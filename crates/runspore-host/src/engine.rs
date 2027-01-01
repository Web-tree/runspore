use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fmt;
use std::fs::File;
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nix::fcntl::Flock;
use runspore_types::artifact::{Artifact, Manifest};
use runspore_types::canonical;
use runspore_types::capabilities::{self, HostCapabilities, Shortfall};
use runspore_types::digest::{self, ids};
use runspore_types::failpoint;
use runspore_types::model::{
    event_kind, workflow_action, ActivityResult, AttemptStatus, InvocationResolved, Resolution,
    RunStarted, RunState, RunStatus, SignalReceived, Workflow, WorkflowLimits, KIND_WORKFLOW,
    OUTCOME_EXHAUSTED, OUTCOME_RECEIVED, WORKFLOW_FORMAT, WORKFLOW_FORMAT_0_3,
};
use runspore_types::reducer::{Envelope, Identity, Limits, Reducer, TransitionRequest};
use runspore_types::store::*;
use runspore_wasmtime::ArtifactReader;
use serde_json::{json, Map, Value};
use tokio::sync::{watch, Notify};
use tokio::task::JoinSet;

use crate::activity::{ActivityContext, ActivityOutput, ActivityRegistry, DEFAULT_STOP_GRACE_MS};
use crate::arrival::{Arrival, Trail};
use crate::component;
use crate::disk::{self, Disk};
use crate::error::{HostError, Unrouted};
use crate::external;
use crate::files::{self, FilesDir, StepFiles, Unmade};
use crate::guard;
use crate::needs::Need;
use crate::process::{self, Leftover, AFTER_KILL};
use crate::progress::{self, Change, Happened, Progress};

mod cancel;
mod child;
mod held;
mod intervention;
mod pressure;
mod queue;
mod slots;
mod steps;

pub use cancel::{Cancelled, Stopped};
pub use child::{
    child_package, CANCELLED_BY_PARENT, CHILD_CANCELLED, CHILD_HOLD_MS, CHILD_UNREACHABLE,
};
pub use pressure::DISK_FULL;
pub use slots::{cut_off, CutOff, CutOffReason, HeldSlot};
pub use steps::{
    AsyncStep, Candidate, StepClaim, StepDescription, StepProposed, StepRenewed, StepReport,
    StepState, StepWithdrawn,
};

/// Quarantine code of a run whose stored artifact cannot be read.
pub const ARTIFACT_UNREADABLE: &str = "artifact.unreadable";
/// Refusal and quarantine code of an artifact with files on an engine without `files_dir`.
pub const FILES_DIR_MISSING: &str = "host.files-dir-missing";
/// Quarantine code of a run whose step files or work folder cannot be written.
pub const FILES_UNWRITABLE: &str = "host.files-unwritable";
/// The code of an `onIntervention` action this host has no runner for (spec/host.md §2,
/// The handshake); 0.1 called it `host.runner-missing`.
pub const CAPABILITY_MISSING: &str = "capability-missing";
/// How often the sweep looks for step files no unfinished run needs.
const FILES_SWEEP_EVERY: Duration = Duration::from_secs(30);

/// Engine settings. Defaults are those of the host specification.
#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub tenant: String,
    pub worker_id: String,
    pub lease_ms: u64,
    pub heartbeat_ms: u64,
    pub poll_ms: u64,
    pub shutdown_grace_ms: u64,
    pub max_concurrent_activities: usize,
    pub turns_per_run: u32,
    pub limits: Limits,
    /// Recorded as the base folder of every run this engine starts. Dispatch uses the
    /// run's recorded folder; this one serves only runs that have none.
    pub base_dir: PathBuf,
    /// The database's absolute path, given to every program a step starts as
    /// `RUNSPORE_DB`.
    pub db_path: Option<PathBuf>,
    pub run_ids: RunIds,
    /// SIGTERM to SIGKILL when a command's process group is stopped.
    pub stop_grace_ms: u64,
    /// The executable whose guard mode runs in front of every command; by default this
    /// process's own. Its `main` must call `guard::main_if_requested` first.
    pub guard: PathBuf,
    /// Where step files and work folders go. Required for a workflow artifact that
    /// declares files; without it, steps get neither.
    pub files_dir: Option<PathBuf>,
    /// Recorded as the parent of every run this engine starts: the run and node of
    /// the step it is started from, if any.
    pub parent: Option<RunParent>,
    /// Watches of held async attempts the engine runs at once, apart from
    /// `max_concurrent_activities`.
    pub max_watches: usize,
    /// Free bytes the disk of `files_dir` (else `base_dir`) must keep for a step to be
    /// claimed; 0 never pauses.
    pub disk_floor: u64,
    /// How that disk's free space is read.
    pub disk: Disk,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            tenant: DEFAULT_TENANT.to_string(),
            worker_id: format!("worker-{}", process_nonce()),
            lease_ms: 10_000,
            heartbeat_ms: 3_000,
            poll_ms: 200,
            shutdown_grace_ms: 10_000,
            max_concurrent_activities: 4,
            turns_per_run: 32,
            limits: Limits::default(),
            base_dir: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            db_path: None,
            run_ids: RunIds::random(),
            stop_grace_ms: DEFAULT_STOP_GRACE_MS,
            guard: guard::own_executable(),
            files_dir: None,
            parent: None,
            max_watches: 16,
            disk_floor: disk::DEFAULT_FLOOR,
            disk: Disk::system(),
        }
    }
}

type NextRunId = dyn Fn() -> Result<String, HostError> + Send + Sync;

/// Where the ID of each new run comes from. Run IDs are never derived from a start
/// key, so two stores never share a run ID or anything built from it.
#[derive(Clone)]
pub struct RunIds(Arc<NextRunId>);

impl RunIds {
    /// `run_<32 lowercase hex>`: 128 bits from the operating system's random source.
    pub fn random() -> Self {
        Self(Arc::new(|| {
            let mut bytes = [0u8; 16];
            getrandom::fill(&mut bytes).map_err(|e| {
                HostError::invalid("run.id-unavailable", format!("random source: {e}"))
            })?;
            Ok(bytes.iter().fold(String::from("run_"), |mut id, b| {
                id.push_str(&format!("{b:02x}"));
                id
            }))
        }))
    }

    /// Hands out `ids` in order, for tests. Once they run out, starting a new run
    /// fails with `run.ids-exhausted`.
    pub fn fixed<I>(ids: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<String>,
    {
        let ids = Mutex::new(ids.into_iter().map(Into::into).collect::<VecDeque<_>>());
        Self(Arc::new(move || {
            ids.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop_front()
                .ok_or_else(|| HostError::invalid("run.ids-exhausted", "no run IDs left"))
        }))
    }

    fn next(&self) -> Result<String, HostError> {
        (self.0)()
    }
}

impl fmt::Debug for RunIds {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RunIds")
    }
}

/// Unique per call: engines created in one process within one clock tick differ by
/// the counter.
fn process_nonce() -> String {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let n = CALLS.fetch_add(1, Ordering::Relaxed);
    format!("{:x}-{nanos:x}-{n:x}", std::process::id())
}

/// The process a default worker ID, `worker-<process nonce>`, was made in; `None` for a
/// worker ID set otherwise.
fn worker_pid(worker_id: &str) -> Option<i32> {
    let nonce = worker_id.strip_prefix("worker-")?;
    i32::from_str_radix(nonce.split('-').next()?, 16).ok()
}

/// The result of `start`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartOutcome {
    pub key: RunKey,
    /// False when the run already existed: the call was a client retry.
    pub created: bool,
}

/// What one `tick` did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TickReport {
    pub expired: usize,
    /// Commits whose receipt was `applied`.
    pub turns: usize,
    pub quarantined: usize,
    /// Decisions refused because another coordinator committed a different decision
    /// for the same event.
    pub diverged: usize,
    pub dispatched: usize,
    /// 0.3: the stops run for the held attempts that committed `activity.cancel`
    /// commands expired (spec/host.md §2, `tick`).
    pub stopped: Vec<Stopped>,
}

impl TickReport {
    pub fn did_work(&self) -> bool {
        self.expired + self.turns + self.quarantined + self.diverged + self.dispatched > 0
    }
}

/// What a claimed attempt runs, and where.
struct Runnable {
    action: Value,
    runner: Arc<dyn crate::ActivityRunner>,
    input: Value,
    /// The node's params, `None` when it has none.
    params: Option<Value>,
    visit: u32,
    base_dir: PathBuf,
    package: Arc<Package>,
    /// The result channel the run recorded for the action, `None` when it recorded none.
    result_channel: Option<String>,
    /// The run ID of the run's parent, `None` when it has none.
    parent_run: Option<String>,
}

/// What `dispatch` did with a due invocation.
enum Dispatched {
    Started,
    Quarantined,
    Not,
}

/// What a due invocation is given before it is claimed: its step files, its work
/// folder, and the artifact's lock, held shared until the try ends.
#[derive(Default)]
struct Delivery {
    files: Option<StepFiles>,
    work_dir: Option<PathBuf>,
    _lock: Option<Flock<File>>,
}

/// Why a due invocation is not claimed.
enum Undeliverable {
    /// The run was quarantined instead.
    Quarantined,
    /// Nothing to do now: the run or its invocation is gone.
    Skip,
}

/// Why a claimed attempt cannot start.
enum Unrunnable {
    /// The run or its package could not be read. Nothing is reported: the lease
    /// expires and the kernel decides, as after a crash.
    Abandon,
    /// The workflow cannot be run as stored: a non-retryable failure is reported.
    Fail(ActivityOutput),
}

struct Package {
    bytes: Vec<u8>,
    /// The workflow's `format`.
    format: String,
    /// The workflow's `name`.
    name: String,
    /// The names of the child workflows it carries in `workflows`.
    children: Vec<String>,
    actions: Map<String, Value>,
    nodes: Map<String, Value>,
    /// `limits.maxVisitsPerNode`: no activation has a higher visit.
    max_visits: u32,
    /// The workflow's `onIntervention`, if it has one.
    on_intervention: Option<Value>,
    /// A 0.2 or later workflow, where no signal takes the `exhausted` route
    /// (spec/kernel.md §7.4).
    reserves_exhausted: bool,
}

impl Package {
    /// Whether a cancel of a run of this workflow is a kernel event, `run.cancelled`
    /// (0.3), rather than the store's `cancel_run`.
    fn cancels_by_event(&self) -> bool {
        self.format == WORKFLOW_FORMAT_0_3
    }

    /// The outcomes an await-signal node `node_id` waiting for `signal` lets a signal
    /// route, as *consume* decides (spec/kernel.md §7.4); `None` when it is no such node.
    fn signal_routes(&self, node_id: &str, signal: &str) -> Option<Vec<String>> {
        let node = self.nodes.get(node_id)?;
        let waits = node.get("kind").and_then(Value::as_str) == Some("await-signal")
            && node.get("signal").and_then(Value::as_str) == Some(signal);
        let outcomes = node.get("outcomes")?.as_object().filter(|_| waits)?;
        let routed = outcomes
            .keys()
            .filter(|outcome| !(self.reserves_exhausted && *outcome == OUTCOME_EXHAUSTED))
            .cloned();
        Some(routed.collect())
    }

