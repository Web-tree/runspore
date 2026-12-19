//! A run's ending outcome (spec/kernel.md §7.4 *Complete*, spec/cli.md): `status`
//! shows it, `--json` carries it, and an output that does not fit its ending's schema
//! fails the run.

mod common;

use common::Dir;
use serde_json::{json, Value};

const FAST: [&str; 3] = ["--native-kernel", "--poll-ms", "20"];

/// Waits for a review and ends `approved` or `withdrawn`; an approval names a reviewer.
fn review() -> Value {
    json!({
        "format": "runspore.workflow/0.2", "name": "review", "start": "wait",
        "outcomes": ["approved", "withdrawn"],
        "outputSchemas": {
            "approved": {"type": "object", "required": ["reviewer"],
                         "properties": {"reviewer": {"type": "string"}}}
        },
        "nodes": {
            "wait": {"kind": "await-signal", "signal": "review",
                     "outcomes": {"approved": "approved", "withdrawn": "withdrawn"}},
            "approved": {"kind": "complete", "outcome": "approved",
                         "output": {"reviewer": {"$get": ["from", "output", "reviewer"]}}},
            "withdrawn": {"kind": "complete", "outcome": "withdrawn"}
        }
    })
}

fn args<'a>(extra: &[&'a str]) -> Vec<&'a str> {
    let mut all = FAST.to_vec();
    all.extend_from_slice(extra);
    all
}

/// A run of `review` at `key`, parked at `wait`; returns its ID.
fn parked(dir: &Dir, key: &str) -> String {
    let out = dir.run(&args(&["--json", "run", "review", "--key", key]));
    assert_eq!(out.code(), Some(3), "{}", out.stdout);
    out.json()["runId"].as_str().unwrap().to_string()
}

fn signal(dir: &Dir, run: &str, outcome: &str, data: &str) {
    let out = dir.run(&args(&[
        "signal",
        run,
        "review",
        "--outcome",
        outcome,
        "--data",
        data,
    ]));
    assert_eq!(out.code(), Some(0), "{}", out.stdout);
}

#[test]
fn status_shows_how_a_run_ended() {
    let dir = Dir::new("endings");
    dir.folder("review", &review());

    let run = parked(&dir, "a");
    let waiting = dir.run(&args(&["--json", "status", &run])).json();
    assert_eq!(waiting["outcome"], Value::Null);

    signal(&dir, &run, "withdrawn", "{}");
    let out = dir.run(&args(&["continue", &run]));
    assert!(
        out.stdout.contains(&format!(
            "run {run} completed at withdrawn with outcome withdrawn"
        )),
        "{}",
        out.stdout
    );
    let done = dir.run(&args(&["--json", "status", &run])).json();
    assert_eq!(done["status"], "completed");
    assert_eq!(done["outcome"], "withdrawn");
    let text = dir.run(&args(&["status", &run])).stdout;
    assert!(text.contains("outcome    withdrawn\n"), "{text}");
}

#[test]
fn an_output_that_does_not_fit_its_endings_schema_fails_the_run() {
    let dir = Dir::new("endings-misfit");
    dir.folder("review", &review());
    let run = parked(&dir, "b");
    signal(&dir, &run, "approved", r#"{"reviewer": 7}"#);
    dir.run(&args(&["continue", &run]));
    let failed = dir.run(&args(&["--json", "status", &run])).json();
    assert_eq!(failed["status"], "failed");
    assert_eq!(failed["outcome"], Value::Null);
    assert_eq!(failed["result"]["error"]["code"], "output.invalid");
    assert_eq!(failed["result"]["error"]["nodeId"], "approved");
}

/// A workflow with no named endings completes with `ok`, and `continue` reads as it
/// always did.
#[test]
fn a_plain_run_ends_ok() {
    let dir = Dir::new("endings-ok");
    dir.folder(
        "plain",
        &json!({"format": "runspore.workflow/0.2", "name": "plain", "start": "done",
                "nodes": {"done": {"kind": "complete"}}}),
    );
    let out = dir.run(&args(&["--json", "run", "plain", "--key", "c"]));
    assert_eq!(out.code(), Some(0), "{}", out.stdout);
    let run = out.json()["runId"].as_str().unwrap().to_string();
    let done = dir.run(&args(&["--json", "status", &run])).json();
    assert_eq!(done["outcome"], "ok");
    let text = dir.run(&args(&["status", &run])).stdout;
    assert!(!text.contains("outcome "), "{text}");
    let out = dir.run(&args(&["continue", &run]));
    assert!(
        out.stdout
            .contains(&format!("run {run} completed at done\n")),
        "{}",
        out.stdout
    );
}
