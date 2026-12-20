//! Steps outside the worker (spec/host.md §2): an actor claims an `external` step's
//! attempt, renews it, and reports its result; the work an async command started
//! reports the same way; a person may abandon either. A step this host falls short of
//! waits outside the worker too, as `capability-missing`.

use std::path::PathBuf;

use runspore_types::canonical;
use runspore_types::capabilities::STORE_CHANNEL;
use runspore_types::digest::ids;
use runspore_types::model::{
    workflow_action, ActivityResult, AttemptStatus, ErrorInfo, InvocationPhase, InvocationState,
    OUTCOME_EXHAUSTED,
};
use runspore_types::store::*;
use serde_json::{json, Value};

use super::held::{now_ms, outcomes};
use super::{
    cut_off, evidence, mutation, retry, CutOff, Engine, Inner, Package, TickReport, Undeliverable,
    ARTIFACT_UNREADABLE, FILES_DIR_MISSING, FILES_UNWRITABLE,
};
use crate::arrival::Arrow;
use crate::error::HostError;
use crate::external::{self, Async, External, StepToken};
use crate::files::Unmade;
use crate::holder::Answer;
use crate::needs::{need, Facts, Needs};

/// The largest result body an actor may report.
const MAX_RESULT_BYTES: usize = 64 * 1024;
/// The code of a reported failure that names none.
const STEP_FAILED: &str = "step.failed";

/// Whether an async step waits for an actor or is held, or whether this host lacks
/// what the step's action needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepState {
    Ready,
    Held,
    CapabilityMissing,
}

impl StepState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Held => "held",
            Self::CapabilityMissing => "capability-missing",
        }
    }
}

/// The step a run waits at outside the worker, as `status` shows it: an async step, or
/// one this host falls short of. Never its input, owner or fence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AsyncStep {
    /// The action's kind: `external`, `command` for an async command, or any kind this
    /// host falls short of.
    pub kind: String,
    pub actor: Option<String>,
    pub state: StepState,
    /// The attempt the kernel last authorized.
    pub attempt: u32,
    pub invocation_id: String,
    pub node_id: String,
    pub action_id: String,
    /// While held: the holder handle given at the claim or printed by the start.
    pub holder: Option<Value>,
    pub deadline_ms: Option<u64>,
    pub lease_until_ms: Option<u64>,
    /// While `capability-missing`: what this host lacks and what to restore.
    pub missing: Option<String>,
    /// While held: what the latest `waits` line a watch this engine runs printed says
    /// the holder waits for.
    pub waits: Option<String>,
    /// While held: the candidate answer the attempt holds.
    pub candidate: Option<Candidate>,
    /// Kind `workflow`: the child run the step waits for (§2, Child runs).
    pub child_run: Option<String>,
}

/// A held attempt's candidate answer as `status` shows it: its outcome and when it was
/// stored, never its output (spec/host.md §2, Candidate answers).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub outcome: String,
    pub at_ms: u64,
}

impl Candidate {
    /// The candidate an invocation's latest attempt holds, if any.
    fn of(invocation: &InvocationView) -> Option<Self> {
        let result: ActivityResult = canonical::decode(invocation.candidate.as_deref()?).ok()?;
        Some(Self {
            outcome: result.outcome?,
            at_ms: invocation.candidate_at_ms?,
        })
    }
}

/// A candidate answer the store took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepProposed {
    pub key: RunKey,
    pub invocation_id: String,
    pub attempt: u32,
    pub candidate: Candidate,
}

/// A withdrawal: whether the attempt held a candidate answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepWithdrawn {
    pub key: RunKey,
    pub invocation_id: String,
    pub attempt: u32,
    pub withdrawn: bool,
}

/// What an actor gets from a claim: everything needed to do the step.
#[derive(Debug, Clone, PartialEq)]
pub struct StepClaim {
    pub token: StepToken,
    pub key: RunKey,
    pub node_id: String,
    pub action_id: String,
    pub invocation_id: String,
    pub attempt: u32,
    pub input: Value,
    /// The node's evaluated `params`, `{}` when it has none.
    pub params: Value,
    pub outcomes: Vec<String>,
    /// The node's `outputSchemas`, or an empty object.
    pub output_schemas: Value,
    pub deadline_ms: u64,
    pub lease_until_ms: u64,
    /// The result channel the run recorded for the action at `start`.
    pub result_channel: String,
    /// The step files folder, its instructions file and the work folder, when the
    /// engine has a `files_dir`.
    pub files: Option<PathBuf>,
    pub instructions: Option<PathBuf>,
    pub work_dir: Option<PathBuf>,
}

