//! `spec/kernel.md` §2 (W01, W16) and §7.4 *Complete*: a workflow's named endings,
//! the outcome a completed run records, and the check of its output against the
//! ending's schema.

mod common;

use common::*;
use runspore_kernel::transition;
use runspore_types::model::{code, event_kind, WORKFLOW_FORMAT};
use runspore_types::reducer::FailureKind::InvalidInput;
use runspore_types::reducer::{Decision, Failure};
use serde_json::{json, Value};

/// The `review` child of the SWL subworkflows fixtures: it waits for a review and
/// ends `approved` or `withdrawn`, each with its own output schema.
fn review() -> Value {
    json!({
        "format": "runspore.workflow/0.2",
        "name": "review",
        "start": "wait",
        "outcomes": ["approved", "withdrawn"],
        "outputSchemas": {
            "approved": {"type": "object", "required": ["reviewer"],
                         "properties": {"reviewer": {"type": "string"}}},
            "withdrawn": {"type": "object", "required": ["reason"],
                          "properties": {"reason": {"type": "string"}}}
        },
        "nodes": {
            "wait": {"kind": "await-signal", "signal": "review",
                     "outcomes": {"approved": "approved", "withdrawn": "withdrawn"}},
            "approved": {"kind": "complete", "outcome": "approved",
                         "output": {"reviewer": {"$get": ["from", "output", "reviewer"]}}},
            "withdrawn": {"kind": "complete", "outcome": "withdrawn",
                          "output": {"reason": {"$get": ["from", "output", "reason"]}}}
        }
    })
}

fn check(workflow: &Value) -> Result<Decision, Failure> {
    transition(&start_request(workflow, json!({})))
}

/// The rule a workflow breaks, from the failure's details.
fn rule(workflow: &Value) -> String {
    let result = check(workflow);
    assert!(result.is_err(), "accepted: {workflow}");
    let failure = result.unwrap_err();
    assert_eq!(failure.kind, InvalidInput);
    assert_eq!(failure.code, code::WORKFLOW_INVALID);
    failure.details[..3].to_string()
}

#[test]
fn the_review_workflow_is_valid() {
    check(&review()).unwrap();
}

#[test]
fn w01_endings_need_format_0_2() {
    let old = |w: Value| with(w, "/format", json!(WORKFLOW_FORMAT));
    assert_eq!(rule(&old(review())), "W01");
    let no_schemas = without(review(), "/outputSchemas");
    assert_eq!(rule(&old(no_schemas.clone())), "W01");
    let one_ending = json!({
        "format": WORKFLOW_FORMAT, "name": "one", "start": "done",
        "nodes": {"done": {"kind": "complete", "outcome": "ok"}}
    });
    assert_eq!(rule(&one_ending), "W01");
}

/// S2: `outcomes` empty, repeating a name, or using a reserved or malformed name.
#[test]
fn w16_outcomes_are_well_formed() {
    for outcomes in [
        json!([]),
        json!(["approved", "withdrawn", "approved"]),
        json!(["approved", "withdrawn", "failed"]),
        json!(["approved", "withdrawn", "exhausted"]),
        json!(["approved", "withdrawn", "unmet"]),
        json!(["approved", "withdrawn", "Expired"]),
    ] {
        assert_eq!(rule(&with(review(), "/outcomes", outcomes)), "W16");
    }
}

/// S3: a `complete` node ends with an outcome its workflow does not declare; with no
/// `outcomes`, any outcome but `ok`.
#[test]
fn w16_a_complete_node_ends_with_a_declared_outcome() {
    let accepted = with(review(), "/nodes/approved/outcome", json!("accepted"));
    assert_eq!(rule(&accepted), "W16");
    // No outcome on the node is `ok`, which `review` does not declare.
    assert_eq!(rule(&without(review(), "/nodes/approved/outcome")), "W16");

    let single = json!({
        "format": "runspore.workflow/0.2", "name": "one", "start": "done",
        "nodes": {"done": {"kind": "complete", "outcome": "ok"}}
    });
    check(&single).unwrap();
    // `ok` is the default, so the state never spells it.
    let run = Run::started(&single, json!({}));
    assert_eq!(run.status(), "completed");
    assert!(run.state().get("outcome").is_none());
    assert_eq!(
        rule(&with(single, "/nodes/done/outcome", json!("done"))),
        "W16"
    );
}

