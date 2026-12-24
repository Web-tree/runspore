//! A step whose action is a child workflow runs as a child run (spec/host.md §2, Child
//! runs; spec/cli.md, Runs that start runs): the example `examples/release-review/`
//! end to end through the compiled binary, `continue --wait` following into the child,
//! and the binary crashed at the failpoints around the child.

mod common;

use std::os::unix::process::ExitStatusExt;
use std::path::Path;

use common::{Dir, Out};
use serde_json::{json, Value};

const NATIVE: &[&str] = &["--native-kernel", "--poll-ms", "20"];

/// A directory holding a copy of `examples/release-review`.
fn project(name: &str) -> Dir {
    let dir = Dir::new(name);
    let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/release-review");
    copy(&example, &dir.file("release-review"));
    dir
}

fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// `spore --native-kernel --json <args>`, with `failpoint` armed when given.
fn spore(dir: &Dir, failpoint: Option<&str>, args: &[&str]) -> Out {
    let mut all = NATIVE.to_vec();
    all.push("--json");
    all.extend_from_slice(args);
    let mut cmd = dir.cmd(&all);
    if let Some(failpoint) = failpoint {
        cmd.env("RUNSPORE_FAILPOINTS", failpoint);
    }
    common::run(cmd)
}

fn killed(out: &Out) -> bool {
    out.status.signal() == Some(9)
}

/// Every run of the database, as `list --json` gives them.
fn runs(dir: &Dir) -> Vec<Value> {
    let out = spore(dir, None, &["list"]);
    out.json()["runs"].as_array().unwrap().clone()
}

/// The child runs of the database.
fn children(dir: &Dir) -> Vec<Value> {
    runs(dir)
        .into_iter()
        .filter(|r| r["runId"].as_str().unwrap().starts_with("child_"))
        .collect()
}

fn the_child(dir: &Dir) -> String {
    let children = children(dir);
    assert_eq!(children.len(), 1, "{children:?}");
    children[0]["runId"].as_str().unwrap().to_string()
}

