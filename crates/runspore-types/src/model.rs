//! Workflow document, run state, event payloads, and command payloads.
//!
//! These types are the wire contract. Every one of them is serialized with
//! [`crate::canonical::encode`]; field names and enum spellings are frozen under
//! [`SEMANTICS_VERSION`]. Behavior is specified in `spec/kernel.md`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The format a host writes when it does not choose; see [`WORKFLOW_FORMATS`].
pub const WORKFLOW_FORMAT: &str = "runspore.workflow/0.1";
pub const WORKFLOW_FORMAT_0_2: &str = "runspore.workflow/0.2";
/// 0.3: SWL core and the `parallel` profile. Splits, gathers, `drop` nodes, the
/// `run.cancelled` event and the statuses `stopping` and `cancelled`; a step that
/// cannot recover ends the run instead of waiting for a person.
pub const WORKFLOW_FORMAT_0_3: &str = "runspore.workflow/0.3";
/// Every format the kernel accepts. A 0.2 document follows 0.1's rules until a rule
/// of `spec/kernel.md` names 0.2, and a 0.3 document follows 0.2's until a rule names 0.3.
pub const WORKFLOW_FORMATS: [&str; 3] = [WORKFLOW_FORMAT, WORKFLOW_FORMAT_0_2, WORKFLOW_FORMAT_0_3];
/// The state format the kernel writes for a 0.1 or 0.2 document: [`State`].
pub const STATE_FORMAT: &str = "runspore.state/0.1";
/// The state format the kernel writes for a 0.3 document: [`RunState`], which holds
/// one position per open branch.
pub const STATE_FORMAT_0_2: &str = "runspore.state/0.2";
/// Every state format the kernel decodes and continues: the ones it writes and each
/// older one a 0.2 kernel wrote (spec/kernel.md, Versions). A new format is added here, never
/// swapped in.
pub const STATE_FORMATS: [&str; 2] = [STATE_FORMAT, STATE_FORMAT_0_2];
/// The semantics a host requests when it does not choose; see [`SEMANTICS_VERSIONS`].
pub const SEMANTICS_VERSION: &str = "0.1";
pub const SEMANTICS_VERSION_0_2: &str = "0.2";
/// Every semantics version the kernel accepts in a request and a snapshot.
pub const SEMANTICS_VERSIONS: [&str; 2] = [SEMANTICS_VERSION, SEMANTICS_VERSION_0_2];
pub const CODEC_VERSION: &str = "jcs-int53/1";
pub const ABI_VERSION: &str = "runspore:machine@0.1.0";

/// Outcome every activity node may route without the action declaring it.
pub const OUTCOME_FAILED: &str = "failed";
/// 0.2 documents: outcome a node with `loopLimits` routes when one of its limits is
/// used up. No action declares it and no signal takes it.
pub const OUTCOME_EXHAUSTED: &str = "exhausted";
/// 0.3 documents: outcome a gather routes, without being entered, when its need can
/// no longer be met. Reserved like `exhausted`, and a workflow's `outcomes` may not
/// list it (W16).
pub const OUTCOME_UNMET: &str = "unmet";
/// Outcome of a success result or a signal that names none.
pub const OUTCOME_OK: &str = "ok";
pub const OUTCOME_RECEIVED: &str = "received";

pub const MAX_NODES: usize = 256;
pub const MAX_BUFFERED_SIGNALS: usize = 64;

/// `u64` counters and timestamps travel as decimal strings, capped at 2^63 − 1.
pub mod u64_str {
    use serde::{Deserialize, Deserializer, Serializer};

    pub const MAX: u64 = i64::MAX as u64;

    pub fn serialize<S: Serializer>(value: &u64, ser: S) -> Result<S::Ok, S::Error> {
        if *value > MAX {
            return Err(serde::ser::Error::custom("counter exceeds 2^63 - 1"));
        }
        ser.serialize_str(&value.to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(de: D) -> Result<u64, D::Error> {
        let text = String::deserialize(de)?;
        let canonical = text == "0" || (!text.starts_with('0') && !text.is_empty());
        let value: u64 = text
            .parse()
            .ok()
            .filter(|_| canonical && text.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(|| {
                serde::de::Error::custom("expected a canonical decimal counter string")
            })?;
        if value > MAX {
            return Err(serde::de::Error::custom("counter exceeds 2^63 - 1"));
        }
        Ok(value)
    }

    /// The same for an optional counter: a decimal string, or null.
    pub mod option {
        use serde::{Deserialize, Deserializer, Serializer};

        pub fn serialize<S: Serializer>(value: &Option<u64>, ser: S) -> Result<S::Ok, S::Error> {
            match value {
                Some(value) => super::serialize(value, ser),
                None => ser.serialize_none(),
            }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(de: D) -> Result<Option<u64>, D::Error> {
            #[derive(Deserialize)]
            struct Counter(#[serde(with = "super")] u64);
            Ok(Option::<Counter>::deserialize(de)?.map(|c| c.0))
        }
    }
}

// ---------------------------------------------------------------------------
// Workflow document
// ---------------------------------------------------------------------------

/// A workflow package: one JSON document holding the graph and its action bindings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Workflow {
    pub format: String,
    pub name: String,
    pub start: String,
    #[serde(default)]
    pub limits: WorkflowLimits,
    /// Action bindings by ID. The kernel reads [`ActionPolicy`] from each entry and
    /// ignores every other field; hosts read their implementation fields.
    #[serde(default)]
    pub actions: BTreeMap<String, Value>,
    pub nodes: BTreeMap<String, Node>,
    /// 0.2: the schema a run's input must fit (`spec/schema.md` §4). The kernel never
    /// reads it; hosts check the input when a run starts, and the schema itself.
    #[serde(
        default,
        rename = "inputSchema",
        skip_serializing_if = "Option::is_none"
    )]
    pub input_schema: Option<BTreeMap<String, Value>>,
    /// 0.2: the action the host runs each time a run enters `needs-intervention` or
    /// ends `failed` (`spec/host.md` §2, Telling a person). The kernel never reads it.
    #[serde(
        default,
        rename = "onIntervention",
        skip_serializing_if = "Option::is_none"
    )]
    pub on_intervention: Option<OnIntervention>,
    /// 0.2: the outcomes a run may end with, each the `outcome` of a `complete` node
    /// (W16). Absent means `["ok"]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcomes: Option<Vec<String>>,
    /// 0.2: the schema a run's output must fit, per ending outcome. The kernel checks
    /// a `complete` node's output against it (§7.4, *Complete*).
    #[serde(
        default,
        rename = "outputSchemas",
        skip_serializing_if = "Option::is_none"
    )]
    pub output_schemas: Option<BTreeMap<String, Value>>,
    /// 0.2, the root document only: every child workflow its workflow actions reach,
    /// transitively, keyed by its `name` (W17). The package digest covers them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflows: Option<BTreeMap<String, Workflow>>,
}

