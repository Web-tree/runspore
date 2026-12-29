//! Child runs (spec/host.md §2, Child runs): an invocation of a workflow action runs as
//! a run of its child workflow, held until the child ends; the child's ending is the
//! step's result; a cancel goes down the tree; a signal goes to the child by its own
//! ID; a restart attaches to the same child. The real kernel and SQLite store.

mod common;

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use runspore_host::needs::Need;
use runspore_host::{
    ActivityOutput, ActivityRegistry, Engine, EngineConfig, NativeRunner, RunIds,
    CANCELLED_BY_PARENT, CHILD_CANCELLED, CHILD_HOLD_MS, CHILD_UNREACHABLE,
};
use runspore_kernel::NativeReducer;
use runspore_store_sqlite::SqliteStore;
use runspore_types::canonical;
use runspore_types::digest::ids;
use runspore_types::model::Resolution;
use runspore_types::store::*;
use serde_json::{json, Value};
use tokio::sync::Notify;

/// `review` waits for the signal `review`: `approved` ends it `approved` with the
/// signal's data, `withdrawn` ends it `withdrawn`, and `broken` fails it.
fn review() -> Value {
    json!({
        "format": "runspore.workflow/0.2", "name": "review", "start": "wait",
        "outcomes": ["approved", "withdrawn"],
        "nodes": {
            "wait": {"kind": "await-signal", "signal": "review",
                     "outcomes": {"approved": "approved", "withdrawn": "withdrawn",
                                  "broken": "broken"}},
            "approved": {"kind": "complete", "outcome": "approved",
                         "output": {"$get": ["nodes", "wait", "output"]}},
            "withdrawn": {"kind": "complete", "outcome": "withdrawn"},
            "broken": {"kind": "fail", "error": {"code": "review.broken", "message": "it broke"}}
        }
    })
}

/// `release` runs `review` as its step `review` with the run's input: `approved`
/// completes with the child's output, `withdrawn` fails, and a failed step completes
/// with its error.
fn release(effect: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "format": "runspore.workflow/0.2", "name": "release", "start": "review",
        "actions": {"review": {"kind": "workflow", "workflow": "review", "effect": effect}},
        "nodes": {
            "review": {"kind": "activity", "action": "review", "input": {"$get": ["input"]},
                       "outcomes": {"approved": "publish", "withdrawn": "abandon",
                                    "failed": "broken"}},
            "publish": {"kind": "complete", "output": {"$get": ["nodes", "review", "output"]}},
            "abandon": {"kind": "fail", "error": {"code": "release.withdrawn", "message": "no"}},
            "broken": {"kind": "complete", "output": {"$get": ["nodes", "review", "output"]}}
        },
        "workflows": {"review": review()}
    }))
    .unwrap()
}

fn config(path: &Path) -> EngineConfig {
    EngineConfig {
        poll_ms: 5,
        heartbeat_ms: 50,
        stop_grace_ms: 200,
        base_dir: path.parent().unwrap().to_path_buf(),
        db_path: Some(path.to_path_buf()),
        guard: env!("CARGO_BIN_EXE_runspore-guard").into(),
        ..EngineConfig::default()
    }
}

fn engine_with(path: &Path, native: NativeRunner, config: EngineConfig) -> Engine {
    Engine::new(
        Arc::new(SqliteStore::open(path).unwrap()),
        Arc::new(NativeReducer),
        ActivityRegistry::with_builtins(native),
        config,
    )
}

fn engine_on(path: &Path) -> Engine {
    engine_with(path, NativeRunner::new(), config(path))
}

async fn view(engine: &Engine, key: &RunKey) -> RunView {
    engine.get_run(key).await.unwrap().unwrap()
}

/// The run's only child.
async fn child_of(engine: &Engine, key: &RunKey) -> RunView {
    let children: Vec<RunView> = engine
        .runs()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.parent.as_ref().is_some_and(|p| p.run_id == key.run))
        .collect();
    assert_eq!(children.len(), 1, "one child: {children:?}");
    children.into_iter().next().unwrap()
}

