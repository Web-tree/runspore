//! The arrow a run took into where it is, read back from its snapshots
//! (`spec/cli.md`, `status --json`: `position.from`, `positions[].from` and `end`).
//!
//! The kernel's state does not record arrows. A transition that moves the run
//! records the result of every node it leaves and then enters that result's route,
//! so the arrow into the new node is found from the snapshot before the transition
//! and the one after it: start at the node the run was parked at and follow, node by
//! node, the route of the result each node now holds (its `exhausted` route when that
//! result used up a loop limit, its `unmet` route when a gather could not be met).
//! Following each node's latest result skips any loop the transition went round, and
//! ends with its last arrow. A run of a 0.3 document may stand at several positions;
//! each keeps the arrow into it, and a gather, which several branches enter at once,
//! has none, as the kernel gives its mappings a `from` of `null`.
//! The same fold keeps when the run came to stand as it stands: the logical time of
//! the last transition that changed its status, its positions, or an invocation's
//! attempt or state.
//! This module only reads routes; it decides nothing.

use std::collections::{HashMap, HashSet};

use runspore_types::model::{
    Branch, InvocationPhase, Node, RunResult, RunState, RunStatus, Workflow, OUTCOME_EXHAUSTED,
};

use crate::progress::routed_gathers;

/// An arrow: the node whose result routed the run, and the outcome it routed on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Arrow {
    pub node_id: String,
    pub outcome: String,
}

/// The node a `completed` or `failed` run ended at, and the arrow into it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct End {
    pub node_id: String,
    pub from: Option<Arrow>,
}

/// Where a run arrived. `from` is the arrow into the current position, the first one
/// when there are several (`None` at the start node's first activation, at a gather,
/// or with no position); `arrows` holds the arrow into each current position by its
/// activation ID, with no entry for a position that has none; `end` is set once the
/// run is `completed` or `failed`. `since_ms` is the accepted time of the event whose
/// transition last changed the run's status, its positions or an invocation (its ID,
/// attempt or state); `None` before the first transition.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Arrival {
    pub from: Option<Arrow>,
    pub arrows: HashMap<String, Arrow>,
    pub end: Option<End>,
    pub since_ms: Option<u64>,
}

impl Arrival {
    /// The arrow into the position `activation_id`, if it has one.
    pub fn arrow_into(&self, activation_id: &str) -> Option<&Arrow> {
        self.arrows.get(activation_id)
    }
}

/// Folds a run's snapshots, oldest first, one per committed transition.
pub struct Trail<'a> {
    workflow: &'a Workflow,
    last: Option<RunState>,
    arrival: Arrival,
}

impl<'a> Trail<'a> {
    pub fn new(workflow: &'a Workflow) -> Self {
        Self {
            workflow,
            last: None,
            arrival: Arrival::default(),
        }
    }

    /// The snapshot the next committed transition produced.
    pub fn push(&mut self, state: RunState) {
        if self.last.as_ref().map(stand) != Some(stand(&state)) {
            self.arrival.since_ms = Some(state.last_accepted_at_ms);
        }
        let Some(before) = self.last.take() else {
            if state.status.is_terminal() {
                self.arrival.end = Some(End {
                    node_id: self.workflow.start.clone(),
                    from: None,
                });
            }
            self.last = Some(state);
            return;
        };
        if !before.status.is_terminal() {
            self.step(&before, &state);
        }
        self.last = Some(state);
    }

    pub fn finish(mut self) -> Arrival {
        let first = self.last.as_ref().and_then(RunState::first);
        self.arrival.from = first.and_then(|p| self.arrival.arrows.get(&p.activation_id).cloned());
        self.arrival
    }

