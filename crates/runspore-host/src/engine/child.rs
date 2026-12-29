//! Child runs (spec/host.md §2, Child runs): an invocation of a workflow action runs as
//! a run of the child workflow it names. The parent's attempt is held, with a holder
//! handle that names the child, until the child ends; the child's ending is then the
//! attempt's result. Cancelling the parent's step cancels the child.

use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use runspore_types::canonical;
use runspore_types::digest::{self, ids};
use runspore_types::failpoint;
use runspore_types::model::{
    command_kind, event_kind, workflow_action, CancelActivity, RunCancelled, RunResult, RunStarted,
    RunStatus,
};
use runspore_types::reducer::Command;
use runspore_types::store::*;
use serde_json::{json, Map, Value};

use super::{
    check_workflow, checked, evidence, is, mutation, retry, visit_of, Checked, Dispatched, Engine,
    Inner, Package, TickReport,
};
use crate::activity::ActivityOutput;
use crate::error::HostError;

/// The code of a parent's step whose child run someone other than the parent cancelled.
pub const CHILD_CANCELLED: &str = "subworkflows.child-cancelled";
/// The code of a parent's step whose child run the parent itself cancelled: its own
/// cancel, a lost race in a parallel run, or a person abandoning the step.
pub const CANCELLED_BY_PARENT: &str = "subworkflows.cancelled-by-parent";
/// The code of an unknown result: the host cannot read the child run's state.
pub const CHILD_UNREACHABLE: &str = "subworkflows.child-unreachable";
/// How long a parent's attempt is held: no deadline in practice (about 100 years). The
/// child's own limits bound it, and a cancel ends it.
pub const CHILD_HOLD_MS: u64 = 100 * 365 * 24 * 60 * 60 * 1000;

/// A boxed future, for the calls that go down and up the run tree.
type Boxed<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The holder handle of a parent's attempt: the child run it waits for.
pub(super) fn holder(child_run: &str) -> Value {
    json!({"childRun": child_run})
}

/// The child run a held attempt waits for, read from its holder handle
/// `{"childRun": …}`, the record of which child the attempt started.
pub(super) fn child_of(holder: Option<&[u8]>) -> Option<String> {
    let holder: Value = serde_json::from_slice(holder?).ok()?;
    holder.get("childRun")?.as_str().map(String::from)
}

/// The cancel request a parent run makes of its child, so the child's cancel record says
/// who cancelled it.
fn parent_request(invocation_id: &str) -> String {
    format!("parent:{invocation_id}")
}

/// The package of the child `name` of `package`: its entry of `workflows`, made a root
/// that carries the entries its own workflow actions reach, transitively, so every
/// entry it carries is used (kernel.md W17). The same package always gives the same
/// bytes.
pub fn child_package(package: &[u8], name: &str) -> Result<Vec<u8>, String> {
    let root: Value = serde_json::from_slice(package).map_err(|e| e.to_string())?;
    let entries = root
        .get("workflows")
        .and_then(Value::as_object)
        .ok_or("the package has no workflows")?;
    let mut child = entries
        .get(name)
        .cloned()
        .ok_or_else(|| format!("the package has no workflow `{name}`"))?;
    let mut reached = BTreeSet::new();
    let mut frontier = vec![name.to_string()];
    while let Some(next) = frontier.pop() {
        let actions = entries[&next].get("actions").and_then(Value::as_object);
        for action in actions.into_iter().flatten().map(|(_, a)| a) {
            if let Some(Some(called)) = workflow_action(action) {
                if !entries.contains_key(called) {
                    return Err(format!("the package has no workflow `{called}`"));
                }
                if reached.insert(called.to_string()) {
                    frontier.push(called.to_string());
                }
            }
        }
    }
    if !reached.is_empty() {
        let carried: Map<String, Value> = reached
            .into_iter()
            .map(|n| (n.clone(), entries[&n].clone()))
            .collect();
        child["workflows"] = Value::Object(carried);
    }
    canonical::to_vec(&child).map_err(|e| e.to_string())
}

