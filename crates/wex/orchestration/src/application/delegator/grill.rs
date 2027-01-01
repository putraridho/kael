//! Grilling an editing worker's finished work before it lands ([`crate::domain::grilling`]): its
//! tests run, then a second worker, on another provider when there is one, looks for what is
//! wrong with it in a throwaway copy and sends that back; the builder fixes it or says why it is
//! right, and they repeat until the reviewer accepts.
//!
//! Whatever cannot be finished falls back to the planner's review, never to a merge. The builder
//! stays on record as running throughout, so the person can still message or stop it from Kael.

use std::collections::HashSet;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::{Duration, Instant};

use serde_json::Value;

use kael_backend::{ProviderId, TurnError, TurnOutcome};
use kael_catalog::domain::model_table::{every_model_of, ModelSpec, TaskType};

use kael_shared::domain::secrets::redact;

use crate::application::ports::{AttemptLog, GrillDesk};
use crate::domain::brief_signals::{worker_task, BriefSignals};
use crate::domain::delegation::{DelegateRequest, ReviewReason};
use crate::domain::file_patch::{split_patch, truncate_report, FileDiff, MAX_SUMMARY_CHARS};
use crate::domain::grilling::{
    fix_prompt, merge_reviews, person_prompt, plan_review_panel, read_review, review_prompt, review_prompt_with_slice, sent_back, unread, GrillEnd, GrillMode, GrillReport, Review, Stuck,
    StuckAnswer, Work, MAX_ROUNDS, NOBODY, UNANSWERED, UNASKED,
};
use crate::domain::leave::Leave;
use crate::domain::worker::short_name;
use crate::domain::worker_mailbox::{framed, inbox_text, Envelope};
use crate::domain::worker_part::Part;
use crate::domain::worker_pilot::PilotMessage;
use crate::domain::worker_step::WorkerStep;

use super::attempt::{commands_ended, slop_scope, Leg, Ran, Run, RunEnd, Verified};
use super::outcome::Verdict;
use super::piloted::{Answers, LOOK_EVERY};
use super::reservation::{create_unless_cancelled, CreateSlot, Reservation};
use super::skips::Skips;
use super::{lock, Delegator};

/// One run inside a grilling, for the log.
struct RunFacts<'a> {
    result: &'a Result<TurnOutcome, TurnError>,
    wall: Duration,
    started_ms: u64,
    files: &'a [String],
    tools: &'a [String],
}

/// How many reviewers may fail at a round before the planner reviews the work instead. One that
/// could not serve at all (a limit, no login) does not count: the next model takes its place.
const MAX_FAILED_REVIEWERS: u32 = 2;

/// An editing worker and what it has made so far; each fix brings the last four up to date.
pub(super) struct Built {
    pub(super) id: String,
    pub(super) spec: &'static ModelSpec,
    pub(super) path: PathBuf,
    /// The part of the plan it carries, for the person's lines.
    pub(super) part: String,
    /// What it was told at first.
    pub(super) prompt: String,
    pub(super) messaging: bool,
    pub(super) steps: Vec<WorkerStep>,
    pub(super) tools: Vec<String>,
    /// Its latest report, cut for the planner.
    pub(super) summary: String,
    pub(super) patch: String,
    /// What auto mode skipped of its calls, and of those of the attempts before it.
    pub(super) skips: Skips,
}

impl Built {
    fn name(&self) -> String {
        short_name(&self.id)
    }

    fn files(&self) -> Vec<String> {
        split_patch(&self.patch).iter().map(|part: &FileDiff| part.stat().path).collect()
    }

    fn diff_lines(&self) -> usize {
        self.patch
            .lines()
            .filter(|l| (l.starts_with('+') && !l.starts_with("+++")) || (l.starts_with('-') && !l.starts_with("---")))
            .count()
    }
}

type PanelFut<'a> = Pin<Box<dyn Future<Output = (Reviewer<'a>, Result<Review, Missed>)> + Send + 'a>>;

/// Polls a batch of borrowed futures concurrently until every one completes.
async fn join_all_borrowed<'a, T>(mut futs: Vec<Pin<Box<dyn Future<Output = T> + Send + 'a>>>) -> Vec<T> {
    let mut results: Vec<Option<T>> = (0..futs.len()).map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut pending = false;
        for (idx, fut) in futs.iter_mut().enumerate() {
            if results[idx].is_none() {
                match fut.as_mut().poll(cx) {
                    Poll::Ready(val) => results[idx] = Some(val),
                    Poll::Pending => pending = true,
                }
            }
        }
        if pending { Poll::Pending } else { Poll::Ready(()) }
    })
    .await;
    results.into_iter().flatten().collect()
}

/// How the way from finished to mergeable ended.
pub(super) enum Grilled {
    /// Where the work goes, and what the grilling came to when there was one.
    Verdict { verdict: Verdict, report: Option<GrillReport> },
    /// The builder took all of its changes back.
    NothingLeft(Option<GrillReport>),
    /// The person dropped it; what the planner is told.
    Dropped(String),
    /// The person stopped the builder from Kael.
    Stopped,
}

/// The worker that looks for what is wrong, kept from round to round.
struct Reviewer<'a> {
    id: String,
    spec: &'static ModelSpec,
    seat: Reservation<'a>,
    tools: usize,
}

/// How one look at the work ended.
enum Look {
    Reviewed(Review),
    /// Nobody could look, and why.
    Nobody(String),
    BuilderStopped,
}

/// How a builder's run on what it was sent ended.
enum Fixed {
    Done,
    Stopped,
    Failed(String),
}

