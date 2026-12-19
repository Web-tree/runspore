//! A 0.3 workflow with a split, through the compiled binary (spec/cli.md, `status`
//! with several positions; Cancelling a run): the branches show as positions, a
//! signal reaches the branch that waits for it, a branch the gather no longer needs
//! is stopped, and a cancel is a kernel event that lets an unsafe step finish.

mod common;

use std::time::{Duration, Instant};

use common::Dir;
use nix::errno::Errno;
use nix::sys::signal::{kill, Signal};
use nix::unistd::Pid;
use serde_json::{json, Value};

const FAST: [&str; 5] = [
    "--native-kernel",
    "--poll-ms",
    "20",
    "--heartbeat-ms",
    "100",
];

fn args<'a>(extra: &[&'a str]) -> Vec<&'a str> {
    let mut all = FAST.to_vec();
    all.extend_from_slice(extra);
    all
}

/// `spore --json …`: the exit code and the JSON it printed.
fn json(dir: &Dir, extra: &[&str]) -> (Option<i32>, Value) {
    let mut all = vec!["--json"];
    all.extend_from_slice(extra);
    let out = dir.run(&args(&all));
    (out.code(), out.json())
}

fn read(dir: &Dir, name: &str) -> String {
    std::fs::read_to_string(dir.file(name)).unwrap_or_default()
}

/// Waits up to 30 s for `name` to exist and returns what it holds.
fn wait_for(dir: &Dir, name: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !dir.file(name).exists() {
        assert!(Instant::now() < deadline, "{name} never appeared");
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(50));
    read(dir, name)
}

/// `plan` splits into `review` and `lint`, each waiting for its own signal; `join`
/// needs one of them and stops the other; `done` completes the run.
const TWO_SIGNALS: &str = r#"digraph "fanout" {
  dialect = "runspore/0.3";
  start = "plan";
  plan [kind=activity];
  review [kind="await-signal"];
  lint [kind="await-signal"];
  join [kind=activity, need=1, losers=stop];
  done [kind=complete];
  plan -> {review lint};
  review -> join [on="approved"];
  lint -> join [on="clean"];
  join -> done;
}
"#;

fn two_signals_settings() -> Value {
    json!({
        "format": "runspore.workflow/0.3",
        "actions": {
            "plan": {"kind": "command", "effect": "pure", "argv": ["/bin/sh", "-c", "true"]},
            "join": {"kind": "command", "effect": "pure", "argv": ["/bin/sh", "-c", "true"]}
        },
        "nodes": {
            "plan": {"action": "plan"},
            "review": {"signal": "approval"},
            "lint": {"signal": "lint"},
            "join": {"action": "join"},
            "done": {"output": {"$get": ["nodes", "join", "arrivals"]}}
        }
    })
}

/// `plan` splits into `build`, which runs `argv`, and `review`, which waits for a
/// signal; `join` needs one of them and stops the other.
const COMMAND_AND_SIGNAL: &str = r#"digraph "race" {
  dialect = "runspore/0.3";
  start = "plan";
  plan [kind=activity];
  build [kind=activity];
  review [kind="await-signal"];
  join [kind=activity, need=1, losers=stop];
  done [kind=complete];
  plan -> {build review};
  build -> join;
  review -> join [on="approved"];
  join -> done;
}
"#;

fn command_and_signal_settings(argv: Value, effect: &str) -> Value {
    json!({
        "format": "runspore.workflow/0.3",
        "actions": {
            "plan": {"kind": "command", "effect": "pure", "argv": ["/bin/sh", "-c", "true"]},
            "build": {"kind": "command", "effect": effect, "argv": argv},
            "join": {"kind": "command", "effect": "pure", "argv": ["/bin/sh", "-c", "true"]}
        },
        "nodes": {
            "plan": {"action": "plan"},
            "build": {"action": "build"},
            "review": {"signal": "approval"},
            "join": {"action": "join"},
            "done": {}
        }
    })
}

/// `plan`, then `charge`, an unsafe step running `argv`, then `done`: no split, so a
/// cancel while `charge` runs lets it finish (kernel §7.4, Stop).
const UNSAFE_STEP: &str = r#"digraph "charge" {
  dialect = "runspore/0.3";
  start = "plan";
  plan [kind=activity];
  charge [kind=activity];
  done [kind=complete];
  plan -> charge;
  charge -> done;
}
"#;

fn unsafe_step_settings(argv: Value) -> Value {
    json!({
        "format": "runspore.workflow/0.3",
        "actions": {
            "plan": {"kind": "command", "effect": "pure", "argv": ["/bin/sh", "-c", "true"]},
            "charge": {"kind": "command", "effect": "unsafe", "argv": argv}
        },
        "nodes": {
            "plan": {"action": "plan"},
            "charge": {"action": "charge"},
            "done": {}
        }
    })
}