/// A package's `name`.
fn package_name(workflow: &Value) -> &str {
    workflow
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

/// What a child run says for its parent's attempt.
enum Attached {
    /// The child has not ended: the attempt stays held.
    Running,
    /// The attempt's result.
    Ended(ActivityOutput),
}

fn unknown(message: impl Into<String>, child_run: &str) -> ActivityOutput {
    ActivityOutput::Unknown {
        error: ActivityOutput::error(CHILD_UNREACHABLE, message, json!({"childRun": child_run})),
    }
}

fn failure(code: &str, message: impl Into<String>, details: Value) -> ActivityOutput {
    ActivityOutput::Failure {
        error: ActivityOutput::error(code, message, details),
        retryable: false,
    }
}

impl Inner {
    /// The name of the child the invocation's action runs, when it is a workflow
    /// action of `package`.
    fn child_name<'a>(package: &'a Package, invocation: &InvocationView) -> Option<&'a str> {
        workflow_action(package.actions.get(&invocation.action_id)?).flatten()
    }

    /// Claims a due invocation of a workflow action and starts its child run (spec/host.md
    /// §2, Child runs). The attempt is held from its claim, with the child's run ID as
    /// its holder handle, so a crash before the child exists leaves an attempt that the
    /// next sweep attaches to: it starts the same child, in the same attempt.
    pub(super) async fn start_child(
        this: &Arc<Self>,
        key: RunKey,
        invocation_id: String,
    ) -> Result<Dispatched, HostError> {
        // The attempt the claim takes: the one the invocation's pending state authorizes.
        let pending = retry(false, || this.store.list_invocations(&key)).await?;
        let Some(number) = pending
            .iter()
            .find(|i| i.invocation_id == invocation_id)
            .map(|i| i.attempt_number)
        else {
            return Ok(Dispatched::Not);
        };
        let child = Inner::child_for(this, &key, &invocation_id, number).await?;
        let handle = canonical::to_vec(&holder(&child))
            .map_err(|e| HostError::invalid(e.code(), e.to_string()))?;
        let request = ClaimAttempt {
            mutation: mutation(
                "claim_attempt",
                this.unique(&format!("claim/{invocation_id}")),
                json!([key, invocation_id, this.config.worker_id, CHILD_HOLD_MS]),
            )?,
            key: key.clone(),
            invocation_id: invocation_id.clone(),
            worker: this.config.worker_id.clone(),
            lease_duration_ms: CHILD_HOLD_MS,
            holder: Some(handle),
            deadline_duration_ms: Some(CHILD_HOLD_MS),
        };
        match retry(true, || this.store.claim_attempt(request.clone())).await {
            Ok(receipt) if receipt.value.attempt_number != number => {
                // Not the attempt the handle names; never reached, since a claim takes
                // the attempt the invocation authorizes. The handle is the record.
                return Err(HostError::invalid(
                    "host.child-attempt",
                    format!(
                        "claimed attempt {} of {invocation_id}, not {number}",
                        receipt.value.attempt_number
                    ),
                ));
            }
            Ok(_) => {}
            Err(f) if matches!(f.kind, StoreFailureKind::Conflict | StoreFailureKind::Stale) => {
                return Ok(Dispatched::Not)
            }
            Err(f) => return Err(f.into()),
        }
        failpoint::hit("host.attempt.after-claim");
        let Some(view) = retry(false, || this.store.get_run(&key)).await? else {
            return Ok(Dispatched::Started);
        };
        let invocations = retry(false, || this.store.list_invocations(&key)).await?;
        if let Some(invocation) = invocations
            .iter()
            .find(|i| i.invocation_id == invocation_id)
        {
            Inner::settle_child(this, &view, invocation).await?;
        }
        // A cancel that came between the claim and the child's start fenced the attempt
        // out before it could cancel the child: the child is cancelled now.
        let invocations = retry(false, || this.store.list_invocations(&key)).await?;
        let running = invocations
            .iter()
            .any(|i| i.invocation_id == invocation_id && i.status == InvocationStatus::Running);
        if !running {
            Inner::cancel_child_of(this, &key, &invocation_id, &child).await?;
        }
        Ok(Dispatched::Started)
    }

    /// The child run attempt `number` of an invocation is for. A later attempt, which a
    /// person's retry makes, attaches to the child of the attempt before it while that
    /// child has not ended, so two children of one invocation never work at once; once
    /// it has ended, the attempt names a new child.
    async fn child_for(
        this: &Arc<Self>,
        key: &RunKey,
        invocation_id: &str,
        number: u32,
    ) -> Result<String, HostError> {
        let named = |attempt| ids::child_run(&key.tenant, &key.run, invocation_id, attempt);
        // The latest child started: an attempt that attached to one started none.
        for earlier in (1..number).rev().map(named) {
            let child_key = RunKey::new(&key.tenant, &earlier);
            let Some(child) = retry(false, || this.store.get_run(&child_key)).await? else {
                continue;
            };
            let ours = child.parent.as_ref().is_some_and(|p| p.run_id == key.run);
            if ours && !child.ended() {
                return Ok(earlier);
            }
            break;
        }
        Ok(named(number))
    }

    /// Looks after the held attempt of `invocation`, a workflow action's: starts its
    /// child run if it does not exist yet, and once the child has ended, finishes the
    /// attempt with the child's result. Nothing for any other invocation.
    pub(super) async fn settle_child(
        this: &Arc<Self>,
        view: &RunView,
        invocation: &InvocationView,
    ) -> Result<(), HostError> {
        if invocation.status != InvocationStatus::Running || invocation.deadline_ms.is_none() {
            return Ok(());
        }
        let Some(attempt) = invocation.attempt.clone() else {
            return Ok(());
        };
        let package = this.package(&view.package_digest).await?;
        let Some(name) = Inner::child_name(&package, invocation) else {
            return Ok(());
        };
        let output = match Inner::attach(this, view, &package, invocation, name).await? {
            Attached::Running => return Ok(()),
            Attached::Ended(output) => output,
        };
        let output = checked(output, |outcome| {
            package.schema(&invocation.node_id, outcome)
        });
        let Some(result) = super::activity_result(output, &attempt, invocation.attempt_number)
        else {
            return Ok(());
        };
        let evidence = evidence(&result)?;
        let request = FinishAttempt {
            mutation: mutation(
                "finish_attempt",
                format!("finish/{}", attempt.attempt_id),
                json!([attempt, evidence.digest]),
            )?,
            attempt,
            result: evidence,
        };
        match retry(true, || this.store.finish_attempt(request.clone())).await {
            Ok(_) => Ok(()),
            // The attempt ended meanwhile: another engine finished it, or a cancel or a
            // person ended it.
            Err(f) if f.kind == StoreFailureKind::Stale => Ok(()),
            Err(f) if is(&f, StoreFailureKind::Conflict, "request.digest-mismatch") => Ok(()),
            Err(f) => Err(f.into()),
        }
    }

    /// The child run of `invocation`, started now if it does not exist, and what it
    /// says for the parent's attempt.
    async fn attach(
        this: &Arc<Self>,
        view: &RunView,
        package: &Package,
        invocation: &InvocationView,
        name: &str,
    ) -> Result<Attached, HostError> {
        let child_run = child_of(invocation.holder.as_deref()).unwrap_or_else(|| {
            ids::child_run(
                &view.key.tenant,
                &view.key.run,
                &invocation.invocation_id,
                invocation.attempt_number,
            )
        });
        let child_key = RunKey::new(&view.key.tenant, &child_run);
        let bytes = match child_package(&package.bytes, name) {
            Ok(bytes) => bytes,
            Err(e) => return Ok(Attached::Ended(unknown(e, &child_run))),
        };
        let child = match retry(false, || this.store.get_run(&child_key)).await? {
            Some(child) => child,
            None => match Inner::create_child(this, view, package, invocation, &child_key, &bytes)
                .await?
            {
                Ok(child) => child,
                Err(output) => return Ok(Attached::Ended(output)),
            },
        };
        let parent = RunParent {
            run_id: view.key.run.clone(),
            node_id: invocation.node_id.clone(),
        };
        if child.package_digest != digest::package(&bytes) || child.parent.as_ref() != Some(&parent)
        {
            let message = format!(
                "run {child_run} is not the child of this step: it was started from another \
                 workflow or by another run"
            );
            return Ok(Attached::Ended(unknown(message, &child_run)));
        }
        // A parent that stopped or let go of the step before the child existed found
        // no child to cancel: the child is cancelled now, before any step of it runs.
        let child = match child.ended() {
            true => child,
            false => {
                Inner::reconcile_child(this, &child).await?;
                match retry(false, || this.store.get_run(&child.key)).await? {
                    Some(now) => now,
                    None => child,
                }
            }
        };
        if !child.ended() {
            return Ok(Attached::Running);
        }
        Ok(Attached::Ended(
            Inner::result_of(this, &child, &invocation.invocation_id).await?,
        ))
    }

    /// Starts the child run: the parent's pinned entry as a root, with the invocation's
    /// evaluated input, the parent's base folder and artifact, and the parent's step as
    /// its parent. A child the host refuses to start is the attempt's failure; a run
    /// that already holds its key with something else, its unknown result.
    async fn create_child(
        this: &Arc<Self>,
        view: &RunView,
        package: &Package,
        invocation: &InvocationView,
        child_key: &RunKey,
        bytes: &[u8],
    ) -> Result<Result<RunView, ActivityOutput>, HostError> {
        let child_run = &child_key.run;
        let refused = |e: HostError| {
            let details = json!({"childRun": child_run});
            failure(
                e.code(),
                format!("the child run did not start: {e}"),
                details,
            )
        };
        let input = match canonical::parse(&invocation.input) {
            Ok(input) => input,
            Err(e) => return Ok(Err(refused(HostError::invalid(e.code(), e.to_string())))),
        };
        let started = evidence(&RunStarted {
            tenant: child_key.tenant.clone(),
            run_id: child_run.clone(),
            input: input.clone(),
        })?;
        let Checked {
            package: bytes,
            workflow,
            result_channels,
        } = match check_workflow(
            &*this.reducer,
            &this.activities,
            this.config.limits,
            bytes,
            &started,
        ) {
            Ok(checked) => checked,
            Err(e) => return Ok(Err(refused(e))),
        };
        if let Some(schema) = workflow.get("inputSchema") {
            if let Err(misfit) = runspore_schema::fit_input(schema, &input) {
                return Ok(Err(refused(HostError::InputInvalid(misfit))));
            }
        }
        let visit = visit_of(
            &view.key,
            &invocation.node_id,
            &invocation.invocation_id,
            package.max_visits,
        )
        .unwrap_or(1);
        // A later attempt, a person's retry, starts its own child: `<visit>.<attempt>`.
        let mut start_key = format!(
            "{}/{}",
            view.start_key,
            ids::activation(&invocation.node_id, visit)
        );
        if invocation.attempt_number > 1 {
            start_key += &format!(".{}", invocation.attempt_number);
        }
        let artifact = match &view.artifact_digest {
            Some(digest) => retry(false, || this.store.get_artifact(digest))
                .await?
                .map(|bytes| StoredArtifact {
                    digest: digest.clone(),
                    bytes,
                }),
            None => None,
        };
        // Each step runner the child's `component` actions name, as `start` checks the
        // root's: sealed under the child's folder of the artifact, and a runner.
        let manifest = match &view.artifact_digest {
            Some(digest) => this.manifest(digest).await.ok(),
            None => None,
        };
        let sealed = manifest
            .as_deref()
            .zip(artifact.as_ref().map(|a| &a.bytes[..]));
        let within = format!("workflows/{}/", package_name(&workflow));
        if let Err(e) = crate::component::check_runners_in(&bytes, sealed, &within) {
            return Ok(Err(refused(e)));
        }
        let package_digest = digest::package(&bytes);
        let request = CreateRun {
            mutation: mutation(
                "create_run",
                format!("child/{child_run}"),
                json!([child_key, start_key, package_digest, started.digest]),
            )?,
            key: child_key.clone(),
            start_key,
            package_digest,
            package: bytes,
            started,
            base_dir: view.base_dir.clone(),
            artifact,
            parent: Some(RunParent {
                run_id: view.key.run.clone(),
                node_id: invocation.node_id.clone(),
            }),
            result_channels,
        };
        match retry(true, || this.store.create_run(request.clone())).await {
            Ok(_) => {}
            Err(f) if f.kind == StoreFailureKind::Conflict => {
                let message = format!("the child run {child_run} cannot be started: {f}");
                return Ok(Err(unknown(message, child_run)));
            }
            Err(f) => return Err(f.into()),
        }
        failpoint::hit("host.attempt.after-effect");
        let child = retry(false, || this.store.get_run(child_key)).await?;
        Ok(child.ok_or_else(|| unknown(format!("run {child_run} is gone"), child_run)))
    }

    /// The parent's result of an ended child run (spec/host.md §2, Child runs).
    async fn result_of(
        this: &Arc<Self>,
        child: &RunView,
        invocation_id: &str,
    ) -> Result<ActivityOutput, HostError> {
        let child_run = &child.key.run;
        if child.status == STATUS_CANCELLED {
            let engine = Engine {
                inner: this.clone(),
            };
            let cancel = engine.cancel_record(child).await?;
            let by_parent = format!("cancel/{}", parent_request(invocation_id));
            let details = json!({"childRun": child_run});
            return Ok(match cancel.is_some_and(|c| c.request_id == by_parent) {
                true => failure(
                    CANCELLED_BY_PARENT,
                    format!("this step cancelled its child run {child_run}"),
                    details,
                ),
                false => failure(
                    CHILD_CANCELLED,
                    format!("the child run {child_run} was cancelled"),
                    details,
                ),
            });
        }
        let Some(state) = child.state() else {
            let message = format!("the state of run {child_run} cannot be read");
            return Ok(unknown(message, child_run));
        };
        Ok(match (state.status, state.result.as_ref()) {
            (RunStatus::Completed, result) => ActivityOutput::Success {
                outcome: state.ending().unwrap_or_default().to_string(),
                output: match result {
                    Some(RunResult::Output(output)) => output.clone(),
                    _ => Value::Null,
                },
            },
            (RunStatus::Failed, Some(RunResult::Error(error))) => failure(
                &error.code,
                error.message.clone(),
                json!({"childRun": child_run, "nodeId": error.node_id,
                       "details": error.details}),
            ),
            _ => unknown(
                format!("run {child_run} ended {} with no result", child.status),
                child_run,
            ),
        })
    }

    /// After a turn of `key` committed: its `activity.cancel` commands cancel the
    /// child run of each workflow action they name, and once the run has ended, its
    /// parent's attempt gets its result. Failures wait for the next sweep.
    pub(super) fn after_turn<'a>(
        this: &'a Arc<Self>,
        key: &'a RunKey,
        status: &'a str,
        commands: &'a [Command],
    ) -> Boxed<'a, ()> {
        Box::pin(async move {
            let cancelled: BTreeSet<String> = commands
                .iter()
                .filter(|command| command.kind == command_kind::ACTIVITY_CANCEL)
                .filter_map(|command| serde_json::from_slice(&command.payload).ok())
                .map(|cancel: CancelActivity| cancel.invocation_id)
                .collect();
            if !cancelled.is_empty() {
                let invocations = retry(false, || this.store.list_invocations(key)).await;
                for invocation in invocations.iter().flatten() {
                    let id = &invocation.invocation_id;
                    if !cancelled.contains(id) {
                        continue;
                    }
                    if let Some(child) = child_of(invocation.holder.as_deref()) {
                        let _ = Inner::cancel_child_of(this, key, id, &child).await;
                    }
                }
            }
            // `RunStatus::parse` reads no 0.3 status, so the ended ones are named here.
            let ended = [
                RunStatus::Completed,
                RunStatus::Failed,
                RunStatus::Cancelled,
            ];
            if ended.iter().any(|s| s.as_str() == status) {
                let _ = Inner::settle_parent(this, key).await;
            }
        })
    }

    /// When `key` is a child run that has ended, finishes its parent's attempt.
    pub(super) async fn settle_parent(this: &Arc<Self>, key: &RunKey) -> Result<(), HostError> {
        let Some(child) = retry(false, || this.store.get_run(key)).await? else {
            return Ok(());
        };
        let Some(parent) = &child.parent else {
            return Ok(());
        };
        let parent_key = RunKey::new(&key.tenant, &parent.run_id);
        let Some(view) = retry(false, || this.store.get_run(&parent_key)).await? else {
            return Ok(());
        };
        let invocations = retry(false, || this.store.list_invocations(&parent_key)).await?;
        let invocation = invocations.iter().find(|i| {
            i.status == InvocationStatus::Running
                && child_of(i.holder.as_deref()).as_deref() == Some(key.run.as_str())
        });
        match invocation {
            Some(invocation) => Inner::settle_child(this, &view, invocation).await,
            None => Ok(()),
        }
    }

    /// Cancels `child_run`, the child run of the invocation `invocation_id` of `key`,
    /// if it exists, is that run's child and has not ended, as its parent's cancel.
    pub(super) fn cancel_child_of<'a>(
        this: &'a Arc<Self>,
        key: &'a RunKey,
        invocation_id: &'a str,
        child_run: &'a str,
    ) -> Boxed<'a, Result<(), HostError>> {
        Box::pin(async move {
            let child_key = RunKey::new(&key.tenant, child_run);
            let Some(child) = retry(false, || this.store.get_run(&child_key)).await? else {
                return Ok(());
            };
            let ours = child.parent.as_ref().is_some_and(|p| p.run_id == key.run);
            if !ours || child.ended() {
                return Ok(());
            }
            let request = parent_request(invocation_id);
            let reason = format!(
                "its parent run {} cancelled step {}",
                key.run,
                child.parent.as_ref().map_or("", |p| p.node_id.as_str())
            );
            let package = this.package(&child.package_digest).await?;
            if child.quarantine.is_some() || !package.cancels_by_event() {
                return Inner::cancel_stored(this, &child_key, &request, &reason).await;
            }
            let body = evidence(&RunCancelled {
                reason: Some(reason),
            })?;
            let receipt = this
                .append(
                    &child_key,
                    format!("cancel/{request}"),
                    ids::event_for_cancel(&request),
                    event_kind::RUN_CANCELLED,
                    body,
                )
                .await?;
            if receipt.disposition != Disposition::Applied {
                return Ok(());
            }
            // The child's turns, until the cancel is consumed: its own steps stop, and
            // its children are cancelled in turn.
            let mut applied = child.applied_sequence;
            loop {
                Inner::coordinate(this, &child_key, &mut TickReport::default()).await?;
                let Some(child) = retry(false, || this.store.get_run(&child_key)).await? else {
                    return Ok(());
                };
                if !child.pending() || child.ended() || child.quarantine.is_some() {
                    return Ok(());
                }
                if child.applied_sequence == applied {
                    return Ok(());
                }
                applied = child.applied_sequence;
            }
        })
    }

    /// A store cancel of a run of a 0.1 or 0.2 document, or of a quarantined run: the
    /// stops of its held attempts run, its children are cancelled, and its parent's
    /// attempt gets its result.
    pub(super) fn cancel_stored<'a>(
        this: &'a Arc<Self>,
        key: &'a RunKey,
        request_id: &'a str,
        reason: &'a str,
    ) -> Boxed<'a, Result<(), HostError>> {
        Box::pin(async move {
            let request = CancelRun {
                mutation: mutation(
                    "cancel_run",
                    format!("cancel/{request_id}"),
                    json!([key, reason]),
                )?,
                key: key.clone(),
                reason: Some(reason.to_string()),
            };
            let receipt = retry(true, || this.store.cancel_run(request.clone())).await?;
            if receipt.disposition == Disposition::Applied {
                this.stop_expired(key, &receipt.value.expired).await;
                Inner::cancel_children(this, key, &receipt.value.expired).await;
                let _ = Inner::settle_parent(this, key).await;
            }
            Ok(())
        })
    }

    /// Cancels `child`, a child run of a workflow step, when its parent no longer waits
    /// for it, as the parent's cancel: the step's attempt was cancelled, abandoned or
    /// expired, or the parent stops (0.3) and awaits it. What a crash between the
    /// parent's cancel and its child's would leave undone. Repeating it changes nothing.
    pub(super) async fn reconcile_child(
        this: &Arc<Self>,
        child: &RunView,
    ) -> Result<(), HostError> {
        let Some(parent) = child.parent.as_ref().filter(|_| !child.ended()) else {
            return Ok(());
        };
        let parent_key = RunKey::new(&child.key.tenant, &parent.run_id);
        let Some(view) = retry(false, || this.store.get_run(&parent_key)).await? else {
            return Ok(());
        };
        let invocations = retry(false, || this.store.list_invocations(&parent_key)).await?;
        // A run started by `spore start` from a step is named by no holder handle.
        let Some(invocation) = invocations
            .iter()
            .find(|i| child_of(i.holder.as_deref()).as_deref() == Some(child.key.run.as_str()))
        else {
            return Ok(());
        };
        let stopping = view.state().is_some_and(|s| s.pending.is_some());
        if invocation.status == InvocationStatus::Running && !stopping && !view.ended() {
            return Ok(());
        }
        Inner::cancel_child_of(this, &parent_key, &invocation.invocation_id, &child.key.run).await
    }

    /// [`Inner::reconcile_child`] of each child run the workflow steps of `view` started.
    pub(super) async fn reconcile_children(
        this: &Arc<Self>,
        view: &RunView,
    ) -> Result<(), HostError> {
        let invocations = retry(false, || this.store.list_invocations(&view.key)).await?;
        for invocation in &invocations {
            let Some(child) = child_of(invocation.holder.as_deref()) else {
                continue;
            };
            let key = RunKey::new(&view.key.tenant, &child);
            if let Some(child) = retry(false, || this.store.get_run(&key)).await? {
                Inner::reconcile_child(this, &child).await?;
            }
        }
        Ok(())
    }

    /// Cancels the child run of each of `expired`, the attempts a store cancel ended.
    pub(super) async fn cancel_children(
        this: &Arc<Self>,
        key: &RunKey,
        expired: &[CancelledAttempt],
    ) {
        let children: BTreeSet<(&str, String)> = expired
            .iter()
            .filter_map(|c| {
                Some((
                    c.attempt.invocation_id.as_str(),
                    child_of(c.holder.as_deref())?,
                ))
            })
            .collect();
        for (invocation_id, child) in &children {
            let _ = Inner::cancel_child_of(this, key, invocation_id, child).await;
        }
    }

    /// Settles every held workflow action's attempt of the tenant (the sweep, spec/host.md
    /// §2 `tick`): a child started by an engine that died before it was created is
    /// created now, and a child that ended gives its parent its result.
    pub(super) async fn settle_children(this: &Arc<Self>, view: &RunView) -> Result<(), HostError> {
        let invocations = retry(false, || this.store.list_invocations(&view.key)).await?;
        let package = this.package(&view.package_digest).await?;
        for invocation in &invocations {
            if Inner::child_name(&package, invocation).is_some() {
                Inner::settle_child(this, view, invocation).await?;
            }
        }
        Ok(())
    }
}
