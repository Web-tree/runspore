//! A run whose steps use shared actions (docs/design/c23): each step finds the action's
//! files where its author put them, in the run's own workflow and in one that a shared
//! action runs, after the spore's folder is gone.

mod common;

use common::Dir;
use serde_json::{json, Value};

const FAST: [&str; 3] = ["--native-kernel", "--poll-ms", "20"];

fn write(dir: &Dir, path: &str, text: &str) {
    let target = dir.file(path);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    std::fs::write(target, text).unwrap();
}

/// A workflow folder of one step, `work`, which ends the run with what it returns.
fn workflow(dir: &Dir, folder: &str, action: Value) {
    let name = folder.rsplit('/').next().unwrap();
    write(
        dir,
        &format!("{folder}/workflow.dot"),
        &format!(
            "digraph {name} {{\n  dialect=\"runspore/0.2\"; start=work;\n  work -> done;\n  \
             done [kind=complete];\n}}\n"
        ),
    );
    let settings = json!({
        "format": "runspore.workflow/0.2",
        "actions": {"work": action},
        "nodes": {"work": {"action": "work"}, "done": {"output": {"$get": ["nodes", "work", "output"]}}}
    });
    write(
        dir,
        &format!("{folder}/settings.json"),
        &settings.to_string(),
    );
}

fn action(dir: &Dir, name: &str, binding: Value) {
    let action = json!({"format": "runspore.action/0.1", "signature": {"effect": "idempotent"},
                        "binding": binding});
    write(
        dir,
        &format!("images/actions/{name}/action.json"),
        &action.to_string(),
    );
}

/// A spore whose action `say` prints a file of its own folder.
fn spore(name: &str) -> Dir {
    let dir = Dir::new(name);
    write(
        &dir,
        "images/spore.toml",
        "format = \"runspore.spore/0.1\"\n",
    );
    let script = "cat \"$RUNSPORE_STEP_FILES/words/hello.txt\"";
    action(
        &dir,
        "say",
        json!({"kind": "command", "argv": ["sh", "-c", script], "assets": ["words/hello.txt"]}),
    );
    write(
        &dir,
        "images/actions/say/words/hello.txt",
        "from the action",
    );
    dir
}

/// What the one step of `workflow` printed.
fn printed(dir: &Dir, workflow: &str) -> Value {
    let mut args = FAST.to_vec();
    args.extend(["--json", "start", workflow, "--key", "k"]);
    let started = dir.run(&args);
    assert_eq!(
        started.code(),
        Some(0),
        "{}{}",
        started.stdout,
        started.stderr
    );
    // The run holds all it needs: nothing of the spore is read again.
    std::fs::remove_dir_all(dir.file("images")).unwrap();
    let run = started.json()["runId"].as_str().unwrap().to_string();
    let mut args = FAST.to_vec();
    args.extend(["--json", "worker", "--run", &run, "--until-parked"]);
    let out = dir.run(&args);
    assert_eq!(out.code(), Some(0), "{}{}", out.stdout, out.stderr);
    out.json()["result"]["output"]["stdout"].clone()
}

#[test]
fn a_step_finds_its_linked_action_s_files() {
    let dir = spore("linked-files");
    workflow(&dir, "images/workflows/greet", json!({"use": "say"}));
    assert_eq!(printed(&dir, "images/workflows/greet"), "from the action");
}

#[test]
fn so_does_a_step_of_a_workflow_a_linked_action_runs() {
    let dir = spore("linked-child");
    action(&dir, "greet", json!({"kind": "workflow"}));
    workflow(&dir, "images/actions/greet", json!({"use": "say"}));
    workflow(&dir, "images/workflows/day", json!({"use": "greet"}));
    assert_eq!(printed(&dir, "images/workflows/day"), "from the action");
}
