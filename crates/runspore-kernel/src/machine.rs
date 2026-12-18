//! Dispatch and procedures: `spec/kernel.md` 7.2–7.5.
//!
//! A [`Machine`] owns a working copy of the state. A failure drops the machine, so
//! nothing of a failed transition survives.

use std::collections::BTreeMap;

use runspore_types::digest::{self, ids};
use runspore_types::model::{
    code, command_kind, u64_str, ActionPolicy, ActivityResult, AttemptStatus, BufferedSignal,
    ErrorInfo, InvocationPhase, InvocationResolved, InvocationState, Node, NodeResult, Position,
    Resolution, RetryActivity, RunResult, RunStatus, ScheduleActivity, SignalReceived, State,
    Streak, MAX_BUFFERED_SIGNALS, OUTCOME_EXHAUSTED, OUTCOME_FAILED, OUTCOME_OK, OUTCOME_RECEIVED,
};
use runspore_types::reducer::{Command, Decision, Diagnostic, Envelope, Failure, Limits};
use serde::Serialize;
use serde_json::Value;

use crate::event::Event;
use crate::failure::{self, object};
use crate::graph::Graph;
use crate::mapping::{self, Context};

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

/// The node the run is parked at, as *Route* needs it: the visit, the routes and the
/// loop limits.
struct Routes<'a> {
    node_id: &'a str,
    visit: u32,
    outcomes: &'a BTreeMap<String, String>,
    loop_limits: Option<&'a BTreeMap<String, u32>>,
}

/// The activity the run is parked at: its routes and its action's policy.
struct Activity<'a> {
    node_id: &'a str,
    routes: Routes<'a>,
    policy: &'a ActionPolicy,
}

/// The await-signal node the run is parked at: its routes and the signal name it
/// waits for.
struct Waiter<'a> {
    node_id: &'a str,
    routes: Routes<'a>,
    signal: &'a str,
}

pub(crate) struct Machine<'a> {
    graph: &'a Graph,
    limits: Limits,
    state: State,
    commands: Vec<Command>,
    diagnostics: Vec<Diagnostic>,
    microsteps: u64,
    operations: u64,
}

