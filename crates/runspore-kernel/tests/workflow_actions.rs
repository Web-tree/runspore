//! `spec/kernel.md` §2 (W01, W17): a workflow action, whose implementation is a child
//! workflow carried in the root document's `workflows`, and its derived contract.

mod common;

use common::*;
use runspore_kernel::transition;
use runspore_types::model::{code, WORKFLOW_FORMAT};
use runspore_types::reducer::FailureKind::InvalidInput;
use runspore_types::reducer::{Decision, Failure};
use serde_json::{json, Value};

/// `review` waits for a review and ends `approved` or `withdrawn`.
fn review() -> Value {
    json!({
        "format": "runspore.workflow/0.2",
        "name": "review",
        "start": "wait",
        "outcomes": ["approved", "withdrawn"],
        "nodes": {
            "wait": {"kind": "await-signal", "signal": "review",
                     "outcomes": {"approved": "approved", "withdrawn": "withdrawn"}},
            "approved": {"kind": "complete", "outcome": "approved"},
            "withdrawn": {"kind": "complete", "outcome": "withdrawn"}
        }
    })
}

/// `notify` sends one message and ends `ok`.
fn notify(effect: &str) -> Value {
    json!({
        "format": "runspore.workflow/0.2",
        "name": "notify",
        "start": "send",
        "actions": {"send": {"kind": "command", "argv": ["true"], "effect": effect}},
        "nodes": {
            "send": {"kind": "activity", "action": "send", "outcomes": {"ok": "done"}},
            "done": {"kind": "complete"}
        }
    })
}

/// `release` builds, then runs `review` as a step and routes both of its endings.
fn release() -> Value {
    json!({
        "format": "runspore.workflow/0.2",
        "name": "release",
        "start": "build",
        "actions": {
            "build": {"kind": "command", "argv": ["make"], "effect": "idempotent"},
            "review": {"kind": "workflow", "workflow": "review", "effect": "idempotent"}
        },
        "nodes": {
            "build": {"kind": "activity", "action": "build", "outcomes": {"ok": "review"}},
            "review": {"kind": "activity", "action": "review",
                       "input": {"pr": {"$get": ["nodes", "build", "output", "pr"]}},
                       "outcomes": {"approved": "publish", "withdrawn": "abandon"}},
            "publish": {"kind": "complete"},
            "abandon": {"kind": "fail", "error": {"code": "release.withdrawn", "message": "withdrawn"}}
        },
        "workflows": {"review": review()}
    })
}

/// `release` with `review` calling `notify`: a closure two deep.
fn nested(effect: &str) -> Value {
    let mut child = review();
    child["actions"] =
        json!({"notify": {"kind": "workflow", "workflow": "notify", "effect": "idempotent"}});
    child["start"] = json!("notify");
    child["nodes"]["notify"] =
        json!({"kind": "activity", "action": "notify", "outcomes": {"ok": "wait"}});
    let mut root = release();
    root["workflows"]["review"] = child;
    root["workflows"]["notify"] = notify(effect);
    root
}

fn check(workflow: &Value) -> Result<Decision, Failure> {
    transition(&start_request(workflow, json!({})))
}

/// The rule and its details a workflow breaks.
fn refusal(workflow: &Value) -> String {
    let result = check(workflow);
    assert!(result.is_err(), "accepted: {workflow}");
    let failure = result.unwrap_err();
    assert_eq!(failure.kind, InvalidInput);
    assert_eq!(failure.code, code::WORKFLOW_INVALID);
    failure.details
}

fn rule(workflow: &Value) -> String {
    refusal(workflow)[..3].to_string()
}

#[test]
fn a_valid_closure_is_accepted() {
    check(&release()).unwrap();
    check(&nested("idempotent")).unwrap();
    // A child named twice, by the root and by another child, appears once.
    let mut twice = nested("idempotent");
    twice["actions"]["notify"] =
        json!({"kind": "workflow", "workflow": "notify", "effect": "pure"});
    twice["nodes"]["publish"] =
        json!({"kind": "activity", "action": "notify", "outcomes": {"ok": "done"}});
    twice["nodes"]["done"] = json!({"kind": "complete"});
    check(&twice).unwrap();
    // An unsafe child behind an unsafe workflow action.
    let mut root = nested("unsafe");
    root["workflows"]["review"]["actions"]["notify"]["effect"] = json!("unsafe");
    root["actions"]["review"]["effect"] = json!("unsafe");
    check(&root).unwrap();
}

/// The derived contract: the child's outcomes, read by W08 and W13 as any action's.
#[test]
fn the_routes_read_the_childs_endings() {
    let unrouted = without(release(), "/nodes/review/outcomes/withdrawn");
    let details = refusal(&unrouted);
    assert!(details.starts_with("W08"), "{details}");
    assert!(details.contains("withdrawn"), "{details}");
    let extra = with(release(), "/nodes/review/outcomes/ok", json!("publish"));
    assert_eq!(rule(&extra), "W08");
    let schema = with(
        release(),
        "/nodes/review/outputSchemas",
        json!({"approved": {"type": "object"}}),
    );
    check(&schema).unwrap();
    let schema = with(
        release(),
        "/nodes/review/outputSchemas",
        json!({"ok": {"type": "object"}}),
    );
    assert_eq!(rule(&schema), "W13");
    // A child that names no endings ends `ok`.
    let mut ok = release();
    ok["workflows"]["review"] = json!({
        "format": "runspore.workflow/0.2", "name": "review", "start": "done",
        "nodes": {"done": {"kind": "complete"}}
    });
    ok["nodes"]["review"]["outcomes"] = json!({"ok": "publish", "failed": "abandon"});
    check(&ok).unwrap();
}