    fn step(&mut self, before: &RunState, after: &RunState) {
        let stays = |p: &Branch, state: &RunState| {
            state
                .positions
                .iter()
                .any(|q| q.activation_id == p.activation_id)
        };
        let left: Vec<&Branch> = before
            .positions
            .iter()
            .filter(|p| !stays(p, after))
            .collect();
        if left.is_empty() {
            return;
        }
        // The arrows into the positions the transition left; one of them is the arrow
        // into the step a failed run ended at.
        let mut gone: HashMap<&str, Arrow> = HashMap::new();
        for parked in &left {
            if let Some(arrow) = self.arrival.arrows.remove(&parked.activation_id) {
                gone.insert(parked.activation_id.as_str(), arrow);
            }
        }
        let failed_at = match (&after.status, &after.result) {
            (RunStatus::Failed, Some(RunResult::Error(error))) => error.node_id.clone(),
            _ => None,
        };
        // Each new position gets the arrow into it, found by walking from the
        // positions the transition left and from a gather it routed without entering.
        // A walk also ends at the node a failed run could not enter.
        let mut walked = HashSet::new();
        let mut ends = Vec::new();
        // While a run stops, a kept step's result is recorded and no arrow is taken.
        for parked in left.iter().filter(|_| before.pending.is_none()) {
            ends.extend(self.walk(
                before,
                after,
                &parked.node_id,
                failed_at.as_deref(),
                &mut walked,
            ));
        }
        for gather in routed_gathers(Some(before), after) {
            ends.extend(self.walk(before, after, &gather, failed_at.as_deref(), &mut walked));
        }
        if !after.positions.is_empty() {
            return;
        }
        if !matches!(after.status, RunStatus::Completed | RunStatus::Failed) {
            return;
        }
        // An activity that failed with no `failed` route ends the run where it stands.
        for parked in &left {
            let routed = after
                .nodes
                .get(&parked.node_id)
                .is_some_and(|record| record.visit == parked.visit && record.outcome.is_some())
                && before
                    .nodes
                    .get(&parked.node_id)
                    .is_none_or(|record| record.visit != parked.visit);
            if !routed && failed_at.as_deref() == Some(parked.node_id.as_str()) {
                self.arrival.end = Some(End {
                    node_id: parked.node_id.clone(),
                    from: gone.remove(parked.activation_id.as_str()),
                });
                return;
            }
        }
        let ends_here = |node: &str, kind: &Node| match &failed_at {
            Some(failed) => node == failed,
            None => matches!(kind, Node::Complete { .. }),
        };
        self.arrival.end = ends
            .into_iter()
            .find(|(node, _)| {
                self.workflow
                    .nodes
                    .get(node)
                    .is_some_and(|kind| ends_here(node, kind))
            })
            .map(|(node_id, from)| End { node_id, from });
    }

    /// From `first`, follows the route of each node's fresh result; records the arrow
    /// into every new position it reaches, and returns each end node it reaches with
    /// the arrow into it, `stop_at` counting as an end.
    fn walk(
        &mut self,
        before: &RunState,
        after: &RunState,
        first: &str,
        stop_at: Option<&str>,
        walked: &mut HashSet<String>,
    ) -> Vec<(String, Option<Arrow>)> {
        let fresh = |node: &str| after.nodes.get(node) != before.nodes.get(node);
        let mut ends = Vec::new();
        let mut pending = vec![first.to_string()];
        while let Some(node_id) = pending.pop() {
            if !walked.insert(node_id.clone()) {
                continue;
            }
            let Some(node) = self.workflow.nodes.get(&node_id) else {
                continue;
            };
            let routed = fresh(&node_id)
                .then(|| taken(after, &node_id, node))
                .flatten()
                .and_then(|arrow| {
                    Some((arrow.to_string(), node.outcomes()?.get(arrow)?.targets()))
                });
            let Some((outcome, targets)) = routed else {
                ends.push((node_id, None));
                continue;
            };
            for to in targets.iter().rev() {
                let arrow = Arrow {
                    node_id: node_id.clone(),
                    outcome: outcome.clone(),
                };
                let entered = after.positions.iter().find(|p| {
                    &p.node_id == to
                        && !before
                            .positions
                            .iter()
                            .any(|q| q.activation_id == p.activation_id)
                });
                if let Some(position) = entered {
                    if !after.is_gathered(to, position.visit) {
                        self.arrival
                            .arrows
                            .insert(position.activation_id.clone(), arrow);
                    }
                    continue;
                }
                let ends_there = self
                    .workflow
                    .nodes
                    .get(to)
                    .and_then(Node::outcomes)
                    .is_none();
                if ends_there || stop_at == Some(to.as_str()) {
                    ends.push((to.clone(), Some(arrow)));
                } else {
                    pending.push(to.clone());
                }
            }
        }
        ends
    }
}