/// The run's result output, or its error.
fn result(view: &RunView) -> Value {
    let state: Value = serde_json::from_slice(view.snapshot.as_ref().unwrap()).unwrap();
    state["result"].clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_that_completes_gives_its_ending_and_output() {
    let path = temp_db("child-completes");
    let engine = engine_on(&path);
    let key = engine
        .start(&release("idempotent"), json!({"change": 7}), "r1")
        .await
        .unwrap()
        .key;
    let parked = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(parked.status, "running");

    // The parent waits on its child, which waits for its signal.
    let child = child_of(&engine, &key).await;
    assert_eq!(child.status, "waiting");
    assert_eq!(
        child.parent,
        Some(RunParent {
            run_id: key.run.clone(),
            node_id: "review".into()
        })
    );
    assert_eq!(child.start_key, "r1/review/1");
    assert!(child.key.run.starts_with("child_"), "{}", child.key.run);
    assert_eq!(
        engine.start_input(&child.key).await.unwrap(),
        Some(json!({"change": 7})),
        "the child's input is the step's input"
    );
    let runs = engine.runs().await.unwrap();
    let needs = engine.needs(&parked, &runs).await.unwrap();
    assert_eq!(needs.need, Some(Need::Child));
    let step = needs.step.expect("the workflow step");
    assert_eq!(step.kind, "workflow");
    assert_eq!(step.child_run.as_deref(), Some(child.key.run.as_str()));
    assert_eq!(step.holder, Some(json!({"childRun": child.key.run})));

    // A signal goes to the child by its own ID; the parent's own signals do not.
    engine
        .signal(
            &key,
            "to-parent",
            "review",
            Some("withdrawn".into()),
            json!(null),
        )
        .await
        .unwrap();
    engine
        .signal(
            &child.key,
            "m1",
            "review",
            Some("approved".into()),
            json!({"by": "ana"}),
        )
        .await
        .unwrap();
    let done = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(done.status, "completed");
    assert_eq!(result(&done), json!({"output": {"by": "ana"}}));
    let results = results(&engine, &key).await;
    assert_eq!(results.len(), 1, "one attempt: {results:?}");
    assert_eq!(results[0]["status"], "success");
    assert_eq!(results[0]["outcome"], "approved");
    assert_eq!(view(&engine, &child.key).await.status, "completed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_that_fails_fails_the_step_once() {
    let path = temp_db("child-fails");
    let engine = engine_on(&path);
    let key = engine
        .start(&release("idempotent"), json!({}), "r1")
        .await
        .unwrap()
        .key;
    engine.run_until_parked(&key).await.unwrap();
    let child = child_of(&engine, &key).await;
    engine
        .signal(
            &child.key,
            "m1",
            "review",
            Some("broken".into()),
            json!(null),
        )
        .await
        .unwrap();
    let done = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(done.status, "completed", "through the failed route");
    let error = &result(&done)["output"]["error"];
    assert_eq!(error["code"], "review.broken");
    assert_eq!(error["message"], "it broke");
    assert_eq!(error["details"]["childRun"], json!(child.key.run));
    let results = results(&engine, &key).await;
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["status"], "failure");
    assert_eq!(results[0]["retryable"], false);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_someone_else_cancels_is_child_cancelled() {
    let path = temp_db("child-cancelled");
    let engine = engine_on(&path);
    let key = engine
        .start(&release("idempotent"), json!({}), "r1")
        .await
        .unwrap()
        .key;
    engine.run_until_parked(&key).await.unwrap();
    let child = child_of(&engine, &key).await;
    let cancelled = engine
        .cancel(&child.key, "person", Some("not now"))
        .await
        .unwrap();
    assert_eq!(cancelled.status, STATUS_CANCELLED);
    let done = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(done.status, "completed", "through the failed route");
    assert_eq!(
        result(&done)["output"]["error"]["code"],
        json!(CHILD_CANCELLED)
    );
}

/// A person's retry of a stuck workflow step is attempt 2 of the same invocation: it
/// starts a new child, named by the attempt too, and the run goes on with that child.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retry_of_a_stuck_workflow_step_starts_a_new_child() {
    let path = temp_db("child-retry");
    let engine = engine_on(&path);
    let mut workflow: Value = serde_json::from_slice(&release("idempotent")).unwrap();
    // No `failed` arrow: a failure makes the step stuck (0.2).
    workflow["nodes"]["review"]["outcomes"]
        .as_object_mut()
        .unwrap()
        .remove("failed");
    workflow["nodes"].as_object_mut().unwrap().remove("broken");
    let workflow = serde_json::to_vec(&workflow).unwrap();
    let key = engine.start(&workflow, json!({}), "r1").await.unwrap().key;
    engine.run_until_parked(&key).await.unwrap();
    let first = child_of(&engine, &key).await;
    engine.cancel(&first.key, "person", None).await.unwrap();
    let stuck = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(stuck.status, "needs-intervention");
    let invocation = engine.list_invocations(&key).await.unwrap()[0]
        .invocation_id
        .clone();
    let last = engine.last_results(&stuck).await.unwrap();
    assert_eq!(
        last[&invocation].error.as_ref().unwrap().code,
        CHILD_CANCELLED
    );

    engine
        .resolve(&key, "again", &invocation, Resolution::Retry)
        .await
        .unwrap();
    let parked = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(parked.status, "running", "held at the new child");
    let open: Vec<RunView> = engine
        .runs()
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.parent.is_some() && !r.ended())
        .collect();
    assert_eq!(open.len(), 1, "{open:?}");
    let second = &open[0];
    assert_ne!(second.key.run, first.key.run);
    assert_eq!(
        second.key.run,
        ids::child_run("default", &key.run, &invocation, 2)
    );
    assert_eq!(second.start_key, "r1/review/1.2");
    let runs = engine.runs().await.unwrap();
    let step = engine.needs(&parked, &runs).await.unwrap().step.unwrap();
    assert_eq!(step.child_run.as_deref(), Some(second.key.run.as_str()));

    engine
        .signal(
            &second.key,
            "m1",
            "review",
            Some("approved".into()),
            json!("ok"),
        )
        .await
        .unwrap();
    let done = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(done.status, "completed");
    assert_eq!(result(&done), json!({"output": "ok"}));
}