    /// The entry `name` of `workflows`, null when there is none.
    fn child(&self, name: &str) -> Value {
        serde_json::from_slice::<Value>(&self.bytes)
            .ok()
            .and_then(|mut root| Some(root.get_mut("workflows")?.get_mut(name)?.take()))
            .unwrap_or(Value::Null)
    }

    /// The outcomes the child `name` of `workflows` ends with; `["ok"]` when it
    /// declares none.
    fn child_outcomes(&self, name: &str) -> Vec<String> {
        held::outcomes(&self.child(name))
    }

    /// The output schemas of node `node_id`, by outcome: the ones it declares, and for
    /// a workflow step its child's for the outcomes it declares none for.
    fn schemas(&self, node_id: &str) -> Map<String, Value> {
        let node = self.nodes.get(node_id).unwrap_or(&Value::Null);
        let child = node["action"]
            .as_str()
            .and_then(|action| workflow_action(self.actions.get(action)?).flatten())
            .map(|name| self.child(name));
        let mut schemas = Map::new();
        for of in child.iter().chain([node]) {
            let declared = of["outputSchemas"].as_object();
            schemas.extend(
                declared
                    .into_iter()
                    .flatten()
                    .map(|(k, v)| (k.clone(), v.clone())),
            );
        }
        schemas
    }

    /// The schema an output of node `node_id` must fit for `outcome`, if any.
    fn schema(&self, node_id: &str, outcome: &str) -> Option<Value> {
        self.schemas(node_id).remove(outcome)
    }

    /// The schema the await-signal nodes waiting for `signal` declare for `outcome`.
    /// W13 makes them equal, so the first one found is the answer.
    fn signal_schema(&self, signal: &str, outcome: &str) -> Option<&Value> {
        self.nodes
            .values()
            .filter(|node| {
                node.get("kind").and_then(Value::as_str) == Some("await-signal")
                    && node.get("signal").and_then(Value::as_str) == Some(signal)
            })
            .find_map(|node| node.get("outputSchemas")?.get(outcome))
    }
}

/// A runner's output, with a success whose output does not fit its outcome's schema
/// turned into a non-retryable `output.invalid` failure (host §2, One attempt).
fn checked(output: ActivityOutput, schema: impl FnOnce(&str) -> Option<Value>) -> ActivityOutput {
    let ActivityOutput::Success { outcome, output } = output else {
        return output;
    };
    match schema(&outcome).map(|schema| runspore_schema::fit(&outcome, &schema, &output)) {
        Some(Err(misfit)) => ActivityOutput::Failure {
            error: ActivityOutput::error(
                runspore_schema::OUTPUT_INVALID,
                misfit.message(),
                misfit.details(),
            ),
            retryable: false,
        },
        _ => ActivityOutput::Success { outcome, output },
    }
}

struct Inner {
    store: Arc<dyn Store>,
    reducer: Arc<dyn Reducer>,
    activities: ActivityRegistry,
    config: EngineConfig,
    nonce: String,
    counter: AtomicU64,
    packages: Mutex<HashMap<String, Arc<Package>>>,
    /// Manifests of stored artifacts, by artifact digest.
    manifests: Mutex<HashMap<String, Arc<Manifest>>>,
    files: Option<FilesDir>,
    /// When the sweep last looked at the step files.
    files_swept: Mutex<Option<Instant>>,
    inflight: Mutex<HashSet<(RunKey, String)>>,
    /// Invocations of `external` actions, which dispatch leaves to actors.
    external: Mutex<HashSet<(RunKey, String)>>,
    /// The held async attempts this engine watches, by run and attempt ID, with what
    /// each watch tells.
    watching: Mutex<HashMap<(RunKey, String), held::Waits>>,
    /// When the sweep last looked after the held async attempts.
    async_swept: Mutex<Option<Instant>>,
    /// What this engine offers (spec/host.md §2, The handshake).
    capabilities: HostCapabilities,
    /// Invocations whose action this engine falls short of, which dispatch leaves for
    /// a host that has the capability.
    short: Mutex<HashSet<(RunKey, String)>>,
    /// The `priority` of each due invocation's action, by run and invocation ID.
    priorities: Mutex<HashMap<(RunKey, String), i64>>,
    tasks: Mutex<JoinSet<()>>,
    settled: Notify,
    /// Set by `shutdown`: no attempt is claimed from then on.
    closing: AtomicBool,
    /// Fires every in-flight attempt's stop signal.
    shutdown: watch::Sender<bool>,
    /// Told every change of every run this engine commits; set by `Engine::observe`.
    observer: OnceLock<Observer>,
    /// The start key of each run the observer was told about.
    start_keys: Mutex<HashMap<RunKey, String>>,
    /// Runs told that a step of theirs waits for disk space, until one is taken again.
    paused: Mutex<HashSet<RunKey>>,
}

/// What `Engine::observe` calls with each change of a run, in commit order.
pub type Observer = Arc<dyn Fn(&Progress) + Send + Sync>;

/// The engine. Cheap to clone; clones share in-flight attempts.
#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

const PAGE: u32 = 256;
const TRANSIENT_RETRIES: u32 = 100;
/// How long `shutdown` waits for aborted attempts to end: longer than a store write
/// takes, the SQLite store's 5-second wait for a locked file included.
const ABORT_WAIT: Duration = Duration::from_secs(10);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn mutation(operation: &str, request_id: String, body: Value) -> Result<Mutation, HostError> {
    Mutation::new(operation, request_id, &body)
        .map_err(|e| HostError::invalid(e.code(), e.to_string()))
}

fn evidence<T: serde::Serialize>(value: &T) -> Result<Evidence, HostError> {
    Evidence::encode(value).map_err(|e| HostError::invalid(e.code(), e.to_string()))
}

fn is(result: &StoreFailure, kind: StoreFailureKind, code: &str) -> bool {
    result.kind == kind && result.code == code
}

/// Sends the identical request again while the store answers `unavailable`, or
/// `unknown-commit` when `ambiguous` is set. Every request is idempotent by its ID.
async fn retry<T, F, Fut>(ambiguous: bool, mut call: F) -> StoreResult<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = StoreResult<T>>,
{
    let mut tries = 0;
    loop {
        match call().await {
            Err(f)
                if tries < TRANSIENT_RETRIES
                    && (f.kind == StoreFailureKind::Unavailable
                        || (ambiguous && f.kind == StoreFailureKind::UnknownCommit)) =>
            {
                tries += 1;
                tokio::time::sleep(Duration::from_millis(10 * u64::from(tries.min(20)))).await;
            }
            other => return other,
        }
    }
}

/// The changes the committed turn made, from the snapshot it started from to `after`.
/// None when a snapshot or the package does not decode.
fn turn_changes(package: &Package, turn: &Turn, after: &[u8]) -> Vec<Change> {
    let workflow: Option<Workflow> = canonical::decode(&package.bytes).ok();
    let before: Option<Option<RunState>> = match &turn.snapshot {
        Some(bytes) => RunState::decode(bytes).ok().map(Some),
        None => Some(None),
    };
    let after: Option<RunState> = RunState::decode(after).ok();
    let (Some(workflow), Some(before), Some(after)) = (workflow, before, after) else {
        return Vec::new();
    };
    let event = &turn.next_event;
    progress::changes(&workflow, before.as_ref(), &after, &event.kind, &event.body)
}

/// Reads the `status` wire string of a canonical `model::State` snapshot.
fn snapshot_status(snapshot: &[u8]) -> Option<&'static str> {
    let state: Value = serde_json::from_slice(snapshot).ok()?;
    let status: RunStatus = serde_json::from_value(state.get("status")?.clone()).ok()?;
    Some(status.as_str())
}

/// The node a run waits at for `signal`, with the outcomes a signal may route there:
/// `None` unless a position of its committed state waits there, whatever the run's
/// status (0.3: another branch may be running), and no event is pending, so the next
/// signal is taken by that node.
fn waiter(view: &RunView, package: &Package, signal: &str) -> Option<(String, Vec<String>)> {
    if view.pending() {
        return None;
    }
    let state = view.state()?;
    if state.status.is_terminal() {
        return None;
    }
    state
        .positions
        .iter()
        .filter(|position| position.invocation.is_none())
        .find_map(|position| {
            let outcomes = package.signal_routes(&position.node_id, signal)?;
            Some((position.node_id.clone(), outcomes))
        })
}

/// The visit `v` of the claimed node, at most `max_visits`, whose activation
/// `<node>/<v>` derives the claimed invocation ID.
fn invocation_visit(key: &RunKey, claim: &Claim, max_visits: u32) -> Option<u32> {
    visit_of(
        key,
        &claim.node_id,
        &claim.attempt.invocation_id,
        max_visits,
    )
}

/// The visit `v` of `node_id`, at most `max_visits`, whose activation `<node>/<v>`
/// derives `invocation_id`.
fn visit_of(key: &RunKey, node_id: &str, invocation_id: &str, max_visits: u32) -> Option<u32> {
    (1..=max_visits).find(|visit| {
        let activation = ids::activation(node_id, *visit);
        ids::invocation(&key.tenant, &key.run, &activation) == invocation_id
    })
}

/// The `ActivityResult` of an attempt's output (spec/host.md §2, One attempt); `None`
/// for a holder handle, which is no result.
fn activity_result(
    output: ActivityOutput,
    attempt: &AttemptRef,
    number: u32,
) -> Option<ActivityResult> {
    let (status, outcome, output, error, retryable) = match output {
        ActivityOutput::Success { outcome, output } => {
            (AttemptStatus::Success, Some(outcome), output, None, true)
        }
        ActivityOutput::Failure { error, retryable } => (
            AttemptStatus::Failure,
            None,
            Value::Null,
            Some(error),
            retryable,
        ),
        ActivityOutput::Unknown { error } => {
            (AttemptStatus::Unknown, None, Value::Null, Some(error), true)
        }
        ActivityOutput::Held { .. } => return None,
    };
    Some(ActivityResult {
        invocation_id: attempt.invocation_id.clone(),
        attempt_id: attempt.attempt_id.clone(),
        attempt: number,
        status,
        outcome,
        output,
        error,
        retryable,
    })
}

/// Whether the run has no event left to apply, or has ended or is quarantined and
/// applies none.
fn applied(view: &RunView) -> bool {
    view.ended() || view.quarantine.is_some() || !view.pending()
}

fn identity(reducer: &dyn Reducer, package_digest: &str) -> Identity {
    let descriptor = reducer.describe();
    Identity {
        package_digest: package_digest.to_string(),
        kernel_digest: reducer.kernel_digest(),
        semantics_version: descriptor.semantics_version,
        codec_version: descriptor.codec_version,
    }
}

/// What replaying a run's events needs: its package, as bytes and decoded, and the
/// identity its transitions ran under.
struct Replay {
    graph: Vec<u8>,
    workflow: Workflow,
    identity: Identity,
}