/// How a run stands: its status and, per position, its activation and its
/// invocation's ID, attempt and state.
type Stand<'s> = (
    RunStatus,
    Vec<(&'s str, Option<(&'s str, u32, InvocationPhase)>)>,
);

/// How a run stands: what a person reading `status` waits on.
fn stand(state: &RunState) -> Stand<'_> {
    let positions = state
        .positions
        .iter()
        .map(|p| {
            let invocation = p
                .invocation
                .as_ref()
                .map(|i| (i.invocation_id.as_str(), i.attempt, i.state));
            (p.activation_id.as_str(), invocation)
        })
        .collect();
    (state.status, positions)
}

/// The outcome whose route a node's recorded result took. A limited outcome with no
/// streak left took the `exhausted` route: *Route* (kernel §7.4) keeps a streak after
/// every limited outcome except the one that used the limit up. A gather entered and
/// not yet routed has none.
pub(crate) fn taken<'s>(state: &'s RunState, node_id: &str, node: &Node) -> Option<&'s str> {
    let outcome = state.nodes.get(node_id)?.outcome.as_deref()?;
    let limited = node
        .loop_limits()
        .is_some_and(|limits| limits.contains_key(outcome));
    if limited && !state.streaks.contains_key(node_id) {
        return Some(OUTCOME_EXHAUSTED);
    }
    Some(outcome)
}

#[cfg(test)]
mod tests {
    use runspore_types::model::{
        event_kind, CODEC_VERSION, SEMANTICS_VERSION, SEMANTICS_VERSION_0_2,
    };
    use runspore_types::reducer::{Envelope, Identity, Limits, TransitionRequest};
    use runspore_types::{canonical, digest};
    use serde_json::{json, Value};

    use super::*;

    const RUN: &str = "run_trail";

    /// `work` hands over to two gates that pass a run back and forth on buffered
    /// signals before it returns to `work` or finishes.
    fn gates() -> Value {
        json!({
            "format": "runspore.workflow/0.2", "name": "gates", "start": "work",
            "actions": {"act": {"effect": "pure", "outcomes": ["ok", "red"]}},
            "nodes": {
                "work": {"kind": "activity", "action": "act",
                         "outcomes": {"ok": "gate1", "red": "work"}},
                "gate1": {"kind": "await-signal", "signal": "s1",
                          "outcomes": {"go": "gate2", "back": "work"}},
                "gate2": {"kind": "await-signal", "signal": "s2",
                          "outcomes": {"go": "work", "loop": "gate1", "end": "done"}},
                "done": {"kind": "complete"}
            }
        })
    }

    /// 0.3: `plan` splits into `build` and `lint`, which meet at `review`; `lint` may
    /// `skip` to `drop`, and `review` takes `unmet` to `ship` when both branches drop.
    fn split() -> Value {
        json!({
            "format": "runspore.workflow/0.3", "name": "split", "start": "plan",
            "actions": {"go": {"effect": "pure", "outcomes": ["ok"]},
                        "act": {"effect": "pure", "outcomes": ["ok", "skip"]}},
            "nodes": {
                "plan": {"kind": "activity", "action": "go",
                         "outcomes": {"ok": ["build", "lint"]}},
                "build": {"kind": "activity", "action": "act",
                          "outcomes": {"ok": "review", "skip": "drop"}},
                "lint": {"kind": "activity", "action": "act",
                         "outcomes": {"ok": "review", "skip": "drop"}},
                "drop": {"kind": "drop"},
                "review": {"kind": "activity", "action": "act", "need": "all",
                           "outcomes": {"ok": "done", "skip": "done", "unmet": "ship"}},
                "ship": {"kind": "activity", "action": "act", "outcomes": {"ok": "done", "skip": "done"}},
                "done": {"kind": "complete"}
            }
        })
    }

