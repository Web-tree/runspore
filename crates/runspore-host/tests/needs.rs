//! What an unfinished run needs, one row of spec/cli.md's table (What a run needs) per
//! test, decided from the run's view and the facts beside it.

use std::collections::BTreeMap;

use runspore_host::needs::{deciding, need, Facts, Need};
use runspore_host::{AsyncStep, StepState};
use runspore_types::store::{Quarantine, RunKey, RunView};

/// A run that has applied every event it accepted, with `status`.
fn run(status: &str) -> RunView {
    RunView {
        key: RunKey::new("default", "run_1"),
        start_key: "key".into(),
        package_digest: "sha256:0".into(),
        artifact_digest: None,
        status: status.into(),
        revision: 3,
        applied_sequence: 2,
        next_sequence: 3,
        snapshot: None,
        snapshot_digest: None,
        quarantine: None,
        created_at_ms: 0,
        updated_at_ms: 0,
        base_dir: None,
        parent: None,
        result_channels: BTreeMap::new(),
        cancel: None,
    }
}

/// `run`, with an event accepted and not yet applied.
fn pending(status: &str) -> RunView {
    RunView {
        next_sequence: 4,
        ..run(status)
    }
}

fn step(state: StepState) -> AsyncStep {
    AsyncStep {
        kind: "external".into(),
        actor: Some("reviewer".into()),
        state,
        attempt: 1,
        invocation_id: "inv".into(),
        node_id: "review".into(),
        action_id: "review".into(),
        holder: None,
        deadline_ms: None,
        lease_until_ms: None,
        missing: None,
        candidate: None,
        waits: None,
        child_run: None,
    }
}

fn alone() -> Facts<'static> {
    Facts::default()
}

#[test]
fn a_finished_run_needs_nothing() {
    for status in ["completed", "failed", "cancelled"] {
        assert_eq!(need(&run(status), &alone()), None, "{status}");
    }
}

#[test]
fn a_quarantined_run_needs_its_release_whatever_else_holds() {
    let mut view = pending("waiting");
    view.quarantine = Some(Quarantine {
        code: "host.files-unwritable".into(),
        details: "No space left on device".into(),
        at_ms: 1,
    });
    let held = step(StepState::Held);
    let facts = Facts {
        step: Some(&held),
        cut_off: true,
        child_unfinished: true,
    };
    assert_eq!(need(&view, &facts), Some(Need::Quarantined));
}

#[test]
fn a_run_with_an_event_not_yet_applied_is_working() {
    assert_eq!(need(&pending("waiting"), &alone()), Some(Need::Working));
    assert_eq!(
        need(&pending("needs-intervention"), &alone()),
        Some(Need::Working)
    );
    assert_eq!(need(&pending("created"), &alone()), Some(Need::Working));
}

#[test]
fn a_run_at_a_step_a_worker_runs_is_working() {
    assert_eq!(need(&run("running"), &alone()), Some(Need::Working));
}

#[test]
fn a_working_run_whose_try_is_cut_off_needs_a_driver() {
    let facts = Facts {
        cut_off: true,
        ..alone()
    };
    assert_eq!(need(&run("running"), &facts), Some(Need::Driver));
    assert_eq!(need(&pending("running"), &facts), Some(Need::Driver));
}

#[test]
fn a_run_at_an_await_signal_node_needs_a_signal() {
    assert_eq!(need(&run("waiting"), &alone()), Some(Need::Signal));
}

#[test]
fn a_run_that_waits_while_a_run_it_started_is_unfinished_waits_on_that_child() {
    let facts = Facts {
        child_unfinished: true,
        ..alone()
    };
    assert_eq!(need(&run("waiting"), &facts), Some(Need::Child));
}

#[test]
fn a_run_that_needs_intervention_is_stuck() {
    assert_eq!(
        need(&run("needs-intervention"), &alone()),
        Some(Need::Stuck)
    );
}

#[test]
fn a_run_at_an_external_step_nobody_holds_is_external_ready() {
    let ready = step(StepState::Ready);
    let facts = Facts {
        step: Some(&ready),
        ..alone()
    };
    assert_eq!(need(&run("running"), &facts), Some(Need::ExternalReady));
}