/// S4: a declared outcome that no `complete` node ends with.
#[test]
fn w16_every_declared_outcome_is_some_complete_nodes() {
    let expired = with(
        review(),
        "/outcomes",
        json!(["approved", "withdrawn", "expired"]),
    );
    assert_eq!(rule(&expired), "W16");
    // Two complete nodes may end the same way.
    let both = with(review(), "/nodes/withdrawn/outcome", json!("approved"));
    let both = with(both, "/outcomes", json!(["approved"]));
    let both = without(both, "/outputSchemas/withdrawn");
    check(&both).unwrap();
    // Without `outcomes`, `ok` is not declared but defaulted: a workflow may still end
    // at `fail` nodes alone.
    let failing = json!({
        "format": "runspore.workflow/0.2", "name": "fails", "start": "end",
        "nodes": {"end": {"kind": "fail", "error": {"code": "x", "message": "y"}}}
    });
    check(&failing).unwrap();
}

/// S5: an `outputSchemas` key that is not a declared outcome; and, as W13 for a
/// node, an empty `outputSchemas` or a schema that is not an object.
#[test]
fn w16_output_schemas_name_declared_outcomes() {
    let expired = with(
        review(),
        "/outputSchemas/expired",
        json!({"type": "object"}),
    );
    assert_eq!(rule(&expired), "W16");
    let ok = with(
        without(review(), "/outcomes"),
        "/outputSchemas",
        json!({"ok": {}}),
    );
    assert_eq!(
        rule(&ok),
        "W16",
        "no outcomes means only ok, which no node ends with"
    );
    assert_eq!(rule(&with(review(), "/outputSchemas", json!({}))), "W16");
    assert_eq!(
        rule(&with(review(), "/outputSchemas/approved", json!(true))),
        "W16"
    );
}

/// S6: `outcome` on a node that is not `complete` does not decode.
#[test]
fn an_outcome_on_another_node_does_not_decode() {
    let failure = check(&with(review(), "/nodes/wait/outcome", json!("approved"))).unwrap_err();
    assert_eq!(failure.code, code::WORKFLOW_INVALID);
    assert!(failure.details.contains("outcome"), "{}", failure.details);
}

#[test]
fn a_completed_run_records_its_ending_outcome() {
    let mut run = Run::started(&review(), json!({}));
    run.signal(
        "review",
        Some("withdrawn"),
        json!({"reason": "stale"}),
        1_500,
    );
    let state = run.state();
    assert_eq!(state["status"], json!("completed"));
    assert_eq!(state["outcome"], json!("withdrawn"));
    assert_eq!(state["result"], json!({"output": {"reason": "stale"}}));
}

/// A workflow with no named endings writes no `outcome`: its snapshots are the bytes
/// they were before endings existed.
#[test]
fn a_run_that_ends_ok_records_no_outcome() {
    let mut run = Run::started(&review_loop(), json!({"repo": "r"}));
    run.signal("approval", Some("approved"), json!(null), 1_500);
    run.succeed("ok", json!({"v": 1}), 2_000);
    let state = run.state();
    assert_eq!(state["status"], json!("completed"));
    assert!(state.get("outcome").is_none(), "{state}");
}

#[test]
fn an_output_that_does_not_fit_its_endings_schema_fails_the_run() {
    let mut run = Run::started(&review(), json!({}));
    run.signal("review", Some("approved"), json!({"reviewer": 7}), 1_500);
    let state = run.state();
    assert_eq!(state["status"], json!("failed"));
    assert!(state.get("outcome").is_none(), "{state}");
    let error = &state["result"]["error"];
    assert_eq!(error["code"], json!(code::OUTPUT_INVALID));
    assert_eq!(error["nodeId"], json!("approved"));
    assert_eq!(
        error["details"]["errors"][0]["path"],
        json!("/reviewer"),
        "{error}"
    );
}