    /// Applies `events` with the native kernel and folds every snapshot.
    fn arrival(workflow: &Value, events: &[(&str, Value)]) -> Arrival {
        let graph = canonical::to_vec(workflow).unwrap();
        let parsed: Workflow = canonical::decode(&graph).unwrap();
        let semantics = match workflow["format"].as_str() {
            Some("runspore.workflow/0.3") => SEMANTICS_VERSION_0_2,
            _ => SEMANTICS_VERSION,
        };
        let mut trail = Trail::new(&parsed);
        let mut snapshot: Option<Vec<u8>> = None;
        let started = json!({"tenant": "default", "runId": RUN, "input": null});
        let all = std::iter::once((event_kind::RUN_STARTED, started)).chain(events.iter().cloned());
        for (index, (kind, payload)) in all.enumerate() {
            let sequence = u64::try_from(index).unwrap() + 1;
            let decision = runspore_kernel::transition(&TransitionRequest {
                identity: Identity {
                    package_digest: digest::package(&graph),
                    kernel_digest: "test".into(),
                    semantics_version: semantics.into(),
                    codec_version: CODEC_VERSION.into(),
                },
                graph: graph.clone(),
                snapshot: snapshot.take(),
                input_event: Envelope {
                    event_id: format!("e{sequence}"),
                    sequence,
                    accepted_at_ms: 1_000 * sequence,
                    kind: kind.to_string(),
                    payload: canonical::to_vec(&payload).unwrap(),
                },
                frozen_limits: Limits::default(),
            })
            .unwrap();
            trail.push(RunState::decode(&decision.snapshot).unwrap());
            snapshot = Some(decision.snapshot);
        }
        trail.finish()
    }

    fn result(visit: u32, outcome: &str) -> (&'static str, Value) {
        result_of("work", visit, outcome)
    }

    fn result_of(node: &str, visit: u32, outcome: &str) -> (&'static str, Value) {
        let invocation = digest::ids::invocation("default", RUN, &format!("{node}/{visit}"));
        (
            event_kind::ACTIVITY_RESULT,
            json!({"invocationId": invocation, "attemptId": format!("{invocation}.1"),
                   "attempt": 1, "status": "success", "outcome": outcome}),
        )
    }

    fn signal(name: &str, outcome: &str) -> (&'static str, Value) {
        (
            event_kind::SIGNAL_RECEIVED,
            json!({"name": name, "outcome": outcome}),
        )
    }

    fn arrow(node: &str, outcome: &str) -> Option<Arrow> {
        Some(Arrow {
            node_id: node.into(),
            outcome: outcome.into(),
        })
    }

    #[test]
    fn the_start_node_has_no_arrow() {
        let arrived = arrival(&gates(), &[]);
        assert_eq!((arrived.from, arrived.end), (None, None));
    }

    /// A signal another node waits for is only buffered: the run stands as it did. The
    /// result that moves it on is when it came to stand at the gate.
    #[test]
    fn since_is_the_last_transition_that_changed_how_the_run_stands() {
        assert_eq!(arrival(&gates(), &[]).since_ms, Some(1_000));
        let buffered = [signal("s2", "go")];
        assert_eq!(arrival(&gates(), &buffered).since_ms, Some(1_000));
        let moved = [signal("s2", "go"), result(1, "ok")];
        assert_eq!(arrival(&gates(), &moved).since_ms, Some(3_000));
    }

