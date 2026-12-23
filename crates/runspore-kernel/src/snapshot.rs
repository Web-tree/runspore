//! Snapshots: the initial state and request check 5 of `spec/kernel.md` 7.1.
//!
//! The kernel works on a [`RunState`] for every document. A 0.1 or 0.2 document's
//! snapshot is written and read as the older [`State`] (`runspore.state/0.1`), so its
//! bytes never change; a 0.3 document's snapshot is the [`RunState`] itself
//! (`runspore.state/0.2`).

use std::collections::BTreeMap;

use runspore_types::canonical;
use runspore_types::digest::ids;
use runspore_types::model::{
    code, Branch, InvocationPhase, InvocationState, Node, RunResult, RunStarted, RunState,
    RunStatus, State, MAX_BUFFERED_SIGNALS, STATE_FORMAT, STATE_FORMATS, STATE_FORMAT_0_2,
};
use runspore_types::reducer::Failure;
use serde::Deserialize;
use serde_json::Value;

use crate::failure;
use crate::graph::Graph;

/// The state format a document's snapshots use.
pub(crate) fn format_for(graph: &Graph) -> &'static str {
    if graph.is_0_3() {
        STATE_FORMAT_0_2
    } else {
        STATE_FORMAT
    }
}

/// The state a `run.started` event creates under `semantics`, before its start node
/// is entered.
pub(crate) fn initial(started: &RunStarted, semantics: &str, graph: &Graph) -> RunState {
    RunState {
        format: format_for(graph).to_string(),
        semantics: semantics.to_string(),
        tenant: started.tenant.clone(),
        run_id: started.run_id.clone(),
        status: RunStatus::Running,
        input: started.input.clone(),
        nodes: BTreeMap::new(),
        visits: BTreeMap::new(),
        streaks: BTreeMap::new(),
        activations: 0,
        positions: Vec::new(),
        splits: BTreeMap::new(),
        pending: None,
        signals: Vec::new(),
        result: None,
        outcome: None,
        last_sequence: 0,
        last_accepted_at_ms: 0,
    }
}

/// The canonical bytes of a state, in the format its `format` names.
pub(crate) fn encode(state: &RunState) -> Result<Vec<u8>, Failure> {
    if state.format == STATE_FORMAT {
        let state = state
            .to_state()
            .map_err(|what| failure::invariant(format!("a 0.1 snapshot cannot hold {what}")))?;
        failure::encode(&state)
    } else {
        failure::encode(state)
    }
}

/// Decodes a canonical snapshot of a run under `semantics`. A `format` this kernel does
/// not know, or a run under other semantics, is reported before the shape is judged,
/// because a later format need not decode as this one. Every format of
/// [`STATE_FORMATS`] decodes, so a newer kernel continues an older kernel's runs. A
/// snapshot that decodes but contradicts itself or the graph is not a state this kernel
/// wrote, and is rejected like an undecodable one.
pub(crate) fn load(bytes: &[u8], semantics: &str, graph: &Graph) -> Result<RunState, Failure> {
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
    let invalid =
        |reason: String| failure::invalid(code::STATE_INVALID, format!("snapshot: {reason}"));
    let state = if found("format") == Some(STATE_FORMAT_0_2) {
        RunState::deserialize(value).map_err(|error| invalid(error.to_string()))?
    } else {
        let state = State::deserialize(value).map_err(|error| invalid(error.to_string()))?;
        RunState::from_state(state)
    };
    if state.format != format_for(graph) {
        return Err(invalid(format!(
            "format {:?} is not the format of this document's snapshots",
            state.format
        )));
    }
    consistent(&state, graph).map_err(|reason| invalid(reason.to_string()))?;
    Ok(state)
}

/// The status a state that is not terminal has, from its positions: the highest of
/// `needs-intervention`, `stopping`, `running` and `waiting`.
pub(crate) fn status_of(state: &RunState) -> RunStatus {
    let phase = |wanted: InvocationPhase| {
        state.positions.iter().any(|branch| {
            branch
                .invocation
                .as_ref()
                .is_some_and(|i| i.state == wanted)
        })
    };
    if phase(InvocationPhase::Unknown) || phase(InvocationPhase::Stuck) {
        RunStatus::NeedsIntervention
    } else if state.pending.is_some() {
        RunStatus::Stopping
    } else if phase(InvocationPhase::Scheduled) {
        RunStatus::Running
    } else {
        RunStatus::Waiting
    }
}