/// `release` whose child `review` has one step, of action `action`.
fn release_running(action: Value) -> Vec<u8> {
    let mut workflow: Value = serde_json::from_slice(&release("idempotent")).unwrap();
    workflow["workflows"]["review"] = json!({
        "format": "runspore.workflow/0.2", "name": "review", "start": "work",
        "outcomes": ["approved", "withdrawn"],
        "actions": {"work": action},
        "nodes": {
            "work": {"kind": "activity", "action": "work",
                     "outcomes": {"approved": "approved", "withdrawn": "withdrawn"}},
            "approved": {"kind": "complete", "outcome": "approved"},
            "withdrawn": {"kind": "complete", "outcome": "withdrawn"}
        }
    });
    serde_json::to_vec(&workflow).unwrap()
}

/// The error of the parent's step, taken through its `failed` arrow.
async fn step_error(engine: &Engine, key: &RunKey) -> Value {
    let done = engine.run_until_parked(key).await.unwrap();
    assert_eq!(done.status, "completed", "through the failed route");
    let results = results(engine, key).await;
    assert_eq!(results.len(), 1, "{results:?}");
    assert_eq!(results[0]["retryable"], false);
    result(&done)["output"]["error"].clone()
}

/// A child whose step runner the artifact does not hold (here: no artifact at all) is
/// refused when it starts, as `start` refuses a root: the parent's step fails at once
/// with the refusal's code, and no child run is created.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_whose_runner_is_missing_fails_the_step_at_its_start() {
    let path = temp_db("child-no-runner");
    let engine = engine_on(&path);
    let action = json!({"kind": "component", "module": "runner.wasm", "effect": "idempotent",
                        "outcomes": ["approved", "withdrawn"]});
    let key = engine
        .start(&release_running(action), json!({}), "r1")
        .await
        .unwrap()
        .key;
    let error = step_error(&engine, &key).await;
    assert_eq!(error["code"], "component.no-artifact", "{error}");
    assert_eq!(engine.runs().await.unwrap().len(), 1, "no child run");
}