/// A report or an abandon that the store took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepReport {
    pub key: RunKey,
    pub invocation_id: String,
    pub attempt: u32,
    pub disposition: Disposition,
}

/// A renewal: the new lease end and the deadline it never passes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRenewed {
    pub key: RunKey,
    pub lease_until_ms: u64,
    pub deadline_ms: Option<u64>,
}

/// The step a run is at, as `spore step show` describes it: never its input or token.
#[derive(Debug, Clone, PartialEq)]
pub struct StepDescription {
    pub key: RunKey,
    pub node_id: String,
    /// `activity` or `await-signal`.
    pub node_kind: String,
    pub activation_id: String,
    /// The action of an activity node.
    pub action_id: Option<String>,
    /// The signal an await-signal node waits for.
    pub signal: Option<String>,
    /// The action's outcomes, or the outcomes the node routes but `exhausted`.
    pub outcomes: Vec<String>,
    /// The node's `outputSchemas`, or an empty object.
    pub output_schemas: Value,
    /// The step files folder and its instructions file, when the run has an artifact.
    pub files: Option<PathBuf>,
    pub instructions: Option<PathBuf>,
    /// The arrow that brought the run to the node, `None` at the start node's first
    /// activation.
    pub from: Option<Arrow>,
    /// The candidate answer the step's held attempt holds.
    pub candidate: Option<Candidate>,
}

/// What a claim hands the actor from the package.
struct Wanted {
    outcomes: Vec<String>,
    schemas: Value,
    external: External,
    channel: String,
}

/// A held attempt a token names, with what the host needs to check a report.
struct Held {
    attempt: AttemptRef,
    number: u32,
    node_id: String,
    bounds: Async,
    outcomes: Vec<String>,
    schemas: Value,
    deadline_ms: Option<u64>,
}

/// The `success` result an actor reports for `held`: an outcome the action declares and
/// output in the canonical domain that fits the outcome's schema, or the refusal.
fn success(held: &Held, outcome: &str, output: Value) -> Result<ActivityResult, HostError> {
    if !held.outcomes.iter().any(|o| o == outcome) {
        return Err(HostError::invalid(
            "step.undeclared-outcome",
            format!(
                "step {} declares the outcomes {}, not \"{outcome}\"",
                held.node_id,
                held.outcomes.join(", ")
            ),
        ));
    }
    canonical::to_vec(&output)
        .map_err(|e| HostError::invalid("step.output-not-canonical", e.to_string()))?;
    if let Some(schema) = held.schemas.get(outcome) {
        runspore_schema::fit(outcome, schema, &output).map_err(HostError::OutputInvalid)?;
    }
    Ok(ActivityResult {
        invocation_id: held.attempt.invocation_id.clone(),
        attempt_id: held.attempt.attempt_id.clone(),
        attempt: held.number,
        status: AttemptStatus::Success,
        outcome: Some(outcome.to_string()),
        output,
        error: None,
        retryable: true,
    })
}

/// `evidence`, refused when its body is over 64 KiB.
fn sized(evidence: Evidence) -> Result<Evidence, HostError> {
    if evidence.body.len() > MAX_RESULT_BYTES {
        return Err(HostError::invalid(
            "step.output-too-large",
            format!(
                "the result is {} bytes; at most {MAX_RESULT_BYTES}",
                evidence.body.len()
            ),
        ));
    }
    Ok(evidence)
}

/// Step files that could not be made, under the code a dispatch would quarantine with.
fn unmade(unmade: Unmade) -> HostError {
    match unmade {
        Unmade::Unreadable(details) => HostError::invalid(ARTIFACT_UNREADABLE, details),
        Unmade::Unwritable(details) | Unmade::DiskFull(details) => {
            HostError::invalid(FILES_UNWRITABLE, details)
        }
        Unmade::DirMissing => HostError::invalid(
            FILES_DIR_MISSING,
            "the run's workflow declares files, and the engine has no files_dir",
        ),
    }
}