/// A 0.3 workflow folder `wf` in a fresh directory.
fn folder(name: &str, dot: &str, settings: &Value) -> Dir {
    let dir = Dir::new(name);
    let wf = dir.file("wf");
    std::fs::create_dir_all(&wf).unwrap();
    std::fs::write(wf.join("workflow.dot"), dot).unwrap();
    std::fs::write(
        wf.join("settings.json"),
        serde_json::to_vec_pretty(settings).unwrap(),
    )
    .unwrap();
    dir
}

#[test]
fn two_waiting_branches_show_as_positions_and_one_signal_decides_the_gather() {
    let dir = folder("parallel-positions", TWO_SIGNALS, &two_signals_settings());
    let (code, parked) = json(&dir, &["run", "wf", "--key", "k"]);
    assert_eq!(code, Some(3), "{parked}");
    let run = parked["runId"].as_str().unwrap().to_string();
    assert_eq!(parked["status"], "waiting");
    // Branches are entered in the order of the route array, which is sorted.
    let positions = parked["positions"].as_array().unwrap();
    assert_eq!(positions.len(), 2, "{parked}");
    assert_eq!(positions[0]["nodeId"], "lint");
    assert_eq!(positions[1]["nodeId"], "review");
    for position in positions {
        assert_eq!(position["split"], "plan/1");
        assert_eq!(position["from"], json!({"nodeId": "plan", "outcome": "ok"}));
        assert!(position["waiting"].is_object(), "{position}");
        assert!(position["invocation"].is_null() && position["running"].is_null());
    }
    assert_eq!(positions[0]["branch"], "lint");
    assert_eq!(positions[1]["branch"], "review");
    assert_eq!(positions[1]["waiting"]["signal"], "approval");
    // The top-level fields describe the first position, as they do for a run with one.
    assert_eq!(parked["position"]["nodeId"], "lint");
    assert_eq!(parked["position"]["from"]["nodeId"], "plan");
    assert_eq!(parked["waiting"]["signal"], "lint");
    assert_eq!(parked["waiting"]["nodeId"], "lint");

    let text = dir.run(&args(&["status", &run])).stdout;
    for line in [
        "position   lint (lint/1, from plan on ok, branch lint of plan/1)\n",
        "position   review (review/1, from plan on ok, branch review of plan/1)\n",
        "waiting    for signal lint",
        "waiting    for signal approval",
    ] {
        assert!(text.contains(line), "{line:?} missing from:\n{text}");
    }
    let (_, listed) = json(&dir, &["list"]);
    assert_eq!(listed["runs"][0]["nodeId"], "lint, review");

    // The signal the second branch waits for is taken although the run's status is
    // the first branch's too; `join` then needs no more and the first branch is dropped.
    let (code, sent) = json(&dir, &["signal", &run, "approval", "--outcome", "approved"]);
    assert_eq!(code, Some(0), "{sent}");
    let (code, finished) = json(&dir, &["worker", "--run", &run, "--until-parked"]);
    assert_eq!(code, Some(0), "{finished}");
    assert_eq!(finished["status"], "completed");
    assert_eq!(finished["positions"], json!([]));
    assert_eq!(finished["end"]["nodeId"], "done");
    assert_eq!(
        finished["end"]["from"],
        json!({"nodeId": "join", "outcome": "ok"})
    );
    assert_eq!(
        finished["nodes"]["join"]["arrivals"],
        json!({"review": {"outcome": "approved", "output": null}})
    );
    assert_eq!(
        finished["result"]["output"],
        finished["nodes"]["join"]["arrivals"]
    );

    let text = dir.run(&args(&["events", &run])).stdout;
    assert!(text.contains("approved -> join"), "{text}");
}