#[test]
fn a_run_at_a_held_async_step_is_held_whatever_its_holder_reports() {
    let mut held = step(StepState::Held);
    let facts = Facts {
        step: Some(&held),
        ..alone()
    };
    assert_eq!(need(&run("running"), &facts), Some(Need::Held));
    held.waits = Some("approve the release?".into());
    let facts = Facts {
        step: Some(&held),
        ..alone()
    };
    assert_eq!(need(&run("running"), &facts), Some(Need::Held));
}

/// 0.3: a held async command whose holder still works decides before a held workflow
/// step listed ahead of it, so following the run goes on while that command works.
#[test]
fn a_working_async_step_decides_before_a_workflow_step() {
    let mut workflow = step(StepState::Held);
    workflow.kind = "workflow".into();
    workflow.child_run = Some("child_1".into());
    let command = AsyncStep {
        kind: "command".into(),
        node_id: "build".into(),
        ..step(StepState::Held)
    };
    let both = [workflow, command.clone()];
    assert_eq!(deciding(&both, false), Some(&command));
    let facts = Facts {
        step: deciding(&both, false),
        ..alone()
    };
    assert_eq!(need(&run("running"), &facts), Some(Need::Held));
}

/// A held workflow step waits on its child run: the run needs `child`.
#[test]
fn a_run_at_a_held_workflow_step_waits_on_its_child() {
    let mut held = step(StepState::Held);
    held.kind = "workflow".into();
    held.child_run = Some("child_1".into());
    let facts = Facts {
        step: Some(&held),
        ..alone()
    };
    assert_eq!(need(&run("running"), &facts), Some(Need::Child));
}

#[test]
fn a_run_at_a_step_this_spore_cannot_act_on_is_capability_missing() {
    let missing = step(StepState::CapabilityMissing);
    let facts = Facts {
        step: Some(&missing),
        ..alone()
    };
    assert_eq!(need(&run("running"), &facts), Some(Need::CapabilityMissing));
}

#[test]
fn a_held_or_external_step_is_never_cut_off() {
    let held = step(StepState::Held);
    let facts = Facts {
        step: Some(&held),
        cut_off: true,
        ..alone()
    };
    assert_eq!(need(&run("running"), &facts), Some(Need::Held));
}

#[test]
fn each_need_reads_as_the_spec_names_it() {
    let names: Vec<&str> = [
        Need::Quarantined,
        Need::Working,
        Need::Driver,
        Need::Signal,
        Need::Child,
        Need::Stuck,
        Need::ExternalReady,
        Need::Held,
        Need::CapabilityMissing,
    ]
    .iter()
    .map(|n| n.as_str())
    .collect();
    assert_eq!(
        names,
        [
            "quarantined",
            "working",
            "driver",
            "signal",
            "child",
            "stuck",
            "external-ready",
            "held",
            "capability-missing"
        ]
    );
    assert_eq!(
        serde_json::to_value(Need::ExternalReady).unwrap(),
        "external-ready"
    );
}

/// 0.3: with several branches open, the run waits on the outside only when no branch
/// moves without it. A step a worker runs keeps it working; a held step the engine
/// follows wins over an external step nobody holds; else the first step decides.
#[test]
fn the_step_that_decides_is_the_one_the_engine_still_moves() {
    let ready = step(StepState::Ready);
    let held = AsyncStep {
        kind: "command".into(),
        node_id: "build".into(),
        ..step(StepState::Held)
    };
    let waiting = AsyncStep {
        waits: Some("approve the change".into()),
        ..held.clone()
    };
    let both = [ready.clone(), held.clone()];
    assert_eq!(
        deciding(&both, true),
        None,
        "a worker step keeps the run working"
    );
    assert_eq!(deciding(&both, false), Some(&held));
    let facts = Facts {
        step: deciding(&both, false),
        ..alone()
    };
    assert_eq!(need(&run("running"), &facts), Some(Need::Held));
    // A held step whose holder waits on a person moves no more than the external one.
    let stalled = [ready.clone(), waiting];
    assert_eq!(deciding(&stalled, false), Some(&ready));
    assert_eq!(deciding(&[], false), None);
}
