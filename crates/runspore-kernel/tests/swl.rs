//! The SWL conformance fixtures (`conformance/swl/fixtures`, SWL `spec/fixtures.md`)
//! against the native kernel.
//!
//! A fixture speaks SWL: a definition with `routes`, events that name an invocation
//! by `{node, visit}`, portable commands and diagnostics. This runner is the adapter
//! between that and the kernel: it writes each definition as a 0.3 package, maps each
//! event to a kernel event, and reads what the fixture asserts back out of the
//! decision. `conformance/swl/README.md` lists what the adapter translates and the
//! fixtures the kernel cannot pass as written.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use runspore_kernel::transition;
use runspore_types::canonical;
use runspore_types::digest::{self, ids};
use runspore_types::model::{
    code, command_kind, event_kind, CancelActivity, NodeRecord, RetryActivity, RunResult, RunState,
    ScheduleActivity, CODEC_VERSION, SEMANTICS_VERSION_0_2, WORKFLOW_FORMAT_0_3,
};
use runspore_types::reducer::{Envelope, Failure, Identity, Limits, TransitionRequest};
use serde_json::{json, Map, Value};

/// The profiles this kernel claims. A fixture runs when it needs only these.
const CLAIMED: &[&str] = &["core", "parallel", "subworkflows"];

/// Fixtures the kernel cannot pass as written, with the reason. Each is a question
/// for the standard, recorded in `conformance/swl/README.md`.
const KNOWN: &[(&str, &str)] = &[(
    "definition/core-route-target-and-incomplete.json",
    "expects two codes at once; the kernel reports the first violation only",
)];

/// The SWL fixtures, copied from the standard and never edited here.
fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/swl/fixtures")
}