/// A child with an action of a kind the host that reaches it does not run is refused
/// at its start the same way, rather than left waiting for a capable host.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_this_host_cannot_run_fails_the_step_at_its_start() {
    let path = temp_db("child-kind-missing");
    let native = NativeRunner::new().function("decide", |_ctx, _input| async move {
        ActivityOutput::Success {
            outcome: "approved".into(),
            output: json!(null),
        }
    });
    let starter = engine_with(&path, native, config(&path));
    let action = json!({"kind": "native", "function": "decide", "effect": "idempotent",
                        "outcomes": ["approved", "withdrawn"]});
    let key = starter
        .start(&release_running(action), json!({}), "r1")
        .await
        .unwrap()
        .key;
    // A host with no `native` runner works the run.
    let worker = Engine::new(
        Arc::new(SqliteStore::open(&path).unwrap()),
        Arc::new(NativeReducer),
        ActivityRegistry::new().with("command", Arc::new(runspore_host::CommandRunner)),
        config(&path),
    );
    let error = step_error(&worker, &key).await;
    assert_eq!(error["code"], "action.kind-unregistered", "{error}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_the_parent_cancels_its_child() {
    let path = temp_db("parent-cancelled");
    let engine = engine_on(&path);
    let key = engine
        .start(&release("idempotent"), json!({}), "r1")
        .await
        .unwrap()
        .key;
    engine.run_until_parked(&key).await.unwrap();
    let child = child_of(&engine, &key).await;
    let cancelled = engine.cancel(&key, "c1", Some("stop")).await.unwrap();
    assert_eq!(cancelled.status, STATUS_CANCELLED);
    let child = view(&engine, &child.key).await;
    assert_eq!(child.status, STATUS_CANCELLED);
    let invocation = engine.list_invocations(&key).await.unwrap()[0]
        .invocation_id
        .clone();
    let record = engine.cancel_record(&child).await.unwrap().unwrap();
    assert_eq!(record.request_id, format!("cancel/parent:{invocation}"));
}

/// A child run the host cannot read as this step's child (another run holds its ID)
/// is an unknown result: an `unsafe` step waits for a person, who resolves it in the
/// parent; the other run is untouched.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_that_cannot_be_read_is_unknown() {
    let path = temp_db("child-unreachable");
    let invocation = ids::invocation("default", "run_parent", "review/1");
    let squatter = ids::child_run("default", "run_parent", &invocation, 1);
    let other = engine_with(
        &path,
        NativeRunner::new(),
        EngineConfig {
            run_ids: RunIds::fixed([squatter.clone()]),
            ..config(&path)
        },
    );
    let squatting = serde_json::to_vec(&review()).unwrap();
    other.start(&squatting, json!({}), "squat").await.unwrap();

    let engine = engine_with(
        &path,
        NativeRunner::new(),
        EngineConfig {
            run_ids: RunIds::fixed(["run_parent"]),
            ..config(&path)
        },
    );
    let key = engine
        .start(&release("unsafe"), json!({}), "r1")
        .await
        .unwrap()
        .key;
    let parked = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(parked.status, "needs-intervention");
    let last = engine.last_results(&parked).await.unwrap();
    let error = last[&invocation].error.clone().expect("an error");
    assert_eq!(error.code, CHILD_UNREACHABLE);

    engine
        .resolve(
            &key,
            "r1",
            &invocation,
            Resolution::Complete {
                outcome: "approved".into(),
                output: json!({"by": "a person"}),
            },
        )
        .await
        .unwrap();
    let done = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(done.status, "completed");
    let squat = view(&engine, &RunKey::new("default", &squatter)).await;
    assert_eq!(squat.start_key, "squat");
    assert_eq!(squat.parent, None);
}

