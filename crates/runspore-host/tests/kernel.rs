//! Full runs: the real kernel, the real SQLite store, and the engine between them.

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::*;
use runspore_host::{
    validate_workflow, ActivityContext, ActivityOutput, ActivityRegistry, Engine, EngineConfig,
    NativeRunner, RunIds, TickReport,
};
use runspore_kernel::NativeReducer;
use runspore_store_conformance::ManualClock;
use runspore_store_sqlite::SqliteStore;
use runspore_types::digest::{self, ids};
use runspore_types::model::{Resolution, SEMANTICS_VERSION, SEMANTICS_VERSION_0_2};
use runspore_types::reducer::{Decision, Descriptor, Failure, Limits, Reducer, TransitionRequest};
use runspore_types::store::{InvocationStatus, RunKey, RunView, Store};
use runspore_wasmtime::WasmtimeReducer;
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot};

const T0: u64 = 1_000_000;

/// `fetch`, then `flaky` (fails its first attempt), then the `approval` signal, then
/// `publish`; the run's output is `publish`'s output.
fn flow() -> Vec<u8> {
    serde_json::to_vec(&json!({
        "format": "runspore.workflow/0.2",
        "name": "flow",
        "start": "fetch",
        "actions": {
            "fetch": {"kind": "native", "function": "fetch", "effect": "idempotent"},
            "flaky": {"kind": "native", "function": "flaky", "effect": "idempotent",
                      "retry": {"maxAttempts": 3}},
            "publish": {"kind": "native", "function": "publish", "effect": "idempotent"}
        },
        "nodes": {
            "fetch": {"kind": "activity", "action": "fetch", "input": {"$get": ["input"]},
                      "outcomes": {"ok": "flaky"}},
            "flaky": {"kind": "activity", "action": "flaky",
                      "input": {"$get": ["nodes", "fetch", "output"]},
                      "outcomes": {"ok": "approve"}},
            "approve": {"kind": "await-signal", "signal": "approval",
                        "outcomes": {"approved": "publish"}},
            "publish": {"kind": "activity", "action": "publish",
                        "input": {"checked": {"$get": ["nodes", "flaky", "output"]},
                                  "approval": {"$get": ["nodes", "approve", "output"]}},
                        "outcomes": {"ok": "done"}},
            "done": {"kind": "complete", "output": {"$get": ["nodes", "publish", "output"]}}
        }
    }))
    .unwrap()
}

/// One activity `work` with the given effect and attempt budget, then `complete`.
fn single(effect: &str, max_attempts: u32) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "format": "runspore.workflow/0.2",
        "name": "single",
        "start": "work",
        "actions": {
            "work": {"kind": "native", "function": "work", "effect": effect,
                     "retry": {"maxAttempts": max_attempts}}
        },
        "nodes": {
            "work": {"kind": "activity", "action": "work", "input": {"$get": ["input"]},
                     "outcomes": {"ok": "done"}},
            "done": {"kind": "complete", "output": {"$get": ["nodes", "work", "output"]}}
        }
    }))
    .unwrap()
}

/// Every call of a native function: its attempt number and effect key, by function.
#[derive(Default)]
struct Effects(Mutex<BTreeMap<String, Vec<(u32, String)>>>);

impl Effects {
    fn record(&self, function: &str, ctx: &ActivityContext) {
        let mut calls = self.0.lock().unwrap();
        let entry = calls.entry(function.to_string()).or_default();
        entry.push((ctx.attempt, ctx.effect_key.clone()));
    }

    fn calls(&self, function: &str) -> Vec<(u32, String)> {
        self.0
            .lock()
            .unwrap()
            .get(function)
            .cloned()
            .unwrap_or_default()
    }

    fn counts(&self) -> BTreeMap<String, u32> {
        let calls = self.0.lock().unwrap();
        calls
            .iter()
            .map(|(f, c)| (f.clone(), c.len() as u32))
            .collect()
    }
}

fn ok(output: Value) -> ActivityOutput {
    ActivityOutput::Success {
        outcome: "ok".into(),
        output,
    }
}

fn transient() -> ActivityOutput {
    ActivityOutput::Failure {
        error: ActivityOutput::error("work.transient", "try again", Value::Null),
        retryable: true,
    }
}