impl<'a> Machine<'a> {
    pub(crate) fn new(graph: &'a Graph, limits: Limits, state: State) -> Self {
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
        match event {
            Event::Started(_) => self.enter(self.graph.start(), None),
            Event::Signal(signal) => self.on_signal(envelope, signal),
            Event::Result(result) => self.on_result(result),
            Event::Resolved(resolved) => self.on_resolved(resolved),
            Event::Noted => Ok(()),
        }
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
        let snapshot = failure::encode(&self.state)?;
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

    /// A signal the parked waiter waits for is taken directly, so a full buffer never
    /// starves it. Any other signal is appended, or dropped when the buffer is full.
    fn on_signal(&mut self, envelope: &Envelope, signal: SignalReceived) -> Result<(), Failure> {
        let arrived = BufferedSignal {
            event_id: envelope.event_id.clone(),
            sequence: envelope.sequence,
            name: signal.name,
            outcome: signal.outcome,
            data: signal.data,
        };
        if self.state.status == RunStatus::Waiting {
            let waiter = self.waiter()?;
            if arrived.name == waiter.signal {
                return match self.take(&waiter, arrived)? {
                    Some(target) => self.enter(target, Some(waiter.node_id)),
                    None => Ok(()),
                };
            }
        }
        if self.state.signals.len() >= MAX_BUFFERED_SIGNALS {
            let details = object([("eventId", Value::String(arrived.event_id))]);
            return self.diagnose(code::SIGNAL_BUFFER_OVERFLOW, None, details);
        }
        self.state.signals.push(arrived);
        Ok(())
    }

    /// A result applies only to the attempt the state authorizes; anything else is stale.
    fn on_result(&mut self, result: ActivityResult) -> Result<(), Failure> {
        let current = self
            .state
            .invocation
            .as_ref()
            .filter(|invocation| invocation.invocation_id == result.invocation_id);
        let applies = current.is_some_and(|invocation| {
            invocation.attempt == result.attempt && invocation.state == InvocationPhase::Scheduled
        });
        if !applies {
            let node = current.map(|invocation| invocation.node_id.clone());
            let details = object([
                ("invocationId", Value::String(result.invocation_id)),
                ("attempt", Value::from(result.attempt)),
            ]);
            return self.diagnose(code::RESULT_STALE, node.as_deref(), details);
        }

        let activity = self.activity()?;
        let retry = &activity.policy.retry;
        match result.status {
            AttemptStatus::Success => {
                let outcome = result.outcome.unwrap_or_else(|| OUTCOME_OK.to_string());
                if activity.policy.outcomes.contains(&outcome) {
                    self.complete(&activity, outcome, result.output)
                } else {
                    let details = object([("outcome", Value::String(outcome))]);
                    self.fail_invocation(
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
                    self.retry(&activity, retry.delay_after(result.attempt))
                } else {
                    let error = result.error.unwrap_or_else(|| {
                        kernel_error(code::ACTIVITY_FAILED, MESSAGE_ACTIVITY_FAILED, Value::Null)
                    });
                    self.fail_invocation(&activity, error, true)
                }
            }
            AttemptStatus::Unknown | AttemptStatus::Expired => {
                let status = Value::String(status_name(result.status).to_string());
                if !activity.policy.effect.repeatable() {
                    if let Some(invocation) = self.state.invocation.as_mut() {
                        invocation.state = InvocationPhase::Unknown;
                    }
                    self.state.status = RunStatus::NeedsIntervention;
                    let details = object([
                        ("invocationId", Value::String(result.invocation_id)),
                        ("attempt", Value::from(result.attempt)),
                        ("status", status),
                    ]);
                    self.diagnose(code::INVOCATION_UNKNOWN, Some(activity.node_id), details)
                } else if result.attempt < retry.max_attempts {
                    self.retry(&activity, retry.delay_after(result.attempt))
                } else {
                    self.fail_invocation(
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

    /// A resolution applies only to the current invocation while its outcome is unknown.
    fn on_resolved(&mut self, resolved: InvocationResolved) -> Result<(), Failure> {
        let current = self
            .state
            .invocation
            .as_ref()
            .filter(|invocation| invocation.invocation_id == resolved.invocation_id);
        let refusal = match current {
            None => Some(REASON_MISMATCH),
            Some(invocation) if invocation.state == InvocationPhase::Scheduled => {
                Some(REASON_NOT_UNKNOWN)
            }
            Some(_) => None,
        };
        if let Some(reason) = refusal {
            let node = current.map(|invocation| invocation.node_id.clone());
            return self.not_applicable(resolved.invocation_id, node.as_deref(), reason);
        }

        let activity = self.activity()?;
        let kept = current.and_then(|invocation| invocation.error.clone());
        match resolved.resolution {
            Resolution::Complete { outcome, output } => {
                if activity.policy.outcomes.contains(&outcome) {
                    self.complete(&activity, outcome, output)
                } else {
                    self.not_applicable(
                        resolved.invocation_id,
                        Some(activity.node_id),
                        REASON_OUTCOME_UNDECLARED,
                    )
                }
            }
            Resolution::Retry => self.retry(&activity, 0),
            Resolution::Fail { error } => match kept {
                Some(kept) => {
                    self.terminate(kept);
                    Ok(())
                }
                None => self.fail_invocation(&activity, error, false),
            },
        }
    }

    fn not_applicable(
        &mut self,
        invocation_id: String,
        node_id: Option<&str>,
        reason: &str,
    ) -> Result<(), Failure> {
        let details = object([
            ("invocationId", Value::String(invocation_id)),
            ("reason", Value::String(reason.to_string())),
        ]);
        self.diagnose(code::RESOLVE_NOT_APPLICABLE, node_id, details)
    }

    /// Enter (7.4): admit the node against the graph limits, count the visit, then
    /// act by node kind. Only a consumed signal continues the loop. `from` names the
    /// node whose just-recorded result routed here; `None` for the start node.
    fn enter(&mut self, first: &'a str, from: Option<&'a str>) -> Result<(), Failure> {
        let graph = self.graph;
        let mut target = first;
        let mut from = from;
        loop {
            self.count_microstep()?;
            let Some((node_id, node)) = graph.node(target) else {
                return Err(failure::invariant(format!(
                    "route to {target:?}, which names no node"
                )));
            };

            let visits = self.state.visits.get(node_id).copied().unwrap_or(0);
            if visits >= graph.limits().max_visits_per_node {
                self.terminate(node_error(
                    code::LIMIT_VISITS_EXCEEDED,
                    MESSAGE_VISITS_EXCEEDED,
                    node_id,
                    Value::Null,
                ));
                return Ok(());
            }
            if self.state.activations >= graph.limits().max_activations {
                self.terminate(node_error(
                    code::LIMIT_ACTIVATIONS_EXCEEDED,
                    MESSAGE_ACTIVATIONS_EXCEEDED,
                    node_id,
                    Value::Null,
                ));
                return Ok(());
            }
            let (Some(visit), Some(activations)) =
                (visits.checked_add(1), self.state.activations.checked_add(1))
            else {
                return Err(failure::invariant("visit counter beyond the graph limits"));
            };
            self.state.visits.insert(node_id.to_string(), visit);
            self.state.activations = activations;
            let position = Position {
                node_id: node_id.to_string(),
                activation_id: ids::activation(node_id, visit),
                visit,
            };

            match node {
                Node::Activity {
                    action,
                    input,
                    params,
                    ..
                } => {
                    let Some(input) = self.evaluate(input, "input", node_id, from)? else {
                        return Ok(());
                    };
                    let params = match params {
                        Some(params) => match self.evaluate(params, "params", node_id, from)? {
                            Some(params) => Some(params),
                            None => return Ok(()),
                        },
                        None => None,
                    };
                    return self.schedule(position, action, input, params);
                }
                Node::AwaitSignal { .. } => {
                    self.state.position = Some(position);
                    self.state.status = RunStatus::Waiting;
                    self.state.invocation = None;
                    match self.consume()? {
                        Some(next) => {
                            from = Some(node_id);
                            target = next;
                        }
                        None => return Ok(()),
                    }
                }
                Node::Complete { output, outcome } => {
                    let Some(output) = self.evaluate(output, "output", node_id, from)? else {
                        return Ok(());
                    };
                    let ending = node.ending().unwrap_or(OUTCOME_OK);
                    let schema = self.graph.ending_schema(ending);
                    if let Some(Err(misfit)) =
                        schema.map(|schema| runspore_schema::fit(ending, schema, &output))
                    {
                        self.terminate(node_error(
                            code::OUTPUT_INVALID,
                            &misfit.message(),
                            node_id,
                            misfit.details(),
                        ));
                        return Ok(());
                    }
                    self.state.status = RunStatus::Completed;
                    self.state.result = Some(RunResult::Output(output));
                    // `ok` is the default: the state never spells it.
                    self.state.outcome = outcome.clone().filter(|o| o != OUTCOME_OK);
                    self.state.position = None;
                    return Ok(());
                }
                Node::Fail { error } => {
                    let mut error = error.clone();
                    error.node_id = Some(node_id.to_string());
                    self.terminate(error);
                    return Ok(());
                }
            }
        }
    }

    /// Creates the invocation of a freshly entered activity and authorizes attempt 1.
    fn schedule(
        &mut self,
        position: Position,
        action: &str,
        input: Value,
        params: Option<Value>,
    ) -> Result<(), Failure> {
        let input_digest = digest::body(&failure::to_vec(&input)?);
        let invocation_id = ids::invocation(
            &self.state.tenant,
            &self.state.run_id,
            &position.activation_id,
        );
        let payload = ScheduleActivity {
            invocation_id: invocation_id.clone(),
            activation_id: position.activation_id.clone(),
            node_id: position.node_id.clone(),
            action_id: action.to_string(),
            effect_key: ids::effect_key(&invocation_id),
            attempt: 1,
            not_before_ms: self.state.last_accepted_at_ms,
            input,
            params,
        };
        self.command(
            &position.activation_id,
            1,
            command_kind::ACTIVITY_SCHEDULE,
            &payload,
        )?;
        self.state.invocation = Some(InvocationState {
            invocation_id,
            activation_id: position.activation_id.clone(),
            node_id: position.node_id.clone(),
            action_id: action.to_string(),
            attempt: 1,
            state: InvocationPhase::Scheduled,
            input_digest,
            error: None,
        });
        self.state.position = Some(position);
        self.state.status = RunStatus::Running;
        Ok(())
    }

    /// Consume (7.4), at the await-signal node the run is parked at: take matching
    /// signals earliest first until one routes. Returns the node to enter, if any.
    fn consume(&mut self) -> Result<Option<&'a str>, Failure> {
        let waiter = self.waiter()?;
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
            if let Some(target) = self.take(&waiter, taken)? {
                return Ok(Some(target));
            }
        }
    }

    /// The await-signal node a waiting run is parked at.
    fn waiter(&self) -> Result<Waiter<'a>, Failure> {
        let graph = self.graph;
        let Some(position) = &self.state.position else {
            return Err(failure::invariant("a waiting run has no position"));
        };
        let Some((
            node_id,
            Node::AwaitSignal {
                signal,
                outcomes,
                loop_limits,
                ..
            },
        )) = graph.node(&position.node_id)
        else {
            return Err(failure::invariant(
                "a waiting run is not at an await-signal node",
            ));
        };
        Ok(Waiter {
            node_id,
            routes: Routes {
                node_id,
                visit: position.visit,
                outcomes,
                loop_limits: loop_limits.as_ref(),
            },
            signal,
        })
    }

    /// Takes one signal at the waiter for one microstep: it either routes the node and
    /// returns the node to enter, or is dropped with `signal.outcome-unrouted`. In a 0.2
    /// document no signal takes the `exhausted` route.
    fn take(
        &mut self,
        waiter: &Waiter<'a>,
        taken: BufferedSignal,
    ) -> Result<Option<&'a str>, Failure> {
        self.count_microstep()?;
        let outcome = taken
            .outcome
            .unwrap_or_else(|| OUTCOME_RECEIVED.to_string());
        let reserved = outcome == OUTCOME_EXHAUSTED && self.graph.reserves_exhausted();
        if reserved || !waiter.routes.outcomes.contains_key(&outcome) {
            let details = object([
                ("eventId", Value::String(taken.event_id)),
                ("outcome", Value::String(outcome)),
            ]);
            self.diagnose(code::SIGNAL_OUTCOME_UNROUTED, Some(waiter.node_id), details)?;
            return Ok(None);
        }
        self.route(&waiter.routes, outcome, taken.data).map(Some)
    }

    /// Route (7.4): records the node's result, counts its streak when the node has loop
    /// limits, and returns the node to enter: the outcome's route, or the `exhausted`
    /// route once the outcome's limit is used up.
    fn route(
        &mut self,
        routes: &Routes<'a>,
        outcome: String,
        output: Value,
    ) -> Result<&'a str, Failure> {
        let node_id = routes.node_id;
        self.state.nodes.insert(
            node_id.to_string(),
            NodeResult {
                visit: routes.visit,
                outcome: outcome.clone(),
                output,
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
        match routes.outcomes.get(taken) {
            Some(target) => Ok(target.as_str()),
            None => Err(failure::invariant(format!(
                "node {node_id:?} has no route for {taken:?}"
            ))),
        }
    }

    /// A success: clear the invocation, route the node, enter where it leads.
    fn complete(
        &mut self,
        activity: &Activity<'a>,
        outcome: String,
        output: Value,
    ) -> Result<(), Failure> {
        self.state.invocation = None;
        let target = self.route(&activity.routes, outcome, output)?;
        self.enter(target, Some(activity.node_id))
    }

    /// Retry (7.4): authorize the next attempt of the same invocation. The delay
    /// counts from logical now.
    fn retry(&mut self, activity: &Activity<'a>, delay_ms: u64) -> Result<(), Failure> {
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
        let Some(invocation) = self.state.invocation.as_mut() else {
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
        self.state.status = RunStatus::Running;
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
        )
    }

    /// Fail the invocation (7.4): take the node's `failed` route when it has one.
    /// Otherwise a 0.2 document parks the step as stuck when `may_park`, and anything
    /// else ends the run with the error.
    fn fail_invocation(
        &mut self,
        activity: &Activity<'a>,
        mut error: ErrorInfo,
        may_park: bool,
    ) -> Result<(), Failure> {
        error.node_id = Some(activity.node_id.to_string());
        if !activity.routes.outcomes.contains_key(OUTCOME_FAILED) {
            if may_park && self.graph.parks_stuck_steps() {
                return self.stick(activity, error);
            }
            self.terminate(error);
            return Ok(());
        }
        self.state.invocation = None;
        let error = serde_json::to_value(&error)
            .map_err(|cause| failure::invariant(format!("error is not JSON: {cause}")))?;
        let output = object([("error", error)]);
        let target = self.route(&activity.routes, OUTCOME_FAILED.to_string(), output)?;
        self.enter(target, Some(activity.node_id))
    }

    /// A stuck step (7.4): the invocation keeps its error and waits for a person.
    fn stick(&mut self, activity: &Activity<'a>, error: ErrorInfo) -> Result<(), Failure> {
        let Some(invocation) = self.state.invocation.as_mut() else {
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
        self.state.status = RunStatus::NeedsIntervention;
        self.diagnose(code::INVOCATION_STUCK, Some(activity.node_id), details)
    }

    /// Terminal `failed`: the error becomes the result; position and invocation clear.
    fn terminate(&mut self, error: ErrorInfo) {
        self.state.status = RunStatus::Failed;
        self.state.result = Some(RunResult::Error(error));
        self.state.position = None;
        self.state.invocation = None;
    }

    /// Evaluates a node's mapping, its `field`; `from` reads the recorded result of
    /// the node that routed here. A mapping error ends the run and yields `None`.
    fn evaluate(
        &mut self,
        mapping: &Value,
        field: &str,
        node_id: &str,
        from: Option<&str>,
    ) -> Result<Option<Value>, Failure> {
        let context = Context {
            input: &self.state.input,
            nodes: &self.state.nodes,
            run_id: &self.state.run_id,
            tenant: &self.state.tenant,
            from: from
                .and_then(|id| self.state.nodes.get_key_value(id))
                .map(|(id, result)| (id.as_str(), result)),
        };
        let error = match mapping::evaluate(mapping, &context, &mut self.operations) {
            Ok(value) => return Ok(Some(value)),
            Err(mapping::Error::Unencodable(error)) => return Err(failure::unencodable(error)),
            Err(error) => error,
        };
        let message = match error {
            mapping::Error::MissingPath(_) => MESSAGE_MISSING_PATH,
            _ => MESSAGE_INVALID_OPERAND,
        };
        let details = error.details(&[Value::String(field.to_string())]);
        self.terminate(node_error(error.code(), message, node_id, details));
        Ok(None)
    }

    fn activity(&self) -> Result<Activity<'a>, Failure> {
        let graph = self.graph;
        let Some(position) = &self.state.position else {
            return Err(failure::invariant("an invocation without a position"));
        };
        let Some((
            node_id,
            Node::Activity {
                action,
                outcomes,
                loop_limits,
                ..
            },
        )) = graph.node(&position.node_id)
        else {
            return Err(failure::invariant("an invocation outside an activity node"));
        };
        let Some(policy) = graph.policy(action) else {
            return Err(failure::invariant("an activity without an action policy"));
        };
        Ok(Activity {
            node_id,
            routes: Routes {
                node_id,
                visit: position.visit,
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

    /// `ordinal` is the attempt the command authorizes.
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