#[test]
fn a_branch_the_gather_no_longer_needs_is_stopped() {
    let settings =
        command_and_signal_settings(json!(["/bin/sh", "-c", "echo $$ > pid; sleep 30"]), "pure");
    let dir = folder("parallel-loser", COMMAND_AND_SIGNAL, &settings);
    let child = dir.spawn(&args(&["--json", "run", "wf", "--key", "race"]));
    let pid: i32 = wait_for(&dir, "pid").trim().parse().unwrap();
    let (_, listed) = json(&dir, &["list"]);
    let run = listed["runs"][0]["runId"].as_str().unwrap().to_string();
    let (code, status) = json(&dir, &["status", &run, "--no-probe"]);
    assert_eq!(code, Some(0), "{status}");
    assert_eq!(status["status"], "running");
    let positions = status["positions"].as_array().unwrap();
    assert_eq!(positions.len(), 2, "{status}");
    assert_eq!(positions[0]["nodeId"], "build");
    assert!(positions[0]["running"].is_object(), "{status}");
    assert_eq!(positions[1]["waiting"]["signal"], "approval");

    let signalled_at = Instant::now();
    let (code, sent) = json(&dir, &["signal", &run, "approval", "--outcome", "approved"]);
    assert_eq!(code, Some(0), "{sent}");
    let out = child.wait_with_output().unwrap();
    assert!(
        signalled_at.elapsed() < Duration::from_secs(10),
        "the run ended soon after the signal"
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let printed: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(printed["status"], "completed");
    assert_eq!(
        printed["nodes"]["join"]["arrivals"],
        json!({"review": {"outcome": "approved", "output": null}})
    );
    assert!(
        printed["nodes"].get("build").is_none(),
        "{}",
        printed["nodes"]
    );
    assert_eq!(
        kill(Pid::from_raw(pid), None),
        Err(Errno::ESRCH),
        "the stopped branch's command is gone"
    );
    let (_, events) = json(&dir, &["events", &run]);
    let kinds: Vec<&str> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert!(
        kinds.iter().filter(|k| **k == "activity.result").count() >= 3,
        "plan, the expired build and join: {kinds:?}"
    );
    let expired = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["payload"]["status"] == "expired")
        .unwrap_or_else(|| panic!("an expired result for build: {events}"));
    assert_eq!(expired["diagnostics"][0]["code"], "result.stale");
}

#[test]
fn a_cancel_of_a_0_3_run_is_an_event_that_ends_it() {
    let dir = folder("parallel-cancel", TWO_SIGNALS, &two_signals_settings());
    let (code, parked) = json(&dir, &["run", "wf", "--key", "k"]);
    assert_eq!(code, Some(3), "{parked}");
    let run = parked["runId"].as_str().unwrap().to_string();

    let (code, cancelled) = json(
        &dir,
        &["cancel", &run, "--reason", "no longer needed", "--id", "c1"],
    );
    assert_eq!(code, Some(0), "{cancelled}");
    assert_eq!(
        (
            &cancelled["disposition"],
            &cancelled["status"],
            &cancelled["cancel"]["reason"],
            &cancelled["stops"]
        ),
        (
            &json!("applied"),
            &json!("cancelled"),
            &json!("no longer needed"),
            &json!([])
        )
    );
    let (code, status) = json(&dir, &["status", &run]);
    assert_eq!(code, Some(0), "{status}");
    assert_eq!(status["status"], "cancelled");
    // The kernel ends a 0.3 run: its positions are gone, unlike a 0.2 run's.
    assert_eq!(status["positions"], json!([]));
    assert!(status["position"].is_null());
    assert_eq!(status["cancel"]["reason"], "no longer needed");
    assert_eq!(status["cancel"]["at"], cancelled["cancel"]["at"]);
    assert!(status["end"].is_null() && status["waiting"].is_null());
    let text = dir.run(&args(&["status", &run])).stdout;
    assert!(text.contains("cancelled  "), "{text}");
    assert!(text.contains("no longer needed"), "{text}");

    let (code, out) = json(&dir, &["continue", &run]);
    assert_eq!((code, &out["needs"]), (Some(7), &Value::Null), "{out}");
    let (code, listed) = json(&dir, &["list", "--unfinished"]);
    assert_eq!((code, &listed["runs"]), (Some(0), &json!([])));

    let (_, events) = json(&dir, &["events", &run]);
    assert_eq!(events["cancel"]["requestId"], "cancel/c1");
    assert_eq!(events["cancel"]["reason"], "no longer needed");
    let last = events["events"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["kind"], "run.cancelled");
    assert_eq!(last["payload"]["reason"], "no longer needed");
    assert!(last["consumedRevision"].is_string(), "{last}");
    let text = dir.run(&args(&["events", &run])).stdout;
    let last = text.trim_end().lines().last().unwrap().to_string();
    assert!(
        last.contains("run.cancelled")
            && last.contains("no longer needed")
            && last.contains("cancelled"),
        "{last}"
    );

    let (code, again) = json(
        &dir,
        &["cancel", &run, "--reason", "no longer needed", "--id", "c1"],
    );
    assert_eq!(
        (code, &again["disposition"], &again["status"]),
        (Some(0), &json!("duplicate"), &json!("cancelled")),
        "{again}"
    );
    let (code, reused) = json(&dir, &["cancel", &run, "--reason", "other", "--id", "c1"]);
    assert_eq!(
        (code, &reused["error"]["code"]),
        (Some(2), &json!("cancel.id-reused")),
        "{reused}"
    );
    let (code, other) = json(&dir, &["cancel", &run]);
    assert_eq!(
        (code, &other["disposition"]),
        (Some(0), &json!("duplicate"))
    );
}