/// `continue --wait` follows the run into its child and stops where the child waits
/// for its signal, naming the child and the signals to send it.
fn waits_on_the_child(dir: &Dir, run: &str) -> String {
    let out = spore(dir, None, &["continue", run, "--wait"]);
    assert_eq!(out.code(), Some(0), "{}{}", out.stdout, out.stderr);
    let json = out.json();
    assert_eq!(json["needs"], "child", "{json}");
    let child = the_child(dir);
    let commands: Vec<&str> = json["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap())
        .collect();
    assert!(
        commands.contains(&format!("spore signal {child} review --outcome rejected").as_str()),
        "{commands:?}"
    );
    assert_eq!(json["step"]["kind"], "workflow", "{json}");
    assert_eq!(json["step"]["childRun"], json!(child), "{json}");
    child
}

#[test]
fn the_example_routes_on_two_endings_of_its_child() {
    let dir = project("child-runs-example");
    let out = spore(&dir, None, &["validate", "release-review"]);
    assert_eq!(out.code(), Some(0), "{}", out.stderr);

    // Approved: the child's output reaches the parent's next step.
    let out = spore(&dir, None, &["run", "release-review", "--key", "r1"]);
    assert_eq!(out.code(), Some(6), "held at its child: {}", out.stderr);
    let run = out.json()["runId"].as_str().unwrap().to_string();
    let child = waits_on_the_child(&dir, &run);
    let shown = spore(&dir, None, &["step", "show", &run]).json();
    assert_eq!(
        shown["outcomes"],
        json!(["approved", "rejected"]),
        "the step ends as its child does: {shown}"
    );
    assert_eq!(
        shown["outputSchemas"]["approved"]["required"],
        json!(["by"]),
        "with its child's schemas: {shown}"
    );
    let out = spore(
        &dir,
        None,
        &[
            "signal",
            &child,
            "review",
            "--outcome",
            "approved",
            "--data",
            r#"{"by": "ana"}"#,
        ],
    );
    assert_eq!(out.code(), Some(0), "{}", out.stderr);
    let out = spore(&dir, None, &["continue", &run, "--wait", "--exit-status"]);
    assert_eq!(out.code(), Some(0), "{}{}", out.stdout, out.stderr);
    let status = spore(&dir, None, &["status", &run]).json();
    assert_eq!(status["status"], "completed", "{status}");
    assert_eq!(
        status["result"]["output"],
        json!({"version": "1.2.0", "approvedBy": "ana"}),
        "{status}"
    );
    let child_status = spore(&dir, None, &["status", &child]).json();
    assert_eq!(child_status["status"], "completed");

    // Rejected: the parent takes its other arrow.
    let out = spore(&dir, None, &["run", "release-review", "--key", "r2"]);
    assert_eq!(out.code(), Some(6), "{}", out.stderr);
    let second = out.json()["runId"].as_str().unwrap().to_string();
    let child = children(&dir)
        .into_iter()
        .find(|c| c["status"] == "waiting")
        .expect("the second child waits")["runId"]
        .as_str()
        .unwrap()
        .to_string();
    let out = spore(
        &dir,
        None,
        &["signal", &child, "review", "--outcome", "rejected"],
    );
    assert_eq!(out.code(), Some(0), "{}", out.stderr);
    let out = spore(
        &dir,
        None,
        &["continue", &second, "--wait", "--exit-status"],
    );
    assert_eq!(out.code(), Some(1), "{}{}", out.stdout, out.stderr);
    let status = spore(&dir, None, &["status", &second]).json();
    assert_eq!(status["result"]["error"]["code"], "release.rejected");
}

/// `continue` with no run continues the parent, not its child too.
#[test]
fn continue_without_a_run_takes_the_parent() {
    let dir = project("child-runs-continue");
    let out = spore(&dir, None, &["run", "release-review", "--key", "r1"]);
    assert_eq!(out.code(), Some(6), "{}", out.stderr);
    let run = out.json()["runId"].as_str().unwrap().to_string();
    let out = spore(&dir, None, &["continue"]);
    assert_eq!(out.code(), Some(6), "{}{}", out.stdout, out.stderr);
    assert_eq!(out.json()["runId"], json!(run));
}

/// The binary dies right after it claims the workflow step, before the child exists,
/// and right after the child is created: the next `continue` attaches to the one child
/// of that attempt, and the run completes with one attempt.
#[test]
fn a_crash_around_the_childs_start_attaches_to_one_child() {
    // The second hit of each: the first is the `build` step's.
    for failpoint in ["host.attempt.after-claim:2", "host.attempt.after-effect:2"] {
        let dir = project(&format!("child-runs-{failpoint}"));
        let out = spore(
            &dir,
            Some(failpoint),
            &["run", "release-review", "--key", "r1"],
        );
        assert!(killed(&out), "{failpoint}: {}", out.stderr);
        let run = runs(&dir)
            .into_iter()
            .find(|r| r["runId"].as_str().unwrap().starts_with("run_"))
            .unwrap()["runId"]
            .as_str()
            .unwrap()
            .to_string();
        let child = waits_on_the_child(&dir, &run);
        let out = spore(
            &dir,
            None,
            &[
                "signal",
                &child,
                "review",
                "--outcome",
                "approved",
                "--data",
                r#"{"by": "ana"}"#,
            ],
        );
        assert_eq!(out.code(), Some(0), "{}", out.stderr);
        let out = spore(&dir, None, &["continue", &run, "--wait", "--exit-status"]);
        assert_eq!(out.code(), Some(0), "{failpoint}: {}", out.stderr);
        assert_eq!(children(&dir).len(), 1, "{failpoint}: one child");
        let events = spore(&dir, None, &["events", &run]).json();
        let results = events["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "activity.result")
            .count();
        assert_eq!(
            results, 3,
            "{failpoint}: build, review and publish, once each"
        );
    }
}

/// The binary dies after the child's last turn commits and before the parent's step
/// gets its result: the next `continue` finds the ended child and finishes the step.
#[test]
fn a_crash_between_the_childs_end_and_the_parents_result_recovers() {
    let dir = project("child-runs-after-end");
    let out = spore(&dir, None, &["run", "release-review", "--key", "r1"]);
    assert_eq!(out.code(), Some(6), "{}", out.stderr);
    let run = out.json()["runId"].as_str().unwrap().to_string();
    let child = the_child(&dir);
    let out = spore(
        &dir,
        None,
        &["signal", &child, "review", "--outcome", "rejected"],
    );
    assert_eq!(out.code(), Some(0), "{}", out.stderr);
    // The first commit of this process is the child's last turn.
    let out = spore(&dir, Some("host.turn.after-commit"), &["continue", &run]);
    assert!(killed(&out), "{}{}", out.stdout, out.stderr);
    let child_status = spore(&dir, None, &["status", &child]).json();
    assert_eq!(child_status["status"], "completed");
    let status = spore(&dir, None, &["status", &run, "--no-probe"]).json();
    assert_eq!(status["status"], "running", "the step has no result yet");

    let out = spore(&dir, None, &["continue", &run, "--wait", "--exit-status"]);
    assert_eq!(out.code(), Some(1), "{}{}", out.stdout, out.stderr);
    let status = spore(&dir, None, &["status", &run]).json();
    assert_eq!(status["result"]["error"]["code"], "release.rejected");
}

/// Cancelling the parent cancels its child, as the parent's cancel.
#[test]
fn cancelling_the_parent_cancels_the_child() {
    let dir = project("child-runs-cancel");
    let out = spore(&dir, None, &["run", "release-review", "--key", "r1"]);
    assert_eq!(out.code(), Some(6), "{}", out.stderr);
    let run = out.json()["runId"].as_str().unwrap().to_string();
    let child = the_child(&dir);
    let out = spore(&dir, None, &["cancel", &run, "--reason", "not this week"]);
    assert_eq!(out.code(), Some(0), "{}", out.stderr);
    let status = spore(&dir, None, &["status", &child]).json();
    assert_eq!(status["status"], "cancelled", "{status}");
}

/// A child cancelled by someone else leaves the parent's step stuck; `resolve --retry`
/// starts a new child for the new attempt, and the run completes with it.
#[test]
fn a_retry_of_a_stuck_step_starts_a_new_child() {
    let dir = project("child-runs-retry");
    let out = spore(&dir, None, &["run", "release-review", "--key", "r1"]);
    assert_eq!(out.code(), Some(6), "{}", out.stderr);
    let run = out.json()["runId"].as_str().unwrap().to_string();
    let first = the_child(&dir);
    let out = spore(&dir, None, &["cancel", &first]);
    assert_eq!(out.code(), Some(0), "{}", out.stderr);
    let out = spore(&dir, None, &["continue", &run, "--wait", "--exit-status"]);
    assert_eq!(out.code(), Some(4), "stuck: {}{}", out.stdout, out.stderr);
    // A person's answer must fit the child's schema for the outcome.
    let misfit = ["resolve", &run, "--complete", "approved", "--output", "{}"];
    let out = spore(&dir, None, &misfit);
    assert_eq!(out.code(), Some(2), "{}{}", out.stdout, out.stderr);
    assert!(out.stdout.contains("output.invalid"), "{}", out.stdout);
    let out = spore(&dir, None, &["resolve", &run, "--retry"]);
    assert_eq!(out.code(), Some(0), "{}", out.stderr);
    let out = spore(&dir, None, &["continue", &run, "--wait"]);
    let json = out.json();
    assert_eq!(json["needs"], "child", "{json}");
    let second = json["step"]["childRun"].as_str().unwrap().to_string();
    assert_ne!(second, first);
    let out = spore(
        &dir,
        None,
        &[
            "signal",
            &second,
            "review",
            "--outcome",
            "approved",
            "--data",
            r#"{"by": "bo"}"#,
        ],
    );
    assert_eq!(out.code(), Some(0), "{}", out.stderr);
    let out = spore(&dir, None, &["continue", &run, "--wait", "--exit-status"]);
    assert_eq!(out.code(), Some(0), "{}{}", out.stdout, out.stderr);
}

/// A 0.3 parent `p` whose step `call` runs the child `wait`, which waits for a signal;
/// the workflow action's effect is `effect`.
fn parallel_parent(dir: &Dir, effect: &str) {
    let write = |path: &str, text: &str| {
        let path = dir.file(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write(
        "p/workflow.dot",
        "digraph \"p\" {\n  dialect = \"runspore/0.3\";\n  start = \"call\";\n  call;\n  done [kind=\"complete\"];\n  call -> done;\n}\n",
    );
    write(
        "p/settings.json",
        &json!({
            "format": "runspore.workflow/0.3",
            "actions": {"call": {"kind": "workflow", "workflow": "wait", "effect": effect}},
            "nodes": {"call": {"action": "call"}}
        })
        .to_string(),
    );
    write(
        "p/workflows/wait/workflow.dot",
        "digraph \"wait\" {\n  dialect = \"runspore/0.3\";\n  start = \"wait\";\n  wait [kind=\"await-signal\"];\n  done [kind=\"complete\"];\n  wait -> done;\n}\n",
    );
    write(
        "p/workflows/wait/settings.json",
        &json!({"format": "runspore.workflow/0.3", "nodes": {"wait": {"signal": "go"}}})
            .to_string(),
    );
}

/// The binary dies right after the turn that takes a 0.3 parent's cancel commits, before
/// it cancels the child. A later `spore` cancels the child as the parent's cancel: the
/// sweep for a parent that ended at once, and `status` for one that stops and awaits
/// the child, which then ends.
#[test]
fn a_crash_after_the_parents_cancel_still_cancels_the_child() {
    for effect in ["idempotent", "unsafe"] {
        let dir = Dir::new(&format!("child-runs-cancel-crash-{effect}"));
        parallel_parent(&dir, effect);
        let out = spore(&dir, None, &["run", "p", "--key", "k"]);
        assert_eq!(out.code(), Some(6), "{effect}: {}", out.stderr);
        let run = out.json()["runId"].as_str().unwrap().to_string();
        let child = the_child(&dir);
        let out = spore(&dir, Some("host.turn.after-commit"), &["cancel", &run]);
        assert!(killed(&out), "{effect}: {}{}", out.stdout, out.stderr);
        let status = spore(&dir, None, &["status", &child, "--no-probe"]).json();
        assert_eq!(status["status"], "waiting", "{effect}: the child was left");

        match effect {
            // The parent ended at once: a worker's sweep finds the child left behind.
            "idempotent" => {
                let out = spore(&dir, None, &["continue", &child]);
                assert_eq!(out.code(), Some(7), "{}{}", out.stdout, out.stderr);
            }
            // The parent stops and awaits the child: its status cancels the child,
            // whose end the parent then takes.
            _ => {
                let parent = spore(&dir, None, &["status", &run]).json();
                assert_eq!(parent["status"], "stopping", "{parent}");
                let out = spore(&dir, None, &["continue", &run, "--wait", "--exit-status"]);
                assert_eq!(out.code(), Some(7), "{}{}", out.stdout, out.stderr);
            }
        }
        let status = spore(&dir, None, &["status", &child]).json();
        assert_eq!(status["status"], "cancelled", "{effect}: {status}");
        let parent = spore(&dir, None, &["status", &run]).json();
        assert_eq!(parent["status"], "cancelled", "{effect}: {parent}");
    }
}