fn undecodable(e: canonical::CanonError) -> HostError {
    HostError::invalid(e.code(), e.to_string())
}

/// The identity of a turn on `snapshot`: the semantics the run recorded, so a newer
/// kernel whose default moved on still continues it (spec/host.md §2). A run's first
/// turn, with no snapshot, takes the kernel's default.
fn turn_identity(reducer: &dyn Reducer, package_digest: &str, snapshot: Option<&[u8]>) -> Identity {
    let recorded = snapshot
        .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
        .and_then(|state| state.get("semantics")?.as_str().map(str::to_string));
    let identity = identity(reducer, package_digest);
    match recorded {
        Some(semantics_version) => Identity {
            semantics_version,
            ..identity
        },
        None => identity,
    }
}

/// Checks a workflow without a store: canonicalizes it, validates every action with
/// the runner its `kind` names, and runs a dry `run.started` transition with a null
/// input. Returns the canonical package bytes. `start` performs the same checks.
pub fn validate_workflow(
    reducer: &dyn Reducer,
    activities: &ActivityRegistry,
    limits: Limits,
    workflow_json: &[u8],
) -> Result<Vec<u8>, HostError> {
    let started = evidence(&RunStarted {
        tenant: DEFAULT_TENANT.to_string(),
        run_id: "validate".to_string(),
        input: Value::Null,
    })?;
    Ok(check_workflow(reducer, activities, limits, workflow_json, &started)?.package)
}

/// The checks `start_artifact` makes of a loaded artifact, without a store: those of
/// `validate_workflow` on its package, and each step runner it holds loaded as a
/// component of world `runner` (spec/host.md §3, `component`).
pub fn validate_artifact(
    reducer: &dyn Reducer,
    activities: &ActivityRegistry,
    limits: Limits,
    artifact: &Artifact,
) -> Result<Vec<u8>, HostError> {
    let package = validate_workflow(reducer, activities, limits, &artifact.package)?;
    component::check_runners(&artifact.package, Some(artifact))?;
    // A child's runners are checked when its run starts; here, before there is one.
    let workflow = canonical::parse(&artifact.package).unwrap_or_default();
    let children = workflow.get("workflows").and_then(Value::as_object);
    for (name, child) in children.into_iter().flatten() {
        let child =
            canonical::to_vec(child).map_err(|e| HostError::invalid(e.code(), e.to_string()))?;
        let sealed = Some((&artifact.manifest, &artifact.bytes[..]));
        component::check_runners_in(&child, sealed, &format!("workflows/{name}/"))?;
    }
    Ok(package)
}

/// A workflow that passed the checks of `validate_workflow`.
struct Checked {
    /// The canonical package bytes.
    package: Vec<u8>,
    /// The package as JSON, for the checks `start` adds.
    workflow: Value,
    /// The result channel picked for each async action, by action ID.
    result_channels: BTreeMap<String, String>,
}

/// The checks of `validate_workflow`, with the dry transition fed `started`.
fn check_workflow(
    reducer: &dyn Reducer,
    activities: &ActivityRegistry,
    limits: Limits,
    workflow_json: &[u8],
    started: &Evidence,
) -> Result<Checked, HostError> {
    let workflow =
        canonical::parse(workflow_json).map_err(|e| HostError::invalid(e.code(), e.to_string()))?;
    let package =
        canonical::to_vec(&workflow).map_err(|e| HostError::invalid(e.code(), e.to_string()))?;
    let offered = activities.capabilities();
    let mut result_channels = BTreeMap::new();
    // The root's actions, then each child's: the closure is checked before any effect.
    let children = workflow.get("workflows").and_then(Value::as_object);
    let actions = std::iter::once((None, &workflow)).chain(
        children
            .into_iter()
            .flatten()
            .map(|(name, child)| (Some(name.as_str()), child)),
    );
    let actions = actions.flat_map(|(child, w)| {
        let actions = w.get("actions").and_then(Value::as_object);
        actions
            .into_iter()
            .flatten()
            .map(move |(id, action)| (child, id, action))
    });
    for (child, action_id, action) in actions {
        let action_id = &match child {
            Some(child) => format!("{child}/{action_id}"),
            None => action_id.clone(),
        };
        let kind = action.get("kind").and_then(Value::as_str).ok_or_else(|| {
            HostError::invalid("action.kind-missing", format!("action `{action_id}`"))
        })?;
        // The kernel derives a workflow action's contract from its child (kernel.md
        // W17); the engine runs it as a child run, with no runner (§2, Child runs).
        if kind == KIND_WORKFLOW {
            continue;
        }
        // First what the host offers, so a component program or a channel it lacks is
        // named as such rather than as a malformed field.
        if let Some(shortfall) = offered.shortfalls(action).into_iter().next() {
            return Err(refused(action_id, &shortfall));
        }
        if kind == external::KIND {
            external::parse(action).map_err(|e| {
                HostError::invalid("action.invalid", format!("action `{action_id}`: {e}"))
            })?;
        }
        // Before its runner's `validate`, so a grant of another kind has its own code.
        if kind == component::KIND && activities.get(kind).is_some() {
            component::parse(action_id, action)?;
            external::async_of(action).map_err(|e| {
                HostError::invalid("action.invalid", format!("action `{action_id}`: {e}"))
            })?;
        }
        if let (true, Some(channel), None) =
            (capabilities::is_async(action), offered.pick(action), child)
        {
            result_channels.insert(action_id.clone(), channel);
        }
        // An external action has no runner: an actor outside the worker does it.
        if let Some(runner) = activities.get(kind).filter(|_| kind != external::KIND) {
            runner
                .validate(action_id, action)
                .map_err(|e| HostError::invalid("action.invalid", e))?;
        }
    }
    reducer.transition(&TransitionRequest {
        identity: identity(reducer, &digest::package(&package)),
        graph: package.clone(),
        snapshot: None,
        input_event: Envelope {
            event_id: ids::EVENT_STARTED.to_string(),
            sequence: 1,
            accepted_at_ms: 0,
            kind: event_kind::RUN_STARTED.to_string(),
            payload: started.body.clone(),
        },
        frozen_limits: limits,
    })?;
    check_schemas(&workflow, 0)?;
    for (name, child) in children.into_iter().flatten() {
        check_schemas(child, runspore_schema::ENTRY_DEPTH)
            .map_err(|e| HostError::invalid(e.code(), format!("workflows.{name}: {e}")))?;
    }
    intervention::check(&workflow)?;
    Ok(Checked {
        package,
        workflow,
        result_channels,
    })
}

/// The refusal of an action the host falls short of: its code, the action, and what to
/// configure.
fn refused(action_id: &str, shortfall: &Shortfall) -> HostError {
    HostError::invalid(
        shortfall.code(),
        format!("action `{action_id}`: {shortfall}"),
    )
}

/// Every schema in a node's `outputSchemas` and in the workflow's against the subset
/// (spec/schema.md §1), and the package's `inputSchema` against the subset and for
/// its object root (§4).
/// The kernel has already checked the fields' shapes (W13; an object). `depth` is how
/// much deeper `workflow` sits in the package: an entry of its `workflows` is deeper.
fn check_schemas(workflow: &Value, depth: usize) -> Result<(), HostError> {
    if let Some(schema) = workflow.get("inputSchema") {
        runspore_schema::check_input_at(schema, runspore_schema::INPUT_LEVEL + depth).map_err(
            |e| HostError::invalid(runspore_schema::INVALID_SCHEMA, format!("inputSchema: {e}")),
        )?;
    }
    let endings = workflow.get("outputSchemas").and_then(Value::as_object);
    for (outcome, schema) in endings.into_iter().flatten() {
        runspore_schema::check(schema, runspore_schema::ENDING_LEVEL + depth).map_err(|e| {
            HostError::invalid(
                runspore_schema::INVALID_SCHEMA,
                format!("outputSchemas.{outcome}: {e}"),
            )
        })?;
    }
    let nodes = workflow.get("nodes").and_then(Value::as_object);
    for (id, node) in nodes.into_iter().flatten() {
        let schemas = node.get("outputSchemas").and_then(Value::as_object);
        for (outcome, schema) in schemas.into_iter().flatten() {
            runspore_schema::check(schema, runspore_schema::ROOT_LEVEL + depth).map_err(|e| {
                HostError::invalid(
                    runspore_schema::INVALID_SCHEMA,
                    format!("nodes.{id}.outputSchemas.{outcome}: {e}"),
                )
            })?;
        }
    }
    Ok(())
}

impl Engine {
    pub fn new(
        store: Arc<dyn Store>,
        reducer: Arc<dyn Reducer>,
        activities: ActivityRegistry,
        config: EngineConfig,
    ) -> Self {
        let (shutdown, _) = watch::channel(false);
        let capabilities = activities.capabilities();
        Self {
            inner: Arc::new(Inner {
                store,
                reducer,
                activities,
                files: config.files_dir.as_deref().map(FilesDir::new),
                config,
                nonce: process_nonce(),
                counter: AtomicU64::new(0),
                packages: Mutex::new(HashMap::new()),
                manifests: Mutex::new(HashMap::new()),
                files_swept: Mutex::new(None),
                inflight: Mutex::new(HashSet::new()),
                external: Mutex::new(HashSet::new()),
                watching: Mutex::new(HashMap::new()),
                async_swept: Mutex::new(None),
                capabilities,
                short: Mutex::new(HashSet::new()),
                priorities: Mutex::new(HashMap::new()),
                tasks: Mutex::new(JoinSet::new()),
                settled: Notify::new(),
                closing: AtomicBool::new(false),
                shutdown,
                observer: OnceLock::new(),
                start_keys: Mutex::new(HashMap::new()),
                paused: Mutex::new(HashSet::new()),
            }),
        }
    }

    pub fn config(&self) -> &EngineConfig {
        &self.inner.config
    }

    /// What this engine offers: the action kinds it runs, those it runs async, and its
    /// result channels (spec/host.md §2, The handshake).
    pub fn capabilities(&self) -> &HostCapabilities {
        &self.inner.capabilities
    }

    /// Calls `observer` with every change of every run this engine commits from now on
    /// (spec/host.md §2, Progress). One observer per engine: a second call is ignored.
    pub fn observe(&self, observer: Observer) {
        let _ = self.inner.observer.set(observer);
    }

    fn key(&self, run: &str) -> RunKey {
        RunKey::new(&self.inner.config.tenant, run)
    }

    /// Validates and starts a workflow. Retrying with the same `start_key` is a
    /// duplicate; the key names a run only within this store.
    pub async fn start(
        &self,
        workflow_json: &[u8],
        input: Value,
        start_key: &str,
    ) -> Result<StartOutcome, HostError> {
        component::check_runners(workflow_json, None)?;
        self.start_from(workflow_json, None, input, start_key).await
    }