/// A worker that dies between the claim and the child's start leaves a held attempt
/// with no child. The next engine's sweep starts that same child, in the same attempt,
/// and no later sweep or engine starts another.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_attaches_to_the_same_child() {
    let path = temp_db("child-reattach");
    // No slot: its tick takes the first turn and claims nothing.
    let first = engine_with(
        &path,
        NativeRunner::new(),
        EngineConfig {
            max_concurrent_activities: 0,
            ..config(&path)
        },
    );
    let key = first
        .start(&release("idempotent"), json!({"n": 1}), "r1")
        .await
        .unwrap()
        .key;
    first.tick().await.unwrap();
    let invocation = engine_on(&path).list_invocations(&key).await.unwrap()[0]
        .invocation_id
        .clone();
    let child_run = ids::child_run("default", &key.run, &invocation, 1);
    // The claim the dying worker made, as it makes it.
    let store = SqliteStore::open(&path).unwrap();
    let holder = canonical::to_vec(&json!({"childRun": child_run})).unwrap();
    let claim = ClaimAttempt {
        mutation: Mutation::new("claim_attempt", "claim/dead", &json!([invocation])).unwrap(),
        key: key.clone(),
        invocation_id: invocation.clone(),
        worker: "worker-dead".into(),
        lease_duration_ms: CHILD_HOLD_MS,
        holder: Some(holder),
        deadline_duration_ms: Some(CHILD_HOLD_MS),
    };
    store.claim_attempt(claim).await.unwrap();
    assert_eq!(first.runs().await.unwrap().len(), 1, "no child yet");

    let second = engine_on(&path);
    second.tick().await.unwrap();
    let child = child_of(&second, &key).await;
    assert_eq!(child.key.run, child_run);
    // Attaching again, by another engine and by a probe, finds the same child.
    let third = engine_on(&path);
    third.tick().await.unwrap();
    third.probe_step(&key).await.unwrap();
    assert_eq!(third.runs().await.unwrap().len(), 2);

    third.run_until_parked(&key).await.unwrap();
    third
        .signal(
            &child.key,
            "m1",
            "review",
            Some("approved".into()),
            json!(1),
        )
        .await
        .unwrap();
    let done = third.run_until_parked(&key).await.unwrap();
    assert_eq!(done.status, "completed");
    let invocations = third.list_invocations(&key).await.unwrap();
    assert_eq!(invocations[0].attempt_number, 1, "one attempt");
}