/// Runspore's own fixtures in the same format: regressions the SWL suite does not
/// cover, or that need what only Runspore has (buffered signals, a `default` beside
/// `$get`). Candidates for the standard where they are portable.
fn own_fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn files(root: &Path, kind: &str) -> Vec<PathBuf> {
    let dir = root.join(kind);
    let mut paths: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|entry| entry.expect("directory entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort();
    paths
}

fn load(path: &Path) -> Value {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn name_of(path: &Path) -> String {
    let kind = path.parent().and_then(Path::file_name).unwrap_or_default();
    format!(
        "{}/{}",
        kind.to_string_lossy(),
        path.file_name().unwrap_or_default().to_string_lossy()
    )
}

fn claims(fixture: &Value) -> bool {
    fixture["profiles"].as_array().is_some_and(|profiles| {
        profiles
            .iter()
            .all(|p| CLAIMED.contains(&p.as_str().unwrap_or("")))
    })
}

#[derive(Default)]
struct Report {
    passed: Vec<String>,
    failed: Vec<(String, String)>,
    skipped: Vec<(String, String)>,
}

/// Runs every `definition` and `trace` fixture under `root`.
fn run(root: &Path) -> Report {
    let mut report = Report::default();
    for path in files(root, "definition") {
        let fixture = load(&path);
        let name = name_of(&path);
        if !claims(&fixture) {
            report
                .skipped
                .push((name, "needs a profile the kernel does not claim".into()));
            continue;
        }
        match check_definition(&fixture) {
            Ok(()) => report.passed.push(name),
            Err(why) => report.failed.push((name, why)),
        }
    }
    for path in files(root, "trace") {
        let fixture = load(&path);
        let name = name_of(&path);
        if !claims(&fixture) {
            report
                .skipped
                .push((name, "needs a profile the kernel does not claim".into()));
            continue;
        }
        match std::panic::catch_unwind(|| check_trace(&fixture)) {
            Ok(Ok(())) => report.passed.push(name),
            Ok(Err(why)) => report.failed.push((name, why)),
            Err(panic) => {
                let why = panic
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_else(|| "panic".into());
                report.failed.push((name, format!("panicked: {why}")));
            }
        }
    }
    report
}

/// Runspore's own fixtures: every one must pass.
#[test]
fn own_fixtures_hold() {
    let report = run(&own_fixtures());
    println!(
        "Runspore fixtures: {} passed, {} failed, {} skipped",
        report.passed.len(),
        report.failed.len(),
        report.skipped.len()
    );
    assert!(report.skipped.is_empty(), "skipped: {:#?}", report.skipped);
    assert!(
        report.failed.is_empty(),
        "fixtures failed: {:#?}",
        report.failed
    );
    assert!(!report.passed.is_empty(), "no fixtures found");
}

/// One test, so the report is printed once and read as a whole.
#[test]
fn swl_fixtures_hold() {
    let mut report = run(&fixtures());
    for path in files(&fixtures(), "dot") {
        report.skipped.push((
            name_of(&path),
            "SWL-DOT is read by the build, not the kernel; see runspore-build".into(),
        ));
    }

    println!(
        "SWL fixtures: {} passed, {} failed, {} skipped",
        report.passed.len(),
        report.failed.len(),
        report.skipped.len()
    );
    for (name, why) in &report.skipped {
        println!("skipped {name}: {why}");
    }
    for (name, why) in &report.failed {
        println!("FAILED {name}: {why}");
    }
    let known: BTreeSet<&str> = KNOWN.iter().map(|(name, _)| *name).collect();
    let unexpected: Vec<&(String, String)> = report
        .failed
        .iter()
        .filter(|(name, _)| !known.contains(name.as_str()))
        .collect();
    assert!(unexpected.is_empty(), "fixtures failed: {unexpected:#?}");
    let passing_known: Vec<&str> = KNOWN
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| report.passed.iter().any(|p| p == name))
        .collect();
    assert!(
        passing_known.is_empty(),
        "fixtures listed as known failures now pass; remove them from KNOWN: {passing_known:?}"
    );
    assert!(
        report.passed.len() >= 115,
        "too few fixtures passed: {}",
        report.passed.len()
    );
}

// ---------------------------------------------------------------------------
// Definitions
// ---------------------------------------------------------------------------

const TOP_MEMBERS: &[&str] = &[
    "language",
    "name",
    "start",
    "nodes",
    "actions",
    "requires",
    "limits",
    "inputSchema",
    "outcomes",
    "outputSchemas",
    "workflows",
];
const ACTION_MEMBERS: &[&str] = &[
    "effect",
    "outcomes",
    "retry",
    "inputSchema",
    "outputSchemas",
    "capabilities",
    "workflow",
];
const GATHER_MEMBERS: &[&str] = &["need", "optional", "losers"];

fn node_members(kind: &str) -> Option<Vec<&'static str>> {
    let own: &[&str] = match kind {
        "activity" => &["kind", "action", "routes", "input", "params", "loopLimits"],
        "await-signal" => &["kind", "signal", "routes", "loopLimits"],
        "complete" => &["kind", "output", "outcome"],
        "fail" => &["kind", "error"],
        "drop" => return Some(vec!["kind"]),
        _ => return None,
    };
    Some(own.iter().chain(GATHER_MEMBERS).copied().collect())
}

/// Whether a definition uses a member of the `subworkflows` profile (SWL S1).
fn uses_subworkflows(definition: &Map<String, Value>) -> bool {
    let holds = |of: &str, member: &str| {
        definition
            .get(of)
            .and_then(Value::as_object)
            .is_some_and(|map| map.values().any(|v| v.get(member).is_some()))
    };
    ["outcomes", "outputSchemas", "workflows"]
        .iter()
        .any(|member| definition.contains_key(*member))
        || holds("actions", "workflow")
        || holds("nodes", "outcome")
}

