//! A worker the person can pilot from Kael: the approver that puts a tool call the rules
//! would refuse to the person watching, and what a message, a stop or a restart does to its run.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kael_backend::{Approver, Decision, ElicitationAnswer, ElicitationRequest, PermissionRequest, Questioner, NO_ONE_TO_ASK};
use tokio::sync::oneshot;

use crate::application::delegator::Delegator;
use crate::application::ports::{LeaveNow, Pilot, Records};
use crate::domain::leave::Leave;
use crate::domain::worker_pilot::PilotQuestion;
use crate::domain::worker_step::WorkerStep;

/// How often the inbox is looked at, and whether the person still watches a waiting question.
pub(super) const LOOK_EVERY: Duration = Duration::from_millis(250);
/// A question stands this long after the person stops watching; then the rule answers.
pub(super) const UNWATCHED_GRACE: Duration = crate::domain::worker_pilot::UNWATCHED_GRACE;
/// A worker that cannot take a message mid-turn restarts once the person has been quiet this
/// long, so several messages in a row cost one restart, not one each.
pub(super) const QUIET: Duration = Duration::from_secs(2);

/// The questions waiting for the person, by number: the run loop hands an answer to the one it
/// is for, which wakes at once. An answer to a question no longer waiting is dropped.
#[derive(Clone, Default)]
pub(super) struct Answers(Arc<Mutex<HashMap<u64, oneshot::Sender<bool>>>>);

impl Answers {
    fn waiting(&self) -> std::sync::MutexGuard<'_, HashMap<u64, oneshot::Sender<bool>>> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Wait for the answer to question `number`; it stops waiting when the receiver goes.
    fn expect(&self, number: u64) -> (oneshot::Receiver<bool>, Expected<'_>) {
        let (tx, rx) = oneshot::channel();
        self.waiting().insert(number, tx);
        (rx, Expected { answers: self, number })
    }

    /// The person's answer to question `number`: true when a question took it.
    pub fn give(&self, number: u64, allow: bool) -> bool {
        self.waiting().remove(&number).is_some_and(|tx| tx.send(allow).is_ok())
    }

    #[cfg(test)]
    pub fn awaited(&self) -> Vec<u64> {
        let mut n: Vec<u64> = self.waiting().keys().copied().collect();
        n.sort_unstable();
        n
    }
}

/// A question's place among the waiting, given up when its wait ends however it ends (an
/// answer, the grace running out, or the turn dropping the call).
struct Expected<'a> {
    answers: &'a Answers,
    number: u64,
}

impl Drop for Expected<'_> {
    fn drop(&mut self) {
        self.answers.waiting().remove(&self.number);
    }
}

/// The worker's rules first; what they refuse for want of someone to ask goes to the person when they are
/// watching. In auto mode nobody is asked, watching or not, and the rules' answer stands.
pub(super) struct PilotedApprover {
    pub rules: Arc<dyn Approver>,
    pub pilot: Arc<dyn Pilot>,
    pub leave: LeaveNow,
    pub records: Option<Arc<dyn Records>>,
    pub id: String,
    pub answers: Answers,
    pub asked: AtomicU64,
    /// How long a question stands once nobody watches ([`UNWATCHED_GRACE`]).
    pub grace: Duration,
}

impl PilotedApprover {
    /// `f` on the pilot's files, run where blocking IO belongs ([`Delegator::off_thread`]).
    async fn off_thread<T: Default + Send + 'static>(&self, f: impl FnOnce(&dyn Pilot, &str) -> T + Send + 'static) -> T {
        let (pilot, id) = (self.pilot.clone(), self.id.clone());
        Delegator::off_thread(move || f(&*pilot, &id)).await.unwrap_or_default()
    }

    fn note(&self, text: String) {
        if let Some(r) = &self.records {
            r.note_step(&self.id, &WorkerStep::Note(text).capped());
        }
    }

    async fn ask(&self, req: &PermissionRequest, refused: Decision) -> Decision {
        let number = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
        let detail = req.summary.lines().collect::<Vec<_>>().join(" ⏎ ");
        let question = PilotQuestion { number, tool: req.tool.clone(), detail };
        let (mut answer, _place) = self.answers.expect(number);
        self.note(format!("asked you: {}", question.summary()));
        self.off_thread(move |pilot, id| pilot.ask(id, &question)).await;
        let mut unwatched_since: Option<Instant> = None;
        let decision = loop {
            tokio::select! {
                given = &mut answer => {
                    let allow = given.unwrap_or(false);
                    self.note(if allow { "you allowed it".into() } else { "you said no".into() });
                    break if allow { Decision::Allow } else { Decision::Deny { reason: "The person watching you said no to this call. Do it another way, or finish without it and say what is left.".into() } };
                }
                () = tokio::time::sleep(LOOK_EVERY) => {
                    if (self.leave)() == Leave::All {
                        let ruled = self.rules.decide(req).await;
                        self.note(format!("auto mode is on now, so its rules answered: {}", if matches!(ruled, Decision::Deny { .. }) { "no" } else { "yes" }));
                        break ruled;
                    }
                    if self.off_thread(|pilot, id| pilot.watched(id)).await {
                        unwatched_since = None;
                    } else if unwatched_since.get_or_insert_with(Instant::now).elapsed() >= self.grace {
                        self.note("you left the worker, so its rules answered: no".into());
                        break refused;
                    }
                }
            }
        };
        self.off_thread(|pilot, id| pilot.clear_question(id)).await;
        decision
    }
}

impl Approver for PilotedApprover {
    fn decide<'a>(&'a self, req: &'a PermissionRequest) -> Pin<Box<dyn Future<Output = Decision> + Send + 'a>> {
        Box::pin(async move {
            let ruled = self.rules.decide(req).await;
            let open = matches!(&ruled, Decision::Deny { reason } if reason == NO_ONE_TO_ASK);
            if open && (self.leave)() != Leave::All && self.off_thread(|pilot, id| pilot.watched(id)).await {
                return self.ask(req, ruled).await;
            }
            ruled
        })
    }

    fn withdrawn(&self, req: &PermissionRequest) {
        self.pilot.clear_question(&self.id);
        self.rules.withdrawn(req);
    }

    fn elicit<'a>(&'a self, req: &'a ElicitationRequest) -> Pin<Box<dyn Future<Output = ElicitationAnswer> + Send + 'a>> {
        self.rules.elicit(req)
    }

    fn elicitation_withdrawn(&self, req: &ElicitationRequest) {
        self.rules.elicitation_withdrawn(req);
    }

    fn questioner(&self) -> &dyn Questioner {
        self.rules.questioner()
    }
}
