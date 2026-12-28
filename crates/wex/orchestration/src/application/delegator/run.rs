//! A whole delegation: judge the brief, then run workers until one succeeds.

use serde_json::Value;

use kael_judgment::domain::want::ProviderWant;
use crate::application::ports::StepEnd;
use crate::application::delegator::attempt::Try;
use crate::application::delegator::outcome::{AttemptOutcome, Finished};
use crate::application::delegator::skips::Skips;
use crate::domain::brief_signals::BriefSignals;
use crate::domain::delegation::{DelegateRequest, DelegateResult};
use crate::domain::worker_part::{Part, TakeOver};
use crate::domain::worker_prompt::worker_prompt;

use super::{lock, Delegator};

/// A worker whose work failed is retried on the next worker pick (another model, see
/// [`kael_providers::application::provider_registry::Runtime::react`]) up to this many attempts in
/// all (so: once more); after that the planner, which sees the failure, decides what follows.
///
/// A provider that could not serve at all (no login, no key, no credit, a limit: see
/// [`kael_backend::ErrorKind::unavailable`]) is not an attempt at the work: it is left out and
/// the next model is tried without using up this allowance. That still ends, because every
/// such failure removes at least the failed model from what may be picked.
pub const MAX_WORKER_ATTEMPTS: u32 = 2;

/// Jev's judgment of a brief, as the signals a worker pick reads.
fn signals_of(w: &ProviderWant, read_only: bool) -> BriefSignals {
    BriefSignals { task: w.task, security_p: w.security_p, edit_p: w.edit_p, read_only }
}

impl Delegator {
    /// Judge the brief, then run workers until one succeeds or the attempts are used up. Who may get
    /// it is asked before each: the person may have kept it here since.
    /// Nothing reaches the main tree here: that is [`Delegator::settle`]'s.
    pub(super) async fn run(&self, req: DelegateRequest) -> Finished {
        let skips = Skips::default();
        let finished = self.run_until_done(req, &skips).await;
        finished.with_skipped(skips.list())
    }

    async fn run_until_done(&self, req: DelegateRequest, skips: &Skips) -> Finished {
        let repo = self.worktrees.repo();
        let outgoing = worker_prompt(&req.brief, &req.files, req.read_only);
        let screen = self.policy.screen(&repo, &outgoing, &req.brief);
        let mut excluded = req.avoid.clone();
        for p in kael_shared::ALL_PROVIDERS.into_iter().filter(|p| !screen.permitted.contains(p)) {
            excluded.extend(kael_catalog::domain::model_table::every_model_of(p));
        }
        if screen.permitted.is_empty() {
            return Finished::done(DelegateResult::failed(format!("not delegated: {}", screen.refusal), Vec::new()));
        }
        let want = match screen.judge_prompt {
            Some(prompt) => (self.judge)(prompt).await,
            None => None,
        };
        let signals = want.as_ref().map_or_else(BriefSignals::unjudged, |w| signals_of(w, req.read_only));
        let jev = want.map_or(Value::Null, |w| w.signals.to_json());
        let mut retries: Vec<String> = Vec::new();
        let mut part = Part { asked: req.asked.clone(), ..Part::first(req.part.as_deref(), &req.brief) };
        let mut counted = 0;
        for attempt in 1.. {
            counted += 1;
            if attempt > 1 {
                let screen = self.policy.screen(&repo, &outgoing, &req.brief);
                if screen.permitted.is_empty() {
                    return Finished::done(DelegateResult::failed(format!("not tried again: {}", screen.refusal), retries));
                }
                for p in kael_shared::ALL_PROVIDERS.into_iter().filter(|p| !screen.permitted.contains(p)) {
                    excluded.extend(kael_catalog::domain::model_table::every_model_of(p));
                }
            }
            match self.attempt(&req, &signals, &jev, &excluded, Try { attempt, part: &part, skips }).await {
                Ok(finished) => {
                    if let Some(p) = finished.answered_by() {
                        lock(&self.runtime).note_success(p, (self.now)());
                    }
                    return finished.with_retries(retries, part.took_over.clone());
                }
                Err(AttemptOutcome::Stop(message)) => {
                    if let Some(before) = &part.took_over {
                        self.step_ended(&before.worker_id, StepEnd::Failed(message.clone())).await;
                    }
                    return Finished::done(DelegateResult::failed(message, retries));
                }
                Err(AttemptOutcome::Failed(f)) => {
                    let react = lock(&self.runtime).react(f.spec.provider, f.spec.id, &f.err, &mut excluded, (self.now)());
                    if f.err.kind.unavailable() {
                        counted -= 1;
                    }
                    match react {
                        Some(note) if counted < MAX_WORKER_ATTEMPTS => {
                            retries.push(note);
                            let limit = matches!(f.err.kind, kael_backend::ErrorKind::Quota { .. } | kael_backend::ErrorKind::ModelQuota { .. });
                            part = part.retry(TakeOver { worker_id: f.id.clone(), provider: f.spec.provider.to_string(), limit });
                        }
                        _ => {
                            let mut failed = DelegateResult::failed(format!("{} {} failed: {}", f.spec.provider, f.spec.id, f.err.message), retries);
                            failed.worker_id = f.id;
                            failed.provider = Some(f.spec.provider);
                            failed.model = Some(f.spec.id.to_string());
                            return Finished::done(failed);
                        }
                    }
                }
            }
        }
        Finished::done(DelegateResult::failed("no worker succeeded".into(), retries))
    }
}