/// The SWL codes the adapter reports itself: the shape of the document, which the
/// kernel would refuse to decode without naming a code (S6 among them), the required
/// profiles, and P1 and S1, which a Runspore package cannot express because its format
/// declares the profile. Each entry of `workflows` is checked the same way, under its
/// own `requires`.
fn shape_errors(definition: &Value, supported: &[&str]) -> Vec<String> {
    let mut errors = Vec::new();
    let mut err = |code: &str| errors.push(code.to_string());
    let Some(top) = definition.as_object() else {
        return vec!["definition.language".into()];
    };
    if top.get("language").and_then(Value::as_str) != Some("swl") {
        return vec!["definition.language".into()];
    }
    for key in top.keys() {
        if !TOP_MEMBERS.contains(&key.as_str()) {
            err("definition.member");
        }
    }
    let Some(nodes) = top
        .get("nodes")
        .and_then(Value::as_object)
        .filter(|n| !n.is_empty())
    else {
        err("nodes.empty");
        return errors;
    };
    let requires: Vec<&str> = top
        .get("requires")
        .and_then(Value::as_array)
        .map(|r| r.iter().filter_map(Value::as_str).collect())
        .unwrap_or_else(|| vec!["core"]);
    for profile in &requires {
        if !supported.contains(profile) {
            err("requires.unsupported");
        }
    }
    for action in top
        .get("actions")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|a| a.values())
    {
        match action.as_object() {
            Some(action) => {
                for key in action.keys() {
                    if !ACTION_MEMBERS.contains(&key.as_str()) {
                        err("action.member");
                    }
                }
            }
            None => err("action.member"),
        }
    }
    if !requires.contains(&"subworkflows") && uses_subworkflows(top) {
        err("subworkflows.s1");
    }
    let parallel = requires.contains(&"parallel");
    for node in nodes.values() {
        let Some(node) = node.as_object() else {
            err("node.kind");
            continue;
        };
        let kind = node.get("kind").and_then(Value::as_str).unwrap_or("");
        let Some(allowed) = node_members(kind) else {
            err("node.kind");
            continue;
        };
        for key in node.keys() {
            if key == "outcome" && kind != "complete" {
                err("subworkflows.s6");
            } else if !allowed.contains(&key.as_str()) {
                err("node.member");
            }
        }
        if matches!(kind, "activity" | "await-signal") {
            match node.get("routes").and_then(Value::as_object) {
                Some(routes) if !routes.is_empty() => {
                    if !parallel {
                        if routes.values().any(Value::is_array) {
                            err("parallel.p1");
                        }
                        if routes.contains_key("unmet") {
                            err("parallel.p1");
                        }
                    }
                }
                _ => err("routes.missing"),
            }
        }
        if kind == "await-signal" && node.get("signal").and_then(Value::as_str).is_none() {
            err("node.signal");
        }
        if kind == "fail" {
            let error = node.get("error").and_then(Value::as_object);
            let complete = error.is_some_and(|e| {
                e.get("code")
                    .and_then(Value::as_str)
                    .is_some_and(|c| !c.is_empty())
                    && e.get("message")
                        .and_then(Value::as_str)
                        .is_some_and(|m| !m.is_empty())
            });
            if !complete {
                err("node.error");
            }
        }
        if !parallel {
            if kind == "drop" {
                err("parallel.p1");
            }
            if GATHER_MEMBERS.iter().any(|m| node.contains_key(*m)) {
                err("parallel.p1");
            }
        }
    }
    if let Some(entries) = top.get("workflows").and_then(Value::as_object) {
        for entry in entries.values() {
            errors.extend(shape_errors(entry, supported));
        }
    }
    errors
}