    #[test]
    fn a_self_loop_is_its_own_arrow() {
        let arrived = arrival(&gates(), &[result(1, "red")]);
        assert_eq!(arrived.from, arrow("work", "red"));
    }

    /// One transition takes four buffered signals and goes round the gates twice;
    /// the arrow is the last one taken.
    #[test]
    fn one_transition_round_a_loop_reports_its_last_arrow() {
        let events = [
            signal("s1", "go"),
            signal("s2", "loop"),
            signal("s1", "go"),
            signal("s2", "go"),
            result(1, "ok"),
        ];
        assert_eq!(arrival(&gates(), &events).from, arrow("gate2", "go"));

        let events = [signal("s1", "go"), result(1, "ok")];
        assert_eq!(arrival(&gates(), &events).from, arrow("gate1", "go"));
    }

    #[test]
    fn a_completed_run_ends_at_its_complete_node() {
        let events = [
            signal("s1", "go"),
            signal("s2", "loop"),
            signal("s1", "go"),
            signal("s2", "end"),
            result(1, "ok"),
        ];
        let arrived = arrival(&gates(), &events);
        assert_eq!(arrived.from, None);
        assert_eq!(
            arrived.end,
            Some(End {
                node_id: "done".into(),
                from: arrow("gate2", "end"),
            })
        );
    }

    /// A used-up loop limit routes `exhausted`, and the arrow says so; the `red` before
    /// it is an ordinary arrow.
    #[test]
    fn a_used_up_loop_limit_is_an_exhausted_arrow() {
        let mut workflow = gates();
        workflow["nodes"]["work"]["loopLimits"] = json!({"red": 1});
        workflow["nodes"]["work"]["outcomes"]["exhausted"] = json!("gate2");
        assert_eq!(
            arrival(&workflow, &[result(1, "red")]).from,
            arrow("work", "red")
        );
        assert_eq!(
            arrival(&workflow, &[result(1, "red"), result(2, "red")]).from,
            arrow("work", "exhausted")
        );
    }

    #[test]
    fn a_run_over_the_visit_limit_ends_where_it_could_not_enter() {
        let mut workflow = gates();
        workflow["limits"] = json!({"maxVisitsPerNode": 1});
        assert_eq!(
            arrival(&workflow, &[result(1, "red")]).end,
            Some(End {
                node_id: "work".into(),
                from: arrow("work", "red"),
            })
        );
    }

    /// Each branch keeps the arrow from the split; the gather, which both enter, has
    /// none; a gather that could not be met routes `unmet` from where the last branch
    /// dropped.
    #[test]
    fn each_position_keeps_its_arrow_and_a_gather_has_none() {
        let arrived = arrival(&split(), &[result_of("plan", 1, "ok")]);
        assert_eq!(arrived.from, arrow("plan", "ok"));
        assert_eq!(arrived.arrow_into("build/1"), arrow("plan", "ok").as_ref());
        assert_eq!(arrived.arrow_into("lint/1"), arrow("plan", "ok").as_ref());
        assert_eq!(arrived.since_ms, Some(2_000));

        let met = [
            result_of("plan", 1, "ok"),
            result_of("build", 1, "ok"),
            result_of("lint", 1, "ok"),
        ];
        let arrived = arrival(&split(), &met);
        assert_eq!((arrived.from, arrived.arrows.len()), (None, 0));

        let unmet = [
            result_of("plan", 1, "ok"),
            result_of("build", 1, "skip"),
            result_of("lint", 1, "skip"),
        ];
        assert_eq!(arrival(&split(), &unmet).from, arrow("review", "unmet"));

        let done = [
            result_of("plan", 1, "ok"),
            result_of("build", 1, "ok"),
            result_of("lint", 1, "ok"),
            result_of("review", 1, "ok"),
        ];
        assert_eq!(
            arrival(&split(), &done).end,
            Some(End {
                node_id: "done".into(),
                from: arrow("review", "ok"),
            })
        );
    }
}
