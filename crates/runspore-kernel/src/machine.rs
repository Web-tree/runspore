//! Dispatch and procedures: `spec/kernel.md` 7.2–7.5.
//!
//! A [`Machine`] owns a working copy of the state. A failure drops the machine, so
//! nothing of a failed transition survives.
//!
//! The state holds one position per open branch. A document below 0.3 has at most
//! one, and every procedure below acts on the position it is given, so such a
//! document's decisions are what they were before positions became a list. A 0.3
//! document adds splits, gathers, cancellation and the `stopping` status.

use std::collections::BTreeMap;

use runspore_types::digest::{self, ids};
use runspore_types::model::{
    code, command_kind, u64_str, ActionPolicy, ActivityResult, Arrival, Arrivals, AttemptStatus,
    Branch, BufferedSignal, CancelActivity, ErrorInfo, InvocationPhase, InvocationResolved,
    InvocationState, Node, NodeRecord, PendingEnd, Resolution, RetryActivity, Route, RunCancelled,
    RunResult, RunState, RunStatus, ScheduleActivity, SignalReceived, SplitInstance, Streak,
    CANCEL_ORDINAL, MAX_BUFFERED_SIGNALS, OUTCOME_EXHAUSTED, OUTCOME_FAILED, OUTCOME_OK,
    OUTCOME_RECEIVED, OUTCOME_UNMET,
};
use runspore_types::reducer::{Command, Decision, Diagnostic, Envelope, Failure, Limits};
use serde::Serialize;
use serde_json::Value;

use crate::event::Event;
use crate::failure::{self, object};
use crate::graph::Graph;
use crate::mapping::{self, Context};
use crate::snapshot;
use runspore_types::parallel::Losers;

const MESSAGE_VISITS_EXCEEDED: &str = "node visit limit exceeded";
const MESSAGE_ACTIVATIONS_EXCEEDED: &str = "run activation limit exceeded";
const MESSAGE_MISSING_PATH: &str = "mapping path does not resolve";
const MESSAGE_INVALID_OPERAND: &str = "mapping operand has the wrong type";
const MESSAGE_UNDECLARED_OUTCOME: &str = "activity reported an undeclared outcome";
const MESSAGE_ATTEMPTS_EXHAUSTED: &str = "activity attempts exhausted";
const MESSAGE_ACTIVITY_FAILED: &str = "activity failed";

/// `reason` values of a `resolve.not-applicable` diagnostic.
const REASON_MISMATCH: &str = "invocation-mismatch";
const REASON_NOT_UNKNOWN: &str = "invocation-not-unknown";
const REASON_OUTCOME_UNDECLARED: &str = "outcome-undeclared";

/// Which position a procedure acts on. A position keeps this identity while it moves
/// from node to node: the split instance it belongs to and its branch name, both
/// `None` for the one position outside every split.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Who {
    split: Option<String>,
    branch: Option<String>,
}

impl Who {
    const TOP: Who = Who {
        split: None,
        branch: None,
    };

    fn of(branch: &Branch) -> Self {
        Self {
            split: branch.split.clone(),
            branch: branch.branch.clone(),
        }
    }
}

/// What a procedure leaves for its caller to do: nothing, or end the run `failed`
/// with this error (a limit, a mapping error, a `fail` node, or a step that gave up
/// with no `failed` route in a document that does not park it).
#[derive(Debug, Clone, PartialEq)]
enum Flow {
    Continue,
    Fail(ErrorInfo),
}

/// What routing a node leaves to do: enter the next node at the same position, or
/// nothing more (the position split, arrived, dropped, or the run must fail).
enum Step<'a> {
    Enter(&'a str),
    Done(Flow),
}

/// The node a position is parked at, as *Route* needs it: the visit, the routes and
/// the loop limits.
struct Routes<'a> {
    node_id: &'a str,
    visit: u32,
    outcomes: &'a BTreeMap<String, Route>,
    loop_limits: Option<&'a BTreeMap<String, u32>>,
}

/// The activity a position is parked at: its routes and its action's policy.
struct Activity<'a> {
    node_id: &'a str,
    routes: Routes<'a>,
    policy: &'a ActionPolicy,
}

/// The await-signal node a position is parked at: its routes and the signal name it
/// waits for.
struct Waiter<'a> {
    node_id: &'a str,
    routes: Routes<'a>,
    signal: &'a str,
}

pub(crate) struct Machine<'a> {
    graph: &'a Graph,
    limits: Limits,
    state: RunState,
    commands: Vec<Command>,
    diagnostics: Vec<Diagnostic>,
    microsteps: u64,
    operations: u64,
}

impl<'a> Machine<'a> {
    pub(crate) fn new(graph: &'a Graph, limits: Limits, state: RunState) -> Self {
        Self {
            graph,
            limits,
            state,
            commands: Vec::new(),
            diagnostics: Vec::new(),
            microsteps: 0,
            operations: 0,
        }
    }

    /// Bookkeeping (7.2), then dispatch by event kind (7.3). A terminal state
    /// consumes every event without any other change.
    pub(crate) fn apply(&mut self, envelope: &Envelope, event: Event) -> Result<(), Failure> {
        self.state.last_sequence = envelope.sequence;
        self.state.last_accepted_at_ms =
            self.state.last_accepted_at_ms.max(envelope.accepted_at_ms);

        if self.state.status.is_terminal() {
            let details = object([("kind", Value::String(envelope.kind.clone()))]);
            return self.diagnose(code::EVENT_IGNORED_TERMINAL, None, details);
        }
        let flow = match event {
            Event::Started(_) => {
                self.state.positions.push(Branch {
                    node_id: self.graph.start().to_string(),
                    activation_id: String::new(),
                    visit: 0,
                    invocation: None,
                    split: None,
                    branch: None,
                });
                self.enter(&Who::TOP, self.graph.start(), None, None)?
            }
            Event::Signal(signal) => self.on_signal(envelope, signal)?,
            Event::Result(result) => self.on_result(result)?,
            Event::Resolved(resolved) => self.on_resolved(resolved)?,
            Event::Cancelled(cancelled) => self.on_cancelled(cancelled)?,
            Event::Noted => Flow::Continue,
        };
        if let Flow::Fail(error) = flow {
            self.end_failed(error);
        }
        if !self.state.status.is_terminal() {
            self.state.status = snapshot::status_of(&self.state);
        }
        Ok(())
    }