/// The functions of `flow`. When `entered` is set, `flaky`'s first attempt sends an
/// acknowledgement sender through it and waits for the acknowledgement before failing.
fn flow_functions(
    effects: Arc<Effects>,
    entered: Option<mpsc::UnboundedSender<oneshot::Sender<()>>>,
) -> NativeRunner {
    let (e1, e2, e3) = (effects.clone(), effects.clone(), effects);
    NativeRunner::new()
        .function("fetch", move |ctx, input| {
            e1.record("fetch", &ctx);
            async move { ok(json!({"fetched": input})) }
        })
        .function("flaky", move |ctx, input| {
            e2.record("flaky", &ctx);
            let entered = entered.clone();
            async move {
                if ctx.attempt > 1 {
                    return ok(json!({"checked": input}));
                }
                if let Some(entered) = entered {
                    let (ack, acked) = oneshot::channel();
                    let _ = entered.send(ack);
                    let _ = acked.await;
                }
                transient()
            }
        })
        .function("publish", move |ctx, input| {
            e3.record("publish", &ctx);
            async move { ok(json!({"published": input})) }
        })
}

/// A function `work` that records its calls and answers with `answer(attempt)`.
fn work(
    effects: Arc<Effects>,
    answer: impl Fn(u32) -> ActivityOutput + Send + Sync + 'static,
) -> NativeRunner {
    let answer = Arc::new(answer);
    NativeRunner::new().function("work", move |ctx, _input| {
        effects.record("work", &ctx);
        let answer = answer.clone();
        async move { answer(ctx.attempt) }
    })
}

fn store(path: &Path, clock: Option<Arc<ManualClock>>) -> Arc<dyn Store> {
    match clock {
        Some(clock) => Arc::new(SqliteStore::open_with_clock(path, clock).unwrap()),
        None => Arc::new(SqliteStore::open(path).unwrap()),
    }
}

fn kernel_engine(
    store: Arc<dyn Store>,
    reducer: Arc<dyn Reducer>,
    native: NativeRunner,
    config: EngineConfig,
) -> Engine {
    let config = EngineConfig {
        guard: env!("CARGO_BIN_EXE_runspore-guard").into(),
        ..config
    };
    Engine::new(
        store,
        reducer,
        ActivityRegistry::with_builtins(native),
        config,
    )
}

fn native(path: &Path, clock: Option<Arc<ManualClock>>, functions: NativeRunner) -> Engine {
    kernel_engine(
        store(path, clock),
        Arc::new(NativeReducer),
        functions,
        EngineConfig::default(),
    )
}

/// The decoded `model::State` of a run.
fn state(view: &RunView) -> Value {
    serde_json::from_slice(view.snapshot.as_deref().unwrap()).unwrap()
}

fn diagnostic_codes(events: &[runspore_types::store::EventRecord]) -> Vec<String> {
    events
        .iter()
        .flat_map(|e| e.diagnostics.iter().map(|d| d.code.clone()))
        .collect()
}