/// The SWL definition as a `runspore.workflow/0.3` package: `routes` become
/// `outcomes`, `language` and `requires` go, since the format says what the kernel
/// runs, a workflow action gets the kind `workflow`, each entry of `workflows` becomes
/// a package the same way, and everything else keeps its name.
fn package(definition: &Value) -> Value {
    let top = definition
        .as_object()
        .expect("a shaped definition is an object");
    let mut out = Map::new();
    out.insert("format".into(), json!(WORKFLOW_FORMAT_0_3));
    for key in [
        "name",
        "start",
        "limits",
        "inputSchema",
        "outcomes",
        "outputSchemas",
    ] {
        if let Some(value) = top.get(key) {
            out.insert(key.into(), value.clone());
        }
    }
    if let Some(actions) = top.get("actions") {
        let mut actions = actions.clone();
        for action in actions
            .as_object_mut()
            .into_iter()
            .flat_map(|a| a.values_mut())
        {
            if action.get("workflow").is_some() {
                action["kind"] = json!("workflow");
            }
        }
        out.insert("actions".into(), actions);
    }
    if let Some(entries) = top.get("workflows").and_then(Value::as_object) {
        let entries: Map<String, Value> = entries
            .iter()
            .map(|(key, entry)| (key.clone(), package(entry)))
            .collect();
        out.insert("workflows".into(), Value::Object(entries));
    }
    let mut nodes = Map::new();
    for (id, node) in top["nodes"].as_object().expect("nodes") {
        let mut node = node.as_object().expect("node").clone();
        if let Some(routes) = node.remove("routes") {
            node.insert("outcomes".into(), routes);
        }
        nodes.insert(id.clone(), Value::Object(node));
    }
    out.insert("nodes".into(), Value::Object(nodes));
    Value::Object(out)
}

/// The SWL code of a kernel validation failure: the details read `<rule> <code>: …`,
/// after `workflows "<key>": ` when the rule is broken in a child.
fn validation_code(failure: &Failure) -> Option<String> {
    if failure.code == code::WORKFLOW_UNSUPPORTED_EFFECT {
        return Some("action.effect".into());
    }
    if failure.code != code::WORKFLOW_INVALID {
        return None;
    }
    let details = match failure.details.strip_prefix("workflows ") {
        Some(child) => child.split_once(": ")?.1,
        None => &failure.details,
    };
    let mut words = details.split_whitespace();
    let rule = words.next()?;
    let code = words.next()?.trim_end_matches(':');
    (rule.starts_with('W') || rule.starts_with('P')).then(|| code.to_string())
}

/// Every code the kernel and the adapter report for a definition.
fn validate(definition: &Value, supported: &[&str]) -> Vec<String> {
    let shape = shape_errors(definition, supported);
    if !shape.is_empty() {
        return shape;
    }
    let graph = canonical::to_vec(&package(definition)).expect("a fixture is canonical");
    let request = TransitionRequest {
        identity: identity(&graph),
        graph: graph.clone(),
        snapshot: None,
        input_event: envelope(
            1,
            1_000,
            event_kind::RUN_STARTED,
            &json!({"tenant": "default", "runId": "check", "input": {}}),
        ),
        frozen_limits: Limits::default(),
    };
    match transition(&request) {
        Ok(_) => Vec::new(),
        Err(failure) => match validation_code(&failure) {
            Some(code) => vec![code],
            None if failure.code == code::WORKFLOW_INVALID => {
                vec![format!("workflow.invalid ({})", failure.details)]
            }
            None => Vec::new(),
        },
    }
}