    /// Result checks (7.5), in order: command count, state bytes, expression operations.
    pub(crate) fn finish(self) -> Result<Decision, Failure> {
        let command_count = u64::try_from(self.commands.len()).unwrap_or(u64::MAX);
        if command_count > u64::from(self.limits.max_command_count) {
            return Err(failure::resource(
                code::BUDGET_COMMAND_COUNT,
                format!(
                    "{command_count} commands exceed the budget of {}",
                    self.limits.max_command_count
                ),
            ));
        }
        let snapshot = snapshot::encode(&self.state)?;
        let state_bytes = u64::try_from(snapshot.len()).unwrap_or(u64::MAX);
        if state_bytes > u64::from(self.limits.max_state_bytes) {
            return Err(failure::resource(
                code::BUDGET_STATE_BYTES,
                format!(
                    "snapshot of {state_bytes} bytes exceeds the budget of {}",
                    self.limits.max_state_bytes
                ),
            ));
        }
        if self.operations > u64::from(self.limits.expression_operations) {
            return Err(failure::resource(
                code::BUDGET_EXPRESSION_OPERATIONS,
                format!(
                    "{} expression operations exceed the budget of {}",
                    self.operations, self.limits.expression_operations
                ),
            ));
        }
        Ok(Decision {
            snapshot_digest: digest::state(&snapshot),
            snapshot,
            commands: self.commands,
            diagnostics: self.diagnostics,
        })
    }

    // -----------------------------------------------------------------------
    // Positions
    // -----------------------------------------------------------------------

    fn index(&self, who: &Who) -> Option<usize> {
        self.state
            .positions
            .iter()
            .position(|branch| branch.split == who.split && branch.branch == who.branch)
    }

    fn branch(&self, who: &Who) -> Result<&Branch, Failure> {
        self.index(who)
            .map(|index| &self.state.positions[index])
            .ok_or_else(|| failure::invariant("a procedure acts on a position that is gone"))
    }

    fn branch_mut(&mut self, who: &Who) -> Result<&mut Branch, Failure> {
        let index = self
            .index(who)
            .ok_or_else(|| failure::invariant("a procedure acts on a position that is gone"))?;
        Ok(&mut self.state.positions[index])
    }

    /// The position whose invocation has `invocation_id`, whatever its phase.
    fn holder(&self, invocation_id: &str) -> Option<&Branch> {
        self.state.positions.iter().find(|branch| {
            branch
                .invocation
                .as_ref()
                .is_some_and(|invocation| invocation.invocation_id == invocation_id)
        })
    }

