//! What an unfinished run needs (spec/cli.md, What a run needs): the one answer that
//! `status`, `list` and `continue` show and that `follow` and `run_until_parked` stop on.

use serde::Serialize;

use runspore_types::model::RunStatus;
use runspore_types::store::RunView;

use crate::{AsyncStep, CutOff, StepState};

/// What an unfinished run needs, by the names of spec/cli.md.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Need {
    /// The run is quarantined, whatever else holds.
    Quarantined,
    /// A worker has something to do.
    Working,
    /// It would be working, but its try is cut off.
    Driver,
    /// It waits at an await-signal node.
    Signal,
    /// It waits for a signal while a run it started has not ended, or at a workflow
    /// step for its child run.
    Child,
    /// It needs intervention.
    Stuck,
    /// It is at an external step nobody holds.
    ExternalReady,
    /// It is at an async step that is held.
    Held,
    /// It is at a step this host cannot act on the way the run recorded.
    CapabilityMissing,
}

impl Need {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Quarantined => "quarantined",
            Self::Working => "working",
            Self::Driver => "driver",
            Self::Signal => "signal",
            Self::Child => "child",
            Self::Stuck => "stuck",
            Self::ExternalReady => "external-ready",
            Self::Held => "held",
            Self::CapabilityMissing => "capability-missing",
        }
    }
}

/// What a run needs, with the facts beside its view it was decided from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Needs {
    pub need: Option<Need>,
    /// The async step the run is at, or the step this host falls short of.
    pub step: Option<AsyncStep>,
    /// The run's claimed try when nothing works it any more.
    pub cut_off: Option<CutOff>,
}

/// What decides a run's need beside its view.
#[derive(Debug, Clone, Copy, Default)]
pub struct Facts<'a> {
    /// The async step the run is at, or the step this host falls short of.
    pub step: Option<&'a AsyncStep>,
    /// Whether the run's claimed try is cut off.
    pub cut_off: bool,
    /// Whether a run it started has not ended.
    pub child_unfinished: bool,
}

/// With several positions (0.3), the async step that decides what the run needs, of
/// `steps`, the run's open async steps in position order: none while a worker runs
/// another branch's step (`worker_step`), since the engine is working; else a held step
/// whose holder reported no wait, which the engine follows, an async step before a
/// workflow step, whose child says what it needs; else the first. A run
/// waits on the outside only when no branch moves without it.
pub fn deciding(steps: &[AsyncStep], worker_step: bool) -> Option<&AsyncStep> {
    if worker_step {
        return None;
    }
    let moving = |s: &&AsyncStep| s.state == StepState::Held && s.waits.is_none();
    // A held async step whose holder still works first: a held workflow step waits on
    // its child, which says on its own what it needs.
    steps
        .iter()
        .find(|s| moving(s) && s.child_run.is_none())
        .or_else(|| steps.iter().find(moving))
        .or(steps.first())
}

/// What the run needs; `None` once it has completed, failed or been cancelled.
pub fn need(view: &RunView, facts: &Facts) -> Option<Need> {
    if view.quarantine.is_some() {
        return Some(Need::Quarantined);
    }
    if view.ended() {
        return None;
    }
    let need = match RunStatus::parse(&view.status) {
        _ if view.pending() => Need::Working,
        Some(RunStatus::Waiting) if facts.child_unfinished => Need::Child,
        Some(RunStatus::Waiting) => Need::Signal,
        Some(RunStatus::NeedsIntervention) => Need::Stuck,
        _ => match facts.step.map(|s| s.state) {
            Some(StepState::Held) if facts.step.is_some_and(|s| s.child_run.is_some()) => {
                Need::Child
            }
            Some(StepState::Ready) => Need::ExternalReady,
            Some(StepState::Held) => Need::Held,
            Some(StepState::CapabilityMissing) => Need::CapabilityMissing,
            None => Need::Working,
        },
    };
    // A try held outside the worker is never cut off: its probe and its lease say.
    Some(match need {
        Need::Working if facts.cut_off && facts.step.is_none() => Need::Driver,
        need => need,
    })
}