fn check_definition(fixture: &Value) -> Result<(), String> {
    let supported: Vec<&str> = fixture["supported"]
        .as_array()
        .map(|s| s.iter().filter_map(Value::as_str).collect())
        .unwrap_or_else(|| CLAIMED.to_vec());
    let codes = validate(&fixture["definition"], &supported);
    let expect = &fixture["expect"];
    if expect["valid"] == json!(true) {
        return if codes.is_empty() {
            Ok(())
        } else {
            Err(format!("expected valid, got {codes:?}"))
        };
    }
    let wanted: Vec<&str> = expect["errors"]
        .as_array()
        .map(|e| e.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let missing: Vec<&&str> = wanted
        .iter()
        .filter(|w| !codes.iter().any(|c| c == *w))
        .collect();
    if missing.is_empty() {
        Ok(())
    } else {
        Err(format!("expected {wanted:?}, got {codes:?}"))
    }
}

// ---------------------------------------------------------------------------
// Traces
// ---------------------------------------------------------------------------

fn identity(graph: &[u8]) -> Identity {
    Identity {
        package_digest: digest::package(graph),
        kernel_digest: "swl-fixtures".into(),
        semantics_version: SEMANTICS_VERSION_0_2.into(),
        codec_version: CODEC_VERSION.into(),
    }
}

fn envelope(sequence: u64, at: u64, kind: &str, payload: &Value) -> Envelope {
    Envelope {
        event_id: format!("e{sequence}"),
        sequence,
        accepted_at_ms: at,
        kind: kind.into(),
        payload: canonical::to_vec(payload).expect("payload is canonical"),
    }
}

/// What the adapter remembers about one logical invocation, from the invoke command
/// that created it: enough to name it in later events and to write a retry as the
/// portable invoke command, which repeats the action and input.
#[derive(Clone)]
struct Known {
    node: String,
    visit: u64,
    action: String,
    input: Value,
    params: Value,
    attempt: u32,
}

struct Session {
    graph: Vec<u8>,
    snapshot: Option<Vec<u8>>,
    state: Option<RunState>,
    sequence: u64,
    /// `node#visit` -> invocation ID.
    ids: HashMap<String, String>,
    /// invocation ID -> what is known about it.
    known: HashMap<String, Known>,
}

fn reference_key(reference: &Value) -> String {
    format!(
        "{}#{}",
        reference["node"].as_str().unwrap_or("?"),
        reference["visit"]
    )
}

fn error_info(message: Option<&Value>, code: &str) -> Value {
    json!({
        "code": code,
        "message": message.and_then(Value::as_str).unwrap_or("failed"),
        "nodeId": null,
        "details": null,
    })
}

impl Session {
    /// The kernel event for a fixture event, or `None` for a `start` after the first.
    fn event(&self, event: &Value) -> (String, Value) {
        let kind = event["type"].as_str().unwrap_or("");
        match kind {
            "start" => (
                event_kind::RUN_STARTED.into(),
                json!({
                    "tenant": "default",
                    // SWL gives a run ID no format; Runspore's holds no `/`.
                    "runId": event["runId"].as_str().unwrap_or("").replace('/', "."),
                    "input": event.get("input").cloned().unwrap_or_else(|| json!({})),
                }),
            ),
            "result" => {
                let key = reference_key(&event["invocation"]);
                let id = self
                    .ids
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| format!("inv_never_{key}"));
                let attempt = self.known.get(&id).map_or(1, |k| k.attempt);
                let mut payload = json!({
                    "invocationId": id,
                    "attemptId": ids::attempt(&id, attempt),
                    "attempt": attempt,
                    "status": event["status"],
                    "outcome": event.get("outcome").cloned().unwrap_or(Value::Null),
                    "output": event.get("output").cloned().unwrap_or(Value::Null),
                    "error": Value::Null,
                    "retryable": event.get("retryable").cloned().unwrap_or(json!(true)),
                });
                if event["status"] != "success" {
                    payload["error"] = error_info(event.get("error"), "action.failed");
                }
                (event_kind::ACTIVITY_RESULT.into(), payload)
            }
            "signal" => (
                event_kind::SIGNAL_RECEIVED.into(),
                json!({
                    "name": event["name"],
                    "outcome": event["outcome"],
                    "data": event.get("output").cloned().unwrap_or(Value::Null),
                }),
            ),
            "resolve" => {
                let key = reference_key(&event["invocation"]);
                let id = self
                    .ids
                    .get(&key)
                    .cloned()
                    .unwrap_or_else(|| format!("inv_never_{key}"));
                let resolution = match event["action"].as_str().unwrap_or("") {
                    "complete" => json!({
                        "action": "complete",
                        "outcome": event.get("outcome").cloned().unwrap_or(json!("ok")),
                        "output": event.get("output").cloned().unwrap_or(Value::Null),
                    }),
                    "retry" => json!({"action": "retry"}),
                    _ => {
                        json!({"action": "fail", "error": error_info(event.get("error"), "resolved.failed")})
                    }
                };
                (
                    event_kind::INVOCATION_RESOLVED.into(),
                    json!({"invocationId": id, "resolution": resolution}),
                )
            }
            "cancel" => {
                let mut payload = Map::new();
                if let Some(reason) = event.get("reason") {
                    payload.insert("reason".into(), reason.clone());
                }
                (event_kind::RUN_CANCELLED.into(), Value::Object(payload))
            }
            other => panic!("unknown fixture event type {other:?}"),
        }
    }

    /// Learns the invocations a decision's commands create or repeat, and writes the
    /// commands in the portable form.
    fn portable_commands(&mut self, commands: &[runspore_types::reducer::Command]) -> Vec<Value> {
        let mut out = Vec::new();
        for command in commands {
            match command.kind.as_str() {
                command_kind::ACTIVITY_SCHEDULE => {
                    let payload: ScheduleActivity =
                        canonical::decode(&command.payload).expect("schedule payload");
                    let (node, visit) = split_activation(&payload.activation_id);
                    let known = Known {
                        node: node.clone(),
                        visit,
                        action: payload.action_id.clone(),
                        input: payload.input.clone(),
                        params: payload.params.clone().unwrap_or(Value::Null),
                        attempt: payload.attempt,
                    };
                    self.ids
                        .insert(format!("{node}#{visit}"), payload.invocation_id.clone());
                    out.push(invoke(&known));
                    self.known.insert(payload.invocation_id, known);
                }
                command_kind::ACTIVITY_RETRY => {
                    let payload: RetryActivity =
                        canonical::decode(&command.payload).expect("retry payload");
                    let known = self
                        .known
                        .get_mut(&payload.invocation_id)
                        .expect("a retry of a known invocation");
                    known.attempt = payload.attempt;
                    out.push(invoke(known));
                }
                command_kind::ACTIVITY_CANCEL => {
                    let payload: CancelActivity =
                        canonical::decode(&command.payload).expect("cancel payload");
                    let (node, visit) = split_activation(&payload.activation_id);
                    out.push(
                        json!({"type": "cancel", "invocation": {"node": node, "visit": visit}}),
                    );
                }
                other => panic!("unknown command kind {other:?}"),
            }
        }
        out
    }
}