async fn h1_once(iteration: usize) {
    let path = temp_db(&format!("h1-{iteration}"));
    let effects = Arc::new(Effects::default());
    let (entered_tx, mut entered_rx) = mpsc::unbounded_channel();
    let config = |worker: &str| EngineConfig {
        worker_id: worker.into(),
        poll_ms: 1,
        ..EngineConfig::default()
    };
    let functions = || flow_functions(effects.clone(), Some(entered_tx.clone()));
    let reducer: Arc<dyn Reducer> = Arc::new(NativeReducer);
    let a = kernel_engine(
        store(&path, None),
        reducer.clone(),
        functions(),
        config("a"),
    );
    let b = kernel_engine(store(&path, None), reducer, functions(), config("b"));
    let key = a
        .start(&flow(), json!({"n": iteration}), "h1")
        .await
        .unwrap()
        .key;
    let (stop, stopped) = oneshot::channel::<()>();
    let serving = tokio::spawn({
        let b = b.clone();
        async move {
            b.serve(async {
                let _ = stopped.await;
            })
            .await
            .unwrap()
        }
    });
    let signaller = tokio::spawn({
        let (a, key) = (a.clone(), key.clone());
        async move {
            let ack = entered_rx.recv().await.unwrap();
            let approval = json!({"by": "ops"});
            a.signal(&key, "m1", "approval", Some("approved".into()), approval)
                .await
                .unwrap();
            ack.send(()).unwrap();
        }
    });
    let view = a.run_until_parked(&key).await.unwrap();
    stop.send(()).unwrap();
    serving.await.unwrap();
    signaller.await.unwrap();

    let at = format!("iteration {iteration}");
    assert_eq!(view.status, "completed", "{at}");
    let events = events(&a, &key).await;
    assert!(events.iter().all(|e| e.consumed_revision.is_some()), "{at}");
    assert_eq!(
        view.revision,
        events.len() as u64,
        "{at}: one commit per event"
    );
    let codes = diagnostic_codes(&events);
    assert!(
        !codes.iter().any(|c| c == "result.stale"),
        "{at}: {codes:?}"
    );
    assert!(
        !codes.iter().any(|c| c == "event.ignored-terminal"),
        "{at}: {codes:?}"
    );

    let mut authorized = BTreeMap::new();
    let mut expected = BTreeMap::new();
    for invocation in a.list_invocations(&key).await.unwrap() {
        authorized.insert(invocation.node_id.clone(), invocation.attempt_number);
        for attempt in 1..=u64::from(invocation.attempt_number) {
            expected.insert((invocation.invocation_id.clone(), attempt), 1);
        }
    }
    let mut accepted = BTreeMap::new();
    for result in results(&a, &key).await {
        let id = result["invocationId"].as_str().unwrap().to_string();
        let attempt = result["attempt"].as_u64().unwrap();
        *accepted.entry((id, attempt)).or_insert(0) += 1;
    }
    assert_eq!(accepted, expected, "{at}: accepted results per attempt");
    let want = BTreeMap::from([
        ("fetch".to_string(), 1),
        ("flaky".to_string(), 2),
        ("publish".to_string(), 1),
    ]);
    assert_eq!(authorized, want, "{at}: attempts the kernel authorized");
    assert_eq!(effects.counts(), want, "{at}: attempts executed");
    let output = &state(&view)["result"]["output"];
    let fetched = json!({"fetched": {"n": iteration}});
    let expected_output = json!({"published": {
        "checked": {"checked": fetched},
        "approval": {"by": "ops"}
    }});
    assert_eq!(output, &expected_output, "{at}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn h1_two_engines_on_one_store_complete_a_run_exactly_once() {
    for iteration in 0..20 {
        h1_once(iteration).await;
    }
}

/// Starts `single("unsafe", 1)` whose first attempt reports `unknown`, and drives it
/// until it parks. Returns the engine, the run, and the invocation ID.
async fn parked_unknown(name: &str, effects: &Arc<Effects>) -> (Engine, RunKey, String) {
    let path = temp_db(name);
    let functions = work(effects.clone(), |attempt| {
        if attempt == 1 {
            ActivityOutput::Unknown {
                error: ActivityOutput::error("work.lost", "connection dropped", Value::Null),
            }
        } else {
            ok(json!({"attempt": attempt}))
        }
    });
    let engine = native(&path, None, functions);
    let key = engine
        .start(&single("unsafe", 1), json!({}), name)
        .await
        .unwrap()
        .key;
    let view = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(view.status, "needs-intervention");
    for _ in 0..3 {
        assert_eq!(engine.tick().await.unwrap(), TickReport::default());
    }
    assert_eq!(
        effects.calls("work").len(),
        1,
        "a parked run was dispatched"
    );
    let invocation = engine.list_invocations(&key).await.unwrap()[0]
        .invocation_id
        .clone();
    (engine, key, invocation)
}

#[tokio::test]
async fn an_unknown_unsafe_effect_parks_and_resolving_complete_finishes_the_run() {
    let effects = Arc::new(Effects::default());
    let (engine, key, invocation) = parked_unknown("unsafe-complete", &effects).await;
    let resolution = Resolution::Complete {
        outcome: "ok".into(),
        output: json!({"charged": true}),
    };
    engine
        .resolve(&key, "op-1", &invocation, resolution)
        .await
        .unwrap();
    let view = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(view.status, "completed");
    assert_eq!(state(&view)["result"]["output"], json!({"charged": true}));
    assert_eq!(effects.calls("work").len(), 1, "the effect ran again");
}

#[tokio::test]
async fn an_unknown_unsafe_effect_resolved_with_retry_runs_again_with_the_same_key() {
    let effects = Arc::new(Effects::default());
    let (engine, key, invocation) = parked_unknown("unsafe-retry", &effects).await;
    engine
        .resolve(&key, "op-1", &invocation, Resolution::Retry)
        .await
        .unwrap();
    let view = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(view.status, "completed");
    assert_eq!(state(&view)["result"]["output"], json!({"attempt": 2}));
    let calls = effects.calls("work");
    let key_of_attempt_1 = calls[0].1.clone();
    assert_eq!(
        calls,
        vec![(1, key_of_attempt_1.clone()), (2, key_of_attempt_1)]
    );
}

/// Runs attempt 1 of `single(effect, 2)` on an engine whose runtime is then dropped
/// with the attempt in flight, then recovers on a new engine whose clock is past the
/// lease. Returns the recovered run, the calls of `work`, and the result statuses.
fn crash_then_recover(name: &str, effect: &str) -> (RunView, Vec<(u32, String)>, Vec<Value>) {
    const LEASE_MS: u64 = 1_000;
    let path = temp_db(name);
    let effects = Arc::new(Effects::default());
    let (entered_tx, mut entered_rx) = mpsc::unbounded_channel::<()>();
    let functions = || {
        let (effects, entered) = (effects.clone(), entered_tx.clone());
        NativeRunner::new().function("work", move |ctx, input| {
            effects.record("work", &ctx);
            let entered = entered.clone();
            async move {
                if ctx.attempt == 1 {
                    let _ = entered.send(());
                    std::future::pending::<()>().await;
                }
                ok(input)
            }
        })
    };
    let config = EngineConfig {
        lease_ms: LEASE_MS,
        ..EngineConfig::default()
    };
    let runtime = |threads| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(threads)
            .enable_all()
            .build()
            .unwrap()
    };

    let crashed = runtime(2);
    let key = crashed.block_on(async {
        let engine = kernel_engine(
            store(&path, Some(ManualClock::new(T0))),
            Arc::new(NativeReducer),
            functions(),
            config.clone(),
        );
        let key = engine
            .start(&single(effect, 2), json!({"n": 1}), name)
            .await
            .unwrap()
            .key;
        assert_eq!(engine.tick().await.unwrap().dispatched, 1);
        entered_rx.recv().await.unwrap();
        key
    });
    crashed.shutdown_background();

    runtime(2).block_on(async {
        let engine = kernel_engine(
            store(&path, Some(ManualClock::new(T0 + LEASE_MS + 1))),
            Arc::new(NativeReducer),
            functions(),
            config,
        );
        let view = engine.run_until_parked(&key).await.unwrap();
        let statuses = results(&engine, &key)
            .await
            .into_iter()
            .map(|r| r["status"].clone())
            .collect();
        (view, effects.calls("work"), statuses)
    })
}