    /// Whether the position `who` lies inside the split instance `key`, directly or
    /// through nested splits.
    fn belongs<'s>(&'s self, mut split: Option<&'s str>, key: &str) -> bool {
        while let Some(current) = split {
            if current == key {
                return true;
            }
            split = self
                .state
                .splits
                .get(current)
                .and_then(|instance| instance.parent.as_deref());
        }
        false
    }

    // -----------------------------------------------------------------------
    // Dispatch
    // -----------------------------------------------------------------------

    /// A signal the parked waiter waits for is taken directly, so a full buffer never
    /// starves it. Any other signal is appended, or dropped when the buffer is full.
    /// With several positions (0.3) the waiter is the one position waiting at an
    /// await-signal node of that name; P12 allows at most one.
    fn on_signal(&mut self, envelope: &Envelope, signal: SignalReceived) -> Result<Flow, Failure> {
        let arrived = BufferedSignal {
            event_id: envelope.event_id.clone(),
            sequence: envelope.sequence,
            name: signal.name,
            outcome: signal.outcome,
            data: signal.data,
        };
        let waiting = self.state.positions.iter().find(|branch| {
            branch.invocation.is_none()
                && matches!(
                    self.graph.node(&branch.node_id),
                    Some((_, Node::AwaitSignal { signal, .. })) if *signal == arrived.name
                )
        });
        if let Some(branch) = waiting {
            let who = Who::of(branch);
            let waiter = self.waiter(&who)?;
            return match self.take(&waiter, arrived)? {
                Some(step) => self.advance(&who, waiter.node_id, step),
                None => Ok(Flow::Continue),
            };
        }
        if self.state.signals.len() >= MAX_BUFFERED_SIGNALS {
            let details = object([("eventId", Value::String(arrived.event_id))]);
            self.diagnose(code::SIGNAL_BUFFER_OVERFLOW, None, details)?;
            return Ok(Flow::Continue);
        }
        if self.graph.is_0_3() {
            let details = object([
                ("eventId", Value::String(arrived.event_id.clone())),
                ("name", Value::String(arrived.name.clone())),
            ]);
            self.diagnose(code::SIGNAL_BUFFERED, None, details)?;
        }
        self.state.signals.push(arrived);
        Ok(Flow::Continue)
    }

    /// A result applies only to the attempt the state authorizes; anything else is stale.
    fn on_result(&mut self, result: ActivityResult) -> Result<Flow, Failure> {
        let current = self.holder(&result.invocation_id);
        let applies = current.is_some_and(|branch| {
            let invocation = branch.invocation.as_ref();
            invocation.is_some_and(|invocation| {
                invocation.attempt == result.attempt
                    && invocation.state == InvocationPhase::Scheduled
            })
        });
        if !applies {
            let node = current.map(|branch| branch.node_id.clone());
            let details = object([
                ("invocationId", Value::String(result.invocation_id)),
                ("attempt", Value::from(result.attempt)),
            ]);
            self.diagnose(code::RESULT_STALE, node.as_deref(), details)?;
            return Ok(Flow::Continue);
        }
        let who = Who::of(current.ok_or_else(|| failure::invariant("a result without a holder"))?);
        let activity = self.activity(&who)?;
        if self.state.pending.is_some() {
            return self.settle_result(&who, &activity, result);
        }

        let retry = &activity.policy.retry;
        match result.status {
            AttemptStatus::Success => {
                let outcome = result.outcome.unwrap_or_else(|| OUTCOME_OK.to_string());
                if activity.policy.outcomes.contains(&outcome) {
                    self.complete(&who, &activity, outcome, result.output)
                } else {
                    let details = object([("outcome", Value::String(outcome))]);
                    self.fail_invocation(
                        &who,
                        &activity,
                        kernel_error(
                            code::ACTIVITY_UNDECLARED_OUTCOME,
                            MESSAGE_UNDECLARED_OUTCOME,
                            details,
                        ),
                        true,
                    )
                }
            }
            AttemptStatus::Failure => {
                if result.retryable && result.attempt < retry.max_attempts {
                    self.retry(&who, &activity, retry.delay_after(result.attempt))
                } else {
                    let error = result.error.unwrap_or_else(|| {
                        kernel_error(code::ACTIVITY_FAILED, MESSAGE_ACTIVITY_FAILED, Value::Null)
                    });
                    self.fail_invocation(&who, &activity, error, true)
                }
            }
            AttemptStatus::Unknown | AttemptStatus::Expired => {
                let status = Value::String(status_name(result.status).to_string());
                let exhausted = result.attempt >= retry.max_attempts;
                // 0.3: attempts used up by unknown results park the position for a
                // person, as an effect that must not be repeated does at once. Running
                // out of attempts is not proof that the effect did not happen.
                if !activity.policy.effect.repeatable() || (exhausted && self.graph.is_0_3()) {
                    self.park(
                        &who,
                        &activity,
                        result.invocation_id,
                        result.attempt,
                        status,
                    )
                } else if !exhausted {
                    self.retry(&who, &activity, retry.delay_after(result.attempt))
                } else {
                    self.fail_invocation(
                        &who,
                        &activity,
                        kernel_error(
                            code::ACTIVITY_ATTEMPTS_EXHAUSTED,
                            MESSAGE_ATTEMPTS_EXHAUSTED,
                            object([("lastStatus", status)]),
                        ),
                        true,
                    )
                }
            }
        }
    }

    /// An unknown result of an invocation that must not be repeated parks its position
    /// for a person.
    fn park(
        &mut self,
        who: &Who,
        activity: &Activity<'a>,
        invocation_id: String,
        attempt: u32,
        status: Value,
    ) -> Result<Flow, Failure> {
        if let Some(invocation) = self.branch_mut(who)?.invocation.as_mut() {
            invocation.state = InvocationPhase::Unknown;
        }
        let details = object([
            ("invocationId", Value::String(invocation_id)),
            ("attempt", Value::from(attempt)),
            ("status", status),
        ]);
        self.diagnose(code::INVOCATION_UNKNOWN, Some(activity.node_id), details)?;
        Ok(Flow::Continue)
    }

    /// A result while the run is `stopping` (0.3): a known result is recorded and
    /// routes nowhere, an unknown one parks the position (execution §5).
    fn settle_result(
        &mut self,
        who: &Who,
        activity: &Activity<'a>,
        result: ActivityResult,
    ) -> Result<Flow, Failure> {
        let visit = activity.routes.visit;
        match result.status {
            AttemptStatus::Success => {
                let outcome = result.outcome.unwrap_or_else(|| OUTCOME_OK.to_string());
                self.settle(who, NodeRecord::routed(visit, outcome, result.output))
            }
            AttemptStatus::Failure => {
                let mut error = result.error.unwrap_or_else(|| {
                    kernel_error(code::ACTIVITY_FAILED, MESSAGE_ACTIVITY_FAILED, Value::Null)
                });
                error.node_id = Some(activity.node_id.to_string());
                self.settle(
                    who,
                    NodeRecord::routed(visit, OUTCOME_FAILED, failed_output(&error)?),
                )
            }
            AttemptStatus::Unknown | AttemptStatus::Expired => {
                let status = Value::String(status_name(result.status).to_string());
                self.park(who, activity, result.invocation_id, result.attempt, status)
            }
        }
    }

    /// A resolution applies only to an invocation whose outcome is unknown or stuck.
    fn on_resolved(&mut self, resolved: InvocationResolved) -> Result<Flow, Failure> {
        let current = self.holder(&resolved.invocation_id);
        let refusal = match current.and_then(|branch| branch.invocation.as_ref()) {
            None => Some(REASON_MISMATCH),
            Some(invocation) if invocation.state == InvocationPhase::Scheduled => {
                Some(REASON_NOT_UNKNOWN)
            }
            Some(_) => None,
        };
        if let Some(reason) = refusal {
            let node = current.map(|branch| branch.node_id.clone());
            return self.not_applicable(resolved.invocation_id, node.as_deref(), reason);
        }
        let branch = current.ok_or_else(|| failure::invariant("a resolution without a holder"))?;
        let who = Who::of(branch);
        let kept = branch
            .invocation
            .as_ref()
            .and_then(|invocation| invocation.error.clone());
        let activity = self.activity(&who)?;
        let stopping = self.state.pending.is_some();
        match resolved.resolution {
            Resolution::Complete { outcome, output } => {
                if !activity.policy.outcomes.contains(&outcome) {
                    return self.not_applicable(
                        resolved.invocation_id,
                        Some(activity.node_id),
                        REASON_OUTCOME_UNDECLARED,
                    );
                }
                if stopping {
                    let record = NodeRecord::routed(activity.routes.visit, outcome, output);
                    self.settle(&who, record)
                } else {
                    self.complete(&who, &activity, outcome, output)
                }
            }
            Resolution::Retry => self.retry(&who, &activity, 0),
            Resolution::Fail { error } => {
                if stopping {
                    let mut error = error;
                    error.node_id = Some(activity.node_id.to_string());
                    let record = NodeRecord::routed(
                        activity.routes.visit,
                        OUTCOME_FAILED,
                        failed_output(&error)?,
                    );
                    return self.settle(&who, record);
                }
                match kept {
                    Some(kept) => Ok(Flow::Fail(kept)),
                    None => self.fail_invocation(&who, &activity, error, false),
                }
            }
        }
    }

    /// 0.3: a cancel request ends the run as `cancelled`, or holds it `stopping` while
    /// an invocation that must not be repeated is out. A second request while stopping
    /// changes nothing.
    fn on_cancelled(&mut self, cancelled: RunCancelled) -> Result<Flow, Failure> {
        let reason = cancelled.reason.map_or(Value::Null, Value::String);
        if self.state.pending.is_some() {
            self.diagnose(code::RUN_CANCEL_IGNORED, None, object([("reason", reason)]))?;
            return Ok(Flow::Continue);
        }
        self.diagnose(
            code::RUN_CANCEL_REQUESTED,
            None,
            object([("reason", reason)]),
        )?;
        self.stop(PendingEnd {
            status: RunStatus::Cancelled,
            error: None,
        })?;
        Ok(Flow::Continue)
    }

    fn not_applicable(
        &mut self,
        invocation_id: String,
        node_id: Option<&str>,
        reason: &str,
    ) -> Result<Flow, Failure> {
        let details = object([
            ("invocationId", Value::String(invocation_id)),
            ("reason", Value::String(reason.to_string())),
        ]);
        self.diagnose(code::RESOLVE_NOT_APPLICABLE, node_id, details)?;
        Ok(Flow::Continue)
    }

    // -----------------------------------------------------------------------
    // Procedures
    // -----------------------------------------------------------------------

    /// Enter (7.4) at the position `who`: admit the node against the graph limits,
    /// count the visit, then act by node kind. Only a consumed signal continues the
    /// loop. `from` names the node whose just-recorded result routed here; `None` for
    /// the start node and for a gather, which gets its `arrivals` instead.
    fn enter(
        &mut self,
        who: &Who,
        first: &'a str,
        from: Option<&'a str>,
        arrivals: Option<Arrivals>,
    ) -> Result<Flow, Failure> {
        let graph = self.graph;
        let mut target = first;
        let mut from = from;
        let mut arrivals = arrivals;
        loop {
            self.count_microstep()?;
            let Some((node_id, node)) = graph.node(target) else {
                return Err(failure::invariant(format!(
                    "route to {target:?}, which names no node"
                )));
            };

            let visits = self.state.visits.get(node_id).copied().unwrap_or(0);
            if visits >= graph.limits().max_visits_per_node {
                return Ok(Flow::Fail(node_error(
                    code::LIMIT_VISITS_EXCEEDED,
                    MESSAGE_VISITS_EXCEEDED,
                    node_id,
                    Value::Null,
                )));
            }
            if self.state.activations >= graph.limits().max_activations {
                return Ok(Flow::Fail(node_error(
                    code::LIMIT_ACTIVATIONS_EXCEEDED,
                    MESSAGE_ACTIVATIONS_EXCEEDED,
                    node_id,
                    Value::Null,
                )));
            }
            let (Some(visit), Some(activations)) =
                (visits.checked_add(1), self.state.activations.checked_add(1))
            else {
                return Err(failure::invariant("visit counter beyond the graph limits"));
            };
            self.state.visits.insert(node_id.to_string(), visit);
            self.state.activations = activations;
            let branch = self.branch_mut(who)?;
            branch.node_id = node_id.to_string();
            branch.activation_id = ids::activation(node_id, visit);
            branch.visit = visit;
            branch.invocation = None;
            let arrivals = arrivals.take();
            if let Some(arrivals) = &arrivals {
                self.state.nodes.insert(
                    node_id.to_string(),
                    NodeRecord {
                        visit,
                        outcome: None,
                        output: None,
                        arrivals: Some(arrivals.clone()),
                    },
                );
            }

            match node {
                Node::Activity {
                    action,
                    input,
                    params,
                    ..
                } => {
                    let input =
                        match self.evaluate(input, "input", node_id, from, arrivals.as_ref())? {
                            Ok(input) => input,
                            Err(error) => return Ok(Flow::Fail(error)),
                        };
                    let params = match params {
                        Some(params) => {
                            match self.evaluate(
                                params,
                                "params",
                                node_id,
                                from,
                                arrivals.as_ref(),
                            )? {
                                Ok(params) => Some(params),
                                Err(error) => return Ok(Flow::Fail(error)),
                            }
                        }
                        None => None,
                    };
                    self.schedule(who, action, input, params)?;
                    return Ok(Flow::Continue);
                }
                Node::AwaitSignal { .. } => match self.consume(who)? {
                    Some(Step::Enter(next)) => {
                        from = Some(node_id);
                        target = next;
                    }
                    Some(Step::Done(flow)) => return Ok(flow),
                    None => return Ok(Flow::Continue),
                },
                Node::Complete {
                    output, outcome, ..
                } => {
                    let output =
                        match self.evaluate(output, "output", node_id, from, arrivals.as_ref())? {
                            Ok(output) => output,
                            Err(error) => return Ok(Flow::Fail(error)),
                        };
                    let ending = outcome.as_deref().unwrap_or(OUTCOME_OK);
                    let schema = self.graph.ending_schema(ending);
                    if let Some(Err(misfit)) =
                        schema.map(|schema| runspore_schema::fit(ending, schema, &output))
                    {
                        return Ok(Flow::Fail(node_error(
                            code::OUTPUT_INVALID,
                            &misfit.message(),
                            node_id,
                            misfit.details(),
                        )));
                    }
                    self.state.status = RunStatus::Completed;
                    self.state.result = Some(RunResult::Output(output));
                    // `ok` is the default: the state never spells it.
                    self.state.outcome = outcome.clone().filter(|o| o != OUTCOME_OK);
                    self.state.positions.clear();
                    self.state.splits.clear();
                    return Ok(Flow::Continue);
                }
                Node::Fail { error, .. } => {
                    let mut error = error.clone();
                    error.node_id = Some(node_id.to_string());
                    return Ok(Flow::Fail(error));
                }
                Node::Drop => {
                    return Err(failure::invariant("a drop node is never entered"));
                }
            }
        }
    }

    /// Enters the node a step names, or leaves the position where routing put it.
    fn advance(&mut self, who: &Who, from: &'a str, step: Step<'a>) -> Result<Flow, Failure> {
        match step {
            Step::Enter(target) => self.enter(who, target, Some(from), None),
            Step::Done(flow) => Ok(flow),
        }
    }

    /// Creates the invocation of a freshly entered activity and authorizes attempt 1.
    fn schedule(
        &mut self,
        who: &Who,
        action: &str,
        input: Value,
        params: Option<Value>,
    ) -> Result<(), Failure> {
        let branch = self.branch(who)?;
        let (node_id, activation_id) = (branch.node_id.clone(), branch.activation_id.clone());
        let input_digest = digest::body(&failure::to_vec(&input)?);
        let invocation_id = ids::invocation(&self.state.tenant, &self.state.run_id, &activation_id);
        let payload = ScheduleActivity {
            invocation_id: invocation_id.clone(),
            activation_id: activation_id.clone(),
            node_id: node_id.clone(),
            action_id: action.to_string(),
            effect_key: ids::effect_key(&invocation_id),
            attempt: 1,
            not_before_ms: self.state.last_accepted_at_ms,
            input,
            params,
        };
        self.command(&activation_id, 1, command_kind::ACTIVITY_SCHEDULE, &payload)?;
        self.branch_mut(who)?.invocation = Some(InvocationState {
            invocation_id,
            activation_id,
            node_id,
            action_id: action.to_string(),
            attempt: 1,
            state: InvocationPhase::Scheduled,
            input_digest,
            error: None,
        });
        Ok(())
    }

    /// Consume (7.4), at the await-signal node the position is parked at: take matching
    /// signals earliest first until one routes.
    fn consume(&mut self, who: &Who) -> Result<Option<Step<'a>>, Failure> {
        let waiter = self.waiter(who)?;
        loop {
            let Some(index) = self
                .state
                .signals
                .iter()
                .position(|buffered| buffered.name == waiter.signal)
            else {
                return Ok(None);
            };
            let taken = self.state.signals.remove(index);
            if let Some(step) = self.take(&waiter, taken)? {
                return Ok(Some(step));
            }
        }
    }

    /// The await-signal node the position `who` is parked at.
    fn waiter(&self, who: &Who) -> Result<Waiter<'a>, Failure> {
        let branch = self.branch(who)?;
        let Some((
            node_id,
            Node::AwaitSignal {
                signal,
                outcomes,
                loop_limits,
                ..
            },
        )) = self.graph.node(&branch.node_id)
        else {
            return Err(failure::invariant(
                "a waiting position is not at an await-signal node",
            ));
        };
        Ok(Waiter {
            node_id,
            routes: Routes {
                node_id,
                visit: branch.visit,
                outcomes,
                loop_limits: loop_limits.as_ref(),
            },
            signal,
        })
    }

    /// Takes one signal at the waiter for one microstep: it either routes the node and
    /// returns the step to take, or is dropped with `signal.outcome-unrouted`. A
    /// reserved outcome name routes nothing: `exhausted` from 0.2, and in 0.3 also
    /// `failed` and `unmet`.
    fn take(
        &mut self,
        waiter: &Waiter<'a>,
        taken: BufferedSignal,
    ) -> Result<Option<Step<'a>>, Failure> {
        self.count_microstep()?;
        let outcome = taken
            .outcome
            .unwrap_or_else(|| OUTCOME_RECEIVED.to_string());
        let reserved = if self.graph.is_0_3() {
            self.graph.reserved(&outcome)
        } else {
            outcome == OUTCOME_EXHAUSTED && self.graph.reserves_exhausted()
        };
        if reserved || !waiter.routes.outcomes.contains_key(&outcome) {
            let details = object([
                ("eventId", Value::String(taken.event_id)),
                ("outcome", Value::String(outcome)),
            ]);
            self.diagnose(code::SIGNAL_OUTCOME_UNROUTED, Some(waiter.node_id), details)?;
            return Ok(None);
        }
        let who = Who {
            split: self.branch_at(waiter.node_id)?.split.clone(),
            branch: self.branch_at(waiter.node_id)?.branch.clone(),
        };
        self.route(&who, &waiter.routes, outcome, taken.data)
            .map(Some)
    }

    /// The position parked at `node_id`; at most one position is ever at a node.
    fn branch_at(&self, node_id: &str) -> Result<&Branch, Failure> {
        self.state
            .positions
            .iter()
            .find(|branch| branch.node_id == node_id)
            .ok_or_else(|| failure::invariant("no position at the routed node"))
    }

    /// Route (7.4): records the node's result, counts its streak when the node has loop
    /// limits, and follows the outcome's route, or the `exhausted` route once the
    /// outcome's limit is used up.
    fn route(
        &mut self,
        who: &Who,
        routes: &Routes<'a>,
        outcome: String,
        output: Value,
    ) -> Result<Step<'a>, Failure> {
        let node_id = routes.node_id;
        let arrivals = self
            .state
            .nodes
            .get(node_id)
            .filter(|record| record.visit == routes.visit)
            .and_then(|record| record.arrivals.clone());
        self.state.nodes.insert(
            node_id.to_string(),
            NodeRecord {
                visit: routes.visit,
                outcome: Some(outcome.clone()),
                output: Some(output),
                arrivals,
            },
        );
        let mut taken = outcome.as_str();
        if let Some(limits) = routes.loop_limits {
            match limits.get(&outcome) {
                Some(&limit) => {
                    let count = self
                        .state
                        .streaks
                        .get(node_id)
                        .filter(|streak| streak.outcome == outcome)
                        .map_or(0, |streak| streak.count);
                    if count >= limit {
                        self.state.streaks.remove(node_id);
                        let details = object([
                            ("outcome", Value::String(outcome.clone())),
                            ("limit", Value::from(limit)),
                        ]);
                        self.diagnose(code::LOOP_EXHAUSTED, Some(node_id), details)?;
                        taken = OUTCOME_EXHAUSTED;
                    } else {
                        let streak = Streak {
                            outcome: outcome.clone(),
                            count: count + 1,
                        };
                        self.state.streaks.insert(node_id.to_string(), streak);
                    }
                }
                None => {
                    self.state.streaks.remove(node_id);
                }
            }
        }
        let Some(route) = routes.outcomes.get(taken) else {
            return Err(failure::invariant(format!(
                "node {node_id:?} has no route for {taken:?}"
            )));
        };
        self.follow(who, node_id, taken, route)
    }

    /// Follows one route out of `source` at the position `who`: a split enters every
    /// target, a route into the position's gather is an arrival, a route to a `drop`
    /// node ends the branch, and any other route is entered at the same position.
    fn follow(
        &mut self,
        who: &Who,
        source: &'a str,
        outcome: &str,
        route: &'a Route,
    ) -> Result<Step<'a>, Failure> {
        let target = match route {
            Route::Many(_) => return self.split(who, source, outcome).map(Step::Done),
            Route::One(target) => target.as_str(),
        };
        let instance = self
            .branch(who)?
            .split
            .as_deref()
            .and_then(|key| self.state.splits.get(key));
        if let Some(instance) = instance {
            if target == instance.gather {
                let record =
                    self.state.nodes.get(source).ok_or_else(|| {
                        failure::invariant("an arrival from a node with no record")
                    })?;
                let arrival = Arrival {
                    outcome: record.outcome.clone().unwrap_or_default(),
                    output: record.output.clone().unwrap_or(Value::Null),
                };
                return self.arrive(who, Some(arrival)).map(Step::Done);
            }
            if matches!(self.graph.node(target), Some((_, Node::Drop))) {
                return self.arrive(who, None).map(Step::Done);
            }
        }
        if matches!(self.graph.node(target), Some((_, Node::Drop))) {
            return Err(failure::invariant(
                "a route to a drop node from outside a region",
            ));
        }
        let Some((target, _)) = self.graph.node(target) else {
            return Err(failure::invariant(format!(
                "route to {target:?}, which names no node"
            )));
        };
        Ok(Step::Enter(target))
    }

    /// Takes a split (parallel §4.2): the position becomes one branch per target,
    /// entered in array order. Every target is entered or none: when entering one
    /// fails, the state goes back to before the split and the failure is left to the
    /// caller, so no command of the split is emitted.
    fn split(&mut self, who: &Who, source: &'a str, outcome: &str) -> Result<Flow, Failure> {
        let saved = (
            self.state.clone(),
            self.commands.len(),
            self.diagnostics.len(),
        );
        let Some(definition) = self.graph.split(source, outcome) else {
            return Err(failure::invariant(format!(
                "no split at {source:?} for {outcome:?}"
            )));
        };
        let index = self
            .index(who)
            .ok_or_else(|| failure::invariant("a split at a position that is gone"))?;
        let parent = self.state.positions[index].clone();
        let visit = self.state.visits.get(source).copied().unwrap_or(0);
        let key = SplitInstance::key(source, visit);
        self.state.splits.insert(
            key.clone(),
            SplitInstance {
                node_id: source.to_string(),
                visit,
                outcome: outcome.to_string(),
                gather: definition.gather.clone(),
                targets: definition.targets.clone(),
                parent: parent.split.clone(),
                branch: parent.branch.clone(),
                arrivals: BTreeMap::new(),
            },
        );
        let branches = definition.targets.iter().map(|target| Branch {
            node_id: target.clone(),
            activation_id: String::new(),
            visit: 0,
            invocation: None,
            split: Some(key.clone()),
            branch: Some(target.clone()),
        });
        self.state.positions.splice(index..=index, branches);
        for target in &definition.targets {
            let who = Who {
                split: Some(key.clone()),
                branch: Some(target.clone()),
            };
            let Some((target, _)) = self.graph.node(target) else {
                return Err(failure::invariant("a split target names no node"));
            };
            // An earlier target can reach the gather at once (an await-signal that
            // takes a buffered signal), and a gather that decides discards the branches
            // still open: this one is a loser before it was entered.
            if self.index(&who).is_none() {
                continue;
            }
            if let Flow::Fail(error) = self.enter(&who, target, Some(source), None)? {
                self.state = saved.0;
                self.commands.truncate(saved.1);
                self.diagnostics.truncate(saved.2);
                return Ok(Flow::Fail(error));
            }
        }
        Ok(Flow::Continue)
    }

    /// A branch reached its gather (an arrival) or a `drop` node (`None`). The gather
    /// then decides (parallel §4.5): met enters it, unmet takes its `unmet` route, and
    /// either way the losers are discarded and their invocations cancelled.
    fn arrive(&mut self, who: &Who, arrival: Option<Arrival>) -> Result<Flow, Failure> {
        let index = self
            .index(who)
            .ok_or_else(|| failure::invariant("an arrival from a position that is gone"))?;
        let branch = self.state.positions.remove(index);
        let (Some(key), Some(name)) = (branch.split, branch.branch) else {
            return Err(failure::invariant("an arrival from outside every split"));
        };
        let Some(instance) = self.state.splits.get_mut(&key) else {
            return Err(failure::invariant(
                "an arrival at a split instance that is gone",
            ));
        };
        instance.arrivals.insert(name, arrival);
        let instance = instance.clone();
        let Some(definition) = self.graph.split(&instance.node_id, &instance.outcome) else {
            return Err(failure::invariant("a split instance of no split"));
        };

        let count = definition.branch_count();
        let open = instance
            .targets
            .iter()
            .filter(|target| !instance.arrivals.contains_key(*target))
            .count();
        let arrived = u32::try_from(
            instance
                .arrivals
                .values()
                .filter(|arrival| arrival.is_some())
                .count(),
        )
        .unwrap_or(u32::MAX);
        let (met, unmet) = if definition.need == count {
            let met = instance
                .targets
                .iter()
                .all(|target| match instance.arrivals.get(target) {
                    Some(Some(_)) => true,
                    Some(None) => definition.optional.contains(target),
                    None => false,
                });
            let unmet = instance.arrivals.iter().any(|(target, arrival)| {
                arrival.is_none() && !definition.optional.contains(target)
            });
            (met, unmet)
        } else {
            let open = u32::try_from(open).unwrap_or(u32::MAX);
            (
                arrived >= definition.need,
                arrived.saturating_add(open) < definition.need,
            )
        };
        if (definition.losers == Losers::Wait && open > 0) || (!met && !unmet) {
            return Ok(Flow::Continue);
        }

        // Decided. Losers are discarded in position order, nested branches with
        // them, and each open invocation gets a cancel command.
        let before = self.state.positions[..index]
            .iter()
            .filter(|other| !self.belongs(other.split.as_deref(), &key))
            .count();
        let losers: Vec<Branch> = self
            .state
            .positions
            .iter()
            .filter(|other| self.belongs(other.split.as_deref(), &key))
            .cloned()
            .collect();
        for loser in &losers {
            if let Some(invocation) = &loser.invocation {
                self.cancel(invocation, false)?;
            }
        }
        let gone: Vec<String> = self
            .state
            .splits
            .keys()
            .filter(|other| self.belongs(Some(other), &key))
            .cloned()
            .collect();
        self.state
            .positions
            .retain(|other| !losers.iter().any(|loser| loser == other));
        for other in gone {
            self.state.splits.remove(&other);
        }

        let gather_who = Who {
            split: instance.parent.clone(),
            branch: instance.branch.clone(),
        };
        self.state.positions.insert(
            before,
            Branch {
                node_id: instance.gather.clone(),
                activation_id: String::new(),
                visit: 0,
                invocation: None,
                split: instance.parent.clone(),
                branch: instance.branch.clone(),
            },
        );
        let Some((gather, node)) = self.graph.node(&instance.gather) else {
            return Err(failure::invariant("a gather that names no node"));
        };
        if met {
            return self.enter(&gather_who, gather, None, Some(instance.arrivals));
        }
        let visit = self.state.visits.get(gather).copied().unwrap_or(0);
        self.state.nodes.insert(
            gather.to_string(),
            NodeRecord {
                visit,
                outcome: Some(OUTCOME_UNMET.to_string()),
                output: Some(Value::Null),
                arrivals: Some(instance.arrivals),
            },
        );
        let Some(route) = node
            .outcomes()
            .and_then(|outcomes| outcomes.get(OUTCOME_UNMET))
        else {
            return Err(failure::invariant(format!(
                "gather {gather:?} can miss its need and routes no {OUTCOME_UNMET:?}"
            )));
        };
        let step = self.follow(&gather_who, gather, OUTCOME_UNMET, route)?;
        self.advance(&gather_who, gather, step)
    }

    /// A success: clear the invocation, route the node, enter where it leads.
    fn complete(
        &mut self,
        who: &Who,
        activity: &Activity<'a>,
        outcome: String,
        output: Value,
    ) -> Result<Flow, Failure> {
        self.branch_mut(who)?.invocation = None;
        let step = self.route(who, &activity.routes, outcome, output)?;
        self.advance(who, activity.node_id, step)
    }

    /// Retry (7.4): authorize the next attempt of the same invocation. The delay
    /// counts from logical now.
    fn retry(
        &mut self,
        who: &Who,
        activity: &Activity<'a>,
        delay_ms: u64,
    ) -> Result<Flow, Failure> {
        let now = self.state.last_accepted_at_ms;
        let Some(not_before_ms) = now
            .checked_add(delay_ms)
            .filter(|time| *time <= u64_str::MAX)
        else {
            return Err(failure::resource(
                crate::code::BUDGET_COUNTER_RANGE,
                "retry time exceeds 2^63 - 1",
            ));
        };
        let Some(invocation) = self.branch_mut(who)?.invocation.as_mut() else {
            return Err(failure::invariant("retry without an invocation"));
        };
        let Some(attempt) = invocation.attempt.checked_add(1) else {
            return Err(failure::resource(
                crate::code::BUDGET_COUNTER_RANGE,
                "attempt number exceeds its range",
            ));
        };
        invocation.attempt = attempt;
        invocation.state = InvocationPhase::Scheduled;
        invocation.error = None;
        let payload = RetryActivity {
            invocation_id: invocation.invocation_id.clone(),
            attempt,
            not_before_ms,
        };
        let activation_id = invocation.activation_id.clone();
        self.command(
            &activation_id,
            attempt,
            command_kind::ACTIVITY_RETRY,
            &payload,
        )?;
        let details = object([("attempt", Value::from(attempt))]);
        self.diagnose(
            code::ACTIVITY_RETRY_SCHEDULED,
            Some(activity.node_id),
            details,
        )?;
        Ok(Flow::Continue)
    }

    /// Fail the invocation (7.4): take the node's `failed` route when it has one.
    /// Otherwise a 0.2 document parks the step as stuck when `may_park`, and anything
    /// else ends the run with the error.
    fn fail_invocation(
        &mut self,
        who: &Who,
        activity: &Activity<'a>,
        mut error: ErrorInfo,
        may_park: bool,
    ) -> Result<Flow, Failure> {
        error.node_id = Some(activity.node_id.to_string());
        if !activity.routes.outcomes.contains_key(OUTCOME_FAILED) {
            if may_park && self.graph.parks_stuck_steps() {
                return self.stick(who, activity, error);
            }
            self.branch_mut(who)?.invocation = None;
            return Ok(Flow::Fail(error));
        }
        self.branch_mut(who)?.invocation = None;
        let output = failed_output(&error)?;
        let step = self.route(who, &activity.routes, OUTCOME_FAILED.to_string(), output)?;
        self.advance(who, activity.node_id, step)
    }

    /// A stuck step (7.4): the invocation keeps its error and waits for a person.
    fn stick(
        &mut self,
        who: &Who,
        activity: &Activity<'a>,
        error: ErrorInfo,
    ) -> Result<Flow, Failure> {
        let Some(invocation) = self.branch_mut(who)?.invocation.as_mut() else {
            return Err(failure::invariant("a stuck step without an invocation"));
        };
        let details = object([
            (
                "invocationId",
                Value::String(invocation.invocation_id.clone()),
            ),
            ("attempt", Value::from(invocation.attempt)),
            (
                "error",
                serde_json::to_value(&error)
                    .map_err(|cause| failure::invariant(format!("error is not JSON: {cause}")))?,
            ),
        ]);
        invocation.state = InvocationPhase::Stuck;
        invocation.error = Some(error);
        self.diagnose(code::INVOCATION_STUCK, Some(activity.node_id), details)?;
        Ok(Flow::Continue)
    }

    /// The run must end `failed` with `error`. A 0.3 document stops every other
    /// branch first and may hold `stopping`; an older document ends at once.
    fn end_failed(&mut self, error: ErrorInfo) {
        if self.graph.is_0_3() {
            // A cancel command's payload is canonical by construction; the only way
            // `stop` fails is an unencodable error, which `Flow::Fail` never carries.
            if let Err(failure) = self.stop(PendingEnd {
                status: RunStatus::Failed,
                error: Some(error.clone()),
            }) {
                debug_assert!(false, "stop failed: {failure}");
                self.terminate(error);
            }
        } else {
            self.terminate(error);
        }
    }

    /// Terminal `failed` at once: the error becomes the result; positions clear.
    fn terminate(&mut self, error: ErrorInfo) {
        self.end(PendingEnd {
            status: RunStatus::Failed,
            error: Some(error),
        });
    }

    /// 0.3: ends the run with `end`, or holds it `stopping` while an invocation that
    /// must not be repeated is out (execution §5). Every open invocation gets a cancel command,
    /// in position order.
    fn stop(&mut self, end: PendingEnd) -> Result<(), Failure> {
        let mut kept = Vec::new();
        for branch in self.state.positions.clone() {
            let Some(invocation) = &branch.invocation else {
                continue;
            };
            let irreversible = self
                .graph
                .node_policy(&branch.node_id)
                .is_some_and(|policy| !policy.effect.repeatable());
            self.cancel(invocation, irreversible)?;
            if irreversible {
                kept.push(branch);
            }
        }
        if kept.is_empty() {
            self.end(end);
        } else {
            // No gather decides again, but the kept positions keep their split and
            // branch, and the split instances stay until `end`: that pair is how a
            // result finds its position (`index`), and two kept positions must not
            // look alike.
            self.state.positions = kept;
            self.state.pending = Some(end);
        }
        Ok(())
    }

    /// During `stopping`, a known result of a kept invocation is recorded and the
    /// position is gone; the last one ends the run.
    fn settle(&mut self, who: &Who, record: NodeRecord) -> Result<Flow, Failure> {
        let index = self
            .index(who)
            .ok_or_else(|| failure::invariant("a settled position that is gone"))?;
        let branch = self.state.positions.remove(index);
        self.state.nodes.insert(branch.node_id, record);
        if self.state.positions.is_empty() {
            let Some(end) = self.state.pending.take() else {
                return Err(failure::invariant("settling without a pending end"));
            };
            self.end(end);
        }
        Ok(Flow::Continue)
    }

    /// Ends the run: the status, the result it carries, and no position left.
    fn end(&mut self, end: PendingEnd) {
        self.state.status = end.status;
        self.state.result = end.error.map(RunResult::Error);
        self.state.positions.clear();
        self.state.splits.clear();
        self.state.pending = None;
    }

    /// Emits the cancel command for an invocation that is out; `awaited` when the run
    /// keeps waiting for its result.
    fn cancel(&mut self, invocation: &InvocationState, awaited: bool) -> Result<(), Failure> {
        let payload = CancelActivity {
            invocation_id: invocation.invocation_id.clone(),
            activation_id: invocation.activation_id.clone(),
            node_id: invocation.node_id.clone(),
            attempt: invocation.attempt,
            awaited,
        };
        self.command(
            &invocation.activation_id,
            CANCEL_ORDINAL,
            command_kind::ACTIVITY_CANCEL,
            &payload,
        )
    }

    /// Evaluates a node's mapping, its `field`; `from` reads the recorded result of
    /// the node that routed here and `arrivals` is what a gather's branches
    /// delivered. A mapping error is returned for the run to end with.
    fn evaluate(
        &mut self,
        mapping: &Value,
        field: &str,
        node_id: &str,
        from: Option<&str>,
        arrivals: Option<&Arrivals>,
    ) -> Result<Result<Value, ErrorInfo>, Failure> {
        let context = Context {
            input: &self.state.input,
            nodes: &self.state.nodes,
            run_id: &self.state.run_id,
            tenant: &self.state.tenant,
            from: from
                .and_then(|id| self.state.nodes.get_key_value(id))
                .map(|(id, result)| (id.as_str(), result)),
            arrivals,
        };
        let error = match mapping::evaluate(mapping, &context, &mut self.operations) {
            Ok(value) => return Ok(Ok(value)),
            Err(mapping::Error::Unencodable(error)) => return Err(failure::unencodable(error)),
            Err(error) => error,
        };
        let message = match error {
            mapping::Error::MissingPath(_) => MESSAGE_MISSING_PATH,
            _ => MESSAGE_INVALID_OPERAND,
        };
        let details = error.details(&[Value::String(field.to_string())]);
        Ok(Err(node_error(error.code(), message, node_id, details)))
    }

    /// The activity node the position `who` is parked at.
    fn activity(&self, who: &Who) -> Result<Activity<'a>, Failure> {
        let branch = self.branch(who)?;
        let Some((
            node_id,
            Node::Activity {
                action,
                outcomes,
                loop_limits,
                ..
            },
        )) = self.graph.node(&branch.node_id)
        else {
            return Err(failure::invariant("an invocation outside an activity node"));
        };
        let Some(policy) = self.graph.policy(action) else {
            return Err(failure::invariant("an activity without an action policy"));
        };
        Ok(Activity {
            node_id,
            routes: Routes {
                node_id,
                visit: branch.visit,
                outcomes,
                loop_limits: loop_limits.as_ref(),
            },
            policy,
        })
    }

    fn count_microstep(&mut self) -> Result<(), Failure> {
        self.microsteps = self.microsteps.saturating_add(1);
        if self.microsteps > u64::from(self.limits.microsteps) {
            return Err(failure::resource(
                code::BUDGET_MICROSTEPS,
                format!(
                    "more than {} microsteps in one transition",
                    self.limits.microsteps
                ),
            ));
        }
        Ok(())
    }

    /// `ordinal` is the attempt the command authorizes, or 0 for a cancel.
    fn command<T: Serialize>(
        &mut self,
        activation_id: &str,
        ordinal: u32,
        kind: &str,
        payload: &T,
    ) -> Result<(), Failure> {
        let command_id = ids::command(
            &self.state.tenant,
            &self.state.run_id,
            activation_id,
            ordinal,
        );
        self.commands.push(Command {
            command_id,
            activation_id: activation_id.to_string(),
            kind: kind.to_string(),
            payload: failure::encode(payload)?,
        });
        Ok(())
    }

    /// `node_id` is the position's node when the diagnostic concerns it.
    fn diagnose(
        &mut self,
        code: &str,
        node_id: Option<&str>,
        details: Value,
    ) -> Result<(), Failure> {
        self.diagnostics.push(Diagnostic {
            code: code.to_string(),
            node_id: node_id.map(str::to_string),
            details: failure::to_vec(&details)?,
        });
        Ok(())
    }
}

/// `{"error": <error>}`: the output a `failed` route carries.
fn failed_output(error: &ErrorInfo) -> Result<Value, Failure> {
    let error = serde_json::to_value(error)
        .map_err(|cause| failure::invariant(format!("error is not JSON: {cause}")))?;
    Ok(object([("error", error)]))
}

fn kernel_error(code: &str, message: &str, details: Value) -> ErrorInfo {
    ErrorInfo {
        code: code.to_string(),
        message: message.to_string(),
        node_id: None,
        details,
    }
}

fn node_error(code: &str, message: &str, node_id: &str, details: Value) -> ErrorInfo {
    ErrorInfo {
        node_id: Some(node_id.to_string()),
        ..kernel_error(code, message, details)
    }
}

fn status_name(status: AttemptStatus) -> &'static str {
    match status {
        AttemptStatus::Success => "success",
        AttemptStatus::Failure => "failure",
        AttemptStatus::Unknown => "unknown",
        AttemptStatus::Expired => "expired",
    }
}