/// The schema belongs to the outcome, not the node: a node ending without one is not
/// checked.
#[test]
fn an_ending_without_a_schema_is_not_checked() {
    let workflow = without(review(), "/outputSchemas/withdrawn");
    let mut run = Run::started(&workflow, json!({}));
    run.signal("review", Some("withdrawn"), json!({"reason": 1}), 1_500);
    assert_eq!(run.status(), "completed");
}

/// A snapshot that says a run which is not completed has an outcome is not one the
/// kernel wrote.
#[test]
fn only_a_completed_snapshot_has_an_outcome() {
    let mut run = Run::started(&review(), json!({}));
    let mut state = run.state();
    state["outcome"] = json!("approved");
    run.snapshot = Some(canon(&state));
    let result = run.apply(
        event_kind::SIGNAL_RECEIVED,
        &json!({"name": "review", "outcome": "approved", "data": {"reviewer": "a"}}),
        1_500,
    );
    assert_failure(result, InvalidInput, code::STATE_INVALID);
}

/// 0.3: two branches that each wait for a review, gathered at a named ending whose
/// output reads both arrivals.
fn two_reviews() -> Value {
    json!({
        "format": "runspore.workflow/0.3",
        "name": "two-reviews",
        "start": "ask",
        "outcomes": ["approved"],
        "outputSchemas": {
            "approved": {"type": "object", "required": ["first", "second"],
                         "properties": {"first": {"type": "string"},
                                        "second": {"type": "string"}}}
        },
        "nodes": {
            "ask": {"kind": "await-signal", "signal": "go", "outcomes": {"ok": ["first", "second"]}},
            "first": {"kind": "await-signal", "signal": "first", "outcomes": {"ok": "approved"}},
            "second": {"kind": "await-signal", "signal": "second", "outcomes": {"ok": "approved"}},
            "approved": {"kind": "complete", "outcome": "approved",
                         "output": {"first": {"$get": ["arrivals", "first", "output", "by"]},
                                    "second": {"$get": ["arrivals", "second", "output", "by"]}}}
        }
    })
}

/// A gather can be a named ending: the run completes with its outcome once both
/// branches have arrived, and the output it builds from the arrivals is checked
/// against that ending's schema.
#[test]
fn a_gather_that_is_a_named_ending_records_its_outcome() {
    let mut run = Run::started(&two_reviews(), json!({}));
    run.signal("go", Some("ok"), json!(null), 1_000);
    run.signal("first", Some("ok"), json!({"by": "ana"}), 1_500);
    assert_eq!(run.status(), "waiting");
    run.signal("second", Some("ok"), json!({"by": "bo"}), 2_000);
    let state = run.state();
    assert_eq!(state["status"], json!("completed"), "{state}");
    assert_eq!(state["outcome"], json!("approved"));
    assert_eq!(
        state["result"],
        json!({"output": {"first": "ana", "second": "bo"}})
    );
}

#[test]
fn a_gather_whose_output_misfits_its_ending_fails_the_run() {
    let mut run = Run::started(&two_reviews(), json!({}));
    run.signal("go", Some("ok"), json!(null), 1_000);
    run.signal("first", Some("ok"), json!({"by": "ana"}), 1_500);
    run.signal("second", Some("ok"), json!({"by": 7}), 2_000);
    let state = run.state();
    assert_eq!(state["status"], json!("failed"), "{state}");
    assert!(state.get("outcome").is_none(), "{state}");
    assert_eq!(
        state["result"]["error"]["code"],
        json!(code::OUTPUT_INVALID)
    );
    assert_eq!(state["result"]["error"]["nodeId"], json!("approved"));
}

/// `unmet` is reserved for a gather in 0.3, so no workflow ending may take the name.
#[test]
fn w16_unmet_is_no_ending_in_a_0_3_workflow() {
    let workflow = with(two_reviews(), "/outcomes", json!(["approved", "unmet"]));
    assert_eq!(rule(&workflow), "W16");
}