    /// `start` with the package of a loaded workflow artifact. The store keeps the
    /// artifact and the run records its digest; a run found by its start key keeps
    /// the artifact it was first started from.
    pub async fn start_artifact(
        &self,
        artifact: &Artifact,
        input: Value,
        start_key: &str,
    ) -> Result<StartOutcome, HostError> {
        if self.inner.files.is_none() && files::declares_files(&artifact.manifest) {
            return Err(HostError::invalid(
                FILES_DIR_MISSING,
                "the workflow declares instructions or assets, and the engine has no files_dir",
            ));
        }
        component::check_runners(&artifact.package, Some(artifact))?;
        let stored = StoredArtifact {
            digest: artifact.digest.clone(),
            bytes: artifact.bytes.clone(),
        };
        self.start_from(&artifact.package, Some(stored), input, start_key)
            .await
    }

    async fn start_from(
        &self,
        workflow_json: &[u8],
        artifact: Option<StoredArtifact>,
        input: Value,
        start_key: &str,
    ) -> Result<StartOutcome, HostError> {
        match self
            .try_start(workflow_json, artifact.clone(), &input, start_key)
            .await
        {
            // Another start with this key created its run after our lookup; the next
            // lookup finds it.
            Err(HostError::Store(f)) if f.code == "run.start-key-mismatch" => {
                self.try_start(workflow_json, artifact, &input, start_key)
                    .await
            }
            other => other,
        }
    }

    async fn try_start(
        &self,
        workflow_json: &[u8],
        artifact: Option<StoredArtifact>,
        input: &Value,
        start_key: &str,
    ) -> Result<StartOutcome, HostError> {
        let inner = &self.inner;
        let tenant = &inner.config.tenant;
        let found = retry(false, || inner.store.find_run(tenant, start_key)).await?;
        let key = match found {
            Some(key) => key,
            None => self.key(&inner.config.run_ids.next()?),
        };
        let started = evidence(&RunStarted {
            tenant: tenant.clone(),
            run_id: key.run.clone(),
            input: input.clone(),
        })?;
        let Checked {
            package,
            workflow,
            result_channels,
        } = check_workflow(
            &*inner.reducer,
            &inner.activities,
            inner.config.limits,
            workflow_json,
            &started,
        )?;
        // The input against the workflow's inputSchema, before anything is created
        // (spec/host.md §2, spec/schema.md §4).
        if let Some(schema) = workflow.get("inputSchema") {
            runspore_schema::fit_input(schema, input).map_err(HostError::InputInvalid)?;
        }
        let package_digest = digest::package(&package);
        let request = CreateRun {
            mutation: mutation(
                "create_run",
                format!("start/{start_key}"),
                json!([key, start_key, package_digest, started.digest]),
            )?,
            key: key.clone(),
            start_key: start_key.to_string(),
            package_digest,
            package,
            started,
            base_dir: Some(inner.config.base_dir.to_string_lossy().into_owned()),
            artifact,
            parent: inner.config.parent.clone(),
            result_channels,
        };
        let receipt = retry(true, || inner.store.create_run(request.clone())).await?;
        Ok(StartOutcome {
            key: receipt.value.key,
            created: receipt.disposition == Disposition::Applied,
        })
    }

    /// Delivers a signal. Retrying with the same `message_id` is a duplicate.
    pub async fn signal(
        &self,
        key: &RunKey,
        message_id: &str,
        name: &str,
        outcome: Option<String>,
        data: Value,
    ) -> Result<Receipt<EventAccepted>, HostError> {
        if let Some(view) = self.get_run(key).await? {
            let package = self.inner.package(&view.package_digest).await?;
            let routed = outcome.as_deref().unwrap_or(OUTCOME_RECEIVED);
            if let Some((node_id, outcomes)) = waiter(&view, &package, name) {
                if !outcomes.iter().any(|o| o == routed) {
                    return Err(HostError::OutcomeUnrouted(Unrouted {
                        node_id,
                        signal: name.to_string(),
                        outcome: routed.to_string(),
                        outcomes,
                    }));
                }
            }
            if let Some(schema) = package.signal_schema(name, routed) {
                runspore_schema::fit(routed, schema, &data).map_err(HostError::OutputInvalid)?;
            }
        }
        let body = evidence(&SignalReceived {
            name: name.to_string(),
            outcome,
            data,
        })?;
        let event_id = ids::event_for_signal(message_id);
        let request_id = format!("signal/{message_id}");
        self.inner
            .append(key, request_id, event_id, event_kind::SIGNAL_RECEIVED, body)
            .await
    }

    /// Resolves an invocation in `needs-intervention`. Retrying with the same
    /// `request_id` is a duplicate.
    pub async fn resolve(
        &self,
        key: &RunKey,
        request_id: &str,
        invocation_id: &str,
        resolution: Resolution,
    ) -> Result<Receipt<EventAccepted>, HostError> {
        if let Resolution::Complete { outcome, output } = &resolution {
            self.check_completion(key, invocation_id, outcome, output)
                .await?;
        }
        let body = evidence(&InvocationResolved {
            invocation_id: invocation_id.to_string(),
            resolution,
        })?;
        let event_id = ids::event_for_resolution(request_id);
        let request_id = format!("resolve/{request_id}");
        self.inner
            .append(
                key,
                request_id,
                event_id,
                event_kind::INVOCATION_RESOLVED,
                body,
            )
            .await
    }

    /// The package of a run, or `None` when there is no such run (the append that
    /// follows reports that).
    async fn run_package(&self, key: &RunKey) -> Result<Option<Arc<Package>>, HostError> {
        match self.get_run(key).await? {
            Some(view) => Ok(Some(self.inner.package(&view.package_digest).await?)),
            None => Ok(None),
        }
    }

    /// Checks a `complete` resolution's output against the schema the invocation's
    /// node declares for its outcome. An unknown invocation is left to the kernel.
    async fn check_completion(
        &self,
        key: &RunKey,
        invocation_id: &str,
        outcome: &str,
        output: &Value,
    ) -> Result<(), HostError> {
        let Some(package) = self.run_package(key).await? else {
            return Ok(());
        };
        let invocations = self.list_invocations(key).await?;
        let node = invocations
            .iter()
            .find(|i| i.invocation_id == invocation_id)
            .map(|i| i.node_id.as_str());
        match node.and_then(|node| package.schema(node, outcome)) {
            Some(schema) => {
                runspore_schema::fit(outcome, &schema, output).map_err(HostError::OutputInvalid)
            }
            None => Ok(()),
        }
    }

    /// Lifts a quarantine. The request ID names the quarantine being lifted, so a
    /// retry is a duplicate and a later quarantine needs a new release.
    pub async fn release(&self, key: &RunKey) -> Result<Receipt<QuarantineChanged>, HostError> {
        let view = self.get_run(key).await?.ok_or_else(|| {
            HostError::Store(StoreFailure::new(
                StoreFailureKind::NotFound,
                "run.not-found",
                format!("run {} does not exist", key.run),
            ))
        })?;
        let at = view
            .quarantine
            .map(|q| q.at_ms.to_string())
            .unwrap_or_default();
        let request = ReleaseRun {
            mutation: mutation(
                "release_run",
                format!("release/{}/{at}", view.revision),
                json!([key]),
            )?,
            key: key.clone(),
        };
        Ok(retry(true, || self.inner.store.release_run(request.clone())).await?)
    }

    pub async fn get_run(&self, key: &RunKey) -> Result<Option<RunView>, HostError> {
        Ok(self.inner.store.get_run(key).await?)
    }

    /// The run `start_key` names in this store, if any.
    pub async fn find_run(&self, start_key: &str) -> Result<Option<RunKey>, HostError> {
        let tenant = &self.inner.config.tenant;
        Ok(self.inner.store.find_run(tenant, start_key).await?)
    }

    /// The canonical package bytes stored under `digest`.
    pub async fn get_package(&self, digest: &str) -> Result<Option<Vec<u8>>, HostError> {
        Ok(self.inner.store.get_package(digest).await?)
    }

    /// The run's workflow package, decoded; `None` when it is not stored.
    pub async fn workflow(&self, view: &RunView) -> Result<Option<Workflow>, HostError> {
        let bytes = self.get_package(&view.package_digest).await?;
        Ok(bytes.and_then(|bytes| serde_json::from_slice(&bytes).ok()))
    }

    /// Every run of this engine's tenant, in the store's order.
    pub async fn runs(&self) -> Result<Vec<RunView>, HostError> {
        let mut runs = Vec::new();
        let mut cursor = None;
        loop {
            let page = self.list_runs(cursor, PAGE).await?;
            runs.extend(page.items);
            cursor = page.next;
            if cursor.is_none() {
                return Ok(runs);
            }
        }
    }

    /// The input the run was started with, from its first event; `None` when it has
    /// none.
    pub async fn start_input(&self, key: &RunKey) -> Result<Option<Value>, HostError> {
        let started = self.list_events(key, 0, 1).await?;
        Ok(started
            .items
            .first()
            .and_then(|r| serde_json::from_slice::<Value>(&r.event.body).ok())
            .map(|body| body["input"].clone()))
    }