/// The `kind` of a workflow action: an action whose implementation is a child
/// workflow, `{"kind": "workflow", "workflow": "<name>", "effect": "<effect>"}` (W17).
pub const KIND_WORKFLOW: &str = "workflow";

/// The child a workflow action names: its `workflow` member, for an action of kind
/// [`KIND_WORKFLOW`]; `None` for any other action.
pub fn workflow_action(action: &Value) -> Option<Option<&str>> {
    (action.get("kind").and_then(Value::as_str) == Some(KIND_WORKFLOW))
        .then(|| action.get("workflow").and_then(Value::as_str))
}

/// A workflow's `onIntervention`: an action of the workflow, and the params it gets,
/// a mapping over the run's `input`, `nodes` and `run`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OnIntervention {
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkflowLimits {
    /// Entries allowed into any single node. Bounds every loop.
    #[serde(default = "WorkflowLimits::default_max_visits_per_node")]
    pub max_visits_per_node: u32,
    /// Node entries allowed across the whole run.
    #[serde(default = "WorkflowLimits::default_max_activations")]
    pub max_activations: u32,
}

impl Workflow {
    /// The kernel's policy of action `action_id`: its outcomes, effect and retry.
    /// A workflow action's policy is derived from the child it names, an entry of this
    /// document's `workflows`.
    pub fn policy(&self, action_id: &str) -> Option<ActionPolicy> {
        let action = self.actions.get(action_id)?;
        if let Some(child) = workflow_action(action) {
            let child = self.workflows.as_ref()?.get(child?)?;
            let effect = Effect::deserialize(action.get("effect")?).ok()?;
            return Some(ActionPolicy::derived(child, effect));
        }
        serde_json::from_value(action.clone()).ok()
    }
}

impl WorkflowLimits {
    fn default_max_visits_per_node() -> u32 {
        16
    }
    fn default_max_activations() -> u32 {
        256
    }
}

impl Default for WorkflowLimits {
    fn default() -> Self {
        Self {
            max_visits_per_node: Self::default_max_visits_per_node(),
            max_activations: Self::default_max_activations(),
        }
    }
}

/// Where a route leads: one node, or (0.3) two or more nodes that start together, a
/// split. A single node is written as a plain string, so documents without splits
/// read and write as they always did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Route {
    One(String),
    Many(Vec<String>),
}

impl Route {
    /// The nodes the route leads to, in the order they are entered.
    pub fn targets(&self) -> &[String] {
        match self {
            Route::One(target) => std::slice::from_ref(target),
            Route::Many(targets) => targets,
        }
    }

    /// The one node a plain route leads to; `None` for a split.
    pub fn single(&self) -> Option<&str> {
        match self {
            Route::One(target) => Some(target),
            Route::Many(_) => None,
        }
    }
}

/// 0.3: the members only a gather carries, each as written. The kernel checks their
/// shape (P8) and reads them typed; see `spec/kernel.md` §2, Gathers.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GatherMembers<'a> {
    pub need: Option<&'a Value>,
    pub optional: Option<&'a Value>,
    pub losers: Option<&'a Value>,
}

impl GatherMembers<'_> {
    /// The names of the members the node carries, in the order of the spec's table.
    pub fn present(&self) -> Vec<&'static str> {
        [
            ("need", self.need.is_some()),
            ("optional", self.optional.is_some()),
            ("losers", self.losers.is_some()),
        ]
        .into_iter()
        .filter_map(|(name, present)| present.then_some(name))
        .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Node {
    /// Runs one action. `outcomes` routes each outcome name to the next node ID.
    Activity {
        action: String,
        /// Mapping evaluated against the run context to build the activity input.
        #[serde(default)]
        input: Value,
        /// 0.2: mapping evaluated with `input` to build how the node sets up its
        /// action. Absent means `{}`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        params: Option<Value>,
        outcomes: BTreeMap<String, Route>,
        /// 0.2: the schema each outcome's output must fit. The kernel checks only the
        /// field's shape (W13) and never reads it in a transition; hosts check results.
        #[serde(
            default,
            rename = "outputSchemas",
            skip_serializing_if = "Option::is_none"
        )]
        output_schemas: Option<BTreeMap<String, Value>>,
        /// 0.2: how many times in a row the node may route each outcome before it
        /// routes `exhausted` instead.
        #[serde(
            rename = "loopLimits",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        loop_limits: Option<BTreeMap<String, u32>>,
        /// 0.3, on a gather: how many arrivals it needs; `"all"` when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        need: Option<Value>,
        /// 0.3, on a gather: the branches whose arrival may be missing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        optional: Option<Value>,
        /// 0.3, on a gather: what happens to the branches still running when it
        /// decides; `"stop"` when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        losers: Option<Value>,
    },
    /// Consumes the earliest buffered signal with this name.
    AwaitSignal {
        signal: String,
        outcomes: BTreeMap<String, Route>,
        /// 0.2: as on an activity node; the schema a signal's data must fit.
        #[serde(
            default,
            rename = "outputSchemas",
            skip_serializing_if = "Option::is_none"
        )]
        output_schemas: Option<BTreeMap<String, Value>>,
        #[serde(
            rename = "loopLimits",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        loop_limits: Option<BTreeMap<String, u32>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        need: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        optional: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        losers: Option<Value>,
    },
    Complete {
        /// Mapping evaluated against the run context to build the run output.
        #[serde(default)]
        output: Value,
        /// 0.2: the outcome the run ends with here. Absent means `ok`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outcome: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        need: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        optional: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        losers: Option<Value>,
    },
    Fail {
        error: ErrorInfo,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        need: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        optional: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        losers: Option<Value>,
    },
    /// 0.3: ends one branch of a split with no arrival. Never entered: no visit, no
    /// `nodes` entry.
    Drop,
}

