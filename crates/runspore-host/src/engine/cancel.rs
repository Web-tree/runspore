//! Cancelling a run (spec/host.md §2, Client operations, `cancel`). For a run of a 0.1
//! or 0.2 document the store ends the run and fences out its attempts; the host then
//! runs the stop of each held one. For a run of a 0.3 document the cancel is a kernel
//! event, `run.cancelled`: the host appends it and takes the run's turns, so the
//! kernel stops the open steps and either ends the run or lets an `unsafe` step
//! finish first (kernel §7.4, Stop).

use runspore_types::digest::ids;
use runspore_types::model::{event_kind, RunCancelled, RunStatus};
use runspore_types::store::*;
use serde_json::json;

use super::{evidence, mutation, retry, Engine, Inner};
use crate::error::HostError;

/// What `Engine::cancel` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cancelled {
    pub key: RunKey,
    pub disposition: Disposition,
    /// `cancelled`, or the status the run had already ended with; for a 0.3 run,
    /// `stopping` while an unsafe step finishes.
    pub status: String,
    /// The run's cancel record; `None` for a run that ended otherwise.
    pub cancel: Option<RunCancel>,
    /// The stops this cancel ran, one per held attempt whose action declares one.
    pub stops: Vec<Stopped>,
}

/// A stop that ran: the attempt it was for and its exit code, `None` when it did not
/// exit by itself or could not be started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stopped {
    pub invocation_id: String,
    pub attempt: u32,
    pub exit: Option<i32>,
}

impl Engine {
    /// Ends an unfinished run as `cancelled`. Repeating `request_id` is a duplicate
    /// and runs no stop; a run that has already ended is left as it is.
    ///
    /// For a 0.1 or 0.2 document: store §2 `cancel_run`, with request ID
    /// `cancel/<request_id>`, then the stop of each attempt it expired that was held
    /// outside the worker. For a 0.3 document: the event `run.cancelled` is appended
    /// under the same request ID, and this engine takes the run's turns, claiming
    /// nothing, until the event is consumed; the kernel's `activity.cancel` commands
    /// expire the open attempts, and their stops run as the turns commit.
    pub async fn cancel(
        &self,
        key: &RunKey,
        request_id: &str,
        reason: Option<&str>,
    ) -> Result<Cancelled, HostError> {
        let inner = &self.inner;
        let view = self.get_run(key).await?.ok_or_else(|| {
            HostError::Store(StoreFailure::new(
                StoreFailureKind::NotFound,
                "run.not-found",
                format!("run {} does not exist", key.run),
            ))
        })?;
        // A quarantined run takes no turn until it is released, so a cancel event would
        // wait unconsumed: it is cancelled in the store, as a run of an older document
        // is, which lifts the quarantine and expires its attempts.
        if view.quarantine.is_some() {
            return self.cancel_in_store(key, request_id, reason).await;
        }
        let package = inner.package(&view.package_digest).await?;
        if !package.cancels_by_event() {
            return self.cancel_in_store(key, request_id, reason).await;
        }
        let body = evidence(&RunCancelled {
            reason: reason.map(str::to_string),
        })?;
        let event_id = ids::event_for_cancel(request_id);
        let request_id = format!("cancel/{request_id}");
        if view.ended() {
            // Nothing changes, but the same request ID with another reason is still a
            // reused ID, as the store's `cancel_run` finds it.
            let wanted = mutation(
                "append_event",
                request_id.clone(),
                json!([key, event_id, event_kind::RUN_CANCELLED, body.digest]),
            )?;
            let receipt = retry(false, || inner.store.get_receipt(key, &request_id)).await?;
            if receipt.is_some_and(|r| r.request_digest != wanted.request_digest) {
                return Err(HostError::Store(StoreFailure::new(
                    StoreFailureKind::Conflict,
                    "request.digest-mismatch",
                    format!("request {request_id} was made with another reason"),
                )));
            }
            return Ok(Cancelled {
                key: key.clone(),
                disposition: Disposition::Duplicate,
                status: view.status.clone(),
                cancel: self.cancel_record(&view).await?,
                stops: Vec::new(),
            });
        }
        let receipt = inner
            .append(key, request_id, event_id, event_kind::RUN_CANCELLED, body)
            .await?;
        let mut stops = Vec::new();
        if receipt.disposition == Disposition::Applied {
            // The run's turns, this run alone and with nothing claimed, until the
            // event is consumed or the run is parked another way.
            // However many events are queued ahead of the cancel: each turn consumes
            // at least one, and a tick that consumes none means the run is parked.
            let mut applied = view.applied_sequence;
            loop {
                let report = self
                    .tick_for(Some(std::slice::from_ref(key)), Some(&[]))
                    .await?;
                stops.extend(report.stopped);
                let view = self.get_run(key).await?.ok_or_else(|| {
                    HostError::invalid("run.not-found", format!("run {} is gone", key.run))
                })?;
                if !view.pending() || view.ended() || view.quarantine.is_some() {
                    break;
                }
                if view.applied_sequence == applied {
                    break;
                }
                applied = view.applied_sequence;
            }
        }
        let view = self.get_run(key).await?.ok_or_else(|| {
            HostError::invalid("run.not-found", format!("run {} is gone", key.run))
        })?;
        Ok(Cancelled {
            key: key.clone(),
            disposition: receipt.disposition,
            status: view.status.clone(),
            cancel: self.cancel_record(&view).await?,
            stops,
        })
    }