fn split_activation(activation_id: &str) -> (String, u64) {
    let (node, visit) = activation_id.rsplit_once('/').expect("<node>/<visit>");
    (node.to_string(), visit.parse().expect("visit number"))
}

fn invoke(known: &Known) -> Value {
    json!({
        "type": "invoke",
        "node": known.node,
        "visit": known.visit,
        "attempt": known.attempt,
        "action": known.action,
        "input": known.input,
        "params": known.params,
    })
}

/// The SWL diagnostic a kernel diagnostic stands for. The kernel says why a signal
/// routed nothing (buffered, or an outcome the waiter does not route); SWL only
/// says that it did not match.
fn portable_diagnostic(code: &str) -> &str {
    match code {
        code::SIGNAL_BUFFERED | code::SIGNAL_OUTCOME_UNROUTED => "signal.unmatched",
        other => other,
    }
}

/// `nodes[id]` as the fixture format writes it. A `failed` route's output carries the
/// error: SWL writes the error as the string the result event gave, the kernel as an
/// `ErrorInfo` whose `message` is that string, so the string is compared with the
/// message (`conformance/swl/README.md`).
fn portable_record(record: &NodeRecord, expected: &Value) -> Value {
    let mut value = serde_json::to_value(record).expect("record is JSON");
    let expected_error = expected.get("output").and_then(|o| o.get("error"));
    if let (Some(Value::String(_)), Some(actual)) =
        (expected_error, value.pointer_mut("/output/error"))
    {
        if let Some(message) = actual.get("message").cloned() {
            *actual = message;
        }
    }
    value
}