/// What the grilling has come to so far.
#[derive(Default)]
struct Tally {
    reviewer: String,
    last_reviewer_id: String,
    model: String,
    rounds: u32,
    found: Vec<String>,
    withdrawn: Vec<String>,
    /// How many reviewers failed and were replaced.
    replaced: u32,
    /// What the last look said is wrong.
    wrong: Vec<String>,
    /// What replaced reviewers said.
    unread: Vec<String>,
}

impl Tally {
    fn count(&mut self, reviewer: &Reviewer<'_>, review: &Review) {
        self.reviewer = short_name(&reviewer.id);
        self.model = format!("{} {}", reviewer.spec.provider, reviewer.spec.id);
        self.rounds += 1;
        for problem in &review.problems {
            if !self.found.contains(problem) {
                self.found.push(problem.clone());
            }
        }
        for problem in &review.withdrawn {
            if !self.withdrawn.contains(problem) {
                self.withdrawn.push(problem.clone());
            }
        }
        self.wrong = review.wrong();
    }

    fn report(&self, end: GrillEnd) -> GrillReport {
        GrillReport { reviewer: self.reviewer.clone(), model: self.model.clone(), rounds: self.rounds, found: self.found.clone(), withdrawn: self.withdrawn.len(), unread: self.unread.clone(), end }
    }

    /// Why the planner has to look at it: `wrong` stands and nobody said what to do about it.
    fn still_wrong(&self) -> String {
        let wrong: Vec<String> = self.wrong.iter().map(|p| format!("- {p}")).collect();
        format!("worker {} grilled it {} times and says this is still wrong:\n{}", self.reviewer, self.rounds, wrong.join("\n"))
    }
}

/// What the person sent and nobody has acted on yet, taken.
fn take_said(said: &Mutex<Vec<String>>) -> Option<String> {
    let words = std::mem::take(&mut *lock(said));
    (!words.is_empty()).then(|| words.join("\n\n"))
}

/// The person's answer to whether to grill.
enum Wanted {
    Yes,
    No,
    /// Nobody was there to answer.
    NobodySaid,
    /// They stopped the builder.
    Stopped,
}

/// Why a reviewer gave no review.
enum Missed {
    Failed(TurnError),
    /// Its answer had no verdict to go by.
    Unclear(String),
    /// The person stopped it from Kael.
    Stopped,
    NoCopy(String),
}

/// Keeps the question whether to grill a worker's work on the desk while it lives, so the person
/// is asked it from the moment there is such work, by whichever Kael is open then.
pub(super) struct AskedAbout {
    desk: Arc<dyn GrillDesk>,
    conversation: String,
    worker: String,
}

/// Keeps work that ran out of rounds on the desk while it waits for the person: nothing is asked
/// about it once its worker was stopped.
struct Waiting {
    desk: Arc<dyn GrillDesk>,
    conversation: String,
    worker: String,
}

impl Drop for Waiting {
    fn drop(&mut self) {
        self.desk.withdraw(&self.conversation, &self.worker);
    }
}

impl Drop for AskedAbout {
    fn drop(&mut self) {
        self.desk.unask(&self.conversation, &self.worker);
    }
}

/// Counts a worker as waiting for the person while it lives.
struct Held<'a>(&'a AtomicUsize);