#[test]
fn w01_workflows_need_format_0_2() {
    let old = with(release(), "/format", json!(WORKFLOW_FORMAT));
    assert_eq!(rule(&old), "W01");
}

/// SWL subworkflows W1: `workflow` names an entry of the root's `workflows`.
#[test]
fn w17_a_workflow_action_names_an_entry() {
    let unknown = with(release(), "/actions/review/workflow", json!("reveiw"));
    assert!(refusal(&unknown).contains("names no entry"));
    let no_map = without(release(), "/workflows");
    assert_eq!(rule(&no_map), "W17");
    let missing = without(release(), "/actions/review/workflow");
    assert_eq!(rule(&missing), "W17");
}

/// SWL subworkflows W2: the contract is the child's, so the action writes none.
#[test]
fn w17_a_workflow_action_writes_only_its_binding_and_effect() {
    for (member, value) in [
        ("outcomes", json!(["approved", "withdrawn"])),
        ("retry", json!({"maxAttempts": 1})),
        ("argv", json!(["make"])),
        ("grants", json!({})),
    ] {
        let written = with(release(), &format!("/actions/review/{member}"), value);
        let details = refusal(&written);
        assert!(details.starts_with("W17"), "{member}: {details}");
        assert!(details.contains(member), "{details}");
    }
}

/// SWL subworkflows W3: an unsafe action anywhere in the child's closure makes the
/// workflow action unsafe.
#[test]
fn w17_an_unsafe_closure_needs_an_unsafe_workflow_action() {
    let details = refusal(&nested("unsafe"));
    assert!(details.starts_with("W17"), "{details}");
    assert!(
        details.contains("\"send\"") && details.contains("\"unsafe\""),
        "{details}"
    );
    // The workflow action in `review` that names `notify` is itself unsafe.
    let mut root = nested("idempotent");
    root["workflows"]["review"]["actions"]["notify"]["effect"] = json!("unsafe");
    assert_eq!(rule(&root), "W17");
}

/// SWL subworkflows W4: no definition reaches itself, the root included.
#[test]
fn w17_no_definition_reaches_itself() {
    let mut root = nested("idempotent");
    root["workflows"]["notify"]["actions"]["back"] =
        json!({"kind": "workflow", "workflow": "review", "effect": "idempotent"});
    root["workflows"]["notify"]["nodes"]["done"] = json!({"kind": "activity", "action": "back", "outcomes": {"approved": "end", "withdrawn": "end"}});
    root["workflows"]["notify"]["nodes"]["end"] = json!({"kind": "complete"});
    let details = refusal(&root);
    assert!(details.contains("reaches itself"), "{details}");

    let mut root = nested("idempotent");
    root["workflows"]["notify"]["actions"]["send"] =
        json!({"kind": "workflow", "workflow": "release", "effect": "idempotent"});
    let details = refusal(&root);
    assert!(details.contains("reaches itself"), "{details}");
}

/// SWL subworkflows W5: a child takes only its input.
#[test]
fn w17_no_params_for_a_workflow_action() {
    let params = with(release(), "/nodes/review/params", json!({"x": 1}));
    let details = refusal(&params);
    assert!(details.starts_with("W17"), "{details}");
    assert!(details.contains("params"), "{details}");
}

/// SWL subworkflows W6: entries keyed by name, one level deep, each one called.
#[test]
fn w17_entries_are_keyed_by_name_flat_and_called() {
    let renamed = with(release(), "/workflows/review/name", json!("check"));
    assert!(refusal(&renamed).contains("named \"check\""));
    let deeper = with(
        release(),
        "/workflows/review/workflows",
        json!({"notify": notify("pure")}),
    );
    assert!(refusal(&deeper).contains("of its own"));
    let unused = with(release(), "/workflows/notify", notify("pure"));
    assert!(refusal(&unused).contains("named by no workflow action"));
}

/// Each entry is a workflow of its own: rules W01–W16 hold in it too.
#[test]
fn every_entry_is_validated_as_a_workflow() {
    let broken = with(
        release(),
        "/workflows/review/outcomes",
        json!(["approved", "withdrawn", "expired"]),
    );
    let details = refusal(&broken);
    assert!(
        details.starts_with("workflows \"review\": W16"),
        "{details}"
    );
}

/// 0.3: `release` splits after the build into the child `review`, run as a step, and a
/// changelog step; both meet at `publish`.
fn parallel_release() -> Value {
    let mut root = release();
    root["format"] = json!("runspore.workflow/0.3");
    root["actions"]["changelog"] =
        json!({"kind": "command", "argv": ["true"], "effect": "idempotent"});
    root["nodes"]["build"]["outcomes"] = json!({"ok": ["changelog", "review"]});
    root["nodes"]["changelog"] =
        json!({"kind": "activity", "action": "changelog", "outcomes": {"ok": "publish"}});
    root["nodes"]["review"]["outcomes"] = json!({"approved": "publish", "withdrawn": "abandon"});
    root
}

/// A workflow action can be a branch's step, and a 0.3 entry is held to the split
/// rules as the root is.
#[test]
fn a_workflow_action_can_run_in_a_branch() {
    check(&parallel_release()).unwrap();

    let mut child = review();
    child["format"] = json!("runspore.workflow/0.3");
    child["nodes"]["wait"]["outcomes"] = json!({"approved": ["approved", "withdrawn"]});
    let mut root = parallel_release();
    root["workflows"]["review"] = child;
    let details = refusal(&root);
    assert!(
        details.starts_with("workflows \"review\": P"),
        "a split whose branches end at two complete nodes: {details}"
    );
}