impl Node {
    /// The routes of an activity or await-signal node; `None` for an end node.
    pub fn outcomes(&self) -> Option<&BTreeMap<String, Route>> {
        match self {
            Node::Activity { outcomes, .. } | Node::AwaitSignal { outcomes, .. } => Some(outcomes),
            Node::Complete { .. } | Node::Fail { .. } | Node::Drop => None,
        }
    }

    /// The outcome a run ends with at this node: a `complete` node's `outcome`, `ok`
    /// when it names none; `None` for any other node.
    pub fn ending(&self) -> Option<&str> {
        match self {
            Node::Complete { outcome, .. } => Some(outcome.as_deref().unwrap_or(OUTCOME_OK)),
            _ => None,
        }
    }

    /// The node's `loopLimits`, when it has them.
    pub fn loop_limits(&self) -> Option<&BTreeMap<String, u32>> {
        match self {
            Node::Activity { loop_limits, .. } | Node::AwaitSignal { loop_limits, .. } => {
                loop_limits.as_ref()
            }
            Node::Complete { .. } | Node::Fail { .. } | Node::Drop => None,
        }
    }

    /// The gather members the node carries (0.3), as written.
    pub fn gather_members(&self) -> GatherMembers<'_> {
        match self {
            Node::Activity {
                need,
                optional,
                losers,
                ..
            }
            | Node::AwaitSignal {
                need,
                optional,
                losers,
                ..
            }
            | Node::Complete {
                need,
                optional,
                losers,
                ..
            }
            | Node::Fail {
                need,
                optional,
                losers,
                ..
            } => GatherMembers {
                need: need.as_ref(),
                optional: optional.as_ref(),
                losers: losers.as_ref(),
            },
            Node::Drop => GatherMembers::default(),
        }
    }

    /// The node's kind as the document spells it.
    pub fn kind(&self) -> &'static str {
        match self {
            Node::Activity { .. } => "activity",
            Node::AwaitSignal { .. } => "await-signal",
            Node::Complete { .. } => "complete",
            Node::Fail { .. } => "fail",
            Node::Drop => "drop",
        }
    }
}

/// The fields of an action binding the kernel depends on. Unknown fields are
/// implementation details of the host and are ignored here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionPolicy {
    /// Outcome names a success result may report. `failed` is reserved.
    #[serde(default = "ActionPolicy::default_outcomes")]
    pub outcomes: Vec<String>,
    pub effect: Effect,
    #[serde(default)]
    pub retry: RetryPolicy,
}

impl ActionPolicy {
    fn default_outcomes() -> Vec<String> {
        vec![OUTCOME_OK.to_string()]
    }

    /// The contract of a workflow action naming `child` (spec/kernel.md W17): the
    /// child's `outcomes` (`["ok"]` when it has none), the effect the action writes,
    /// and one attempt.
    pub fn derived(child: &Workflow, effect: Effect) -> Self {
        Self {
            outcomes: child
                .outcomes
                .clone()
                .unwrap_or_else(Self::default_outcomes),
            effect,
            retry: RetryPolicy::default(),
        }
    }
}

/// What may happen when an attempt's outcome is not known to be a success.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Effect {
    Pure,
    ReadOnly,
    Idempotent,
    /// Declared in the architecture but not supported by semantics 0.1; rejected at validation.
    Reconcilable,
    /// An unknown or expired attempt pauses the run for an operator.
    Unsafe,
}