impl<'a> Held<'a> {
    fn new(count: &'a AtomicUsize) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(count)
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Delegator {
    /// Take `built` from finished to mergeable: its tests, the person's word when they are being
    /// asked, then the rounds of grilling. Tells the person what it came to. Touches nothing
    /// outside the workers' own worktrees.
    pub(super) async fn grill(&self, req: &DelegateRequest, signals: &BriefSignals, excluded: &HashSet<(ProviderId, String)>, built: &mut Built, slot: Arc<Mutex<CreateSlot>>) -> Grilled {
        let said: Mutex<Vec<String>> = Mutex::default();
        let mut ended = self.grill_rounds(req, signals, excluded, built, &said, slot).await;
        if let (Some(words), Grilled::Verdict { verdict, .. }) = (take_said(&said), &mut ended) {
            if let Verdict::Review(ReviewReason::Grill(why)) = verdict {
                why.push_str(&format!("\nThe person wrote this to worker {} and it was not read yet, so see to it yourself: {words}", built.id));
            } else {
                self.tell(format!("{} was done before it could read your last message, so nothing was done about it: say it here if you still want it.", built.name())).await;
            }
        }
        if let Grilled::Verdict { report: Some(report), .. } | Grilled::NothingLeft(Some(report)) = &ended {
            self.tell(report.news(&built.name(), &built.part)).await;
        }
        ended
    }

    /// The grilling that worker `id`'s work was to get, when it ended without a report: said to the
    /// person and the planner, since nobody tested or grilled it.
    pub(super) async fn not_grilled(&self, req: &DelegateRequest, id: &str, part: &str) -> Option<GrillReport> {
        if req.grill == GrillMode::Off {
            return None;
        }
        let report = Tally::default().report(GrillEnd::NotFinished("the builder ended without a report".into()));
        self.tell(report.news(&short_name(id), part)).await;
        Some(report)
    }

    async fn grill_rounds(&self, req: &DelegateRequest, signals: &BriefSignals, excluded: &HashSet<(ProviderId, String)>, built: &mut Built, said: &Mutex<Vec<String>>, slot: Arc<Mutex<CreateSlot>>) -> Grilled {
        let mut tally = Tally::default();
        let mut reviewer: Option<Reviewer<'_>> = None;
        let mut allowed = MAX_ROUNDS;
        let mut decided = req.grill == GrillMode::On;
        let handed_over = |tally: &Tally, why: String| Grilled::Verdict { report: Some(tally.report(GrillEnd::NotFinished(why.clone()))), verdict: Verdict::Review(ReviewReason::Grill(why)) };
        loop {
            let passed = {
                let hear = |sent| self.hear(built, said, sent);
                self.test(&built.id, &built.path, built.tools.len(), slot.clone(), &hear).await
            };
            let (tested, command) = match passed {
                Verified::Stopped => return Grilled::Stopped,
                Verified::Verdict(Verdict::Passed { command }) => {
                    if let Some(reason) = self.slop_block(&self.worktrees.repo(), &built.patch, &slop_scope(req)) {
                        return Grilled::Verdict {
                            verdict: Verdict::Review(reason),
                            report: Some(tally.report(GrillEnd::NotFinished("pre-grill slop check flagged the diff".into()))),
                        };
                    }
                    (Verdict::Passed { command: command.clone() }, Some(command))
                }
                Verified::Verdict(Verdict::Review(ReviewReason::NoTestCommand)) => (Verdict::Review(ReviewReason::NoTestCommand), None),
                Verified::Verdict(failed) => {
                    let why = if tally.rounds == 0 { "its tests did not pass" } else { "its tests did not pass after the fixes" };
                    return Grilled::Verdict { verdict: failed, report: Some(tally.report(GrillEnd::NotFinished(why.into()))) };
                }
            };
            if !decided {
                match self.wanted(req, built, said).await {
                    Wanted::Yes => decided = true,
                    Wanted::No if lock(said).is_empty() => return Grilled::Verdict { verdict: self.as_asked(tested, req), report: None },
                    Wanted::No => {}
                    Wanted::NobodySaid if self.in_auto() => return Grilled::Verdict { report: Some(tally.report(GrillEnd::Unasked)), verdict: Verdict::Review(ReviewReason::Grill(UNASKED.into())) },
                    Wanted::NobodySaid => return Grilled::Verdict { report: Some(tally.report(GrillEnd::Unanswered)), verdict: Verdict::Review(ReviewReason::Grill(UNANSWERED.into())) },
                    Wanted::Stopped => return Grilled::Stopped,
                }
            }
            if let Some(words) = take_said(said) {
                match self.send_back(req, signals, built, "your message", person_prompt(&built.prompt, &built.steps, &words)).await {
                    Fixed::Done if split_patch(&built.patch).is_empty() => return Grilled::NothingLeft((tally.rounds > 0).then(|| tally.report(GrillEnd::TakenBack))),
                    Fixed::Done => continue,
                    Fixed::Stopped => return Grilled::Stopped,
                    Fixed::Failed(why) => return handed_over(&tally, format!("the builder could not go on with the person's message: {why}")),
                }
            }
            let review = match self.look_round(req, signals, excluded, built, command.as_deref(), &mut reviewer, &mut tally, said).await {
                Look::Reviewed(review) => review,
                Look::Nobody(why) => return handed_over(&tally, why),
                Look::BuilderStopped => return Grilled::Stopped,
            };
            if review.accepted {
                if lock(said).is_empty() {
                    return Grilled::Verdict { verdict: self.as_asked(tested, req), report: Some(tally.report(GrillEnd::Accepted)) };
                }
                allowed += 1;
                continue;
            }
            if tally.rounds >= allowed {
                match self.ask_about_stuck(built, &tally, said).await {
                    None => return Grilled::Stopped,
                    Some(StuckAnswer::MergeAnyway) => return Grilled::Verdict { verdict: Verdict::MergeAnyway, report: Some(tally.report(GrillEnd::MergedAnyway(tally.wrong.clone()))) },
                    Some(StuckAnswer::AskPlanner) => {
                        return Grilled::Verdict { verdict: Verdict::Review(ReviewReason::Grill(tally.still_wrong())), report: Some(tally.report(GrillEnd::StillWrong(tally.wrong.clone()))) }
                    }
                    Some(StuckAnswer::Drop) => {
                        self.tell(tally.report(GrillEnd::Dropped(tally.wrong.clone())).news(&built.name(), &built.part)).await;
                        return Grilled::Dropped(format!(
                            "the person dropped worker {}'s work: {}. Nothing of it was kept. Ask them what they want before delegating this again.",
                            built.id,
                            tally.still_wrong()
                        ));
                    }
                    Some(StuckAnswer::KeepFixing) => allowed += MAX_ROUNDS,
                }
            }
            let from = reviewer.as_ref().map(|r| r.id.clone()).or_else(|| (!tally.last_reviewer_id.is_empty()).then(|| tally.last_reviewer_id.clone())).unwrap_or_else(|| tally.reviewer.clone());
            self.note_words(&built.id, &from, "found", &sent_back(&review));
            let mail = self.pass_on(&from, &built.id, sent_back(&review)).await;
            let words = take_said(said);
            match self.send_back(req, signals, built, &format!("round {}", tally.rounds), fix_prompt(&built.prompt, &built.steps, &from, &mail, words.as_deref())).await {
                Fixed::Done => {}
                Fixed::Stopped => return Grilled::Stopped,
                Fixed::Failed(why) => return handed_over(&tally, format!("the builder could not finish the fixes ({why}); {}", tally.still_wrong())),
            }
            if split_patch(&built.patch).is_empty() {
                return Grilled::NothingLeft(Some(tally.report(GrillEnd::TakenBack)));
            }
        }
    }

    /// Where tested work goes by the planner's own wish and the person's settings.
    fn as_asked(&self, tested: Verdict, req: &DelegateRequest) -> Verdict {
        match tested {
            Verdict::Passed { .. } if req.review => Verdict::Review(ReviewReason::Asked),
            Verdict::Passed { .. } if !self.auto_merge => Verdict::Review(ReviewReason::Off),
            other => other,
        }
    }

    /// What the person sent the builder while it was not running: messages go to `said`, for its
    /// next run. True when they stopped it.
    fn hear(&self, built: &Built, said: &Mutex<Vec<String>>, sent: Vec<PilotMessage>) -> bool {
        if sent.is_empty() {
            return false;
        }
        let step = |s: WorkerStep| self.note_step(&built.id, s);
        let mut held = lock(said);
        match self.steer(sent, &self.worktrees.repo(), built.spec, &Answers::default(), &step, &mut held) {
            Some(Leg::Stop) => {
                step(WorkerStep::Note("you stopped it".into()));
                true
            }
            Some(Leg::Restart(_)) => {
                step(WorkerStep::Note("not started over: its work is done and being looked at. Write to it to have something changed".into()));
                false
            }
            _ => false,
        }
    }

    /// Hear what the person sent the builder up to now. True when they stopped it.
    async fn stopped_by_now(&self, built: &Built, said: &Mutex<Vec<String>>) -> bool {
        let Some(pilot) = self.pilot.clone() else { return false };
        let id = built.id.clone();
        let sent = Self::off_thread(move || pilot.take(&id)).await.unwrap_or_default();
        self.hear(built, said, sent)
    }

    /// `work`'s outcome, or `None` when the person stops the builder first.
    async fn unless_stopped<T>(&self, built: &Built, said: &Mutex<Vec<String>>, work: impl Future<Output = T>) -> Option<T> {
        tokio::pin!(work);
        loop {
            tokio::select! {
                out = &mut work => return (!self.stopped_by_now(built, said).await).then_some(out),
                () = tokio::time::sleep(LOOK_EVERY) => {
                    if self.stopped_by_now(built, said).await {
                        return None;
                    }
                }
            }
        }
    }

    fn note_step(&self, id: &str, step: WorkerStep) {
        if let Some(records) = &self.records {
            records.note_step(id, &step.capped());
        }
    }

    /// What worker `id` is at now, on its row and in its steps.
    fn note(&self, id: &str, tools: usize, activity: &str) {
        if let Some(records) = &self.records {
            records.note_activity(id, tools, activity);
        }
        self.note_step(id, WorkerStep::Note(activity.into()));
    }

    /// The desk and the conversation it is asked about; `None` when nobody can be asked.
    pub(super) fn front(&self) -> Option<(Arc<dyn GrillDesk>, String)> {
        Some((self.desk.clone()?, self.conversation.clone()?))
    }

    /// Put the question whether to grill what `worker` starts on now to the person, when `req`
    /// has them asked.
    pub(super) fn ask_about(&self, req: &DelegateRequest, worker: &str) -> Option<AskedAbout> {
        let GrillMode::Ask(key) = &req.grill else { return None };
        let (desk, conversation) = self.front().filter(|_| !req.read_only)?;
        desk.ask(&conversation, worker, key);
        Some(AskedAbout { desk, conversation, worker: worker.into() })
    }

    /// One line per thing `from` says, on the steps of `to`: the person reads there what the two
    /// workers tell each other.
    fn note_words(&self, to: &str, from: &str, says: &str, text: &str) {
        for line in text.lines().map(|l| l.trim().trim_start_matches("- ")).filter(|l| !l.is_empty()) {
            self.note_step(to, WorkerStep::Note(format!("{} {says}: {line}", short_name(from))));
        }
    }

    async fn tell(&self, news: String) {
        if let Some((desk, conversation)) = self.front() {
            let _ = Self::off_thread(move || desk.tell(&conversation, &news)).await;
        }
    }

    /// Whether the person wants the work grilled, once they say; the wait ends when they are no
    /// longer being asked for [`super::piloted::UNWATCHED_GRACE`], and at once in auto mode.
    async fn wanted(&self, req: &DelegateRequest, built: &Built, said: &Mutex<Vec<String>>) -> Wanted {
        let GrillMode::Ask(key) = &req.grill else { return Wanted::Yes };
        let Some((desk, conversation)) = self.front() else { return Wanted::NobodySaid };
        let answer = self.ask_until(built, said, "its work is ready; whether to grill it waits for your answer", || {
            let (desk, conversation, key) = (desk.clone(), conversation.clone(), key.clone());
            move || (desk.decision(&conversation, &key), desk.asking(&conversation, &key))
        });
        match answer.await {
            None => Wanted::Stopped,
            Some(Some(true)) => Wanted::Yes,
            Some(Some(false)) => Wanted::No,
            Some(None) => Wanted::NobodySaid,
        }
    }

    /// Put work that ran out of rounds to the person, and what they do with it. `None` when they
    /// stop the builder; the planner gets it when nobody is there, and in auto mode, where nobody
    /// is asked.
    async fn ask_about_stuck(&self, built: &Built, tally: &Tally, said: &Mutex<Vec<String>>) -> Option<StuckAnswer> {
        let Some((desk, conversation)) = self.front().filter(|_| !self.in_auto()) else { return Some(StuckAnswer::AskPlanner) };
        let stuck = Stuck { worker_id: built.id.clone(), builder: built.name(), part: built.part.clone(), reviewer: tally.reviewer.clone(), rounds: tally.rounds, wrong: tally.wrong.clone() };
        let _waiting = Waiting { desk: desk.clone(), conversation: conversation.clone(), worker: built.id.clone() };
        desk.put(&conversation, &stuck);
        let answer = self
            .ask_until(built, said, "still not accepted; what to do with it waits for your answer", || {
                let (desk, conversation, id) = (desk.clone(), conversation.clone(), built.id.clone());
                move || (desk.take_answer(&conversation, &id), desk.attended(&conversation))
            })
            .await;
        Some(answer?.unwrap_or(StuckAnswer::AskPlanner))
    }

    /// Look with `look` (an answer, and whether somebody is there to give one) until there is an
    /// answer, or nobody was there for the grace period (`Some(None)`), which in auto mode is so at
    /// once, also when the person picks it meanwhile. `None` when the person stops the builder.
    async fn ask_until<A, L>(&self, built: &Built, said: &Mutex<Vec<String>>, waiting: &str, look: impl Fn() -> L) -> Option<Option<A>>
    where
        A: Send + 'static,
        L: FnOnce() -> (Option<A>, bool) + Send + 'static,
    {
        let asked = async {
            let mut held = None;
            let mut alone_since: Option<Instant> = None;
            loop {
                let (look, leave) = (look(), self.leave_now());
                let ((answer, there), auto) = Self::off_thread(move || (look(), leave() == Leave::All)).await.unwrap_or(((None, false), false));
                if answer.is_some() || auto {
                    return answer;
                }
                if held.is_none() {
                    held = Some(Held::new(&self.held));
                    self.note(&built.id, built.tools.len(), waiting);
                }
                if there {
                    alone_since = None;
                } else if alone_since.get_or_insert_with(Instant::now).elapsed() >= self.pilot_grace {
                    return None;
                }
                tokio::time::sleep(LOOK_EVERY).await;
            }
        };
        self.unless_stopped(built, said, asked).await
    }

    /// Whether any worker waits for the person's answer now.
    pub(super) fn waits_for_person(&self) -> usize {
        self.held.load(Ordering::SeqCst)
    }

    /// Send `text` from one worker to the other and hand over what the reader has waiting, framed
    /// as another agent's words. The message is on the team's log like any other; Kael puts it
    /// into the reader's next prompt itself, so it arrives whether or not the reader has the
    /// messaging tools.
    async fn pass_on(&self, from: &str, to: &str, text: String) -> String {
        let message = Envelope { from: from.into(), to: to.into(), text: redact(&text).text, sent_ms: (self.now)(), grilling: true };
        let (posted, reader) = (message.clone(), to.to_string());
        let waiting = match self.mailbox.clone() {
            Some(mail) => Self::off_thread(move || {
                mail.post(&posted);
                mail.take(&reader)
            })
            .await
            .unwrap_or_default(),
            None => Vec::new(),
        };
        if waiting.contains(&message) { inbox_text(&waiting) } else { framed(&message) }
    }

    /// Why `provider` may not have `prompt`, when the person's rules keep something in it from it.
    /// Asked before each run of a grilling: what the work touches grows with every fix.
    fn kept_from(&self, provider: &ProviderId, prompt: &str, brief: &str) -> Option<String> {
        let screen = self.policy.screen(&self.worktrees.repo(), prompt, brief);
        (!screen.permitted.contains(provider)).then(|| format!("the privacy rules keep a file of this work from {provider}"))
    }

    /// Run the builder again on `prompt`, in its worktree with its changes there, and bring
    /// `built` up to date. `after` says what sent it back, for the log.
    async fn send_back(&self, req: &DelegateRequest, signals: &BriefSignals, built: &mut Built, after: &str, prompt: String) -> Fixed {
        if let Some(kept) = self.kept_from(&built.spec.provider, &prompt, &req.brief) {
            return Fixed::Failed(kept);
        }
        let started = Instant::now();
        let started_ms = (self.now)();
        let prompt = self.policy.outgoing(&prompt, built.spec.provider, built.spec.id, started_ms);
        let end = self
            .run_worker(Run { id: &built.id, spec: built.spec, dir: &built.path, prompt, read_only: false, effort: req.effort, messaging: built.messaging, tools_before: built.tools.len(), part: Some((&built.part, &built.skips)) })
            .await;
        let RunEnd { ran, tools, steps } = end;
        let Ran::Turn(result) = ran else { return Fixed::Stopped };
        built.steps = steps;
        let path = built.path.clone();
        let patch = self.blocking(move |w| w.diff(&path)).await;
        let files = patch.as_ref().map(|p| split_patch(p).iter().map(|f| f.stat().path).collect::<Vec<_>>()).unwrap_or_default();
        self.log_run(&built.id, built.spec, &format!("fixing {} · {after}", built.name()), worker_task(signals), &RunFacts { result: &result, wall: started.elapsed(), started_ms, files: &files, tools: &tools }, "grill_fix");
        built.tools.extend(tools);
        match patch {
            Ok(patch) => built.patch = patch,
            Err(e) => return Fixed::Failed(format!("its changes could not be read: {e:#}")),
        }
        match *result {
            Ok(out) => {
                lock(&self.runtime).note_success(built.spec.provider, (self.now)());
                let full_report = out.text.trim();
                self.save_report(&built.id, full_report).await;
                built.summary = truncate_report(full_report, MAX_SUMMARY_CHARS, &built.id);
                Fixed::Done
            }
            Err(err) => {
                let _ = lock(&self.runtime).react(built.spec.provider, built.spec.id, &err, &mut HashSet::new(), (self.now)());
                Fixed::Failed(err.message)
            }
        }
    }

    /// A row for one more run of a grilling: `landing` says which kind and how it ended.
    fn log_run(&self, id: &str, spec: &'static ModelSpec, part: &str, task: TaskType, run: &RunFacts<'_>, landing: &'static str) {
        self.log_attempt(&AttemptLog {
            spec,
            id,
            part,
            task,
            attempt: 1,
            read_only: false,
            jev: &Value::Null,
            result: run.result,
            wall_ms: run.wall.as_millis() as u64,
            started_ms: run.started_ms,
            files: run.files,
            tools: run.tools,
            landing: Some(landing),
            in_place: false,
            conversation: self.conversation.as_deref(),
        });
    }

    /// Runs round 1 with an adaptive parallel reviewer panel bounded by the shared M-to-N
    /// `grill_pool` (when `panel.len() > 1`), then uses a single fresh reviewer on round 2+ to
    /// verify the builder's batched fixes.
    #[allow(clippy::too_many_arguments)]
    async fn look_round<'a>(
        &'a self,
        req: &DelegateRequest,
        signals: &BriefSignals,
        excluded: &HashSet<(ProviderId, String)>,
        built: &Built,
        tests: Option<&str>,
        reviewer: &mut Option<Reviewer<'a>>,
        tally: &mut Tally,
        said: &Mutex<Vec<String>>,
    ) -> Look {
        let Some(first_permit) = self.unless_stopped(built, said, self.grill_pool.acquire()).await else {
            commands_ended().await;
            return Look::BuilderStopped;
        };
        let Ok(first_permit) = first_permit else {
            return Look::Nobody(format!("{NOBODY}grill pool closed"));
        };
        let files = built.files();
        let override_count = match self.grill_reviewers.load(Ordering::Relaxed) {
            0 => None,
            n => Some(n),
        };
        let desired = if tally.rounds == 0 {
            plan_review_panel(&files, built.diff_lines(), worker_task(signals) == TaskType::Security, override_count, self.grill_pool_limit)
        } else {
            Vec::new()
        };
        let mut permits = vec![first_permit];
        while permits.len() < desired.len() {
            match self.grill_pool.try_acquire() {
                Ok(p) => permits.push(p),
                Err(_) => break,
            }
        }
        if permits.len() > 1 && tally.rounds == 0 {
            if let Some(outcome) = self.look_parallel_round1(req, signals, excluded, built, tests, &mut permits, tally, said).await {
                drop(permits);
                return outcome;
            }
        }
        permits.truncate(1);
        let outcome = self.look(req, signals, excluded, built, tests, reviewer, tally, said).await;
        drop(permits);
        outcome
    }

    /// Seats up to `permits.len()` reviewers concurrently for round 1, re-plans slices to match
    /// the exact count seated (releasing excess permits immediately), runs them in parallel with
    /// peer messaging when supported, merges all findings, and releases them so round 2 gets a
    /// fresh sign-off reviewer. Returns `None` to fall back to single-reviewer `look` if <2
    /// reviewers could be seated.
    #[allow(clippy::too_many_arguments)]
    async fn look_parallel_round1(
        &self,
        req: &DelegateRequest,
        signals: &BriefSignals,
        excluded: &HashSet<(ProviderId, String)>,
        built: &Built,
        tests: Option<&str>,
        permits: &mut Vec<tokio::sync::SemaphorePermit<'_>>,
        tally: &mut Tally,
        said: &Mutex<Vec<String>>,
    ) -> Option<Look> {
        let files = built.files();
        let work = Work { brief: &req.brief, files: &files, report: &built.summary, tests, unread: &[] };
        let base_probe = review_prompt(work, 1, &[], "");
        let mut seated: Vec<Reviewer<'_>> = Vec::new();
        let mut used_models: HashSet<(ProviderId, String)> = excluded.clone();
        for _ in 0..permits.len() {
            let got = self
                .seat_reviewer(req, signals, &used_models, built, &base_probe, tally.replaced)
                .or_else(|_| self.seat_reviewer(req, signals, excluded, built, &base_probe, tally.replaced));
            if let Ok(rev) = got {
                used_models.insert((rev.spec.provider, rev.spec.id.to_string()));
                seated.push(rev);
            }
        }
        if seated.len() < 2 {
            for rev in seated {
                self.release(rev).await;
            }
            return None;
        }
        permits.truncate(seated.len());
        let panel = plan_review_panel(&files, built.diff_lines(), worker_task(signals) == TaskType::Security, Some(seated.len()), seated.len());
        let names: Vec<String> = seated.iter().map(|r| short_name(&r.id)).collect();
        let full_ids: Vec<String> = seated.iter().map(|r| r.id.clone()).collect();
        self.note(&built.id, built.tools.len(), &format!("{} are grilling it in parallel, round 1", names.join(", ")));
        let total = seated.len();
        let mut jobs: Vec<(Reviewer<'_>, String, String, bool)> = Vec::with_capacity(total);
        for (idx, (rev, slice)) in seated.into_iter().zip(panel.iter()).enumerate() {
            let can_msg = self.can_message(rev.spec.provider);
            let peers: Vec<String> = if can_msg {
                full_ids.iter().enumerate().filter(|(i, _)| *i != idx).map(|(_, id)| id.clone()).collect()
            } else {
                Vec::new()
            };
            let title = format!("grilling {} · round 1 ({}/{total})", built.name(), idx + 1);
            self.update(&rev.id, |w| w.part.title = title.clone()).await;
            let prompt = review_prompt_with_slice(work, 1, &[], "", Some(slice), &peers);
            jobs.push((rev, prompt, title, can_msg));
        }
        let futs: Vec<PanelFut<'_>> = jobs
            .into_iter()
            .map(|(mut rev, prompt, title, messaging)| {
                Box::pin(async move {
                    let res = self.run_reviewer_with_messaging(req, signals, built, &mut rev, prompt, &title, messaging).await;
                    (rev, res)
                }) as PanelFut<'_>
            })
            .collect();
        let Some(outcomes) = self.unless_stopped(built, said, join_all_borrowed(futs)).await else {
            commands_ended().await;
            return Some(Look::BuilderStopped);
        };
        let mut reviews: Vec<Review> = Vec::new();
        let mut last_ok: Option<(String, String, String)> = None;
        let mut last_why = String::new();
        for (rev, res) in outcomes {
            match res {
                Ok(review) => {
                    self.note(&rev.id, rev.tools, if review.accepted { "accepted it" } else { "sent it back" });
                    last_ok = Some((rev.id.clone(), short_name(&rev.id), format!("{} {}", rev.spec.provider, rev.spec.id)));
                    reviews.push(review);
                }
                Err(Missed::Unclear(said_text)) => {
                    let who = format!("{} {}", rev.spec.provider, rev.spec.id);
                    tally.unread.extend(unread(&who, &said_text));
                    last_why = format!("{NOBODY}{who} gave no clear verdict");
                    tally.replaced += 1;
                }
                Err(Missed::Failed(err)) => {
                    let _ = lock(&self.runtime).react(rev.spec.provider, rev.spec.id, &err, &mut HashSet::new(), (self.now)());
                    last_why = format!("{NOBODY}{} {} failed: {}", rev.spec.provider, rev.spec.id, err.message);
                    tally.replaced += 1;
                }
                Err(Missed::Stopped) => last_why = "its grilling was stopped from Kael".into(),
                Err(Missed::NoCopy(e)) => last_why = format!("{NOBODY}{e}"),
            }
            self.release(rev).await;
        }
        if reviews.is_empty() {
            return Some(Look::Nobody(if last_why.is_empty() { format!("{NOBODY}no reviewer finished") } else { last_why }));
        }
        let merged = merge_reviews(&reviews);
        if merged.accepted && reviews.len() < total {
            let why = if last_why.is_empty() { format!("{NOBODY}a parallel reviewer did not finish") } else { last_why };
            return Some(Look::Nobody(why));
        }
        let (full_id, who, model) = last_ok.unwrap_or_else(|| (String::new(), names.join("+"), String::new()));
        tally.last_reviewer_id = full_id;
        tally.reviewer = if reviews.len() > 1 { format!("{who} (+{} peers)", reviews.len() - 1) } else { who };
        tally.model = model;
        tally.rounds += 1;
        for problem in &merged.problems {
            if !tally.found.contains(problem) {
                tally.found.push(problem.clone());
            }
        }
        for taken in &merged.withdrawn {
            if !tally.withdrawn.contains(taken) {
                tally.withdrawn.push(taken.clone());
            }
        }
        tally.wrong = merged.wrong();
        Some(Look::Reviewed(merged))
    }

    /// One look at `built`, by the reviewer of the last round or a new one. A reviewer that fails
    /// or gives no clear answer is replaced, up to [`MAX_FAILED_REVIEWERS`] times.
    #[allow(clippy::too_many_arguments)]
    async fn look<'a>(
        &'a self,
        req: &DelegateRequest,
        signals: &BriefSignals,
        excluded: &HashSet<(ProviderId, String)>,
        built: &Built,
        tests: Option<&str>,
        reviewer: &mut Option<Reviewer<'a>>,
        tally: &mut Tally,
        said: &Mutex<Vec<String>>,
    ) -> Look {
        let files = built.files();
        let round = tally.rounds + 1;
        let mut out: HashSet<(ProviderId, String)> = excluded.clone();
        let mut failed = 0;
        let mut why = String::new();
        loop {
            let unheard = tally.unread.clone();
            let work = Work { brief: &req.brief, files: &files, report: &built.summary, tests, unread: &unheard };
            let mut current = match reviewer.take() {
                Some(current) => current,
                None => {
                    let first_words = review_prompt(work, round, &tally.found, "");
                    match self.seat_reviewer(req, signals, &out, built, &first_words, tally.replaced) {
                        Ok(new) => new,
                        Err(none) => return Look::Nobody(if why.is_empty() { none } else { why }),
                    }
                }
            };
            let title = format!("grilling {} · round {round}", built.name());
            self.update(&current.id, |w| w.part.title = title.clone()).await;
            let mail = if round == 1 {
                String::new()
            } else {
                self.note_words(&current.id, &built.id, "answers", &built.summary);
                self.pass_on(&built.id, &current.id, built.summary.clone()).await
            };
            let prompt = review_prompt(work, round, &tally.found, &mail);
            if let Some(kept) = self.kept_from(&current.spec.provider, &prompt, &req.brief) {
                out.extend(every_model_of(current.spec.provider));
                why = format!("{NOBODY}{kept}");
                self.release(current).await;
                continue;
            }
            self.note(&built.id, built.tools.len(), &format!("{} is grilling it, round {round}", short_name(&current.id)));
            let Some(looked) = self.unless_stopped(built, said, self.run_reviewer(req, signals, built, &mut current, prompt, &title)).await else {
                commands_ended().await;
                return Look::BuilderStopped;
            };
            match looked {
                Ok(review) => {
                    tally.count(&current, &review);
                    self.note(&current.id, current.tools, if review.accepted { "accepted it" } else { "sent it back" });
                    *reviewer = Some(current);
                    return Look::Reviewed(review);
                }
                Err(Missed::Stopped) => {
                    self.release(current).await;
                    return Look::Nobody("its grilling was stopped from Kael".into());
                }
                Err(Missed::Failed(err)) => {
                    let _ = lock(&self.runtime).react(current.spec.provider, current.spec.id, &err, &mut out, (self.now)());
                    why = format!("{NOBODY}{} {} failed: {}", current.spec.provider, current.spec.id, err.message);
                    failed += u32::from(!err.kind.unavailable());
                }
                Err(Missed::Unclear(said)) => {
                    out.insert((current.spec.provider, current.spec.id.to_string()));
                    let who = format!("{} {}", current.spec.provider, current.spec.id);
                    why = format!("{NOBODY}{who} gave no clear verdict");
                    tally.unread.extend(unread(&who, &said));
                    failed += 1;
                }
                Err(Missed::NoCopy(e)) => {
                    self.release(current).await;
                    return Look::Nobody(format!("{NOBODY}{e}"));
                }
            }
            self.release(current).await;
            tally.replaced += 1;
            if failed >= MAX_FAILED_REVIEWERS {
                return Look::Nobody(why);
            }
        }
    }

    /// Take a reviewer for `built`: on another provider when one can serve, else another model of
    /// the builder's, else the builder's own model afresh. Reviewing is never below the tier that
    /// writes code, and what bars a provider from the work bars it here too. `replaced` others
    /// failed at it before: a paid provider may be kept from taking over. OpenCode Go is
    /// picked for neither task: every reviewer is asked to look for security holes.
    fn seat_reviewer(&self, req: &DelegateRequest, signals: &BriefSignals, excluded: &HashSet<(ProviderId, String)>, built: &Built, prompt: &str, replaced: u32) -> Result<Reviewer<'_>, String> {
        let screen = self.policy.screen(&self.worktrees.repo(), prompt, &req.brief);
        if screen.permitted.is_empty() {
            return Err(format!("{NOBODY}{}", screen.refusal));
        }
        let mut barred = excluded.clone();
        for p in kael_shared::ALL_PROVIDERS.into_iter().filter(|p| !screen.permitted.contains(p)) {
            barred.extend(every_model_of(p));
        }
        let task = if worker_task(signals) == TaskType::Security { TaskType::Security } else { TaskType::Review };
        let signals = BriefSignals { task, edit_p: 1.0, read_only: false, ..signals.clone() };
        let its_provider: HashSet<_> = every_model_of(built.spec.provider).collect();
        let its_model = HashSet::from([(built.spec.provider, built.spec.id.to_string())]);
        let id = self.next_id();
        let part = Part { title: format!("grilling {}", built.name()), attempt: 1, took_over: None, asked: req.asked.clone() };
        let mut none = String::new();
        for left_out in [its_provider, its_model, HashSet::new()] {
            match self.reserve(&signals, &barred.union(&left_out).cloned().collect(), prompt.len() + built.patch.len(), &id, replaced, &part) {
                Ok(spec) => return Ok(Reviewer { seat: Reservation::new(self, &id), id, spec, tools: 0 }),
                Err(e) => none = format!("{NOBODY}{e}"),
            }
        }
        Err(none)
    }