    /// The latest applied result of each invocation of the run that waits for a person
    /// (0.3: one per such position), by invocation ID: the error of an attempt whose
    /// outcome is unknown. Empty for a run that waits for nobody.
    pub async fn last_results(
        &self,
        view: &RunView,
    ) -> Result<HashMap<String, ActivityResult>, HostError> {
        let parked: HashSet<String> = view
            .state()
            .map(|s| {
                s.parked()
                    .filter_map(|p| p.invocation.as_ref().map(|i| i.invocation_id.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let mut last = HashMap::new();
        if parked.is_empty() {
            return Ok(last);
        }
        let mut after = 0;
        loop {
            let page = self.list_events(&view.key, after, PAGE).await?;
            let Some(end) = page.items.last() else {
                return Ok(last);
            };
            after = end.event.sequence;
            for record in &page.items {
                let event = &record.event;
                if event.kind != event_kind::ACTIVITY_RESULT || record.consumed_revision.is_none() {
                    continue;
                }
                let result = serde_json::from_slice::<ActivityResult>(&event.body).ok();
                if let Some(result) = result.filter(|r| parked.contains(&r.invocation_id)) {
                    last.insert(result.invocation_id.clone(), result);
                }
            }
        }
    }

    /// The workflow artifact bytes stored under `digest`.
    pub async fn get_artifact(&self, digest: &str) -> Result<Option<Vec<u8>>, HostError> {
        Ok(self.inner.store.get_artifact(digest).await?)
    }

    pub async fn list_runs(
        &self,
        cursor: Option<String>,
        limit: u32,
    ) -> Result<Page<RunView>, HostError> {
        let tenant = &self.inner.config.tenant;
        Ok(self.inner.store.list_runs(tenant, cursor, limit).await?)
    }

    pub async fn list_events(
        &self,
        key: &RunKey,
        after_sequence: u64,
        limit: u32,
    ) -> Result<Page<EventRecord>, HostError> {
        Ok(self
            .inner
            .store
            .list_events(key, after_sequence, limit)
            .await?)
    }

    pub async fn list_invocations(&self, key: &RunKey) -> Result<Vec<InvocationView>, HostError> {
        Ok(self.inner.store.list_invocations(key).await?)
    }

    /// The arrow into the run's position and, once it is `completed` or `failed`, the
    /// node it ended at. Replays the run's consumed events through the reducer, so it
    /// costs one transition per event; the kernel's state holds no arrow.
    pub async fn arrival(&self, view: &RunView) -> Result<Arrival, HostError> {
        let Some(replay) = self.replay_of(view).await? else {
            return Ok(Arrival::default());
        };
        let mut trail = Trail::new(&replay.workflow);
        self.replay(view, &replay, |_, state| trail.push(state))
            .await?;
        Ok(trail.finish())
    }

    /// What each of the run's consumed events was about, by sequence (`spec/cli.md`,
    /// `events`). Replays them through the reducer as [`Engine::arrival`] does; an
    /// event not consumed yet has no entry.
    pub async fn history(&self, view: &RunView) -> Result<HashMap<u64, Happened>, HostError> {
        let mut seen = HashMap::new();
        let Some(replay) = self.replay_of(view).await? else {
            return Ok(seen);
        };
        let mut before: Option<RunState> = None;
        let mut nodes = HashMap::new();
        self.replay(view, &replay, |event, after| {
            let happened = progress::happened(
                &replay.workflow,
                before.as_ref(),
                &after,
                &event.kind,
                &event.payload,
                &nodes,
            );
            seen.insert(event.sequence, happened);
            for i in after.invocations() {
                nodes.insert(i.invocation_id.clone(), i.node_id.clone());
            }
            before = Some(after);
        })
        .await?;
        Ok(seen)
    }

    /// The run's package and the identity its transitions ran under; `None` before
    /// its first transition.
    async fn replay_of(&self, view: &RunView) -> Result<Option<Replay>, HostError> {
        let Some(current) = view.snapshot.as_deref() else {
            return Ok(None);
        };
        let state = RunState::decode(current).map_err(|e| {
            HostError::invalid("host.snapshot-invalid", format!("the run's snapshot: {e}"))
        })?;
        let package = self.inner.package(&view.package_digest).await?;
        let workflow: Workflow = canonical::decode(&package.bytes).map_err(undecodable)?;
        let identity = Identity {
            semantics_version: state.semantics,
            ..identity(&*self.inner.reducer, &view.package_digest)
        };
        Ok(Some(Replay {
            graph: package.bytes.clone(),
            workflow,
            identity,
        }))
    }

    /// Replays the run's consumed events through the reducer, oldest first, handing
    /// `each` every event with the state its transition produced.
    async fn replay(
        &self,
        view: &RunView,
        replay: &Replay,
        mut each: impl FnMut(&Envelope, RunState),
    ) -> Result<(), HostError> {
        // Every replayed decision was committed once, so no budget can refuse it.
        let limits = Limits {
            microsteps: u32::MAX,
            expression_operations: u32::MAX,
            max_state_bytes: u32::MAX,
            max_command_count: u32::MAX,
        };
        let mut snapshot = None;
        let mut after = 0;
        while after < view.applied_sequence {
            let page = self.list_events(&view.key, after, 100).await?;
            if page.items.is_empty() {
                break;
            }
            for record in page.items {
                let event = record.event;
                after = event.sequence;
                if after > view.applied_sequence {
                    break;
                }
                let request = TransitionRequest {
                    identity: replay.identity.clone(),
                    graph: replay.graph.clone(),
                    snapshot: snapshot.take(),
                    input_event: Envelope {
                        event_id: event.id,
                        sequence: event.sequence,
                        accepted_at_ms: event.accepted_at_ms,
                        kind: event.kind,
                        payload: event.body,
                    },
                    frozen_limits: limits,
                };
                let decision = self.inner.reducer.transition(&request)?;
                let after = RunState::decode(&decision.snapshot).map_err(|e| {
                    HostError::invalid("host.snapshot-invalid", format!("a replayed snapshot: {e}"))
                })?;
                each(&request.input_event, after);
                snapshot = Some(decision.snapshot);
            }
        }
        Ok(())
    }

    /// Number of attempts this engine is running.
    pub fn in_flight(&self) -> usize {
        lock(&self.inner.inflight).len()
    }

    /// One bounded pass: sweep expired leases, coordinate ready runs, dispatch due
    /// invocations. Never waits for an activity.
    pub async fn tick(&self) -> Result<TickReport, HostError> {
        self.tick_for(None, None).await
    }

    /// `tick`, coordinating only the runs of `turns` and dispatching only those of
    /// `claims` when given: the sweep still covers every run, but no other run takes a
    /// turn or has an attempt claimed.
    async fn tick_for(
        &self,
        turns: Option<&[RunKey]>,
        claims: Option<&[RunKey]>,
    ) -> Result<TickReport, HostError> {
        let inner = &self.inner;
        let mut report = TickReport::default();
        inner.reap();
        for item in inner.scan_due().await? {
            if let DueItem::Lease { attempt, process } = item {
                if inner.expire(attempt, process.as_ref()).await? {
                    report.expired += 1;
                }
            }
        }
        inner.sweep_files().await;
        Inner::sweep_async(inner).await;
        let mut cursor = None;
        loop {
            let page = retry(false, || inner.store.scan_ready(cursor.clone(), PAGE)).await?;
            for key in &page.items {
                if turns.is_none_or(|turns| turns.contains(key)) {
                    inner.coordinate(key, &mut report).await?;
                }
            }
            cursor = page.next;
            if cursor.is_none() {
                break;
            }
        }
        if inner.closing.load(Ordering::SeqCst) {
            return Ok(report);
        }
        let full = || lock(&inner.inflight).len() >= inner.config.max_concurrent_activities;
        if full() {
            return Ok(report);
        }
        let mut due = inner.scan_due().await?;
        if let Some(claims) = claims {
            due.retain(|item| matches!(item, DueItem::Outbox { key, .. } if claims.contains(key)));
        }
        for (key, invocation_id) in inner.queue(due).await {
            if full() {
                break;
            }
            match Inner::dispatch(inner, key, invocation_id).await? {
                Dispatched::Started => report.dispatched += 1,
                Dispatched::Quarantined => report.quarantined += 1,
                Dispatched::Not => {}
            }
        }
        Ok(report)
    }

    /// Ticks until `shutdown` resolves, sleeping `poll_ms` after a tick that did
    /// nothing, then calls `Engine::shutdown`.
    pub async fn serve(&self, shutdown: impl Future<Output = ()>) -> Result<(), HostError> {
        let inner = &self.inner;
        tokio::pin!(shutdown);
        loop {
            let idle = match self.tick().await {
                Ok(report) => !report.did_work(),
                Err(HostError::Store(f)) if f.kind == StoreFailureKind::Unavailable => true,
                Err(e) => return Err(e),
            };
            let pause = if idle { inner.config.poll_ms } else { 0 };
            tokio::select! {
                biased;
                () = &mut shutdown => break,
                () = tokio::time::sleep(Duration::from_millis(pause)) => {}
                () = inner.settled.notified(), if idle => {}
            }
        }
        self.shutdown().await;
        Ok(())
    }

    /// Stops the engine for good: from now on no attempt is claimed, by this call or
    /// any later `tick`. Waits up to `shutdown_grace_ms` for in-flight attempts, signals
    /// the rest to stop and waits again, up to `shutdown_grace_ms` or, when that is
    /// longer, `stop_grace_ms` plus 1 s, the time a stopped command has to end; an attempt
    /// whose runner returns is finished with what it reported. Attempts still running
    /// are aborted and left to lease expiry, except that a store write under way is
    /// waited for, up to 10 seconds. A last tick then sweeps and coordinates, so the
    /// results just recorded are applied; its errors are ignored. Repeating the call is
    /// harmless.
    pub async fn shutdown(&self) {
        let inner = &self.inner;
        inner.closing.store(true, Ordering::SeqCst);
        let grace = Duration::from_millis(inner.config.shutdown_grace_ms);
        inner.drain(grace).await;
        inner.shutdown.send_replace(true);
        // A stopped command has `stop_grace_ms` to end and may then need a SIGKILL: giving
        // up on it sooner would leave its result unrecorded.
        let stop = Duration::from_millis(inner.config.stop_grace_ms) + AFTER_KILL;
        inner.drain(grace.max(stop)).await;
        let mut tasks = std::mem::take(&mut *lock(&inner.tasks));
        tasks.abort_all();
        // An abort does not interrupt a store write under way: wait for it, so the last
        // tick sees what it recorded. Not for ever: nor does it interrupt a function that
        // blocks its thread.
        let ended = async { while tasks.join_next().await.is_some() {} };
        let _ = tokio::time::timeout(ABORT_WAIT, ended).await;
        drop(tasks);
        lock(&inner.inflight).clear();
        let _ = self.tick().await;
    }

    /// Ticks the run and the runs below it (the runs it started, and theirs) until each
    /// is terminal, `waiting`, `needs-intervention` or quarantined, or waits at an async
    /// step this engine does not watch (or whose watch says that its holder waits for a
    /// person), with no pending event and nothing of them in flight; or until the run
    /// itself has ended, nothing of them is in flight and none has an event left to
    /// apply. It works only these runs, so
    /// returning leaves no other run's attempt claimed and cut off when the parent exits.
    pub async fn run_until_parked(&self, key: &RunKey) -> Result<RunView, HostError> {
        self.until(key, false).await
    }

    /// Ticks as `run_until_parked`, but goes on past a held async step whose holder has
    /// not said it waits: returns only when the run has ended, or when each run of
    /// its tree has ended, waits for a signal, needs intervention or is quarantined, or
    /// is at an async step that needs something from outside (spec/host.md §2, `follow`).
    pub async fn follow(&self, key: &RunKey) -> Result<RunView, HostError> {
        self.until(key, true).await
    }

    async fn until(&self, key: &RunKey, follow: bool) -> Result<RunView, HostError> {
        let inner = &self.inner;
        let mut tree = self.tree(key).await?;
        loop {
            // Once the run has ended, nothing below it is taken up anew, but the runs
            // below still take turns, so a step of theirs that finishes is applied.
            let turns: Vec<RunKey> = tree.iter().map(|view| view.key.clone()).collect();
            let claims = match tree[0].ended() {
                true => &turns[..1],
                false => &turns[..],
            };
            let report = self.tick_for(Some(&turns), Some(claims)).await?;
            tree = self.tree(key).await?;
            let busy = lock(&inner.inflight)
                .iter()
                .any(|(k, _)| tree.iter().any(|view| &view.key == k));
            let mut stops = true;
            for view in &tree {
                stops = stops
                    && match tree[0].ended() {
                        true => applied(view),
                        false => self.stops(view, &tree, follow).await?,
                    };
            }
            if !busy && stops {
                return Ok(tree.swap_remove(0));
            }
            if !report.did_work() {
                let poll = Duration::from_millis(inner.config.poll_ms);
                let _ = tokio::time::timeout(poll, inner.settled.notified()).await;
            }
        }
    }

    /// Whether `until` stops at this run: it has ended, or needs what no worker of this
    /// engine gives it (a signal, a resolution, a release, an actor or a host that can
    /// run its step), or is at a held step: with `follow` one whose holder reported a
    /// wait, else one this engine does not watch. `tree` holds the runs it started.
    async fn stops(
        &self,
        view: &RunView,
        tree: &[RunView],
        follow: bool,
    ) -> Result<bool, HostError> {
        let needs = self.needs(view, tree).await?;
        Ok(match needs.need {
            None
            | Some(
                Need::Quarantined
                | Need::Signal
                | Need::Child
                | Need::Stuck
                | Need::ExternalReady
                | Need::CapabilityMissing,
            ) => true,
            Some(Need::Held) => needs.step.as_ref().is_some_and(|step| match follow {
                true => step.waits.is_some(),
                false => !self.watches(&view.key, &step.invocation_id, step.attempt),
            }),
            Some(Need::Working | Need::Driver) => false,
        })
    }

    /// The run, then the runs below it as `spore list` shows them: each run whose
    /// parent is the run or a run below it.
    async fn tree(&self, key: &RunKey) -> Result<Vec<RunView>, HostError> {
        let mut runs = self.runs().await?;
        let root = runs
            .iter()
            .position(|view| &view.key == key)
            .ok_or_else(|| {
                HostError::invalid("run.not-found", format!("run {} does not exist", key.run))
            })?;
        let mut tree = vec![runs.swap_remove(root)];
        let mut next = 0;
        while next < tree.len() {
            let parent = &tree[next].key.run;
            let (below, rest) = runs.into_iter().partition::<Vec<_>, _>(|view| {
                view.parent.as_ref().is_some_and(|p| &p.run_id == parent)
            });
            runs = rest;
            tree.extend(below);
            next += 1;
        }
        Ok(tree)
    }
}

impl Inner {
    async fn append(
        &self,
        key: &RunKey,
        request_id: String,
        event_id: String,
        kind: &str,
        body: Evidence,
    ) -> Result<Receipt<EventAccepted>, HostError> {
        let request = AppendEvent {
            mutation: mutation(
                "append_event",
                request_id,
                json!([key, event_id, kind, body.digest]),
            )?,
            key: key.clone(),
            event_id,
            kind: kind.to_string(),
            body,
        };
        Ok(retry(true, || self.store.append_event(request.clone())).await?)
    }

    fn unique(&self, prefix: &str) -> String {
        let n = self.counter.fetch_add(1, Ordering::Relaxed);
        format!("{prefix}/{}/{n}", self.nonce)
    }

    fn reap(&self) {
        let mut tasks = lock(&self.tasks);
        while tasks.try_join_next().is_some() {}
    }

    async fn drain(&self, grace: Duration) {
        let deadline = tokio::time::Instant::now() + grace;
        while !lock(&self.inflight).is_empty() {
            if tokio::time::timeout_at(deadline, self.settled.notified())
                .await
                .is_err()
            {
                return;
            }
        }
    }

    async fn scan_due(&self) -> Result<Vec<DueItem>, HostError> {
        let mut items = Vec::new();
        let mut cursor = None;
        loop {
            let page = retry(false, || self.store.scan_due(cursor.clone(), PAGE)).await?;
            items.extend(page.items);
            cursor = page.next;
            if cursor.is_none() {
                return Ok(items);
            }
        }
    }

    async fn package(&self, digest: &str) -> Result<Arc<Package>, HostError> {
        if let Some(package) = lock(&self.packages).get(digest) {
            return Ok(package.clone());
        }
        let bytes = retry(false, || self.store.get_package(digest))
            .await?
            .ok_or_else(|| {
                HostError::Store(StoreFailure::new(
                    StoreFailureKind::Corrupt,
                    "package.missing",
                    format!("package {digest} is not stored"),
                ))
            })?;
        let workflow: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        let section = |name: &str| {
            workflow
                .get(name)
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default()
        };
        let (actions, nodes) = (section("actions"), section("nodes"));
        let max_visits = workflow
            .pointer("/limits/maxVisitsPerNode")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(WorkflowLimits::default().max_visits_per_node);
        let on_intervention = workflow.get("onIntervention").cloned();
        let format = workflow
            .get("format")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let reserves_exhausted = format != WORKFLOW_FORMAT;
        let name = workflow
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let children = section("workflows").keys().cloned().collect();
        let package = Arc::new(Package {
            bytes,
            format,
            name,
            children,
            actions,
            nodes,
            max_visits,
            on_intervention,
            reserves_exhausted,
        });
        lock(&self.packages).insert(digest.to_string(), package.clone());
        Ok(package)
    }

    /// Expires an attempt whose lease ran out, once the process group its record names
    /// is gone from this machine or cannot be checked from here (host §3).
    async fn expire(
        &self,
        attempt: AttemptRef,
        process: Option<&ProcessRecord>,
    ) -> Result<bool, HostError> {
        let grace = Duration::from_millis(self.config.stop_grace_ms);
        let process_unchecked = match process {
            None => false,
            Some(record) => match process::settle(record, grace).await {
                Leftover::Gone => false,
                Leftover::Unchecked => true,
                Leftover::Remains => return Ok(false),
            },
        };
        let request = ExpireAttempt {
            mutation: mutation(
                "expire_attempt",
                format!("expire/{}", attempt.attempt_id),
                json!([attempt, process_unchecked]),
            )?,
            attempt,
            process_unchecked,
            reason: ExpireReason::Lease,
        };
        match retry(true, || self.store.expire_attempt(request.clone())).await {
            Ok(_) => Ok(true),
            // Another sweeper expired it first, or marked it the other way.
            Err(f)
                if is(&f, StoreFailureKind::Stale, "lease.lost")
                    || is(&f, StoreFailureKind::Conflict, "lease.not-due")
                    || is(&f, StoreFailureKind::Conflict, "request.digest-mismatch") =>
            {
                Ok(false)
            }
            Err(f) => Err(f.into()),
        }
    }

    async fn quarantine(&self, turn: &Turn, code: &str, details: &str) -> Result<(), HostError> {
        self.quarantine_at(&turn.key, turn.revision, code, details)
            .await
    }

    /// Quarantines the run at `revision`; a run that has moved on is left alone.
    async fn quarantine_at(
        &self,
        key: &RunKey,
        revision: u64,
        code: &str,
        details: &str,
    ) -> Result<(), HostError> {
        let request = QuarantineRun {
            mutation: mutation(
                "quarantine_run",
                self.unique(&format!("quarantine/{revision}")),
                json!([key, revision, code, details]),
            )?,
            key: key.clone(),
            expected_revision: revision,
            code: code.to_string(),
            details: details.to_string(),
        };
        match retry(true, || self.store.quarantine_run(request.clone())).await {
            Ok(receipt) => {
                if receipt.disposition == Disposition::Applied {
                    let change = Change::Quarantined {
                        code: code.to_string(),
                        details: details.to_string(),
                    };
                    self.tell_observer(key, vec![change]).await;
                }
                Ok(())
            }
            Err(f) if f.kind == StoreFailureKind::Stale => Ok(()),
            Err(f) => Err(f.into()),
        }
    }

    /// Runs up to `turns_per_run` transitions of one run.
    async fn coordinate(
        self: &Arc<Self>,
        key: &RunKey,
        report: &mut TickReport,
    ) -> Result<(), HostError> {
        for _ in 0..self.config.turns_per_run {
            let Some(turn) = retry(false, || self.store.load_turn(key)).await? else {
                return Ok(());
            };
            let package = self.package(&turn.package_digest).await?;
            let event = &turn.next_event;
            let request = TransitionRequest {
                identity: turn_identity(
                    &*self.reducer,
                    &turn.package_digest,
                    turn.snapshot.as_deref(),
                ),
                graph: package.bytes.clone(),
                snapshot: turn.snapshot.clone(),
                input_event: Envelope {
                    event_id: event.id.clone(),
                    sequence: event.sequence,
                    accepted_at_ms: event.accepted_at_ms,
                    kind: event.kind.clone(),
                    payload: event.body.clone(),
                },
                frozen_limits: self.config.limits,
            };
            let decision = match self.reducer.transition(&request) {
                Ok(decision) => decision,
                Err(failure) => {
                    self.quarantine(&turn, &failure.code, &failure.details)
                        .await?;
                    report.quarantined += 1;
                    return Ok(());
                }
            };
            let Some(status) = snapshot_status(&decision.snapshot) else {
                let details = "the decision's snapshot has no valid status";
                self.quarantine(&turn, "host.snapshot-invalid", details)
                    .await?;
                report.quarantined += 1;
                return Ok(());
            };
            failpoint::hit("host.turn.after-reduce");
            let decision_digest = digest::decision(&decision);
            let request = CommitTurn {
                mutation: mutation(
                    "commit_turn",
                    ids::commit_request(turn.revision + 1, &event.id),
                    json!([key, turn.revision, event.id, decision_digest]),
                )?,
                key: key.clone(),
                expected_revision: turn.revision,
                event_id: event.id.clone(),
                event_sequence: event.sequence,
                decision_digest,
                snapshot: decision.snapshot,
                snapshot_digest: decision.snapshot_digest,
                status: status.to_string(),
                commands: decision.commands,
                diagnostics: decision.diagnostics,
            };
            let mut applied = false;
            match retry(true, || self.store.commit_turn(request.clone())).await {
                Ok(receipt) if receipt.disposition == Disposition::Applied => {
                    applied = true;
                    report.turns += 1;
                    // The turn's cancel commands expired held attempts: run their stops
                    // (spec/host.md §2, `cancel`), as a cancel of the whole run does.
                    if !receipt.value.cancelled.is_empty() {
                        let stops = self.stop_expired(key, &receipt.value.cancelled).await;
                        report.stopped.extend(stops);
                    }
                    let before = turn.snapshot.as_deref().and_then(snapshot_status);
                    self.tell(&turn, &package, before, &request.snapshot);
                    if self.observer.get().is_some() {
                        let changes = turn_changes(&package, &turn, &request.snapshot);
                        self.tell_observer(key, changes).await;
                    }
                }
                Ok(_) => {}
                Err(f) if f.kind == StoreFailureKind::Stale => return Ok(()),
                Err(f) if is(&f, StoreFailureKind::Conflict, "request.digest-mismatch") => {
                    report.diverged += 1;
                    return Ok(());
                }
                Err(f) => return Err(f.into()),
            }
            failpoint::hit("host.turn.after-commit");
            // Child runs: a cancelled workflow step cancels its child, and a child that
            // has ended gives its parent's step its result (§2, Child runs).
            if applied {
                Inner::after_turn(self, key, &request.status, &request.commands).await;
            }
        }
        Ok(())
    }

    /// Tells the observer, when there is one, each of `changes` of the run.
    async fn tell_observer(&self, key: &RunKey, changes: Vec<Change>) {
        let Some(observer) = self.observer.get() else {
            return;
        };
        if changes.is_empty() {
            return;
        }
        let known = lock(&self.start_keys).get(key).cloned();
        let start_key = match known {
            Some(start_key) => start_key,
            None => {
                let view = retry(false, || self.store.get_run(key)).await;
                let start_key = view.ok().flatten().map(|v| v.start_key).unwrap_or_default();
                lock(&self.start_keys).insert(key.clone(), start_key.clone());
                start_key
            }
        };
        let at_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        for change in changes {
            observer(&Progress {
                key: key.clone(),
                start_key: start_key.clone(),
                at_ms,
                change,
            });
        }
    }

    async fn heartbeat(&self, attempt: &AttemptRef) -> StoreResult<Receipt<LeaseExtended>> {
        let request = Heartbeat {
            mutation: mutation(
                "heartbeat",
                self.unique(&format!("heartbeat/{}", attempt.attempt_id)),
                json!([attempt, self.config.lease_ms]),
            )
            .map_err(|e| StoreFailure::new(StoreFailureKind::Conflict, e.code(), e.to_string()))?,
            attempt: attempt.clone(),
            extend_ms: self.config.lease_ms,
        };
        retry(true, || self.store.heartbeat(request.clone())).await
    }

    async fn set_process(
        &self,
        attempt: &AttemptRef,
        process: Option<ProcessRecord>,
    ) -> Result<(), HostError> {
        let request = SetProcess {
            mutation: mutation(
                "set_process",
                self.unique(&format!("process/{}", attempt.attempt_id)),
                json!([attempt, process]),
            )?,
            attempt: attempt.clone(),
            process,
        };
        retry(true, || self.store.set_process(request.clone())).await?;
        Ok(())
    }

    /// Gives one due invocation its files, claims it and starts its attempt in the
    /// background, unless the engine is shutting down.
    async fn dispatch(
        this: &Arc<Self>,
        key: RunKey,
        invocation_id: String,
    ) -> Result<Dispatched, HostError> {
        let slot = (key.clone(), invocation_id.clone());
        if this.closing.load(Ordering::SeqCst) || lock(&this.inflight).contains(&slot) {
            return Ok(Dispatched::Not);
        }
        // An actor claims an external step; the worker never does. A step this engine
        // falls short of waits, untouched, for a host that has the capability.
        if this.left_alone(&key, &invocation_id).await {
            return Ok(Dispatched::Not);
        }
        // On a full disk no new step is taken (spec/host.md §2, Disk pressure).
        if let Some(full) = this.disk_full() {
            this.held_back(&key, None, &full).await;
            return Ok(Dispatched::Not);
        }
        this.unpaused(&key);
        // A workflow action runs as a child run, held from its claim (§2, Child runs):
        // like any step, not while the disk is full.
        if this.is_workflow(&key, &invocation_id).await {
            return Inner::start_child(this, key, invocation_id).await;
        }
        let delivery = match this.deliver(&key, &invocation_id).await? {
            Ok(delivery) => delivery,
            Err(Undeliverable::Quarantined) => return Ok(Dispatched::Quarantined),
            Err(Undeliverable::Skip) => return Ok(Dispatched::Not),
        };
        let request = ClaimAttempt {
            mutation: mutation(
                "claim_attempt",
                this.unique(&format!("claim/{invocation_id}")),
                json!([
                    key,
                    invocation_id,
                    this.config.worker_id,
                    this.config.lease_ms
                ]),
            )?,
            key,
            invocation_id,
            worker: this.config.worker_id.clone(),
            lease_duration_ms: this.config.lease_ms,
            holder: None,
            deadline_duration_ms: None,
        };
        let receipt = match retry(true, || this.store.claim_attempt(request.clone())).await {
            Ok(receipt) => receipt,
            Err(f) if matches!(f.kind, StoreFailureKind::Conflict | StoreFailureKind::Stale) => {
                return Ok(Dispatched::Not)
            }
            Err(f) => return Err(f.into()),
        };
        let claim = receipt.value;
        if receipt.disposition == Disposition::Duplicate {
            match this.heartbeat(&claim.attempt).await {
                Ok(hb) if hb.disposition == Disposition::Applied => {}
                _ => return Ok(Dispatched::Not),
            }
        }
        lock(&this.inflight).insert(slot.clone());
        let task = this.clone();
        lock(&this.tasks).spawn(async move {
            task.attempt(claim, delivery).await;
            lock(&task.inflight).remove(&slot);
            task.settled.notify_waiters();
        });
        Ok(Dispatched::Started)
    }

    /// The invocation's view, its run's package, and the result channel the run
    /// recorded for the invocation's action; `None` when the run or the invocation is
    /// gone.
    async fn invocation_package(
        &self,
        key: &RunKey,
        invocation_id: &str,
    ) -> Result<Option<(InvocationView, Arc<Package>, Option<String>)>, HostError> {
        let Some(view) = retry(false, || self.store.get_run(key)).await? else {
            return Ok(None);
        };
        let package = self.package(&view.package_digest).await?;
        let invocations = retry(false, || self.store.list_invocations(key)).await?;
        Ok(invocations
            .into_iter()
            .find(|i| i.invocation_id == invocation_id)
            .map(|invocation| {
                let channel = view.result_channels.get(&invocation.action_id).cloned();
                (invocation, package, channel)
            }))
    }

    /// What this engine lacks to act on a step of `action`, as a sentence that says what
    /// to restore; `None` when it lacks nothing. Checked with the channel the run
    /// recorded, never a new pick, and with the runner's own `validate`, as at `start`
    /// (spec/host.md §2, The handshake).
    fn missing(&self, action_id: &str, action: &Value, channel: Option<&str>) -> Option<String> {
        if let Some(shortfall) = self.capabilities.recheck(action, channel) {
            return Some(shortfall.to_string());
        }
        let kind = action.get("kind").and_then(Value::as_str)?;
        let runner = self
            .activities
            .get(kind)
            .filter(|_| kind != external::KIND)?;
        runner.validate(action_id, action).err().map(|e| {
            format!("this host's `{kind}` runner cannot run it ({e}): use a host that can")
        })
    }

    /// Whether dispatch leaves a due invocation alone: an `external` one, which an
    /// actor claims, or one this engine falls short of, which waits untouched for a host
    /// that has the capability. Remembered, since neither the action nor this engine's
    /// runners change; a run that cannot be read is left to the usual dispatch.
    async fn left_alone(&self, key: &RunKey, invocation_id: &str) -> bool {
        let slot = (key.clone(), invocation_id.to_string());
        if lock(&self.external).contains(&slot) || lock(&self.short).contains(&slot) {
            return true;
        }
        let Ok(Some((invocation, package, channel))) =
            self.invocation_package(key, invocation_id).await
        else {
            return false;
        };
        let Some(action) = package.actions.get(&invocation.action_id) else {
            return false;
        };
        let left = if external::is_external(action) {
            &self.external
        } else if self
            .missing(&invocation.action_id, action, channel.as_deref())
            .is_some()
        {
            &self.short
        } else {
            return false;
        };
        lock(left).insert(slot);
        true
    }

    /// Whether a due invocation belongs to a workflow action; a run that cannot be read
    /// counts as not.
    async fn is_workflow(&self, key: &RunKey, invocation_id: &str) -> bool {
        match self.invocation_package(key, invocation_id).await {
            Ok(Some((invocation, package, _))) => package
                .actions
                .get(&invocation.action_id)
                .is_some_and(|action| workflow_action(action).is_some()),
            _ => false,
        }
    }

    /// Whether a due invocation belongs to an `external` action. Remembered, since an
    /// invocation's action never changes; a run that cannot be read counts as not
    /// external and is left to the usual dispatch.
    async fn is_external(&self, key: &RunKey, invocation_id: &str) -> bool {
        let slot = (key.clone(), invocation_id.to_string());
        if lock(&self.external).contains(&slot) {
            return true;
        }
        let found = match self.invocation_package(key, invocation_id).await {
            Ok(Some((invocation, package, _))) => package
                .actions
                .get(&invocation.action_id)
                .is_some_and(external::is_external),
            _ => false,
        };
        if found {
            lock(&self.external).insert(slot);
        }
        found
    }

    /// The step files and work folder of a due invocation (host §3, Step files and
    /// work folders): checked, or made again, before every dispatch. A run whose files
    /// cannot be made is quarantined.
    async fn deliver(
        &self,
        key: &RunKey,
        invocation_id: &str,
    ) -> Result<Result<Delivery, Undeliverable>, HostError> {
        if self.files.is_none() {
            // Nothing to deliver; `resolve_action` catches an artifact with files.
            return Ok(Ok(Delivery::default()));
        }
        let Some(view) = retry(false, || self.store.get_run(key)).await? else {
            return Ok(Err(Undeliverable::Skip));
        };
        let invocations = retry(false, || self.store.list_invocations(key)).await?;
        let Some(invocation) = invocations
            .iter()
            .find(|i| i.invocation_id == invocation_id)
        else {
            return Ok(Err(Undeliverable::Skip));
        };
        match self.make_files(&view, invocation).await {
            Ok(delivery) => Ok(Ok(delivery)),
            Err(unmade) => self.undeliverable(&view, unmade).await.map(Err),
        }
    }

    async fn undeliverable(
        &self,
        view: &RunView,
        unmade: Unmade,
    ) -> Result<Undeliverable, HostError> {
        // A disk that filled since the check before is no fault of the run's.
        let full = match &unmade {
            Unmade::DiskFull(_) | Unmade::Unwritable(_) => self.disk_full(),
            _ => None,
        };
        if let Some(full) = full {
            self.held_back(&view.key, None, &full).await;
            return Ok(Undeliverable::Skip);
        }
        let (code, details) = match unmade {
            Unmade::Unreadable(details) => (ARTIFACT_UNREADABLE, details),
            // Out of space with free space above the floor, such as out of inodes.
            Unmade::DiskFull(details) => (FILES_UNWRITABLE, details),
            Unmade::Unwritable(details) => (FILES_UNWRITABLE, details),
            Unmade::DirMissing => (
                FILES_DIR_MISSING,
                "the run's workflow declares files, and the engine has no files_dir".into(),
            ),
        };
        self.quarantine_at(&view.key, view.revision, code, &details)
            .await?;
        Ok(Undeliverable::Quarantined)
    }

    /// Checks the invocation's step files, making them again when the check fails, and
    /// creates its work folder.
    async fn make_files(
        &self,
        view: &RunView,
        invocation: &InvocationView,
    ) -> Result<Delivery, Unmade> {
        let dir = self.files.as_ref().expect("checked by the parent");
        let work_dir = Some(dir.work_dir(&view.key.run, &invocation.invocation_id)?);
        let made = self
            .step_files(view, &invocation.node_id, Some(&invocation.action_id))
            .await?;
        let (files, lock) = made.map_or((None, None), |(files, lock)| (Some(files), Some(lock)));
        Ok(Delivery {
            files,
            work_dir,
            _lock: lock,
        })
    }

    /// The step files of `node`, whose action is `action`, checked or made again, with
    /// the artifact's lock held shared; `None` for a run with no artifact.
    async fn step_files(
        &self,
        view: &RunView,
        node: &str,
        action: Option<&str>,
    ) -> Result<Option<(StepFiles, Flock<File>)>, Unmade> {
        let dir = self.files.as_ref().ok_or(Unmade::DirMissing)?;
        let Some(artifact) = view.artifact_digest.as_deref() else {
            return Ok(None);
        };
        let manifest = self.manifest(artifact).await?;
        let package = self
            .package(&view.package_digest)
            .await
            .map_err(|e| Unmade::Unreadable(e.to_string()))?;
        // A child run of the artifact's workflow takes its child's files, in a folder of
        // their own (§3, Step files and work folders).
        let scope = match view.package_digest == manifest.main {
            true => files::Scope::Root(&package.children),
            false => files::Scope::Child(&package.name),
        };
        let (wanted, instructions, assets) = files::wanted(&manifest, &scope, node, action);
        let step_dir = dir.step_dir(artifact, &scope.node_dir(node))?;
        let lock = loop {
            // A sweep holds the lock exclusive only while it reads the runs.
            match dir.try_lock_shared(artifact)? {
                Some(lock) => break lock,
                None => tokio::time::sleep(Duration::from_millis(10)).await,
            }
        };
        if !files::intact(&step_dir, &wanted) {
            let bytes = self.artifact_bytes(artifact).await?;
            let mut reader = ArtifactReader::open(&bytes)?;
            files::make(&step_dir, &wanted, |digest| reader.entry(digest))?;
        }
        let files = StepFiles {
            instructions: instructions.map(|path| step_dir.join(path)),
            dir: step_dir,
            assets,
        };
        Ok(Some((files, lock)))
    }

    /// The stored artifact's bytes, checked against its digest.
    async fn artifact_bytes(&self, artifact: &str) -> Result<Vec<u8>, Unmade> {
        let stored = retry(false, || self.store.get_artifact(artifact))
            .await
            .map_err(|f| Unmade::Unreadable(format!("{}: {}", f.code, f.message)))?;
        let bytes = stored
            .ok_or_else(|| Unmade::Unreadable(format!("the store holds no artifact {artifact}")))?;
        if digest::artifact(&bytes) != artifact {
            return Err(Unmade::Unreadable(format!(
                "the stored artifact {artifact} does not match its digest"
            )));
        }
        Ok(bytes)
    }

    /// The manifest of a stored artifact, read once per engine.
    async fn manifest(&self, artifact: &str) -> Result<Arc<Manifest>, Unmade> {
        if let Some(manifest) = lock(&self.manifests).get(artifact) {
            return Ok(manifest.clone());
        }
        let bytes = self.artifact_bytes(artifact).await?;
        let manifest = Arc::new(Manifest::decode(
            &ArtifactReader::open(&bytes)?.manifest()?,
        )?);
        lock(&self.manifests).insert(artifact.to_string(), manifest.clone());
        Ok(manifest)
    }

    /// Removes the step files of artifacts no unfinished run of this tenant pins, at
    /// most once every `FILES_SWEEP_EVERY`. Its failures wait for the next sweep.
    async fn sweep_files(&self) {
        let Some(dir) = &self.files else {
            return;
        };
        {
            let mut swept = lock(&self.files_swept);
            if swept.is_some_and(|at| at.elapsed() < FILES_SWEEP_EVERY) {
                return;
            }
            *swept = Some(Instant::now());
        }
        let _ = dir
            .sweep(|candidates| async move {
                let mut unpinned: BTreeSet<String> = candidates.into_iter().collect();
                let mut cursor = None;
                loop {
                    let tenant = &self.config.tenant;
                    let page = retry(false, || self.store.list_runs(tenant, cursor.clone(), PAGE))
                        .await
                        .ok()?;
                    for run in &page.items {
                        if let (false, Some(artifact)) = (run.ended(), &run.artifact_digest) {
                            unpinned.remove(artifact);
                        }
                    }
                    cursor = page.next;
                    if cursor.is_none() {
                        return Some(unpinned);
                    }
                }
            })
            .await;
    }

    /// Runs one claimed attempt to its reported result.
    async fn attempt(self: &Arc<Self>, claim: Claim, delivery: Delivery) {
        failpoint::hit("host.attempt.after-claim");
        let attempt = claim.attempt.clone();
        let (stop, stop_rx) = watch::channel(false);
        let mut lost = false;
        let mut stopping = false;
        let mut action_run = None;
        let output = match self.resolve_action(&attempt.key, &claim).await {
            Err(Unrunnable::Abandon) => return,
            Err(Unrunnable::Fail(output)) => output,
            Ok(Runnable {
                action,
                runner,
                input,
                params,
                visit,
                base_dir,
                package,
                result_channel,
                parent_run,
            }) => {
                let mut ctx = ActivityContext::new(
                    attempt.key.clone(),
                    claim.node_id.clone(),
                    claim.action_id.clone(),
                    attempt.invocation_id.clone(),
                    claim.attempt_number,
                    visit,
                    claim.effect_key.clone(),
                    base_dir,
                    stop_rx,
                );
                if let Some(params) = params {
                    ctx.params = params;
                }
                ctx.db = self.config.db_path.clone();
                ctx.parent_run = parent_run;
                ctx.files = delivery.files.clone();
                ctx.work_dir = delivery.work_dir.clone();
                ctx.guard = self.config.guard.clone();
                ctx.stop_grace = Duration::from_millis(self.config.stop_grace_ms);
                ctx.token = Some(held::token(&claim));
                if let Some(channel) = result_channel {
                    ctx.result_channel = channel;
                }
                let (inner, held) = (self.clone(), attempt.clone());
                ctx.process = Arc::new(move |process| {
                    let (inner, held) = (inner.clone(), held.clone());
                    Box::pin(async move {
                        inner
                            .set_process(&held, process)
                            .await
                            .map_err(|e| e.to_string())
                    })
                });
                let period = Duration::from_millis(self.config.heartbeat_ms.max(1));
                let mut beat =
                    tokio::time::interval_at(tokio::time::Instant::now() + period, period);
                let mut shutdown = self.shutdown.subscribe();
                let output = loop {
                    let run = runner.run(&ctx, &action, &input);
                    tokio::pin!(run);
                    let output = loop {
                        tokio::select! {
                            output = &mut run => break output,
                            _ = beat.tick(), if !lost => {
                                if let Err(f) = self.heartbeat(&attempt).await {
                                    if f.kind == StoreFailureKind::Stale {
                                        lost = true;
                                        stop.send_replace(true);
                                    }
                                }
                            }
                            () = async { let _ = shutdown.wait_for(|s| *s).await; }, if !stopping => {
                                stopping = true;
                                stop.send_replace(true);
                            }
                        }
                    };
                    // A try that ended on a full disk is not counted (spec/host.md §2,
                    // Disk pressure): a repeatable one runs again in the same attempt
                    // once there is space; an unsafe one is reported unknown.
                    if lost || stopping || matches!(output, ActivityOutput::Held { .. }) {
                        break output;
                    }
                    let Some(full) = self.disk_full() else {
                        break output;
                    };
                    self.held_back(&attempt.key, Some(&claim.node_id), &full)
                        .await;
                    if !pressure::repeatable(&action) {
                        break pressure::unknown(&full);
                    }
                    if !self.await_space(&attempt, &mut beat, &mut shutdown).await {
                        return;
                    }
                };
                action_run = Some(action.clone());
                checked(output, |outcome| package.schema(&claim.node_id, outcome))
            }
        };
        // The try is over: a sweep may take the artifact's step files from here on.
        drop(delivery);
        failpoint::hit("host.attempt.after-effect");
        if let (ActivityOutput::Held { holder }, Some(action)) = (&output, &action_run) {
            // A lost lease leaves nothing to hand over: the attempt has ended.
            if !lost {
                let _ = Inner::hold(self, &claim, action, holder).await;
            }
            return;
        }
        let Some(result) = activity_result(output, &attempt, claim.attempt_number) else {
            return;
        };
        let Ok(evidence) = evidence(&result) else {
            return;
        };
        if !lost {
            let Ok(mutation) = mutation(
                "finish_attempt",
                format!("finish/{}", attempt.attempt_id),
                json!([attempt, evidence.digest]),
            ) else {
                return;
            };
            let request = FinishAttempt {
                mutation,
                attempt: attempt.clone(),
                result: evidence.clone(),
            };
            let finished = retry(true, || self.store.finish_attempt(request.clone())).await;
            failpoint::hit("host.attempt.after-finish");
            match finished {
                Err(f) if is(&f, StoreFailureKind::Stale, "lease.lost") => {}
                _ => return,
            }
        }
        let Ok(mutation) = mutation(
            "record_late_evidence",
            format!("late/{}/{}", attempt.attempt_id, self.nonce),
            json!([attempt, evidence.digest]),
        ) else {
            return;
        };
        let request = RecordLateEvidence {
            mutation,
            attempt,
            evidence,
        };
        let _ = retry(true, || self.store.record_late_evidence(request.clone())).await;
    }

    /// Finds the action, its runner, the input, the run's base folder and the package
    /// of a claimed attempt.
    async fn resolve_action(&self, key: &RunKey, claim: &Claim) -> Result<Runnable, Unrunnable> {
        let fail = |code: &str, message: String| {
            Unrunnable::Fail(ActivityOutput::Failure {
                error: ActivityOutput::error(code, message, Value::Null),
                retryable: false,
            })
        };
        let Ok(Some(view)) = retry(false, || self.store.get_run(key)).await else {
            return Err(Unrunnable::Abandon);
        };
        if let (None, Some(artifact)) = (&self.files, view.artifact_digest.as_deref()) {
            // A run started by an engine with a files folder: its steps cannot get
            // their files here. The lease runs out, as after a crash.
            if self
                .manifest(artifact)
                .await
                .is_ok_and(|m| files::declares_files(&m))
            {
                let _ = self.undeliverable(&view, Unmade::DirMissing).await;
                return Err(Unrunnable::Abandon);
            }
        }
        let package = self
            .package(&view.package_digest)
            .await
            .map_err(|_| Unrunnable::Abandon)?;
        let action = package
            .actions
            .get(&claim.action_id)
            .cloned()
            .ok_or_else(|| fail("host.action-missing", claim.action_id.clone()))?;
        let kind = action
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        // Dispatch claims nothing this engine has no runner for, so this is not reached;
        // were it, the attempt is left to its lease rather than failed.
        let runner = self
            .activities
            .get(kind)
            .cloned()
            .ok_or(Unrunnable::Abandon)?;
        let input = canonical::parse(&claim.input)
            .map_err(|e| fail("host.input-invalid", e.to_string()))?;
        let params = claim
            .params
            .as_deref()
            .map(canonical::parse)
            .transpose()
            .map_err(|e| fail("host.params-invalid", e.to_string()))?;
        let visit = invocation_visit(key, claim, package.max_visits).ok_or_else(|| {
            fail(
                "host.invocation-unknown",
                claim.attempt.invocation_id.clone(),
            )
        })?;
        let result_channel = view.result_channels.get(&claim.action_id).cloned();
        let parent_run = view.parent.map(|p| p.run_id);
        let base_dir = view
            .base_dir
            .map_or_else(|| self.config.base_dir.clone(), PathBuf::from);
        Ok(Runnable {
            action,
            runner,
            input,
            params,
            visit,
            base_dir,
            package,
            result_channel,
            parent_run,
        })
    }
}