impl Effect {
    /// Whether an attempt with an unknown outcome may be issued again.
    pub fn repeatable(self) -> bool {
        matches!(self, Effect::Pure | Effect::ReadOnly | Effect::Idempotent)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetryPolicy {
    /// Total physical attempts, including the first. 1 to 100.
    #[serde(default = "RetryPolicy::default_max_attempts")]
    pub max_attempts: u32,
    /// Delay before attempt 2; doubles per attempt up to `max_backoff_ms`.
    #[serde(default, with = "u64_str")]
    pub backoff_ms: u64,
    #[serde(default = "RetryPolicy::default_max_backoff_ms", with = "u64_str")]
    pub max_backoff_ms: u64,
}

impl RetryPolicy {
    fn default_max_attempts() -> u32 {
        1
    }
    fn default_max_backoff_ms() -> u64 {
        60_000
    }
    /// Delay before the attempt that follows failed attempt number `failed_attempt`.
    pub fn delay_after(&self, failed_attempt: u32) -> u64 {
        let shift = failed_attempt.saturating_sub(1).min(32);
        self.backoff_ms
            .saturating_mul(1u64 << shift)
            .min(self.max_backoff_ms)
    }
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: Self::default_max_attempts(),
            backoff_ms: 0,
            max_backoff_ms: Self::default_max_backoff_ms(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ErrorInfo {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub node_id: Option<String>,
    #[serde(default)]
    pub details: Value,
}

// ---------------------------------------------------------------------------
// Run state (the snapshot)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct State {
    pub format: String,
    pub semantics: String,
    pub tenant: String,
    pub run_id: String,
    pub status: RunStatus,
    pub input: Value,
    /// Latest result per node ID; a later visit replaces an earlier one.
    pub nodes: BTreeMap<String, NodeResult>,
    /// Entries per node ID so far.
    pub visits: BTreeMap<String, u32>,
    /// 0.2: per node with `loopLimits`, the limited outcome it routed last and how many
    /// times in a row. Absent when empty.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub streaks: BTreeMap<String, Streak>,
    pub activations: u32,
    /// The node the run is parked at; `None` once terminal.
    pub position: Option<Position>,
    /// The single outstanding logical invocation, if any.
    pub invocation: Option<InvocationState>,
    /// Signals accepted but not yet consumed, in acceptance order.
    pub signals: Vec<BufferedSignal>,
    pub result: Option<RunResult>,
    /// The outcome a completed run ended with, when its `complete` node names one;
    /// absent means `ok`. Absent in every other state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    #[serde(with = "u64_str")]
    pub last_sequence: u64,
    /// Logical time: the maximum accepted time seen so far. Never decreases.
    #[serde(with = "u64_str")]
    pub last_accepted_at_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RunStatus {
    /// An activity invocation is scheduled or in flight.
    Running,
    /// Parked at an await-signal node.
    Waiting,
    /// An unsafe invocation has an unknown outcome, or a step is stuck; an operator
    /// must resolve it.
    NeedsIntervention,
    /// 0.3: the run is about to end `failed` or `cancelled` and waits for the known
    /// result of an `unsafe` invocation that was still out.
    Stopping,
    Completed,
    Failed,
    /// 0.3: ended by a `run.cancelled` event.
    Cancelled,
}

impl State {
    /// The outcome a completed run ended with, `ok` when the state names none; `None`
    /// for a run that is not completed.
    pub fn ending(&self) -> Option<&str> {
        (self.status == RunStatus::Completed).then(|| self.outcome.as_deref().unwrap_or(OUTCOME_OK))
    }
}

impl RunStatus {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            RunStatus::Completed | RunStatus::Failed | RunStatus::Cancelled
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            RunStatus::Running => "running",
            RunStatus::Waiting => "waiting",
            RunStatus::NeedsIntervention => "needs-intervention",
            RunStatus::Stopping => "stopping",
            RunStatus::Completed => "completed",
            RunStatus::Failed => "failed",
            RunStatus::Cancelled => "cancelled",
        }
    }

    /// The status of a wire string; `None` for any other, such as a store's `created`.
    pub fn parse(status: &str) -> Option<Self> {
        [
            RunStatus::Running,
            RunStatus::Waiting,
            RunStatus::NeedsIntervention,
            RunStatus::Completed,
            RunStatus::Failed,
        ]
        .into_iter()
        .find(|s| s.as_str() == status)
    }
}

/// The latest result of a node in a `runspore.state/0.1` snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeResult {
    pub visit: u32,
    pub outcome: String,
    pub output: Value,
}

/// 0.3: what one branch delivered to its gather: the outcome and output of the route
/// that reached it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Arrival {
    pub outcome: String,
    pub output: Value,
}

/// 0.3: one entry per finished branch of a split, by branch name: its arrival, or
/// `null` for a branch that ended at a `drop` node.
pub type Arrivals = BTreeMap<String, Option<Arrival>>;

/// The latest record of a node in a `runspore.state/0.2` snapshot. An ordinary node
/// has `{visit, outcome, output}`; a gather that has been entered and not yet routed
/// has `{visit, arrivals}`, and once routed `{visit, outcome, output, arrivals}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NodeRecord {
    pub visit: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    /// Present exactly when `outcome` is; `null` is a value here, not absence.
    #[serde(
        default,
        deserialize_with = "deserialize_present",
        skip_serializing_if = "Option::is_none"
    )]
    pub output: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrivals: Option<Arrivals>,
}

/// `Option<Value>` whose `null` decodes as `Some(Null)`; absence is `None` through
/// `default`.
fn deserialize_present<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(de).map(Some)
}

impl NodeRecord {
    /// A routed node's record.
    pub fn routed(visit: u32, outcome: impl Into<String>, output: Value) -> Self {
        Self {
            visit,
            outcome: Some(outcome.into()),
            output: Some(output),
            arrivals: None,
        }
    }

    /// The record as a 0.1 snapshot holds it; `None` for an entered gather, which a
    /// 0.1 snapshot never holds.
    pub fn to_result(&self) -> Option<NodeResult> {
        Some(NodeResult {
            visit: self.visit,
            outcome: self.outcome.clone()?,
            output: self.output.clone()?,
        })
    }
}