/// `plan` splits into `left` and `right`, two unsafe steps; `join` needs both.
const TWO_STUCK: &str = r#"digraph "stuck" {
  dialect = "runspore/0.3";
  start = "plan";
  plan [kind=activity];
  left [kind=activity];
  right [kind=activity];
  join [kind=activity];
  done [kind=complete];
  plan -> {left right};
  left -> join;
  right -> join;
  join -> done;
}
"#;

#[test]
fn each_branch_with_an_unknown_outcome_gets_resolve_commands_that_name_its_step() {
    let slow = |name: &str| {
        json!({"kind": "command", "effect": "unsafe",
               "argv": ["/bin/sh", "-c", format!("touch {name}; sleep 5")]})
    };
    let ok = json!({"kind": "command", "effect": "pure", "argv": ["/bin/sh", "-c", "true"]});
    let settings = json!({
        "format": "runspore.workflow/0.3",
        "actions": {"plan": ok, "left": slow("left"), "right": slow("right"), "join": ok},
        "nodes": {"plan": {"action": "plan"}, "left": {"action": "left"},
                  "right": {"action": "right"}, "join": {"action": "join"}, "done": {}}
    });
    let dir = folder("parallel-unknown", TWO_STUCK, &settings);
    // Both unsafe steps start; the worker dies; the next run finds both leases out.
    let leased = ["--lease-ms", "500"];
    let mut child = dir.spawn(&args(&[&leased[..], &["run", "wf", "--key", "k"]].concat()));
    wait_for(&dir, "left");
    wait_for(&dir, "right");
    child.kill().unwrap();
    child.wait().unwrap();
    // The run parks once one branch is unknown; driving it again sweeps the other.
    let deadline = Instant::now() + Duration::from_secs(30);
    let parked = loop {
        let (code, parked) = json(&dir, &[&leased[..], &["run", "wf", "--key", "k"]].concat());
        assert_eq!(code, Some(4), "{parked}");
        assert_eq!(parked["status"], "needs-intervention", "{parked}");
        let positions = parked["positions"].as_array().unwrap();
        assert_eq!(positions.len(), 2, "{parked}");
        if positions.iter().all(|p| p["intervention"].is_object()) {
            break parked;
        }
        assert!(Instant::now() < deadline, "{parked}");
        std::thread::sleep(Duration::from_millis(100));
    };
    let run = parked["runId"].as_str().unwrap().to_string();
    let positions = parked["positions"].as_array().unwrap();
    for position in positions {
        let intervention = &position["intervention"];
        let id = intervention["invocationId"].as_str().unwrap();
        assert_eq!(
            intervention["commands"][0],
            format!("spore resolve {run} {id} --retry"),
            "{intervention}"
        );
    }

    // Without the invocation ID, `resolve` cannot tell which step is meant.
    let (code, refused) = json(&dir, &["resolve", &run, "--complete", "ok"]);
    assert_eq!(
        (code, &refused["error"]["code"]),
        (Some(2), &json!("run.several-invocations")),
        "{refused}"
    );
    // Each listed command works as printed.
    for position in positions {
        let command = position["intervention"]["commands"][1].as_str().unwrap();
        let words: Vec<&str> = command.split(' ').skip(1).collect();
        assert_eq!(words[3..], ["--complete", "ok"], "{command}");
        let (code, out) = json(&dir, &words);
        assert_eq!(code, Some(0), "{command}: {out}");
    }
    let (code, finished) = json(&dir, &["worker", "--run", &run, "--until-parked"]);
    assert_eq!(
        (code, &finished["status"]),
        (Some(0), &json!("completed")),
        "{finished}"
    );
}

