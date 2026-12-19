//! A step whose action is a child workflow (spec/dot.md §2, spec/host.md §2): `spore
//! validate` and `spore build` check and seal the closure; no run of one starts yet.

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

/// Running a child is not here yet: a start is refused before anything is stored.
#[test]
fn a_run_with_a_workflow_action_does_not_start() {
    let dir = Dir::new("workflow-actions-start");
    closure(&dir);
    let out = dir.run(&["--native-kernel", "--json", "start", "release"]);
    assert_eq!(out.code(), Some(2), "{}{}", out.stdout, out.stderr);
    let text = format!("{}{}", out.stdout, out.stderr);
    assert!(text.contains("action.workflow-unsupported"), "{text}");
    let out = dir.run(&["--json", "list"]);
    assert_eq!(out.json()["runs"], json!([]), "{}", out.stdout);
}