fn token_invalid(message: impl Into<String>) -> HostError {
    HostError::invalid("step.token-invalid", message)
}

/// A fresh owner for one claim, so its token names that claim alone.
fn fresh_owner() -> Result<String, HostError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|e| HostError::invalid("step.owner-unavailable", format!("random source: {e}")))?;
    Ok(bytes.iter().fold(String::from("actor-"), |mut id, b| {
        id.push_str(&format!("{b:02x}"));
        id
    }))
}

impl Engine {
    /// The async step the run is at, or the step this host falls short of, if any
    /// (spec/host.md §2, Waiting on a step, The handshake): an external step, ready or
    /// held, or an async command's held attempt.
    pub async fn async_step(&self, view: &RunView) -> Result<Option<AsyncStep>, HostError> {
        // With several positions (0.3), the first scheduled invocation that is an
        // async step is the step shown and claimed; the next one follows it.
        Ok(self.open_steps(view).await?.0.into_iter().next())
    }

    /// Every scheduled invocation of the run that is an async step, in position order,
    /// and whether another scheduled invocation is a step a worker runs.
    async fn open_steps(&self, view: &RunView) -> Result<(Vec<AsyncStep>, bool), HostError> {
        let scheduled: Vec<InvocationState> = view
            .state()
            .map(|s| {
                s.invocations()
                    .filter(|i| i.state == InvocationPhase::Scheduled)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let package = self.inner.package(&view.package_digest).await?;
        let (mut steps, mut worker_step) = (Vec::new(), false);
        for scheduled in scheduled {
            match self.async_step_of(view, &package, &scheduled).await? {
                Some(step) => steps.push(step),
                None => worker_step = true,
            }
        }
        Ok((steps, worker_step))
    }

    /// The async step `scheduled` is, if it is one (see `async_step`).
    async fn async_step_of(
        &self,
        view: &RunView,
        package: &Package,
        scheduled: &InvocationState,
    ) -> Result<Option<AsyncStep>, HostError> {
        let Some(action) = package.actions.get(&scheduled.action_id) else {
            return Ok(None);
        };
        let channel = view.result_channels.get(&scheduled.action_id);
        let missing = self
            .inner
            .missing(&scheduled.action_id, action, channel.map(String::as_str));
        let is_external = external::is_external(action);
        let is_workflow = workflow_action(action).is_some();
        if !matches!(external::async_of(action), Ok(Some(_))) && missing.is_none() && !is_workflow {
            return Ok(None);
        }
        let actor = match is_external {
            true => external::parse(action).ok().and_then(|e| e.actor),
            false => None,
        };
        let kind = action
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let invocations = self.list_invocations(&view.key).await?;
        let Some(invocation) = invocations
            .into_iter()
            .find(|i| i.invocation_id == scheduled.invocation_id)
        else {
            return Ok(None);
        };
        let candidate = Candidate::of(&invocation);
        let mut step = AsyncStep {
            kind: kind.to_string(),
            actor,
            state: StepState::Ready,
            attempt: invocation.attempt_number,
            invocation_id: invocation.invocation_id,
            node_id: invocation.node_id,
            action_id: invocation.action_id,
            holder: None,
            deadline_ms: None,
            lease_until_ms: None,
            missing: None,
            waits: None,
            candidate: None,
            child_run: None,
        };
        // An async command is held only once its start has handed over: a pending one
        // waits for a worker, and a running one without a deadline is still starting
        // (or is a step a worker runs).
        let held_by_worker = invocation.deadline_ms.is_none();
        match invocation.status {
            InvocationStatus::Pending if missing.is_some() => {
                step.state = StepState::CapabilityMissing;
                step.missing = missing;
            }
            InvocationStatus::Pending if !is_external => return Ok(None),
            InvocationStatus::Pending => {}
            InvocationStatus::Running if !is_external && held_by_worker => return Ok(None),
            InvocationStatus::Running => {
                // A held attempt this host can no longer look after the way the run
                // recorded is left untouched as well.
                step.state = match missing {
                    Some(_) => StepState::CapabilityMissing,
                    None => StepState::Held,
                };
                step.missing = missing;
                step.child_run = is_workflow
                    .then(|| super::child::child_of(invocation.holder.as_deref()))
                    .flatten();
                step.waits = match is_workflow {
                    true => None,
                    false => self.holder_waits(&view.key),
                };
                step.holder = invocation
                    .holder
                    .as_deref()
                    .and_then(|bytes| canonical::parse(bytes).ok());
                step.deadline_ms = invocation.deadline_ms;
                step.lease_until_ms = invocation.lease_until_ms;
                step.candidate = candidate;
            }
            // Its result is in and not yet applied: the run is about to move on.
            InvocationStatus::Settled => return Ok(None),
        }
        Ok(Some(step))
    }

    /// The step the run is at, without claiming, probing or recording anything; `None`
    /// when the run is finished or not at an activity or await-signal node. The step
    /// files are checked, or made again, as before a dispatch; when they cannot be, the
    /// error is returned and the run is left as it is.
    pub async fn describe_step(
        &self,
        view: &RunView,
    ) -> Result<Option<StepDescription>, HostError> {
        if view.ended() {
            return Ok(None);
        }
        let state = view.state();
        // With several positions (0.3), the first one is described.
        let Some(position) = state
            .filter(|s| !s.status.is_terminal())
            .and_then(|s| s.positions.into_iter().next())
        else {
            return Ok(None);
        };
        let package = self.inner.package(&view.package_digest).await?;
        let Some(node) = package.nodes.get(&position.node_id) else {
            return Ok(None);
        };
        let kind = node["kind"].as_str().unwrap_or_default();
        let (action_id, signal, outcomes) = match kind {
            "activity" => {
                let action_id = node["action"].as_str().unwrap_or_default().to_string();
                let action = package.actions.get(&action_id).unwrap_or(&Value::Null);
                // A workflow action's outcomes are its child's endings (kernel.md W17).
                let outcomes = match workflow_action(action).flatten() {
                    Some(child) => package.child_outcomes(child),
                    None => outcomes(action),
                };
                (Some(action_id), None, outcomes)
            }
            "await-signal" => {
                let routed = node["outcomes"].as_object().into_iter().flatten();
                let routed = routed
                    .map(|(outcome, _)| outcome.clone())
                    .filter(|outcome| outcome != OUTCOME_EXHAUSTED);
                let signal = node["signal"].as_str().map(String::from);
                (None, signal, routed.collect())
            }
            _ => return Ok(None),
        };
        let made = self
            .inner
            .step_files(view, &position.node_id, action_id.as_deref())
            .await
            .map_err(unmade)?;
        let files = made.map(|(files, _lock)| files);
        let candidate = match kind {
            "activity" => self
                .list_invocations(&view.key)
                .await?
                .iter()
                .filter(|i| i.node_id == position.node_id && i.status == InvocationStatus::Running)
                .find_map(Candidate::of),
            _ => None,
        };
        let from = self
            .arrival(view)
            .await?
            .arrow_into(&position.activation_id)
            .cloned();
        Ok(Some(StepDescription {
            key: view.key.clone(),
            node_id: position.node_id,
            node_kind: kind.to_string(),
            activation_id: position.activation_id,
            action_id,
            signal,
            outcomes,
            output_schemas: node
                .get("outputSchemas")
                .cloned()
                .unwrap_or_else(|| json!({})),
            files: files.as_ref().map(|f| f.dir.clone()),
            instructions: files.and_then(|f| f.instructions),
            from,
            candidate,
        }))
    }

    /// What the run needs (spec/cli.md, What a run needs), with the async step it is at
    /// and its cut-off try. `runs` are where to look for the runs it started.
    pub async fn needs(&self, view: &RunView, runs: &[RunView]) -> Result<Needs, HostError> {
        let (steps, worker_step) = self.open_steps(view).await?;
        let deciding = crate::needs::deciding(&steps, worker_step).cloned();
        let child_unfinished = runs.iter().any(|run| {
            !run.ended()
                && run
                    .parent
                    .as_ref()
                    .is_some_and(|p| p.run_id == view.key.run)
        });
        // A try held outside the worker is never cut off: its probe and its lease say.
        let cut_off = match deciding.is_none() && !view.ended() {
            true => self.cut_off_try(view).await?,
            false => None,
        };
        let facts = Facts {
            step: deciding.as_ref(),
            cut_off: cut_off.is_some(),
            child_unfinished,
        };
        Ok(Needs {
            need: need(view, &facts),
            cut_off,
            // The step that explains the need, else the first one, to show.
            step: deciding.or_else(|| steps.into_iter().next()),
        })
    }

    /// The run's claimed try when nothing works it any more. With several positions
    /// (0.3), the first cut-off try.
    async fn cut_off_try(&self, view: &RunView) -> Result<Option<CutOff>, HostError> {
        let Some(state) = view.state() else {
            return Ok(None);
        };
        if state.invocations().next().is_none() {
            return Ok(None);
        }
        let invocations = self.list_invocations(&view.key).await?;
        let now = now_ms();
        let cut = state.invocations().find_map(|invocation| {
            let stored = invocations
                .iter()
                .find(|i| i.invocation_id == invocation.invocation_id)?;
            cut_off(stored, now)
        });
        Ok(cut)
    }

    /// Claims a ready external step whose action's label is `actor` (both absent counts
    /// as equal): that run's, or with no run the oldest of the tenant. `None` when there
    /// is nothing to claim.
    pub async fn claim_step(
        &self,
        run: Option<&str>,
        actor: Option<&str>,
        holder: Option<Value>,
    ) -> Result<Option<StepClaim>, HostError> {
        let holder = match holder {
            None => None,
            Some(holder) => {
                let bytes = canonical::to_vec(&holder)
                    .map_err(|e| HostError::invalid("holder.invalid", e.to_string()))?;
                if bytes.len() > MAX_HOLDER_BYTES {
                    return Err(HostError::invalid(
                        "holder.invalid",
                        format!(
                            "the holder handle is {} bytes; at most {MAX_HOLDER_BYTES}",
                            bytes.len()
                        ),
                    ));
                }
                Some(bytes)
            }
        };
        if let Some(run) = run {
            // A held step whose holder is gone frees the run's step for this claim.
            let key = self.key(run);
            if self.probe_step(&key).await?.is_some_and(Answer::ends) {
                self.inner
                    .coordinate(&key, &mut TickReport::default())
                    .await?;
            }
        }
        for (key, invocation_id) in self.ready_steps(run).await? {
            let Some((invocation, package, channel)) =
                self.inner.invocation_package(&key, &invocation_id).await?
            else {
                continue;
            };
            let Some(action) = package
                .actions
                .get(&invocation.action_id)
                .filter(|a| external::is_external(a))
            else {
                continue;
            };
            let Ok(external) = external::parse(action) else {
                continue;
            };
            // A step this host falls short of is not claimed, so its attempt is untouched.
            if external.actor.as_deref() != actor
                || self
                    .inner
                    .missing(&invocation.action_id, action, channel.as_deref())
                    .is_some()
            {
                continue;
            }
            let wanted = Wanted {
                outcomes: outcomes(action),
                schemas: package
                    .nodes
                    .get(&invocation.node_id)
                    .and_then(|n| n.get("outputSchemas"))
                    .cloned()
                    .unwrap_or_else(|| json!({})),
                external,
                channel: channel.unwrap_or_else(|| STORE_CHANNEL.to_string()),
            };
            if let Some(claim) = self
                .claim_one(&key, &invocation_id, wanted, holder.clone())
                .await?
            {
                return Ok(Some(claim));
            }
        }
        Ok(None)
    }

    /// Pending invocations that may be external steps: the run's, or the tenant's in
    /// the order they are taken: highest action `priority` first, then oldest
    /// `notBeforeMs` first.
    async fn ready_steps(&self, run: Option<&str>) -> Result<Vec<(RunKey, String)>, HostError> {
        if let Some(run) = run {
            let key = self.key(run);
            if self.get_run(&key).await?.is_none() {
                return Err(HostError::Store(StoreFailure::new(
                    StoreFailureKind::NotFound,
                    "run.not-found",
                    format!("run {run} does not exist"),
                )));
            }
            let invocations = self.list_invocations(&key).await?;
            return Ok(invocations
                .into_iter()
                .filter(|i| i.status == InvocationStatus::Pending)
                .map(|i| (key.clone(), i.invocation_id))
                .collect());
        }
        let tenant = &self.inner.config.tenant;
        let due = self.inner.scan_due().await?;
        Ok(self
            .inner
            .queue(due)
            .await
            .into_iter()
            .filter(|(key, _)| &key.tenant == tenant)
            .collect())
    }

    /// Gives the step its files and claims it; `None` when another claimer got there
    /// first or the run was quarantined instead.
    async fn claim_one(
        &self,
        key: &RunKey,
        invocation_id: &str,
        wanted: Wanted,
        holder: Option<Vec<u8>>,
    ) -> Result<Option<StepClaim>, HostError> {
        let inner = &self.inner;
        let external = &wanted.external;
        // The files stay; the actor's work outlives this process, so the lock does not.
        let delivery = match inner.deliver(key, invocation_id).await? {
            Ok(delivery) => delivery,
            Err(Undeliverable::Quarantined | Undeliverable::Skip) => return Ok(None),
        };
        let owner = fresh_owner()?;
        let request = ClaimAttempt {
            mutation: mutation(
                "claim_attempt",
                format!("step-claim/{invocation_id}/{owner}"),
                json!([
                    key,
                    invocation_id,
                    owner,
                    external.bounds.lease_ms(),
                    holder,
                    external.bounds.timeout_ms
                ]),
            )?,
            key: key.clone(),
            invocation_id: invocation_id.to_string(),
            worker: owner,
            lease_duration_ms: external.bounds.lease_ms(),
            holder,
            deadline_duration_ms: Some(external.bounds.timeout_ms),
        };
        let claim = match retry(true, || inner.store.claim_attempt(request.clone())).await {
            Ok(receipt) => receipt.value,
            Err(f) if matches!(f.kind, StoreFailureKind::Conflict | StoreFailureKind::Stale) => {
                return Ok(None)
            }
            Err(f) => return Err(f.into()),
        };
        let input = canonical::parse(&claim.input)
            .map_err(|e| HostError::invalid(e.code(), e.to_string()))?;
        let params = match claim.params.as_deref() {
            Some(bytes) => {
                canonical::parse(bytes).map_err(|e| HostError::invalid(e.code(), e.to_string()))?
            }
            None => Value::Object(serde_json::Map::new()),
        };
        let files = delivery.files.as_ref();
        Ok(Some(StepClaim {
            token: StepToken::of(&claim.attempt, claim.attempt_number),
            key: key.clone(),
            node_id: claim.node_id,
            action_id: claim.action_id,
            invocation_id: invocation_id.to_string(),
            attempt: claim.attempt_number,
            input,
            params,
            outcomes: wanted.outcomes,
            output_schemas: wanted.schemas,
            deadline_ms: claim.deadline_ms.unwrap_or(claim.lease_until_ms),
            lease_until_ms: claim.lease_until_ms,
            result_channel: wanted.channel,
            files: files.map(|f| f.dir.clone()),
            instructions: files.and_then(|f| f.instructions.clone()),
            work_dir: delivery.work_dir.clone(),
        }))
    }

    /// The attempt a token names, if it is an attempt of an external step or an async
    /// command of its run.
    async fn held(&self, token: &str) -> Result<Held, HostError> {
        let token: StepToken = token
            .parse()
            .map_err(|()| token_invalid("not a step token"))?;
        let attempt = token.attempt_ref(&self.inner.config.tenant);
        let unknown = || {
            token_invalid(format!(
                "the token names no attempt of an external step or an async command of run {}",
                token.run
            ))
        };
        let view = self.get_run(&attempt.key).await?.ok_or_else(unknown)?;
        let invocation = self
            .list_invocations(&attempt.key)
            .await?
            .into_iter()
            .find(|i| i.invocation_id == attempt.invocation_id && token.attempt <= i.attempt_number)
            .ok_or_else(unknown)?;
        let package = self.inner.package(&view.package_digest).await?;
        let action = package
            .actions
            .get(&invocation.action_id)
            .ok_or_else(unknown)?;
        let bounds = external::async_of(action)
            .ok()
            .flatten()
            .ok_or_else(unknown)?;
        let schemas = package
            .nodes
            .get(&invocation.node_id)
            .and_then(|n| n.get("outputSchemas"))
            .cloned()
            .unwrap_or(Value::Null);
        Ok(Held {
            attempt,
            number: token.attempt,
            outcomes: outcomes(action),
            node_id: invocation.node_id,
            bounds,
            schemas,
            deadline_ms: invocation.deadline_ms,
        })
    }

    /// Extends the held attempt's lease by `leaseMs` (or `timeoutMs`), never past its
    /// deadline.
    pub async fn renew_step(&self, token: &str) -> Result<StepRenewed, HostError> {
        let held = self.held(token).await?;
        let extend_ms = held.bounds.lease_ms();
        let request = Heartbeat {
            mutation: mutation(
                "heartbeat",
                self.inner
                    .unique(&format!("step-renew/{}", held.attempt.attempt_id)),
                json!([held.attempt, extend_ms]),
            )?,
            attempt: held.attempt.clone(),
            extend_ms,
        };
        let receipt = retry(true, || self.inner.store.heartbeat(request.clone())).await?;
        Ok(StepRenewed {
            key: held.attempt.key,
            lease_until_ms: receipt.value.lease_until_ms,
            deadline_ms: held.deadline_ms,
        })
    }

    /// Reports the step done with `outcome`. An undeclared outcome, output outside the
    /// canonical domain, a body over 64 KiB, or output that does not fit the outcome's
    /// schema is refused and nothing is recorded.
    pub async fn complete_step(
        &self,
        token: &str,
        outcome: &str,
        output: Value,
    ) -> Result<StepReport, HostError> {
        let held = self.held(token).await?;
        let result = success(&held, outcome, output)?;
        self.report(held, result).await
    }

    /// Checks an answer as `complete_step` does and holds it as the attempt's candidate
    /// answer, replacing the one it held, without ending the attempt.
    pub async fn propose_step(
        &self,
        token: &str,
        outcome: &str,
        output: Value,
    ) -> Result<StepProposed, HostError> {
        let held = self.held(token).await?;
        let candidate = sized(evidence(&success(&held, outcome, output)?)?)?;
        let attempt = &held.attempt;
        let request = SetCandidate {
            mutation: mutation(
                "set_candidate",
                self.inner
                    .unique(&format!("propose/{}", attempt.attempt_id)),
                json!([attempt, candidate.digest]),
            )?,
            attempt: attempt.clone(),
            candidate: Some(candidate),
        };
        let set = self.set_candidate(request).await?;
        Ok(StepProposed {
            key: attempt.key.clone(),
            invocation_id: attempt.invocation_id.clone(),
            attempt: held.number,
            candidate: Candidate {
                outcome: outcome.to_string(),
                at_ms: set.candidate_at_ms.unwrap_or_default(),
            },
        })
    }

    /// Discards the attempt's candidate answer; without one it changes nothing.
    pub async fn withdraw_step(&self, token: &str) -> Result<StepWithdrawn, HostError> {
        let held = self.held(token).await?;
        let attempt = &held.attempt;
        let request = SetCandidate {
            mutation: mutation(
                "set_candidate",
                self.inner
                    .unique(&format!("withdraw/{}", attempt.attempt_id)),
                json!([attempt, Value::Null]),
            )?,
            attempt: attempt.clone(),
            candidate: None,
        };
        let set = self.set_candidate(request).await?;
        Ok(StepWithdrawn {
            key: attempt.key.clone(),
            invocation_id: attempt.invocation_id.clone(),
            attempt: held.number,
            withdrawn: set.held,
        })
    }

    /// `set_candidate`; an attempt that has ended is `lease.lost`, and nothing is kept.
    async fn set_candidate(&self, request: SetCandidate) -> Result<CandidateSet, HostError> {
        match retry(true, || self.inner.store.set_candidate(request.clone())).await {
            Ok(receipt) => Ok(receipt.value),
            Err(f) if f.kind == StoreFailureKind::Stale => {
                Err(HostError::Store(StoreFailure::new(
                    f.kind,
                    "lease.lost",
                    "the attempt has already ended (committed, reported, expired, abandoned or \
                 cancelled)",
                )))
            }
            Err(f) => Err(f.into()),
        }
    }

    /// Reports the step failed. `retryable` lets the kernel try again up to the
    /// action's `maxAttempts`.
    pub async fn fail_step(
        &self,
        token: &str,
        message: &str,
        code: Option<&str>,
        retryable: bool,
    ) -> Result<StepReport, HostError> {
        let code = code.unwrap_or(STEP_FAILED);
        if !external::is_label(code) {
            return Err(HostError::invalid(
                "step.bad-code",
                format!("the error code \"{code}\" must match [a-z0-9][a-z0-9.-]{{0,63}}"),
            ));
        }
        let held = self.held(token).await?;
        let result = ActivityResult {
            invocation_id: held.attempt.invocation_id.clone(),
            attempt_id: held.attempt.attempt_id.clone(),
            attempt: held.number,
            status: AttemptStatus::Failure,
            outcome: None,
            output: Value::Null,
            error: Some(ErrorInfo {
                code: code.to_string(),
                message: message.to_string(),
                node_id: None,
                details: Value::Null,
            }),
            retryable,
        };
        self.report(held, result).await
    }

    /// `finish_attempt` with an actor's result; one that lost to an expiry, an abandon
    /// or an earlier report is kept as late evidence and refused with `lease.lost`.
    async fn report(&self, held: Held, result: ActivityResult) -> Result<StepReport, HostError> {
        let evidence = sized(evidence(&result)?)?;
        let attempt = held.attempt;
        let request = FinishAttempt {
            mutation: mutation(
                "finish_attempt",
                format!("step/{}/{}", attempt.attempt_id, evidence.digest),
                json!([attempt, evidence.digest]),
            )?,
            attempt: attempt.clone(),
            result: evidence.clone(),
        };
        let lost = match retry(true, || self.inner.store.finish_attempt(request.clone())).await {
            Ok(receipt) => {
                return Ok(StepReport {
                    key: attempt.key.clone(),
                    invocation_id: attempt.invocation_id.clone(),
                    attempt: held.number,
                    disposition: receipt.disposition,
                })
            }
            Err(f) if f.kind == StoreFailureKind::Stale => f,
            Err(f) => return Err(f.into()),
        };
        let late = RecordLateEvidence {
            mutation: mutation(
                "record_late_evidence",
                format!("late/{}/{}", attempt.attempt_id, evidence.digest),
                json!([attempt, evidence.digest]),
            )?,
            attempt,
            evidence,
        };
        retry(true, || self.inner.store.record_late_evidence(late.clone())).await?;
        Err(HostError::Store(StoreFailure::new(
            lost.kind,
            "lease.lost",
            "the attempt has already ended (abandoned, expired or reported); \
             the report is kept as late evidence",
        )))
    }

    /// Expires the run's held async attempt at once with reason `abandoned`; the
    /// action's effect then decides.
    pub async fn abandon_step(&self, key: &RunKey) -> Result<StepReport, HostError> {
        let not_held = || {
            HostError::invalid(
                "step.not-held",
                format!("run {} has no held async step", key.run),
            )
        };
        let view = self.get_run(key).await?.ok_or_else(|| {
            HostError::Store(StoreFailure::new(
                StoreFailureKind::NotFound,
                "run.not-found",
                format!("run {} does not exist", key.run),
            ))
        })?;
        let step = self.async_step(&view).await?.ok_or_else(not_held)?;
        if step.state != StepState::Held {
            return Err(not_held());
        }
        let attempt = self
            .list_invocations(key)
            .await?
            .into_iter()
            .find(|i| i.invocation_id == step.invocation_id)
            .and_then(|i| i.attempt)
            .ok_or_else(not_held)?;
        let reason = ExpireReason::Abandoned;
        let request = ExpireAttempt {
            mutation: mutation(
                "expire_attempt",
                format!("abandon/{}", attempt.attempt_id),
                json!([attempt, false, reason]),
            )?,
            attempt: attempt.clone(),
            process_unchecked: false,
            reason,
        };
        match retry(true, || self.inner.store.expire_attempt(request.clone())).await {
            Ok(receipt) => {
                // An abandoned workflow step's child is cancelled, as its parent's cancel.
                if let Some(child) = &step.child_run {
                    Inner::cancel_child_of(&self.inner, key, &step.invocation_id, child).await?;
                }
                Ok(StepReport {
                    key: key.clone(),
                    invocation_id: step.invocation_id,
                    attempt: step.attempt,
                    disposition: receipt.disposition,
                })
            }
            // It ended meanwhile: reported, expired, or abandoned by another call.
            Err(f) if f.kind == StoreFailureKind::Stale => Err(not_held()),
            Err(f) => Err(f.into()),
        }
    }
}