    /// The cancel of a run of a 0.1 or 0.2 document: the store's `cancel_run`.
    async fn cancel_in_store(
        &self,
        key: &RunKey,
        request_id: &str,
        reason: Option<&str>,
    ) -> Result<Cancelled, HostError> {
        let inner = &self.inner;
        let request = CancelRun {
            mutation: mutation(
                "cancel_run",
                format!("cancel/{request_id}"),
                json!([key, reason]),
            )?,
            key: key.clone(),
            reason: reason.map(str::to_string),
        };
        let receipt = retry(true, || inner.store.cancel_run(request.clone())).await?;
        let stops = match receipt.disposition {
            Disposition::Applied => {
                let stops = inner.stop_expired(key, &receipt.value.expired).await;
                // Down the tree: each workflow step's child is cancelled as its parent's
                // cancel; up the tree: a child's parent gets `child-cancelled`.
                Inner::cancel_children(inner, key, &receipt.value.expired).await;
                let _ = Inner::settle_parent(inner, key).await;
                stops
            }
            Disposition::Duplicate => Vec::new(),
        };
        Ok(Cancelled {
            key: key.clone(),
            disposition: receipt.disposition,
            status: receipt.value.status,
            cancel: receipt.value.cancel,
            stops,
        })
    }

    /// The run's cancel record: the store's, or for a 0.3 run the first
    /// `run.cancelled` event it accepted, as `{reason, atMs, requestId}` with the
    /// event's accepted time and the request ID it was appended under. `None` for a
    /// run nobody cancelled.
    pub async fn cancel_record(&self, view: &RunView) -> Result<Option<RunCancel>, HostError> {
        if let Some(cancel) = &view.cancel {
            return Ok(Some(cancel.clone()));
        }
        // Only a cancelled or stopping run, one that waits to end (an unsafe step
        // whose result is unknown keeps it `needs-intervention`), or one with an event
        // still pending, can hold a cancel event; a run of an older document never
        // does.
        let may = view.status == RunStatus::Cancelled.as_str()
            || view.status == RunStatus::Stopping.as_str()
            || view.state().is_some_and(|s| s.pending.is_some())
            || view.pending();
        if !may {
            return Ok(None);
        }
        let mut after = 0;
        loop {
            let page = self.list_events(&view.key, after, 100).await?;
            let Some(last) = page.items.last() else {
                return Ok(None);
            };
            after = last.event.sequence;
            for record in &page.items {
                let event = &record.event;
                if event.kind != event_kind::RUN_CANCELLED {
                    continue;
                }
                let cancelled: RunCancelled =
                    serde_json::from_slice(&event.body).unwrap_or(RunCancelled { reason: None });
                let request_id = event
                    .id
                    .strip_prefix("can:")
                    .map_or(event.id.clone(), |id| format!("cancel/{id}"));
                return Ok(Some(RunCancel {
                    reason: cancelled.reason,
                    at_ms: event.accepted_at_ms,
                    request_id,
                }));
            }
            if page.next.is_none() {
                return Ok(None);
            }
        }
    }
}

impl Inner {
    /// Runs, one after another, the stop of each of `expired` that was held outside the
    /// worker and whose action declares one. Its failures are ignored.
    pub(super) async fn stop_expired(
        &self,
        key: &RunKey,
        expired: &[CancelledAttempt],
    ) -> Vec<Stopped> {
        if expired.is_empty() {
            return Vec::new();
        }
        let (Ok(Some(view)), Ok(invocations)) = (
            retry(false, || self.store.get_run(key)).await,
            retry(false, || self.store.list_invocations(key)).await,
        ) else {
            return Vec::new();
        };
        let mut stops = Vec::new();
        for cancelled in expired {
            let Some(invocation) = invocations
                .iter()
                .find(|i| i.attempt.as_ref() == Some(&cancelled.attempt))
            else {
                continue;
            };
            let Some(held) = self.attempt_held(&view, invocation).await else {
                continue;
            };
            let Some(exit) = self.stop(&held).await else {
                continue;
            };
            stops.push(Stopped {
                invocation_id: invocation.invocation_id.clone(),
                attempt: invocation.attempt_number,
                exit,
            });
        }
        stops
    }
}