#[test]
fn a_cancel_lets_an_unsafe_step_finish_first() {
    let settings = unsafe_step_settings(json!(["/bin/sh", "-c", "echo $$ > pid; sleep 2"]));
    let dir = folder("parallel-stopping", UNSAFE_STEP, &settings);
    let child = dir.spawn(&args(&["--json", "run", "wf", "--key", "charge"]));
    let pid: i32 = wait_for(&dir, "pid").trim().parse().unwrap();
    let (_, listed) = json(&dir, &["list"]);
    let run = listed["runs"][0]["runId"].as_str().unwrap().to_string();

    let (code, cancelled) = json(&dir, &["cancel", &run, "--reason", "changed my mind"]);
    assert_eq!(code, Some(0), "{cancelled}");
    assert_eq!(cancelled["disposition"], "applied");
    assert_eq!(cancelled["status"], "stopping", "{cancelled}");
    assert_eq!(cancelled["cancel"]["reason"], "changed my mind");
    let text = dir.run(&args(&["status", &run, "--no-probe"])).stdout;
    assert!(
        text.contains("status     stopping\n") || text.contains("status     cancelled\n"),
        "{text}"
    );
    if text.contains("status     stopping\n") {
        assert!(
            text.contains("stopping   the run ends cancelled once charge has finished\n"),
            "{text}"
        );
        assert!(
            kill(Pid::from_raw(pid), None).is_ok(),
            "the unsafe step keeps running"
        );
    }

    let out = child.wait_with_output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(7),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let printed: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(printed["status"], "cancelled");
    assert_eq!(
        printed["nodes"]["charge"]["outcome"], "ok",
        "{}",
        printed["nodes"]
    );
    assert_eq!(printed["positions"], json!([]));
    assert_eq!(printed["cancel"]["reason"], "changed my mind");
    let (_, status) = json(&dir, &["status", &run]);
    assert_eq!(status["status"], "cancelled");
    assert_eq!(status["pending"], Value::Null);
}

/// A cancelled run whose unsafe step then dies with its result unknown needs a person,
/// and `status` still shows the cancel: its reason, time and request ID.
#[test]
fn a_cancel_stays_shown_while_its_unsafe_step_needs_resolving() {
    let settings = unsafe_step_settings(json!(["/bin/sh", "-c", "echo $$ > pid; sleep 60"]));
    let dir = folder("parallel-stopping-unknown", UNSAFE_STEP, &settings);
    let child = dir.spawn(&args(&["--json", "run", "wf", "--key", "charge"]));
    let pid: i32 = wait_for(&dir, "pid").trim().parse().unwrap();
    let (_, listed) = json(&dir, &["list"]);
    let run = listed["runs"][0]["runId"].as_str().unwrap().to_string();

    let (code, cancelled) = json(&dir, &["cancel", &run, "--reason", "changed my mind"]);
    assert_eq!(code, Some(0), "{cancelled}");
    assert_eq!(cancelled["status"], "stopping", "{cancelled}");
    kill(Pid::from_raw(pid), Signal::SIGKILL).unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(4),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );

    let (_, status) = json(&dir, &["status", &run, "--no-probe"]);
    assert_eq!(status["status"], "needs-intervention", "{status}");
    assert_eq!(status["pending"]["status"], "cancelled", "{status}");
    assert_eq!(status["cancel"]["reason"], "changed my mind", "{status}");
    let (_, events) = json(&dir, &["events", &run]);
    assert_eq!(events["cancel"]["reason"], "changed my mind", "{events}");
}

/// A quarantined 0.3 run takes no turn, so a cancel event would never be consumed: it
/// is cancelled in the store instead, which lifts the quarantine and ends the run.
#[test]
fn a_quarantined_run_is_cancelled_at_once() {
    let dir = folder(
        "parallel-cancel-quarantined",
        TWO_SIGNALS,
        &two_signals_settings(),
    );
    let (code, parked) = json(&dir, &["run", "wf", "--key", "k"]);
    assert_eq!(code, Some(3), "{parked}");
    let run = parked["runId"].as_str().unwrap().to_string();
    let db = rusqlite::Connection::open(dir.file("runspore.db")).unwrap();
    db.execute("DELETE FROM artifacts", []).unwrap();
    json(&dir, &["signal", &run, "lint", "--outcome", "clean"]);
    json(&dir, &["continue", &run]);
    let (_, status) = json(&dir, &["status", &run, "--no-probe"]);
    assert!(
        status["quarantine"].is_object(),
        "not quarantined: {status}"
    );

    let (code, cancelled) = json(&dir, &["cancel", &run, "--reason", "abandoned"]);
    assert_eq!(code, Some(0), "{cancelled}");
    assert_eq!(cancelled["disposition"], "applied", "{cancelled}");
    assert_eq!(cancelled["status"], "cancelled", "{cancelled}");
    let (_, status) = json(&dir, &["status", &run, "--no-probe"]);
    assert_eq!(status["status"], "cancelled", "{status}");
    assert_eq!(status["quarantine"], Value::Null, "{status}");
    assert_eq!(status["cancel"]["reason"], "abandoned", "{status}");
}