    /// Let a reviewer go: its record goes with its last copy.
    async fn release(&self, reviewer: Reviewer<'_>) {
        if let Some(pilot) = &self.pilot {
            pilot.finish(&reviewer.id);
        }
        self.take(&reviewer.id).await;
        reviewer.seat.disarm();
    }

    /// Run `reviewer` on `prompt` in a fresh copy of the builder's worktree, thrown away after.
    async fn run_reviewer(&self, req: &DelegateRequest, signals: &BriefSignals, built: &Built, reviewer: &mut Reviewer<'_>, prompt: String, title: &str) -> Result<Review, Missed> {
        self.run_reviewer_with_messaging(req, signals, built, reviewer, prompt, title, false).await
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_reviewer_with_messaging(
        &self,
        req: &DelegateRequest,
        signals: &BriefSignals,
        built: &Built,
        reviewer: &mut Reviewer<'_>,
        prompt: String,
        title: &str,
        messaging: bool,
    ) -> Result<Review, Missed> {
        let copied = self.blocking({
            let (id, of, slot) = (reviewer.id.clone(), built.path.clone(), reviewer.seat.slot());
            move |w| create_unless_cancelled(w, &slot, |w| w.copy(&id, &of))
        });
        let copy = copied.await.map_err(|e| Missed::NoCopy(format!("no copy of the work could be made: {e:#}")))?;
        self.update(&reviewer.id, |w| w.path = Some(copy.path.clone())).await;
        let prompt = copy.dependency_note.map_or(prompt.clone(), |note| format!("{note}\n\n{prompt}"));
        let started = Instant::now();
        let started_ms = (self.now)();
        let prompt = self.policy.outgoing(&prompt, reviewer.spec.provider, reviewer.spec.id, started_ms);
        let run = Run { id: &reviewer.id, spec: reviewer.spec, dir: &copy.path, prompt, read_only: false, effort: req.effort, messaging, tools_before: reviewer.tools, part: None };
        let RunEnd { ran, tools, .. } = self.run_worker(run).await;
        reviewer.tools += tools.len();
        lock(&reviewer.seat.slot()).path = None;
        let path = copy.path.clone();
        let _ = self.blocking(move |w| w.remove(&path)).await;
        let Ran::Turn(result) = ran else { return Err(Missed::Stopped) };
        let said = result.as_ref().as_ref().map(|out| redact(&out.text).text).unwrap_or_default();
        let review = read_review(&said);
        let landing = match &review {
            Some(r) if r.accepted => "grill_accepted",
            Some(_) => "grill_rejected",
            None => "grill_failed",
        };
        self.log_run(&reviewer.id, reviewer.spec, title, worker_task(signals), &RunFacts { result: &result, wall: started.elapsed(), started_ms, files: &[], tools: &tools }, landing);
        match *result {
            Err(err) => Err(Missed::Failed(err)),
            Ok(_) => {
                lock(&self.runtime).note_success(reviewer.spec.provider, (self.now)());
                review.ok_or(Missed::Unclear(said))
            }
        }
    }
}