fn check_trace(fixture: &Value) -> Result<(), String> {
    let definition = &fixture["definition"];
    let shape = shape_errors(definition, CLAIMED);
    if !shape.is_empty() {
        return Err(format!("trace definition is not valid: {shape:?}"));
    }
    let graph = canonical::to_vec(&package(definition)).map_err(|e| format!("package: {e}"))?;
    let mut session = Session {
        graph,
        snapshot: None,
        state: None,
        sequence: 1,
        ids: HashMap::new(),
        known: HashMap::new(),
    };
    let steps = fixture["steps"].as_array().ok_or("steps")?;
    for (index, step) in steps.iter().enumerate() {
        let at = format!(
            "step {} ({})",
            index + 1,
            step["event"]["type"].as_str().unwrap_or("?")
        );
        let (kind, payload) = session.event(&step["event"]);
        let request = TransitionRequest {
            identity: identity(&session.graph),
            graph: session.graph.clone(),
            snapshot: session.snapshot.clone(),
            input_event: envelope(session.sequence, 1_000 + session.sequence, &kind, &payload),
            frozen_limits: Limits::default(),
        };
        let (commands, diagnostics): (Vec<Value>, Vec<String>) = match transition(&request) {
            Ok(decision) => {
                session.sequence += 1;
                session.snapshot = Some(decision.snapshot.clone());
                session.state = Some(
                    canonical::decode(&decision.snapshot)
                        .map_err(|e| format!("{at}: snapshot: {e}"))?,
                );
                let diagnostics = decision
                    .diagnostics
                    .iter()
                    .map(|d| portable_diagnostic(&d.code).to_string())
                    .collect();
                (session.portable_commands(&decision.commands), diagnostics)
            }
            Err(failure) if failure.code == code::STATE_UNEXPECTED_START => {
                (Vec::new(), vec!["event.duplicate-start".into()])
            }
            Err(failure) => {
                return Err(format!(
                    "{at}: kernel failure {}: {}",
                    failure.code, failure.details
                ))
            }
        };
        let state = session
            .state
            .as_ref()
            .ok_or_else(|| format!("{at}: no state"))?;
        compare(&at, &step["expect"], state, &commands, &diagnostics)?;
    }
    Ok(())
}

fn compare(
    at: &str,
    expect: &Value,
    state: &RunState,
    commands: &[Value],
    diagnostics: &[String],
) -> Result<(), String> {
    let mismatch = |what: &str, expected: &dyn std::fmt::Debug, actual: &dyn std::fmt::Debug| {
        Err(format!(
            "{at}: {what} differs\n  expected {expected:?}\n  actual   {actual:?}"
        ))
    };
    if let Some(status) = expect.get("status") {
        if status != &json!(state.status.as_str()) {
            return mismatch("status", status, &state.status.as_str());
        }
    }
    if let Some(positions) = expect.get("positions") {
        let mut actual: Vec<Value> = state.positions.iter().map(|b| json!(b.node_id)).collect();
        actual.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
        if positions != &json!(actual) {
            return mismatch("positions", positions, &actual);
        }
    }
    if let Some(expected) = expect.get("commands") {
        if expected != &json!(commands) {
            return mismatch("commands", expected, &commands);
        }
    }
    if let Some(expected) = expect.get("diagnostics").and_then(Value::as_array) {
        for wanted in expected {
            if !diagnostics.iter().any(|d| json!(d) == *wanted) {
                return mismatch("diagnostics", &expected, &diagnostics);
            }
        }
    }
    if let Some(nodes) = expect.get("nodes").and_then(Value::as_object) {
        for (id, expected) in nodes {
            let actual = state
                .nodes
                .get(id)
                .map(|record| portable_record(record, expected));
            if actual.as_ref() != Some(expected) {
                return mismatch(&format!("nodes.{id}"), expected, &actual);
            }
        }
    }
    if let Some(outcome) = expect.get("outcome") {
        if outcome != &json!(state.ending()) {
            return mismatch("outcome", outcome, &state.ending());
        }
    }
    if let Some(result) = expect.get("result") {
        let actual = match &state.result {
            Some(RunResult::Output(output)) => output.clone(),
            _ => Value::Null,
        };
        if result != &actual {
            return mismatch("result", result, &actual);
        }
    }
    if let Some(error) = expect.get("error") {
        let Some(RunResult::Error(actual)) = &state.result else {
            return mismatch("error", error, &state.result);
        };
        if error["code"] != json!(actual.code) {
            return mismatch("error.code", &error["code"], &actual.code);
        }
        if let Some(message) = error.get("message") {
            if message != &json!(actual.message) {
                return mismatch("error.message", message, &actual.message);
            }
        }
    }
    Ok(())
}