impl From<NodeResult> for NodeRecord {
    fn from(result: NodeResult) -> Self {
        Self::routed(result.visit, result.outcome, result.output)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Streak {
    pub outcome: String,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Position {
    pub node_id: String,
    pub activation_id: String,
    pub visit: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InvocationState {
    pub invocation_id: String,
    pub activation_id: String,
    pub node_id: String,
    pub action_id: String,
    /// The attempt the kernel last authorized.
    pub attempt: u32,
    pub state: InvocationPhase,
    pub input_digest: String,
    /// The error that made a [`InvocationPhase::Stuck`] invocation stuck; absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InvocationPhase {
    /// Attempt `attempt` is authorized; its result has not been accepted.
    Scheduled,
    /// Attempt `attempt` ended with an unknown outcome on an unsafe action.
    Unknown,
    /// 0.2 documents: the step gave up with no `failed` route and waits for a person.
    Stuck,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BufferedSignal {
    pub event_id: String,
    #[serde(with = "u64_str")]
    pub sequence: u64,
    pub name: String,
    pub outcome: Option<String>,
    pub data: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RunResult {
    Output(Value),
    Error(ErrorInfo),
}

// ---------------------------------------------------------------------------
// Run state with several positions (`runspore.state/0.2`, 0.3 documents)
// ---------------------------------------------------------------------------

/// One open branch of a run: the node it is at, the invocation it waits for, and
/// the split instance it belongs to. A run without a split has at most one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Branch {
    pub node_id: String,
    pub activation_id: String,
    pub visit: u32,
    /// The outstanding logical invocation of an activity node; `None` at a waiter.
    pub invocation: Option<InvocationState>,
    /// The key of the split instance this branch belongs to (`<split node>/<visit>`);
    /// `None` at the top level.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<String>,
    /// The branch's name within that instance: its first node, the split target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

impl Branch {
    /// Whether an invocation of this branch is out: scheduled, or parked on an
    /// unknown result.
    pub fn is_open(&self) -> bool {
        self.invocation.is_some()
    }
}

/// One taking of a split, kept until its gather has decided.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SplitInstance {
    /// The node that holds the split route and the visit of it that took the split.
    pub node_id: String,
    pub visit: u32,
    pub outcome: String,
    pub gather: String,
    /// The branches, in the order of the route array.
    pub targets: Vec<String>,
    /// The enclosing split instance and the branch of it that holds this split.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// One entry per finished branch. Open branches have none.
    pub arrivals: Arrivals,
}

impl SplitInstance {
    /// The key a split instance is stored under: `<split node>/<visit>`.
    pub fn key(node_id: &str, visit: u32) -> String {
        crate::digest::ids::activation(node_id, visit)
    }
}

/// The end a `stopping` run takes once every `unsafe` invocation has a known result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PendingEnd {
    /// `failed` or `cancelled`.
    pub status: RunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorInfo>,
}

/// The state of a run as the kernel works on it, and as the snapshot of a 0.3
/// document stores it (`runspore.state/0.2`). A 0.1 or 0.2 document's snapshot is
/// the older [`State`]; [`RunState::from_state`] and [`RunState::to_state`] convert,
/// so one procedure runs every document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunState {
    pub format: String,
    pub semantics: String,
    pub tenant: String,
    pub run_id: String,
    pub status: RunStatus,
    pub input: Value,
    /// Latest record per node ID; a later visit replaces an earlier one.
    pub nodes: BTreeMap<String, NodeRecord>,
    pub visits: BTreeMap<String, u32>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub streaks: BTreeMap<String, Streak>,
    pub activations: u32,
    /// One per open branch, in entry order; empty once terminal.
    pub positions: Vec<Branch>,
    /// The split instances whose gather has not decided, by key.
    pub splits: BTreeMap<String, SplitInstance>,
    /// Set while the run is `stopping` (or `needs-intervention` on its way to stop).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<PendingEnd>,
    pub signals: Vec<BufferedSignal>,
    pub result: Option<RunResult>,
    /// The outcome a completed run ended with, as in [`State`]; absent means `ok`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    #[serde(with = "u64_str")]
    pub last_sequence: u64,
    #[serde(with = "u64_str")]
    pub last_accepted_at_ms: u64,
}

impl RunState {
    /// The outcome a completed run ended with, `ok` when the state names none; `None`
    /// for a run that is not completed.
    pub fn ending(&self) -> Option<&str> {
        (self.status == RunStatus::Completed).then(|| self.outcome.as_deref().unwrap_or(OUTCOME_OK))
    }

    /// A snapshot in either state format as the kernel works on it: a
    /// `runspore.state/0.2` snapshot as it is, a `runspore.state/0.1` one through
    /// [`RunState::from_state`]. For a host or a tool reading a run's snapshot: it
    /// neither checks that the bytes are canonical nor that the state is consistent,
    /// which is the kernel's job.
    pub fn decode(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        let value: Value = serde_json::from_slice(bytes)?;
        if value.get("format").and_then(Value::as_str) == Some(STATE_FORMAT_0_2) {
            return serde_json::from_value(value);
        }
        serde_json::from_value::<State>(value).map(Self::from_state)
    }

    /// The first position, the only one of a run without a split.
    pub fn first(&self) -> Option<&Branch> {
        self.positions.first()
    }

    /// The outstanding invocation of each position, in position order.
    pub fn invocations(&self) -> impl Iterator<Item = &InvocationState> {
        self.positions
            .iter()
            .filter_map(|branch| branch.invocation.as_ref())
    }

    /// The position whose outstanding invocation is `invocation_id`.
    pub fn holder(&self, invocation_id: &str) -> Option<&Branch> {
        self.positions.iter().find(|branch| {
            branch
                .invocation
                .as_ref()
                .is_some_and(|invocation| invocation.invocation_id == invocation_id)
        })
    }

    /// The positions whose invocation waits for a person: parked on an unknown
    /// result, or stuck.
    pub fn parked(&self) -> impl Iterator<Item = &Branch> {
        self.positions.iter().filter(|branch| {
            branch.invocation.as_ref().is_some_and(|invocation| {
                matches!(
                    invocation.state,
                    InvocationPhase::Unknown | InvocationPhase::Stuck
                )
            })
        })
    }

    /// Whether `node_id` is a gather that has been entered at `visit` and has not
    /// routed yet, or routed from its arrivals: its record carries them.
    pub fn is_gathered(&self, node_id: &str, visit: u32) -> bool {
        self.nodes
            .get(node_id)
            .is_some_and(|record| record.visit == visit && record.arrivals.is_some())
    }

    /// A 0.1 snapshot as the kernel works on it: its one position becomes the one
    /// branch.
    pub fn from_state(state: State) -> Self {
        let positions = state
            .position
            .map(|position| Branch {
                node_id: position.node_id,
                activation_id: position.activation_id,
                visit: position.visit,
                invocation: state.invocation,
                split: None,
                branch: None,
            })
            .into_iter()
            .collect();
        Self {
            format: state.format,
            semantics: state.semantics,
            tenant: state.tenant,
            run_id: state.run_id,
            status: state.status,
            input: state.input,
            nodes: state
                .nodes
                .into_iter()
                .map(|(id, result)| (id, NodeRecord::from(result)))
                .collect(),
            visits: state.visits,
            streaks: state.streaks,
            activations: state.activations,
            positions,
            splits: BTreeMap::new(),
            pending: None,
            signals: state.signals,
            result: state.result,
            outcome: state.outcome,
            last_sequence: state.last_sequence,
            last_accepted_at_ms: state.last_accepted_at_ms,
        }
    }

    /// The state as a 0.1 snapshot holds it. `Err` names what a 0.1 snapshot cannot
    /// hold: more than one position, a split, a pending end, an entered gather, or a
    /// 0.3 status.
    pub fn to_state(&self) -> Result<State, &'static str> {
        if self.positions.len() > 1 {
            return Err("more than one position");
        }
        if !self.splits.is_empty() || self.pending.is_some() {
            return Err("a split or a pending end");
        }
        if matches!(self.status, RunStatus::Stopping | RunStatus::Cancelled) {
            return Err("a status only a 0.3 document has");
        }
        let mut nodes = BTreeMap::new();
        for (id, record) in &self.nodes {
            let result = record.to_result().ok_or("an entered gather")?;
            nodes.insert(id.clone(), result);
        }
        let branch = self.positions.first();
        Ok(State {
            format: self.format.clone(),
            semantics: self.semantics.clone(),
            tenant: self.tenant.clone(),
            run_id: self.run_id.clone(),
            status: self.status,
            input: self.input.clone(),
            nodes,
            visits: self.visits.clone(),
            streaks: self.streaks.clone(),
            activations: self.activations,
            position: branch.map(|branch| Position {
                node_id: branch.node_id.clone(),
                activation_id: branch.activation_id.clone(),
                visit: branch.visit,
            }),
            invocation: branch.and_then(|branch| branch.invocation.clone()),
            signals: self.signals.clone(),
            result: self.result.clone(),
            outcome: self.outcome.clone(),
            last_sequence: self.last_sequence,
            last_accepted_at_ms: self.last_accepted_at_ms,
        })
    }
}

// ---------------------------------------------------------------------------
// Events (inbox) — `Envelope.kind` plus canonical payload
// ---------------------------------------------------------------------------

pub mod event_kind {
    pub const RUN_STARTED: &str = "run.started";
    pub const ACTIVITY_RESULT: &str = "activity.result";
    pub const SIGNAL_RECEIVED: &str = "signal.received";
    pub const INVOCATION_RESOLVED: &str = "invocation.resolved";
    /// 0.2: the workflow's `onIntervention` action failed. Consumed with no change.
    pub const ON_INTERVENTION_FAILED: &str = "on-intervention.failed";
    /// 0.3: a request to end the run as `cancelled`.
    pub const RUN_CANCELLED: &str = "run.cancelled";
}

/// 0.3: the record of a cancel request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunCancelled {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// 0.2: the record of an `onIntervention` action that failed: the action, the run
/// status it was telling about, and its error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OnInterventionFailed {
    pub action: String,
    pub status: RunStatus,
    pub error: ErrorInfo,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RunStarted {
    pub tenant: String,
    pub run_id: String,
    pub input: Value,
}

/// The outcome of one physical attempt, appended by `finish_attempt` or `expire_attempt`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActivityResult {
    pub invocation_id: String,
    pub attempt_id: String,
    pub attempt: u32,
    pub status: AttemptStatus,
    /// Success only; defaults to `ok`.
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub output: Value,
    /// Failure and unknown only.
    #[serde(default)]
    pub error: Option<ErrorInfo>,
    /// Failure only: `false` routes straight to `failed` regardless of the retry budget.
    #[serde(default = "ActivityResult::default_retryable")]
    pub retryable: bool,
}

impl ActivityResult {
    fn default_retryable() -> bool {
        true
    }

