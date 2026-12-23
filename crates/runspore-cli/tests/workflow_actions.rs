//! A step whose action is a child workflow (spec/dot.md §2, spec/host.md §2): `spore
//! validate` and `spore build` check and seal the closure, and a run of one starts.
//! `child_runs.rs` runs them.

mod common;

use common::Dir;
use serde_json::{json, Value};

/// `release` runs `review` as its `review` step and routes both of its endings.
fn release() -> Value {
    json!({
        "format": "runspore.workflow/0.2", "name": "release", "start": "review",
        "actions": {"review": {"kind": "workflow", "workflow": "review", "effect": "idempotent"}},
        "nodes": {
            "review": {"kind": "activity", "action": "review",
                       "outcomes": {"approved": "publish", "withdrawn": "abandon"}},
            "publish": {"kind": "complete"},
            "abandon": {"kind": "fail", "error": {"code": "release.withdrawn", "message": "withdrawn"}}
        }
    })
}

fn review() -> Value {
    json!({
        "format": "runspore.workflow/0.2", "name": "review", "start": "wait",
        "outcomes": ["approved", "withdrawn"],
        "nodes": {
            "wait": {"kind": "await-signal", "signal": "review",
                     "outcomes": {"approved": "approved", "withdrawn": "withdrawn"}},
            "approved": {"kind": "complete", "outcome": "approved"},
            "withdrawn": {"kind": "complete", "outcome": "withdrawn"}
        }
    })
}

fn closure(dir: &Dir) {
    dir.folder("release", &release());
    dir.folder("release/workflows/review", &review());
}

#[test]
fn validate_and_build_take_the_closure() {
    let dir = Dir::new("workflow-actions");
    closure(&dir);
    let out = dir.run(&["--native-kernel", "validate", "release"]);
    assert_eq!(out.code(), Some(0), "{}", out.stderr);

    let out = dir.run(&["--native-kernel", "--json", "build", "release"]);
    assert_eq!(out.code(), Some(0), "{}{}", out.stdout, out.stderr);
}

#[test]
fn a_childs_problem_is_reported_at_its_file() {
    let dir = Dir::new("workflow-actions-child");
    closure(&dir);
    let mut child = review();
    child["outcomes"] = json!(["approved", "withdrawn", "expired"]);
    dir.folder("release/workflows/review", &child);
    let out = dir.run(&["--native-kernel", "validate", "--short", "release"]);
    assert_eq!(out.code(), Some(2), "{}", out.stderr);
    assert!(
        out.stderr
            .contains("release/workflows/review/settings.json:"),
        "{}",
        out.stderr
    );
    assert!(
        out.stderr.contains("workflow.unended-outcome"),
        "{}",
        out.stderr
    );
}

/// A child folder checked by itself is checked in its root's closure: it may run
/// another child of the root, and its package carries that child.
#[test]
fn a_child_folder_alone_may_run_another_child() {
    let dir = Dir::new("workflow-actions-child-alone");
    closure(&dir);
    let mut child = review();
    child["actions"] =
        json!({"tell": {"kind": "workflow", "workflow": "tell", "effect": "idempotent"}});
    child["start"] = json!("tell");
    child["nodes"]["tell"] =
        json!({"kind": "activity", "action": "tell", "outcomes": {"ok": "wait"}});
    dir.folder("release/workflows/review", &child);
    dir.folder(
        "release/workflows/tell",
        &json!({
            "format": "runspore.workflow/0.2", "name": "tell", "start": "done",
            "nodes": {"done": {"kind": "complete"}}
        }),
    );
    let out = dir.run(&["--native-kernel", "validate", "release"]);
    assert_eq!(out.code(), Some(0), "{}", out.stderr);
    let out = dir.run(&["--native-kernel", "validate", "release/workflows/review"]);
    assert_eq!(out.code(), Some(0), "{}", out.stderr);
}

/// A child folder checked by itself reports the problems of a child it runs, at that
/// child's file, and is not valid.
#[test]
fn a_child_folder_alone_reports_a_broken_child_it_runs() {
    let dir = Dir::new("workflow-actions-child-alone-broken");
    closure(&dir);
    let mut child = review();
    child["actions"] =
        json!({"tell": {"kind": "workflow", "workflow": "tell", "effect": "idempotent"}});
    child["start"] = json!("tell");
    child["nodes"]["tell"] =
        json!({"kind": "activity", "action": "tell", "outcomes": {"ok": "wait"}});
    dir.folder("release/workflows/review", &child);
    dir.folder(
        "release/workflows/tell",
        &json!({
            "format": "runspore.workflow/0.2", "name": "tell", "start": "send",
            "actions": {"send": {"kind": "command", "argv": ["echo"]}},
            "nodes": {"send": {"kind": "activity", "action": "send", "outcomes": {"ok": "done"}},
                      "done": {"kind": "complete"}}
        }),
    );
    let out = dir.run(&[
        "--native-kernel",
        "validate",
        "--short",
        "release/workflows/review",
    ]);
    assert_eq!(out.code(), Some(2), "{}{}", out.stdout, out.stderr);
    assert!(out.stderr.contains("tell/settings.json"), "{}", out.stderr);
    assert!(out.stderr.contains("action.no-effect"), "{}", out.stderr);
}

/// A start no longer refuses a workflow action: the run is created.
#[test]
fn a_run_with_a_workflow_action_starts() {
    let dir = Dir::new("workflow-actions-start");
    closure(&dir);
    let out = dir.run(&["--native-kernel", "--json", "start", "release"]);
    assert_eq!(out.code(), Some(0), "{}{}", out.stdout, out.stderr);
    assert_eq!(out.json()["created"], json!(true));
}
