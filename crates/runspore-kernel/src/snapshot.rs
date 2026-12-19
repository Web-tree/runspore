//! Snapshots: the initial state and request check 5 of `spec/kernel.md` 7.1.

use std::collections::BTreeMap;

use runspore_types::canonical;
use runspore_types::digest::ids;
use runspore_types::model::{
    code, InvocationPhase, InvocationState, Node, Position, RunResult, RunStarted, RunStatus,
    State, MAX_BUFFERED_SIGNALS, STATE_FORMAT, STATE_FORMATS,
};
use runspore_types::reducer::Failure;
use serde::Deserialize;
use serde_json::Value;

use crate::failure;
use crate::graph::Graph;

/// The state a `run.started` event creates under `semantics`, before its start node
/// is entered.
pub(crate) fn initial(started: &RunStarted, semantics: &str) -> State {
    State {
        format: STATE_FORMAT.to_string(),
        semantics: semantics.to_string(),
        tenant: started.tenant.clone(),
        run_id: started.run_id.clone(),
        status: RunStatus::Running,
        input: started.input.clone(),
        nodes: BTreeMap::new(),
        visits: BTreeMap::new(),
        streaks: BTreeMap::new(),
        activations: 0,
        position: None,
        invocation: None,
        signals: Vec::new(),
        result: None,
        outcome: None,
        last_sequence: 0,
        last_accepted_at_ms: 0,
    }
}

/// Decodes a canonical snapshot of a run under `semantics`. A `format` this kernel does
/// not know, or a run under other semantics, is reported before the shape is judged,
/// because a later format need not decode as this one. Every format of
/// [`STATE_FORMATS`] decodes, so a newer kernel continues an older kernel's runs. A
/// snapshot that decodes but contradicts itself or the graph is not a state this kernel
/// wrote, and is rejected like an undecodable one.
pub(crate) fn load(bytes: &[u8], semantics: &str, graph: &Graph) -> Result<State, Failure> {
    let value = canonical::parse_canonical(bytes)
        .map_err(|error| failure::invalid(code::STATE_INVALID, format!("snapshot: {error}")))?;
    let found = |field| value.get(field).and_then(Value::as_str);
    if let Some(format) = found("format").filter(|f| !STATE_FORMATS.contains(f)) {
        return Err(failure::incompatible(
            code::VERSION_STATE_FORMAT,
            format!("snapshot format {format:?} is not one of {STATE_FORMATS:?}"),
        ));
    }
    if let Some(recorded) = found("semantics").filter(|s| *s != semantics) {
        return Err(failure::incompatible(
            code::VERSION_STATE_FORMAT,
            format!("snapshot semantics {recorded:?} is not {semantics:?}"),
        ));
    }
    let state = State::deserialize(value)
        .map_err(|error| failure::invalid(code::STATE_INVALID, format!("snapshot: {error}")))?;
    consistent(&state, graph)
        .map_err(|reason| failure::invalid(code::STATE_INVALID, format!("snapshot: {reason}")))?;
    Ok(state)
}

/// The invariants of section 3 that the transition procedures rely on.
fn consistent(state: &State, graph: &Graph) -> Result<(), &'static str> {
    if state.signals.len() > MAX_BUFFERED_SIGNALS {
        return Err("more buffered signals than the buffer holds");
    }
    for (node_id, streak) in &state.streaks {
        let limit = graph
            .node(node_id)
            .and_then(|(_, node)| node.loop_limits())
            .and_then(|limits| limits.get(&streak.outcome));
        if !limit.is_some_and(|limit| (1..=*limit).contains(&streak.count)) {
            return Err("a streak the node's loop limits do not allow");
        }
    }
    if state.status.is_terminal() {
        if state.position.is_some() || state.invocation.is_some() {
            return Err("a terminal state has no position and no invocation");
        }
        if state.status != RunStatus::Completed && state.outcome.is_some() {
            return Err("only a completed state has an outcome");
        }
        return match (state.status, &state.result) {
            (RunStatus::Completed, Some(RunResult::Output(_)))
            | (RunStatus::Failed, Some(RunResult::Error(_))) => Ok(()),
            _ => Err("a terminal state carries the result of its status"),
        };
    }

    if state.result.is_some() {
        return Err("only a terminal state has a result");
    }
    if state.outcome.is_some() {
        return Err("only a completed state has an outcome");
    }
    let Some(position) = &state.position else {
        return Err("a state that is not terminal has a position");
    };
    let Some((_, node)) = graph.node(&position.node_id) else {
        return Err("position names no node of the graph");
    };
    if position.visit == 0 || state.visits.get(&position.node_id) != Some(&position.visit) {
        return Err("position.visit is not the node's visit count");
    }
    if position.activation_id != ids::activation(&position.node_id, position.visit) {
        return Err("position.activationId is not <nodeId>/<visit>");
    }

    match (state.status, node, &state.invocation) {
        (RunStatus::Waiting, Node::AwaitSignal { .. }, None) => Ok(()),
        (RunStatus::Running, Node::Activity { action, .. }, Some(invocation))
            if invocation.state == InvocationPhase::Scheduled =>
        {
            owned_by(invocation, position, action, state)
        }
        (RunStatus::NeedsIntervention, Node::Activity { action, .. }, Some(invocation))
            if invocation.state == InvocationPhase::Unknown =>
        {
            owned_by(invocation, position, action, state)
        }
        (RunStatus::NeedsIntervention, Node::Activity { action, .. }, Some(invocation))
            if invocation.state == InvocationPhase::Stuck =>
        {
            if !graph.parks_stuck_steps() {
                return Err("only a 0.2 document has stuck steps");
            }
            owned_by(invocation, position, action, state)
        }
        _ => Err("status, position and invocation do not agree"),
    }
}

/// The invocation belongs to the activation the run is parked at.
fn owned_by(
    invocation: &InvocationState,
    position: &Position,
    action: &str,
    state: &State,
) -> Result<(), &'static str> {
    let derived = ids::invocation(&state.tenant, &state.run_id, &position.activation_id);
    if invocation.node_id != position.node_id
        || invocation.activation_id != position.activation_id
        || invocation.action_id != action
        || invocation.invocation_id != derived
    {
        return Err("invocation does not belong to the position's activation");
    }
    if invocation.attempt == 0 {
        return Err("invocation.attempt starts at 1");
    }
    if invocation.error.is_some() != (invocation.state == InvocationPhase::Stuck) {
        return Err("exactly a stuck invocation keeps an error");
    }
    Ok(())
}