    /// 0.3: the body a store appends for an `awaited` invocation cancelled before any
    /// worker claimed it (store §2, `commit_turn`): a failure that is not retried, so
    /// the run that kept waiting for it can end. Byte-identical across stores.
    pub fn never_started(invocation_id: &str, attempt: u32) -> Self {
        Self {
            invocation_id: invocation_id.to_string(),
            attempt_id: crate::digest::ids::attempt(invocation_id, attempt),
            attempt,
            status: AttemptStatus::Failure,
            outcome: None,
            output: Value::Null,
            error: Some(ErrorInfo {
                code: "attempt.cancelled".to_string(),
                message: "the step was cancelled before it started".to_string(),
                node_id: None,
                details: Value::Null,
            }),
            retryable: false,
        }
    }

    /// The body every store appends when it expires a lease. Byte-identical across stores.
    pub fn expired(invocation_id: &str, attempt: u32) -> Self {
        Self {
            invocation_id: invocation_id.to_string(),
            attempt_id: crate::digest::ids::attempt(invocation_id, attempt),
            attempt,
            status: AttemptStatus::Expired,
            outcome: None,
            output: Value::Null,
            error: None,
            retryable: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AttemptStatus {
    /// The implementation ran and reported an outcome.
    Success,
    /// The implementation ran and reported that it failed.
    Failure,
    /// The host cannot say whether the effect happened (timeout, killed process).
    Unknown,
    /// The lease ran out with no result; the worker may still be acting.
    Expired,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SignalReceived {
    pub name: String,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub data: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InvocationResolved {
    pub invocation_id: String,
    pub resolution: Resolution,
}

/// An operator's answer for an invocation whose outcome is unknown.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Resolution {
    /// The effect happened; continue with this outcome and output.
    Complete {
        outcome: String,
        #[serde(default)]
        output: Value,
    },
    /// The effect did not happen, or repeating it is acceptable; issue a new attempt.
    Retry,
    /// Give up on the invocation and take the `failed` route.
    Fail { error: ErrorInfo },
}

// ---------------------------------------------------------------------------
// Commands (outbox) — `Command.kind` plus canonical payload
// ---------------------------------------------------------------------------

pub mod command_kind {
    pub const ACTIVITY_SCHEDULE: &str = "activity.schedule";
    pub const ACTIVITY_RETRY: &str = "activity.retry";
    /// 0.3: stop an invocation the run no longer waits for.
    pub const ACTIVITY_CANCEL: &str = "activity.cancel";
}

/// 0.3: asks the host to stop the attempt of an invocation that is out: a loser of a
/// gather, or any open invocation when the run ends. A request, not proof of a stop.
/// Its command ordinal is 0, which no attempt uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CancelActivity {
    pub invocation_id: String,
    pub activation_id: String,
    pub node_id: String,
    /// The attempt that was out when the cancel was decided.
    pub attempt: u32,
    /// Whether the run still waits for the invocation's result: an `unsafe` step a
    /// stopping run keeps (kernel §7.4, Stop). The host then asks the step to stop
    /// but does not fence it out, and reports what it reports; a result the run no
    /// longer waits for is `false`, and the host stops the attempt. Absent means
    /// `false`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub awaited: bool,
}

/// The command ordinal of an `activity.cancel`; attempts count from 1.
pub const CANCEL_ORDINAL: u32 = 0;

/// Creates a logical invocation and authorizes its first attempt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScheduleActivity {
    pub invocation_id: String,
    pub activation_id: String,
    pub node_id: String,
    pub action_id: String,
    pub effect_key: String,
    /// Always 1.
    pub attempt: u32,
    #[serde(with = "u64_str")]
    pub not_before_ms: u64,
    pub input: Value,
    /// The evaluated `params` of a node that has them; absent for one that has none,
    /// whose params are `{}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// Authorizes one more attempt of an existing invocation, with its original input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RetryActivity {
    pub invocation_id: String,
    pub attempt: u32,
    #[serde(with = "u64_str")]
    pub not_before_ms: u64,
}

// ---------------------------------------------------------------------------
// Stable code vocabulary
// ---------------------------------------------------------------------------

/// Codes carried by `Failure`, `Diagnostic`, and `ErrorInfo`. Stable under [`SEMANTICS_VERSION`].
pub mod code {
    // Failure::InvalidInput
    pub const WORKFLOW_INVALID: &str = "workflow.invalid";
    pub const EVENT_INVALID: &str = "event.invalid";
    pub const EVENT_OUT_OF_ORDER: &str = "event.out-of-order";
    pub const EVENT_UNKNOWN_KIND: &str = "event.unknown-kind";
    pub const STATE_INVALID: &str = "state.invalid";
    pub const STATE_MISSING: &str = "state.missing";
    pub const STATE_UNEXPECTED_START: &str = "state.unexpected-start";
    // Failure::IncompatibleVersion
    pub const VERSION_SEMANTICS: &str = "version.semantics";
    pub const VERSION_CODEC: &str = "version.codec";
    pub const VERSION_STATE_FORMAT: &str = "version.state-format";
    pub const WORKFLOW_UNSUPPORTED_EFFECT: &str = "workflow.unsupported-effect";
    // Failure::ResourceLimit
    pub const BUDGET_MICROSTEPS: &str = "budget.microsteps";
    pub const BUDGET_EXPRESSION_OPERATIONS: &str = "budget.expression-operations";
    pub const BUDGET_STATE_BYTES: &str = "budget.state-bytes";
    pub const BUDGET_COMMAND_COUNT: &str = "budget.command-count";
    // Diagnostics (the event is consumed; the decision records why nothing else happened)
    pub const EVENT_IGNORED_TERMINAL: &str = "event.ignored-terminal";
    pub const RESULT_STALE: &str = "result.stale";
    pub const RESOLVE_NOT_APPLICABLE: &str = "resolve.not-applicable";
    pub const SIGNAL_BUFFER_OVERFLOW: &str = "signal.buffer-overflow";
    pub const SIGNAL_OUTCOME_UNROUTED: &str = "signal.outcome-unrouted";
    pub const INVOCATION_UNKNOWN: &str = "invocation.unknown";
    pub const INVOCATION_STUCK: &str = "invocation.stuck";
    pub const ACTIVITY_RETRY_SCHEDULED: &str = "activity.retry-scheduled";
    pub const LOOP_EXHAUSTED: &str = "loop.exhausted";
    /// 0.3: a signal no position waits for was buffered.
    pub const SIGNAL_BUFFERED: &str = "signal.buffered";
    /// 0.3: a `run.cancelled` event was taken.
    pub const RUN_CANCEL_REQUESTED: &str = "run.cancel-requested";
    /// 0.3: a `run.cancelled` event arrived while the run was already stopping.
    pub const RUN_CANCEL_IGNORED: &str = "run.cancel-ignored";
    // ErrorInfo codes produced by the kernel (business-visible failures)
    pub const LIMIT_VISITS_EXCEEDED: &str = "limit.visits-exceeded";
    pub const LIMIT_ACTIVATIONS_EXCEEDED: &str = "limit.activations-exceeded";
    pub const MAPPING_MISSING_PATH: &str = "mapping.missing-path";
    pub const MAPPING_INVALID_OPERAND: &str = "mapping.invalid-operand";
    pub const ACTIVITY_UNDECLARED_OUTCOME: &str = "activity.undeclared-outcome";
    pub const ACTIVITY_ATTEMPTS_EXHAUSTED: &str = "activity.attempts-exhausted";
    pub const ACTIVITY_FAILED: &str = "activity.failed";
    pub const OPERATOR_FAILED: &str = "operator.failed";
    /// 0.2: a `complete` node's output does not fit its outcome's schema.
    pub const OUTPUT_INVALID: &str = "output.invalid";
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canonical;

    const WORKFLOW: &str = r#"{
      "format": "runspore.workflow/0.2",
      "name": "review-loop",
      "start": "build",
      "actions": {
        "build": {"kind": "command", "argv": ["make"], "effect": "idempotent",
                  "outcomes": ["ok", "red"], "retry": {"maxAttempts": 3, "backoffMs": "500"}}
      },
      "nodes": {
        "build": {"kind": "activity", "action": "build",
                  "input": {"repo": {"$get": ["input", "repo"]}},
                  "outcomes": {"ok": "approve", "red": "build", "failed": "broken"}},
        "approve": {"kind": "await-signal", "signal": "approval",
                    "outcomes": {"approved": "done", "rejected": "build"}},
        "done": {"kind": "complete", "output": {"$get": ["nodes", "build", "output"]}},
        "broken": {"kind": "fail", "error": {"code": "build.broken", "message": "build never passed"}}
      }
    }"#;

    #[test]
    fn workflow_document_parses_with_defaults() {
        let bytes = canonical::to_vec(&canonical::parse(WORKFLOW.as_bytes()).unwrap()).unwrap();
        let workflow: Workflow = canonical::decode(&bytes).unwrap();
        assert_eq!(workflow.limits, WorkflowLimits::default());
        assert!(matches!(
            workflow.nodes["approve"],
            Node::AwaitSignal { .. }
        ));
        let policy: ActionPolicy =
            serde_json::from_value(workflow.actions["build"].clone()).unwrap();
        assert_eq!(policy.effect, Effect::Idempotent);
        assert_eq!(policy.retry.max_attempts, 3);
        assert_eq!(policy.retry.backoff_ms, 500);
        assert_eq!(policy.retry.max_backoff_ms, 60_000);
    }

    #[test]
    fn unknown_node_fields_are_rejected() {
        let text = r#"{"kind":"complete","output":null,"extra":1}"#;
        assert!(serde_json::from_str::<Node>(text).is_err());
    }

    #[test]
    fn backoff_doubles_and_caps() {
        let retry = RetryPolicy {
            max_attempts: 9,
            backoff_ms: 1_000,
            max_backoff_ms: 5_000,
        };
        assert_eq!(
            (1..=4).map(|n| retry.delay_after(n)).collect::<Vec<_>>(),
            vec![1_000, 2_000, 4_000, 5_000]
        );
        assert_eq!(retry.delay_after(200), 5_000);
    }

    #[test]
    fn counters_are_canonical_decimal_strings() {
        let retry: RetryPolicy = serde_json::from_str(r#"{"backoffMs":"0"}"#).unwrap();
        assert_eq!(retry.backoff_ms, 0);
        for bad in [
            r#"{"backoffMs":"01"}"#,
            r#"{"backoffMs":5}"#,
            r#"{"backoffMs":"-1"}"#,
            r#"{"backoffMs":"+1"}"#,
            r#"{"backoffMs":"9223372036854775808"}"#,
            r#"{"backoffMs":""}"#,
        ] {
            assert!(serde_json::from_str::<RetryPolicy>(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn state_and_payloads_round_trip_canonically() {
        let state = State {
            format: STATE_FORMAT.into(),
            semantics: SEMANTICS_VERSION.into(),
            tenant: "default".into(),
            run_id: "run_1".into(),
            status: RunStatus::NeedsIntervention,
            input: serde_json::json!({"a": 1}),
            nodes: BTreeMap::from([(
                "build".to_string(),
                NodeResult {
                    visit: 1,
                    outcome: "ok".into(),
                    output: Value::Null,
                },
            )]),
            visits: BTreeMap::from([("build".to_string(), 1)]),
            streaks: BTreeMap::new(),
            activations: 1,
            position: Some(Position {
                node_id: "build".into(),
                activation_id: "build/1".into(),
                visit: 1,
            }),
            invocation: None,
            signals: vec![],
            result: Some(RunResult::Error(ErrorInfo {
                code: "x".into(),
                message: "y".into(),
                node_id: None,
                details: Value::Null,
            })),
            outcome: None,
            last_sequence: 3,
            last_accepted_at_ms: 1_700_000_000_000,
        };
        let bytes = canonical::encode(&state).unwrap();
        assert_eq!(canonical::decode::<State>(&bytes).unwrap(), state);
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains(r#""status":"needs-intervention""#), "{text}");
        assert!(text.contains(r#""result":{"error":{"#), "{text}");
        assert!(text.contains(r#""lastSequence":"3""#), "{text}");

        let resolved: InvocationResolved = serde_json::from_str(
            r#"{"invocationId":"inv_1","resolution":{"action":"complete","outcome":"ok"}}"#,
        )
        .unwrap();
        assert_eq!(
            resolved.resolution,
            Resolution::Complete {
                outcome: "ok".into(),
                output: Value::Null
            }
        );

        let expired = canonical::encode(&ActivityResult::expired("inv_1", 2)).unwrap();
        assert_eq!(
            String::from_utf8(expired).unwrap(),
            r#"{"attempt":2,"attemptId":"inv_1.2","error":null,"invocationId":"inv_1","outcome":null,"output":null,"retryable":true,"status":"expired"}"#
        );
    }
}