#[test]
fn a_crashed_idempotent_attempt_is_expired_and_repeated_with_its_effect_key() {
    let (view, calls, statuses) = crash_then_recover("crash-idempotent", "idempotent");
    assert_eq!(view.status, "completed");
    assert_eq!(statuses, vec![json!("expired"), json!("success")]);
    assert_eq!(calls.len(), 2);
    assert_eq!(
        calls[0].1, calls[1].1,
        "the effect key changed between attempts"
    );
}

#[test]
fn a_crashed_unsafe_attempt_parks_the_run_for_an_operator() {
    let (view, calls, statuses) = crash_then_recover("crash-unsafe", "unsafe");
    assert_eq!(view.status, "needs-intervention");
    assert_eq!(statuses, vec![json!("expired")]);
    assert_eq!(calls.len(), 1);
}

/// Drives `flow` on one engine with a fixed store clock, signalling once it waits.
async fn drive_flow(name: &str, reducer: Arc<dyn Reducer>) -> (RunView, Vec<Value>) {
    let path = temp_db(name);
    let effects = Arc::new(Effects::default());
    let engine = kernel_engine(
        store(&path, Some(ManualClock::new(T0))),
        reducer,
        flow_functions(effects, None),
        // Both kernels drive a run with the same ID, so their histories can match.
        EngineConfig {
            run_ids: RunIds::fixed(["run_flow"]),
            ..EngineConfig::default()
        },
    );
    let key = engine
        .start(&flow(), json!({"n": 7}), "flow")
        .await
        .unwrap()
        .key;
    assert_eq!(
        engine.run_until_parked(&key).await.unwrap().status,
        "waiting"
    );
    let approval = json!({"by": "ops"});
    engine
        .signal(&key, "m1", "approval", Some("approved".into()), approval)
        .await
        .unwrap();
    let view = engine.run_until_parked(&key).await.unwrap();
    let history = events(&engine, &key)
        .await
        .into_iter()
        .map(|e| {
            json!([
                e.event.kind,
                String::from_utf8(e.event.body).unwrap(),
                e.diagnostics
            ])
        })
        .collect();
    (view, history)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_wasm_kernel_and_the_native_kernel_drive_a_run_to_identical_bytes() {
    let wasm = Arc::new(WasmtimeReducer::new().unwrap());
    let (native_view, native_history) = drive_flow("same-native", Arc::new(NativeReducer)).await;
    let (wasm_view, wasm_history) = drive_flow("same-wasm", wasm).await;
    assert_eq!(native_view.status, "completed");
    assert_eq!(wasm_view.status, "completed");
    assert_eq!(native_history, wasm_history);
    assert_eq!(native_view.snapshot_digest, wasm_view.snapshot_digest);
    assert_eq!(
        native_view.snapshot, wasm_view.snapshot,
        "the final snapshot bytes differ"
    );
}

/// The native kernel once its default semantics has moved on to 0.2.
struct NewerDefault;

impl Reducer for NewerDefault {
    fn describe(&self) -> Descriptor {
        Descriptor {
            semantics_version: SEMANTICS_VERSION_0_2.into(),
            ..NativeReducer.describe()
        }
    }
    fn kernel_digest(&self) -> String {
        NativeReducer.kernel_digest()
    }
    fn transition(&self, request: &TransitionRequest) -> Result<Decision, Failure> {
        NativeReducer.transition(request)
    }
}

/// spec/host.md §2, tick: a turn passes the semantics the run recorded, not the
/// kernel's default, so a newer kernel continues an older kernel's run.
#[tokio::test]
async fn a_newer_kernel_continues_a_run_under_the_semantics_it_recorded() {
    let path = temp_db("recorded-semantics");
    let effects = Arc::new(Effects::default());
    let older = native(&path, None, flow_functions(effects.clone(), None));
    let key = older
        .start(&flow(), json!({"n": 7}), "flow")
        .await
        .unwrap()
        .key;
    let parked = older.run_until_parked(&key).await.unwrap();
    assert_eq!(parked.status, "waiting");
    assert_eq!(state(&parked)["semantics"], SEMANTICS_VERSION);
    let arrived = older.arrival(&parked).await.unwrap();
    drop(older);

    let newer = kernel_engine(
        store(&path, None),
        Arc::new(NewerDefault),
        flow_functions(effects, None),
        EngineConfig::default(),
    );
    assert_eq!(
        newer.arrival(&parked).await.unwrap(),
        arrived,
        "replaying the run's events gives the same arrow"
    );
    newer
        .signal(&key, "m1", "approval", Some("approved".into()), json!({}))
        .await
        .unwrap();
    let view = newer.run_until_parked(&key).await.unwrap();
    assert_eq!(
        (view.status.as_str(), view.quarantine.as_ref()),
        ("completed", None)
    );
    assert_eq!(state(&view)["semantics"], SEMANTICS_VERSION);
}

#[tokio::test]
async fn every_attempt_of_an_invocation_carries_its_effect_key() {
    let path = temp_db("effect-key");
    let effects = Arc::new(Effects::default());
    let functions = work(effects.clone(), |attempt| {
        if attempt == 1 {
            transient()
        } else {
            ok(Value::Null)
        }
    });
    let engine = native(&path, None, functions);
    let key = engine
        .start(&single("idempotent", 2), json!({}), "effect-key")
        .await
        .unwrap()
        .key;
    let view = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(view.status, "completed");
    let invocation = &engine.list_invocations(&key).await.unwrap()[0];
    let effect_key = ids::effect_key(&invocation.invocation_id);
    assert_eq!(
        effects.calls("work"),
        vec![(1, effect_key.clone()), (2, effect_key)]
    );
}

#[tokio::test]
async fn a_loop_ends_failed_at_its_visit_limit_without_spinning() {
    let path = temp_db("visits");
    let polls = Arc::new(AtomicUsize::new(0));
    let count = polls.clone();
    let functions = NativeRunner::new().function("poll", move |_ctx, _input| {
        count.fetch_add(1, Ordering::SeqCst);
        async {
            ActivityOutput::Success {
                outcome: "again".into(),
                output: Value::Null,
            }
        }
    });
    let workflow = serde_json::to_vec(&json!({
        "format": "runspore.workflow/0.2",
        "name": "loop",
        "start": "poll",
        "limits": {"maxVisitsPerNode": 3},
        "actions": {
            "poll": {"kind": "native", "function": "poll", "effect": "read-only",
                     "outcomes": ["again"]}
        },
        "nodes": {
            "poll": {"kind": "activity", "action": "poll",
                     "outcomes": {"again": "poll", "failed": "gave-up"}},
            "gave-up": {"kind": "fail", "error": {"code": "poll.failed", "message": "poll failed"}}
        }
    }))
    .unwrap();
    let engine = native(&path, None, functions);
    let key = engine
        .start(&workflow, json!({}), "visits")
        .await
        .unwrap()
        .key;
    let view = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(view.status, "failed");
    let error = &state(&view)["result"]["error"];
    assert_eq!(error["code"], "limit.visits-exceeded");
    assert_eq!(error["nodeId"], "poll");
    assert_eq!(polls.load(Ordering::SeqCst), 3);
    for _ in 0..3 {
        assert_eq!(engine.tick().await.unwrap(), TickReport::default());
    }
}

#[tokio::test]
async fn two_command_activities_pass_output_through_a_mapping() {
    let path = temp_db("commands");
    let workflow = serde_json::to_vec(&json!({
        "format": "runspore.workflow/0.2",
        "name": "commands",
        "start": "make",
        "actions": {
            "make": {"kind": "command", "effect": "read-only", "output": "json",
                     "argv": ["/bin/sh", "-c", "printf '{\"greeting\": \"hello\"}'"]},
            "echo": {"kind": "command", "effect": "read-only", "output": "json",
                     "argv": ["/bin/cat"]}
        },
        "nodes": {
            "make": {"kind": "activity", "action": "make", "outcomes": {"ok": "echo"}},
            "echo": {"kind": "activity", "action": "echo",
                     "input": {"message": {"$get": ["nodes", "make", "output", "greeting"]}},
                     "outcomes": {"ok": "done"}},
            "done": {"kind": "complete", "output": {"$get": ["nodes", "echo", "output"]}}
        }
    }))
    .unwrap();
    let engine = native(&path, None, NativeRunner::new());
    let key = engine
        .start(&workflow, json!({}), "commands")
        .await
        .unwrap()
        .key;
    let view = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(view.status, "completed");
    assert_eq!(
        state(&view)["result"]["output"],
        json!({"message": "hello"})
    );
    let statuses: Vec<Value> = results(&engine, &key)
        .await
        .into_iter()
        .map(|r| r["status"].clone())
        .collect();
    assert_eq!(statuses, vec![json!("success"), json!("success")]);
}

/// One action serves two nodes, each with its own params: the runner gets the params
/// the kernel evaluated for the node, on every try, and `{}` for a node without them.
#[tokio::test]
async fn a_node_s_params_reach_its_action_on_every_try() {
    let path = temp_db("params");
    let workflow = serde_json::to_vec(&json!({
        "format": "runspore.workflow/0.2",
        "name": "params",
        "start": "implement",
        "actions": {
            "claude": {"kind": "native", "function": "claude", "effect": "idempotent",
                       "retry": {"maxAttempts": 2}}
        },
        "nodes": {
            "implement": {"kind": "activity", "action": "claude",
                          "input": {"task": {"$get": ["input", "task"]}},
                          "params": {"tools": {"$join": [{"$get": ["input", "tools"]}, ","]},
                                     "session": {"$uuid": [{"$get": ["run", "id"]}, "implement"]}},
                          "outcomes": {"ok": "review"}},
            "review": {"kind": "activity", "action": "claude",
                       "input": {"$get": ["from", "output"]}, "outcomes": {"ok": "done"}},
            "done": {"kind": "complete", "output": {"$get": ["nodes", "review", "output"]}}
        }
    }))
    .unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let calls = seen.clone();
    let functions = NativeRunner::new().function("claude", move |ctx, input| {
        calls
            .lock()
            .unwrap()
            .push((ctx.node_id.clone(), ctx.attempt, ctx.params.clone()));
        async move {
            if ctx.node_id == "implement" && ctx.attempt == 1 {
                transient()
            } else {
                ok(input)
            }
        }
    });
    let engine = native(&path, None, functions);
    let key = engine
        .start(
            &workflow,
            json!({"task": "fix it", "tools": ["Read", "Edit"]}),
            "params",
        )
        .await
        .unwrap()
        .key;
    let view = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(view.status, "completed");
    let params = json!({
        "session": ids::uuid(format!(r#"["{}","implement"]"#, key.run).as_bytes()),
        "tools": "Read,Edit",
    });
    assert_eq!(
        *seen.lock().unwrap(),
        vec![
            ("implement".to_string(), 1, params.clone()),
            ("implement".to_string(), 2, params),
            ("review".to_string(), 1, json!({})),
        ]
    );
}

/// H7: a command learns its visit; result mode names the outcome.
#[tokio::test]
async fn a_command_gets_the_visit_of_its_activation() {
    let path = temp_db("visit");
    let script = r#"if [ "$RUNSPORE_VISIT" = 1 ]; then o=again; else o=ok; fi
                    printf '{"outcome":"%s","output":%s}' "$o" "$RUNSPORE_VISIT""#;
    let workflow = serde_json::to_vec(&json!({
        "format": "runspore.workflow/0.2",
        "name": "visit",
        "start": "check",
        "actions": {
            "check": {"kind": "command", "effect": "read-only", "output": "result",
                      "outcomes": ["ok", "again"], "argv": ["/bin/sh", "-c", script]}
        },
        "nodes": {
            "check": {"kind": "activity", "action": "check",
                      "outcomes": {"again": "check", "ok": "done"}},
            "done": {"kind": "complete", "output": {"$get": ["nodes", "check", "output"]}}
        }
    }))
    .unwrap();
    let engine = native(&path, None, NativeRunner::new());
    let key = engine
        .start(&workflow, json!({}), "visit")
        .await
        .unwrap()
        .key;
    let view = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(view.status, "completed");
    let results: Vec<(Value, Value)> = results(&engine, &key)
        .await
        .into_iter()
        .map(|r| (r["outcome"].clone(), r["output"].clone()))
        .collect();
    assert_eq!(
        results,
        vec![(json!("again"), json!(1)), (json!("ok"), json!(2))]
    );
}

/// H19: a run's commands run in the base folder recorded at `start`, whichever engine
/// works the run, and get the engine's database as `RUNSPORE_DB`, whatever `env` says.
#[tokio::test]
async fn a_command_runs_in_the_recorded_base_folder_and_gets_the_database() {
    let path = temp_db("base-dir");
    let dir = path.parent().unwrap().canonicalize().unwrap();
    let (starter, worker) = (dir.join("starter"), dir.join("worker"));
    std::fs::create_dir_all(&starter).unwrap();
    std::fs::create_dir_all(&worker).unwrap();
    let script =
        r#"printf '{"outcome":"ok","output":{"cwd":"%s","db":"%s"}}' "$(pwd -P)" "$RUNSPORE_DB""#;
    let workflow = serde_json::to_vec(&json!({
        "format": "runspore.workflow/0.2",
        "name": "where",
        "start": "where",
        "actions": {
            "where": {"kind": "command", "effect": "read-only", "output": "result",
                      "outcomes": ["ok"], "argv": ["/bin/sh", "-c", script],
                      "env": {"RUNSPORE_DB": "/elsewhere.db"}}
        },
        "nodes": {
            "where": {"kind": "activity", "action": "where", "outcomes": {"ok": "done"}},
            "done": {"kind": "complete", "output": {"$get": ["nodes", "where", "output"]}}
        }
    }))
    .unwrap();
    let engine_in = |base_dir: &Path, db_path: Option<&Path>| {
        kernel_engine(
            store(&path, None),
            Arc::new(NativeReducer),
            NativeRunner::new(),
            EngineConfig {
                base_dir: base_dir.to_path_buf(),
                db_path: db_path.map(Path::to_path_buf),
                ..EngineConfig::default()
            },
        )
    };
    let key = engine_in(&starter, None)
        .start(&workflow, json!({}), "where")
        .await
        .unwrap()
        .key;
    let engine = engine_in(&worker, Some(&path));
    let view = engine.run_until_parked(&key).await.unwrap();
    assert_eq!(view.base_dir.as_deref(), starter.to_str());
    assert_eq!(view.status, "completed");
    assert_eq!(
        state(&view)["result"]["output"],
        json!({"cwd": starter.to_str().unwrap(), "db": path.to_str().unwrap()})
    );
}

#[tokio::test]
async fn validate_workflow_checks_what_start_checks_without_a_store() {
    let registry = ActivityRegistry::with_builtins(work(Arc::default(), |_| ok(Value::Null)));
    let validate = |doc: &Value| {
        let bytes = serde_json::to_vec(doc).unwrap();
        validate_workflow(&NativeReducer, &registry, Limits::default(), &bytes)
    };
    let valid: Value = serde_json::from_slice(&single("idempotent", 1)).unwrap();
    let package = validate(&valid).unwrap();
    let path = temp_db("validate");
    let engine = native(&path, None, work(Arc::default(), |_| ok(Value::Null)));
    let key = engine
        .start(&single("idempotent", 1), json!({}), "validate")
        .await
        .unwrap()
        .key;
    let view = engine.get_run(&key).await.unwrap().unwrap();
    assert_eq!(digest::package(&package), view.package_digest);

    let mut unregistered = valid.clone();
    unregistered["actions"]["work"]["kind"] = json!("teleport");
    assert_eq!(
        validate(&unregistered).unwrap_err().code(),
        "action.kind-unregistered"
    );
    let mut misconfigured = valid.clone();
    misconfigured["actions"]["work"]["function"] = json!("missing");
    assert_eq!(
        validate(&misconfigured).unwrap_err().code(),
        "action.invalid"
    );
    let mut invalid = valid;
    invalid["start"] = json!("nowhere");
    assert_eq!(validate(&invalid).unwrap_err().code(), "workflow.invalid");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_command_stopped_by_shutdown_is_finished_and_an_unsafe_run_parks_at_once() {
    let path = temp_db("stopped-command");
    let workflow = serde_json::to_vec(&json!({
        "format": "runspore.workflow/0.2",
        "name": "hang",
        "start": "hang",
        "actions": {
            "hang": {"kind": "command", "effect": "unsafe", "argv": ["/bin/sleep", "30"]}
        },
        "nodes": {
            "hang": {"kind": "activity", "action": "hang", "outcomes": {"ok": "done"}},
            "done": {"kind": "complete"}
        }
    }))
    .unwrap();
    let config = EngineConfig {
        shutdown_grace_ms: 300,
        ..EngineConfig::default()
    };
    let engine = kernel_engine(
        store(&path, Some(ManualClock::new(T0))),
        Arc::new(NativeReducer),
        NativeRunner::new(),
        config,
    );
    let key = engine
        .start(&workflow, json!({}), "stopped")
        .await
        .unwrap()
        .key;
    assert_eq!(engine.tick().await.unwrap().dispatched, 1);
    engine.shutdown().await;
    assert_eq!(engine.in_flight(), 0);
    let reported = results(&engine, &key).await;
    assert_eq!(reported.len(), 1, "the stopped attempt was not finished");
    assert_eq!(reported[0]["status"], "unknown");
    assert_eq!(reported[0]["error"]["code"], "command.stopped");
    let view = engine.get_run(&key).await.unwrap().unwrap();
    assert_eq!(view.status, "needs-intervention");
}

/// A stopped command has `stop_grace_ms` to end, also when `shutdown_grace_ms` is
/// shorter: its try is finished, not left to lease expiry.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_waits_for_a_command_that_ends_within_its_stop_grace() {
    let path = temp_db("slow-stop");
    let ready = path.with_extension("ready");
    let script = "trap 'sleep 1; exit 0' TERM; : > \"$0\"; while :; do sleep 0.05; done";
    let workflow = serde_json::to_vec(&json!({
        "format": "runspore.workflow/0.2",
        "name": "tidy",
        "start": "tidy",
        "actions": {
            "tidy": {"kind": "command", "effect": "unsafe",
                     "argv": ["/bin/sh", "-c", script, ready]}
        },
        "nodes": {
            "tidy": {"kind": "activity", "action": "tidy", "outcomes": {"ok": "done"}},
            "done": {"kind": "complete"}
        }
    }))
    .unwrap();
    let config = EngineConfig {
        shutdown_grace_ms: 100,
        ..EngineConfig::default()
    };
    let engine = kernel_engine(
        store(&path, Some(ManualClock::new(T0))),
        Arc::new(NativeReducer),
        NativeRunner::new(),
        config,
    );
    let key = engine
        .start(&workflow, json!({}), "tidy")
        .await
        .unwrap()
        .key;
    assert_eq!(engine.tick().await.unwrap().dispatched, 1);
    while !ready.exists() {
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    engine.shutdown().await;
    let reported = results(&engine, &key).await;
    assert_eq!(reported.len(), 1, "the stopped attempt was not finished");
    assert_eq!(reported[0]["error"]["code"], "command.stopped");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_applies_the_drained_result_and_claims_nothing_new() {
    let path = temp_db("shutdown");
    let workflow = serde_json::to_vec(&json!({
        "format": "runspore.workflow/0.2",
        "name": "two-steps",
        "start": "slow",
        "actions": {
            "slow": {"kind": "native", "function": "slow", "effect": "idempotent"},
            "next": {"kind": "native", "function": "next", "effect": "idempotent"}
        },
        "nodes": {
            "slow": {"kind": "activity", "action": "slow", "outcomes": {"ok": "next"}},
            "next": {"kind": "activity", "action": "next", "outcomes": {"ok": "done"}},
            "done": {"kind": "complete"}
        }
    }))
    .unwrap();
    let (entered_tx, mut entered_rx) = mpsc::unbounded_channel::<()>();
    let nexts = Arc::new(AtomicUsize::new(0));
    let count = nexts.clone();
    let functions = NativeRunner::new()
        .function("slow", move |ctx, _input| {
            let _ = entered_tx.send(());
            async move {
                ctx.stopped().await;
                ok(json!({"slow": "done"}))
            }
        })
        .function("next", move |_ctx, _input| {
            count.fetch_add(1, Ordering::SeqCst);
            async { ok(Value::Null) }
        });
    let config = EngineConfig {
        shutdown_grace_ms: 20,
        ..EngineConfig::default()
    };
    let engine = kernel_engine(
        store(&path, Some(ManualClock::new(T0))),
        Arc::new(NativeReducer),
        functions,
        config,
    );
    let key = engine
        .start(&workflow, json!({}), "shutdown")
        .await
        .unwrap()
        .key;
    tokio::select! {
        parked = engine.run_until_parked(&key) => panic!("parked early: {parked:?}"),
        _ = entered_rx.recv() => {}
    }
    engine.shutdown().await;

    let view = engine.get_run(&key).await.unwrap().unwrap();
    assert_eq!(
        view.applied_sequence + 1,
        view.next_sequence,
        "a result is pending"
    );
    assert_eq!(view.status, "running");
    let state = state(&view);
    assert_eq!(state["position"]["nodeId"], "next");
    assert_eq!(state["nodes"]["slow"]["output"], json!({"slow": "done"}));
    let next = engine
        .list_invocations(&key)
        .await
        .unwrap()
        .into_iter()
        .find(|i| i.node_id == "next")
        .expect("the next step was scheduled");
    assert_eq!(next.status, InvocationStatus::Pending);
    assert!(next.not_before_ms <= T0, "the next step is not due");
    assert_eq!(engine.tick().await.unwrap(), TickReport::default());
    engine.shutdown().await;
    assert_eq!(
        nexts.load(Ordering::SeqCst),
        0,
        "a step was claimed after shutdown"
    );
    assert_eq!(engine.in_flight(), 0);
}