/// 0.3: an `unsafe` step of the child is not interrupted. Cancelling the parent
/// cancels its child, which stops until that step reports; the parent, whose workflow
/// step is `unsafe` too, stops until the child's result arrives.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unsafe_child_keeps_its_parent_stopping() {
    let path = temp_db("child-stopping");
    let started = Arc::new(AtomicBool::new(false));
    let release_it = Arc::new(Notify::new());
    let (s, r) = (started.clone(), release_it.clone());
    let native = NativeRunner::new().function("deploy", move |_ctx, _input| {
        let (s, r) = (s.clone(), r.clone());
        async move {
            s.store(true, Ordering::SeqCst);
            r.notified().await;
            ActivityOutput::Success {
                outcome: "ok".into(),
                output: json!("deployed"),
            }
        }
    });
    let engine = engine_with(&path, native, config(&path));
    let workflow = serde_json::to_vec(&json!({
        "format": "runspore.workflow/0.3", "name": "ship", "start": "deploy",
        "actions": {"deploy": {"kind": "workflow", "workflow": "deploy", "effect": "unsafe"}},
        "nodes": {
            "deploy": {"kind": "activity", "action": "deploy", "outcomes": {"ok": "done"}},
            "done": {"kind": "complete"}
        },
        "workflows": {"deploy": {
            "format": "runspore.workflow/0.3", "name": "deploy", "start": "deploy",
            "actions": {"deploy": {"kind": "native", "function": "deploy", "effect": "unsafe"}},
            "nodes": {
                "deploy": {"kind": "activity", "action": "deploy", "outcomes": {"ok": "done"}},
                "done": {"kind": "complete"}
            }
        }}
    }))
    .unwrap();
    let key = engine.start(&workflow, json!({}), "s1").await.unwrap().key;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !started.load(Ordering::SeqCst) {
        assert!(Instant::now() < deadline, "the child's step never started");
        engine.tick().await.unwrap();
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let child = child_of(&engine, &key).await;

    let cancelled = engine.cancel(&key, "c1", Some("stop")).await.unwrap();
    assert_eq!(cancelled.status, "stopping");
    assert_eq!(view(&engine, &child.key).await.status, "stopping");

    release_it.notify_one();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !view(&engine, &key).await.ended() {
        assert!(Instant::now() < deadline, "the parent never ended");
        engine.tick().await.unwrap();
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(view(&engine, &key).await.status, STATUS_CANCELLED);
    assert_eq!(view(&engine, &child.key).await.status, STATUS_CANCELLED);
    let results = results(&engine, &key).await;
    assert_eq!(
        results[0]["error"]["code"],
        json!(CANCELLED_BY_PARENT),
        "{results:?}"
    );
}

/// A person abandons an `unsafe` workflow step while its child's `unsafe` step still
/// runs, then retries it: the retry attaches to that child, which is `stopping`, and
/// does not start a second one beside it (SWL subworkflows §6, Identity).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retry_attaches_to_a_child_that_has_not_ended() {
    let path = temp_db("child-retry-alive");
    let calls = Arc::new(AtomicUsize::new(0));
    let release_it = Arc::new(Notify::new());
    let (c, r) = (calls.clone(), release_it.clone());
    let native = NativeRunner::new().function("deploy", move |_ctx, _input| {
        let (c, r) = (c.clone(), r.clone());
        async move {
            c.fetch_add(1, Ordering::SeqCst);
            r.notified().await;
            ActivityOutput::Success {
                outcome: "ok".into(),
                output: json!("deployed"),
            }
        }
    });
    let engine = engine_with(&path, native, config(&path));
    let workflow = serde_json::to_vec(&json!({
        "format": "runspore.workflow/0.3", "name": "ship", "start": "deploy",
        "actions": {"deploy": {"kind": "workflow", "workflow": "deploy", "effect": "unsafe"}},
        "nodes": {
            "deploy": {"kind": "activity", "action": "deploy", "outcomes": {"ok": "done"}},
            "done": {"kind": "complete"}
        },
        "workflows": {"deploy": {
            "format": "runspore.workflow/0.3", "name": "deploy", "start": "deploy",
            "actions": {"deploy": {"kind": "native", "function": "deploy", "effect": "unsafe"}},
            "nodes": {
                "deploy": {"kind": "activity", "action": "deploy", "outcomes": {"ok": "done"}},
                "done": {"kind": "complete"}
            }
        }}
    }))
    .unwrap();
    let key = engine.start(&workflow, json!({}), "s1").await.unwrap().key;
    let ticks = |what: &'static str, count: usize| {
        let (engine, calls) = (&engine, &calls);
        async move {
            let deadline = Instant::now() + Duration::from_secs(10);
            while calls.load(Ordering::SeqCst) < count {
                assert!(Instant::now() < deadline, "{what}");
                engine.tick().await.unwrap();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    };
    ticks("the child's step never started", 1).await;
    let child = child_of(&engine, &key).await;

    let abandoned = engine.abandon_step(&key).await.unwrap();
    let invocation = abandoned.invocation_id;
    assert_eq!(view(&engine, &child.key).await.status, "stopping");
    let deadline = Instant::now() + Duration::from_secs(10);
    while view(&engine, &key).await.status != "needs-intervention" {
        assert!(Instant::now() < deadline, "the parent never parked");
        engine.tick().await.unwrap();
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    engine
        .resolve(&key, "again", &invocation, Resolution::Retry)
        .await
        .unwrap();
    for _ in 0..20 {
        engine.tick().await.unwrap();
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    child_of(&engine, &key).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1, "one deploy in flight");
    let held = view(&engine, &key).await;
    let step = engine.async_step(&held).await.unwrap().expect("held");
    assert_eq!((step.attempt, step.child_run), (2, Some(child.key.run)));

    // The child ends, cancelled, and gives the retried attempt its result: 0.3 fails
    // the run, since the step has no `failed` arrow.
    release_it.notify_one();
    let deadline = Instant::now() + Duration::from_secs(10);
    while view(&engine, &key).await.status != "failed" {
        assert!(Instant::now() < deadline, "the parent never ended");
        engine.tick().await.unwrap();
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

/// 0.3: a branch that loses the race at its gather is cancelled; its child is
/// cancelled as its parent's cancel.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_losing_branch_cancels_its_child() {
    let path = temp_db("child-loses");
    let native = NativeRunner::new()
        .function("echo", |_ctx, input| async move {
            ActivityOutput::Success {
                outcome: "ok".into(),
                output: input,
            }
        })
        .function("later", |_ctx, input| async move {
            // Long enough for the other branch's child to start.
            tokio::time::sleep(Duration::from_millis(300)).await;
            ActivityOutput::Success {
                outcome: "ok".into(),
                output: input,
            }
        });
    let engine = engine_with(&path, native, config(&path));
    let mut child = review();
    child["format"] = json!("runspore.workflow/0.3");
    let workflow = serde_json::to_vec(&json!({
        "format": "runspore.workflow/0.3", "name": "race", "start": "go",
        "actions": {
            "echo": {"kind": "native", "function": "echo", "effect": "idempotent"},
            "later": {"kind": "native", "function": "later", "effect": "idempotent"},
            "review": {"kind": "workflow", "workflow": "review", "effect": "idempotent"}
        },
        "nodes": {
            "go": {"kind": "activity", "action": "echo", "outcomes": {"ok": ["fast", "slow"]}},
            "fast": {"kind": "activity", "action": "later", "outcomes": {"ok": "join"}},
            "slow": {"kind": "activity", "action": "review",
                     "outcomes": {"approved": "join", "withdrawn": "join"}},
            "join": {"kind": "activity", "action": "echo", "need": "any",
                     "outcomes": {"ok": "done"}},
            "done": {"kind": "complete"}
        },
        "workflows": {"review": child}
    }))
    .unwrap();
    let key = engine
        .start(&workflow, json!({}), "race")
        .await
        .unwrap()
        .key;
    let done = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(done.status, "completed");
    let child = child_of(&engine, &key).await;
    assert_eq!(child.status, STATUS_CANCELLED);
    let slow = engine
        .list_invocations(&key)
        .await
        .unwrap()
        .into_iter()
        .find(|i| i.node_id == "slow")
        .unwrap();
    let record = engine.cancel_record(&child).await.unwrap().unwrap();
    assert_eq!(
        record.request_id,
        format!("cancel/parent:{}", slow.invocation_id)
    );
}

/// Cancels the parent through another engine right after the parent's workflow step is
/// claimed, before its child exists.
struct CancelAtClaim {
    other: Engine,
    fired: AtomicBool,
}

#[async_trait::async_trait]
impl Hook for CancelAtClaim {
    async fn claimed(
        &self,
        _inner: &SqliteStore,
        receipt: Receipt<Claim>,
    ) -> StoreResult<Receipt<Claim>> {
        if receipt.value.node_id == "ship" && !self.fired.swap(true, Ordering::SeqCst) {
            let key = receipt.value.attempt.key.clone();
            let cancelled = self.other.cancel(&key, "c1", Some("stop")).await.unwrap();
            assert_eq!(cancelled.status, "stopping", "awaits the step");
        }
        Ok(receipt)
    }
}

/// 0.3: a parent cancelled by another engine after its `unsafe` workflow step is claimed
/// and before the child exists awaits that step, and its cancel finds no child. The
/// child is cancelled as soon as it is created, before any step of it is claimed, and
/// the parent then ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parent_cancelled_before_its_child_exists_cancels_it_at_once() {
    let path = temp_db("child-cancel-early");
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = calls.clone();
    let native = NativeRunner::new().function("deploy", move |_ctx, _input| {
        counted.fetch_add(1, Ordering::SeqCst);
        async move {
            ActivityOutput::Success {
                outcome: "ok".into(),
                output: json!(null),
            }
        }
    });
    // The other engine's first sweep is spent, so its cancel does not start the child
    // itself: the parent's cancel finds no child.
    let other = engine_on(&path);
    other.tick().await.unwrap();
    let store = Hooked {
        inner: Arc::new(SqliteStore::open(&path).unwrap()),
        hook: CancelAtClaim {
            other,
            fired: AtomicBool::new(false),
        },
    };
    let engine = Engine::new(
        Arc::new(store),
        Arc::new(NativeReducer),
        ActivityRegistry::with_builtins(native),
        config(&path),
    );
    let workflow = serde_json::to_vec(&json!({
        "format": "runspore.workflow/0.3", "name": "ship", "start": "ship",
        "actions": {"deploy": {"kind": "workflow", "workflow": "deploy", "effect": "unsafe"}},
        "nodes": {
            "ship": {"kind": "activity", "action": "deploy", "outcomes": {"ok": "done"}},
            "done": {"kind": "complete"}
        },
        "workflows": {"deploy": {
            "format": "runspore.workflow/0.3", "name": "deploy", "start": "deploy",
            "actions": {"deploy": {"kind": "native", "function": "deploy", "effect": "unsafe"}},
            "nodes": {
                "deploy": {"kind": "activity", "action": "deploy", "outcomes": {"ok": "done"}},
                "done": {"kind": "complete"}
            }
        }}
    }))
    .unwrap();
    let key = engine.start(&workflow, json!({}), "s1").await.unwrap().key;
    let done = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(done.status, STATUS_CANCELLED);
    let child = child_of(&engine, &key).await;
    assert_eq!(child.status, STATUS_CANCELLED);
    assert_eq!(calls.load(Ordering::SeqCst), 0, "no step of the child ran");
}