/// The invariants of section 3 that the transition procedures rely on.
fn consistent(state: &RunState, graph: &Graph) -> Result<(), String> {
    if state.signals.len() > MAX_BUFFERED_SIGNALS {
        return Err("more buffered signals than the buffer holds".into());
    }
    for (node_id, streak) in &state.streaks {
        let limit = graph
            .node(node_id)
            .and_then(|(_, node)| node.loop_limits())
            .and_then(|limits| limits.get(&streak.outcome));
        if !limit.is_some_and(|limit| (1..=*limit).contains(&streak.count)) {
            return Err("a streak the node's loop limits do not allow".into());
        }
    }
    if state.status.is_terminal() {
        if !state.positions.is_empty() || !state.splits.is_empty() || state.pending.is_some() {
            return Err("a terminal state has no position, split or pending end".into());
        }
        if state.status != RunStatus::Completed && state.outcome.is_some() {
            return Err("only a completed state has an outcome".into());
        }
        return match (state.status, &state.result) {
            (RunStatus::Completed, Some(RunResult::Output(_)))
            | (RunStatus::Failed, Some(RunResult::Error(_)))
            | (RunStatus::Cancelled, None) => Ok(()),
            _ => Err("a terminal state carries the result of its status".into()),
        };
    }

    if state.result.is_some() {
        return Err("only a terminal state has a result".into());
    }
    if state.outcome.is_some() {
        return Err("only a completed state has an outcome".into());
    }
    if state.positions.is_empty() {
        return Err("a state that is not terminal has a position".into());
    }
    if !graph.is_0_3()
        && (state.positions.len() > 1 || !state.splits.is_empty() || state.pending.is_some())
    {
        return Err("only a 0.3 document has several positions, splits or a pending end".into());
    }
    if let Some(pending) = &state.pending {
        let fits = match pending.status {
            RunStatus::Failed => pending.error.is_some(),
            RunStatus::Cancelled => pending.error.is_none(),
            _ => false,
        };
        if !fits {
            return Err("a pending end is failed with an error or cancelled without".into());
        }
        if !state.positions.iter().all(|branch| {
            branch.is_open()
                && graph
                    .node_policy(&branch.node_id)
                    .is_some_and(|p| !p.effect.repeatable())
        }) {
            return Err(
                "a stopping run holds only open invocations that must not be repeated".into(),
            );
        }
    }
    if state.status != status_of(state) {
        return Err("status does not follow from the positions".into());
    }
    for branch in &state.positions {
        position(branch, state, graph)?;
    }
    for (key, instance) in &state.splits {
        if *key != ids::activation(&instance.node_id, instance.visit) {
            return Err("a split instance is keyed by <split node>/<visit>".into());
        }
        if graph.split(&instance.node_id, &instance.outcome).is_none() {
            return Err("a split instance names no split of the graph".into());
        }
        if let Some(parent) = &instance.parent {
            if !state.splits.contains_key(parent) {
                return Err("a nested split instance names a missing parent".into());
            }
        }
        if instance
            .arrivals
            .keys()
            .any(|branch| !instance.targets.contains(branch))
        {
            return Err("an arrival names no branch of its split".into());
        }
    }
    Ok(())
}

/// One position: at a node of the graph, at its latest visit, with the invocation its
/// kind requires.
fn position(branch: &Branch, state: &RunState, graph: &Graph) -> Result<(), String> {
    let Some((_, node)) = graph.node(&branch.node_id) else {
        return Err("position names no node of the graph".into());
    };
    if branch.visit == 0 || state.visits.get(&branch.node_id) != Some(&branch.visit) {
        return Err("position.visit is not the node's visit count".into());
    }
    if branch.activation_id != ids::activation(&branch.node_id, branch.visit) {
        return Err("position.activationId is not <nodeId>/<visit>".into());
    }
    match (&branch.split, &branch.branch) {
        (None, None) => {}
        (Some(key), Some(name)) => {
            let Some(instance) = state.splits.get(key) else {
                return Err("a branch names a missing split instance".into());
            };
            if !instance.targets.contains(name) || instance.arrivals.contains_key(name) {
                return Err("a branch is an open target of its split instance".into());
            }
        }
        _ => return Err("a branch names its split and its branch together".into()),
    }
    match (node, &branch.invocation) {
        (Node::AwaitSignal { .. }, None) => Ok(()),
        (Node::Activity { action, .. }, Some(invocation)) => {
            if invocation.state == InvocationPhase::Stuck && !graph.parks_stuck_steps() {
                return Err("only a 0.2 document has stuck steps".into());
            }
            owned_by(invocation, branch, action, state)
        }
        _ => Err("position and invocation do not agree with the node's kind".into()),
    }
}

/// The invocation belongs to the activation the branch is parked at.
fn owned_by(
    invocation: &InvocationState,
    branch: &Branch,
    action: &str,
    state: &RunState,
) -> Result<(), String> {
    let derived = ids::invocation(&state.tenant, &state.run_id, &branch.activation_id);
    if invocation.node_id != branch.node_id
        || invocation.activation_id != branch.activation_id
        || invocation.action_id != action
        || invocation.invocation_id != derived
    {
        return Err("invocation does not belong to the position's activation".into());
    }
    if invocation.attempt == 0 {
        return Err("invocation.attempt starts at 1".into());
    }
    if invocation.error.is_some() != (invocation.state == InvocationPhase::Stuck) {
        return Err("exactly a stuck invocation keeps an error".into());
    }
    Ok(())
}
