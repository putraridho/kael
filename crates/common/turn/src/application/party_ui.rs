//! The [`Ui`] of a party turn: what it shows goes onto the task's [`TaskFeed`], and its
//! questions wait on [`PartyQuestions`] until a terminal answers or withdraws them.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, PoisonError};

use kael_approval::domain::always_plan::{Offer, Settled};
use kael_backend::{self as backend, Decision, Event, PermissionRequest};
use kael_approval::domain::question::{Answer as QuestionAnswer, Question, QuestionRequest};

use crate::application::cancel::Cancel;
use crate::application::party_feed::TaskFeed;
use crate::application::ports::{Answer, ElicitationReply, QuestionReply, SteerFilter, Ui};
use crate::domain::failover::Failover;
use crate::domain::party_event::{PartyEvent, Translator};
use crate::domain::route_facts::RouteFacts;

/// What the model hears when a party terminal denied the call without a note.
pub const DENIED_IN_PARTY: &str = "The user denied this tool call in a party terminal.";

/// Called with the number of open questions after every change, so the task can say
/// `waiting for you` while one is open and go back to `working` after the last one closes.
pub type ChangeHook = Arc<dyn Fn(usize) + Send + Sync>;

/// Why an answer to a party question was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerError {
    AlreadyAnswered,
    InvalidChoice,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

struct OpenQuestion {
    sender: tokio::sync::oneshot::Sender<String>,
    choices: Vec<String>,
    allow_free_text: bool,
    multi_select_options: usize,
}

/// The answer channels of a task's open questions, keyed by the question's id (`q1`, `q2`,
/// ...), shared by the task and its [`PartyUi`]. [`PartyHost`](crate::infrastructure::party_host::PartyHost)
/// takes a sender out to answer its question; a withdrawn or abandoned question loses its
/// sender too, and every change is reported to the change hook.
#[derive(Default)]
pub struct PartyQuestions {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    next: u64,
    open: HashMap<String, OpenQuestion>,
    on_change: Option<ChangeHook>,
}

impl PartyQuestions {
    /// Sets the hook called with the number of open questions after every change.
    pub fn watch(&self, hook: ChangeHook) {
        lock(&self.inner).on_change = Some(hook);
    }

    /// Opens a question with allowed choices and optional free-text acceptance, and reports the new count.
    pub fn open_with(
        &self,
        sender: tokio::sync::oneshot::Sender<String>,
        choices: Vec<String>,
        allow_free_text: bool,
    ) -> String {
        self.open_multi(sender, choices, allow_free_text, 0)
    }

    fn open_multi(
        &self,
        sender: tokio::sync::oneshot::Sender<String>,
        choices: Vec<String>,
        allow_free_text: bool,
        multi_select_options: usize,
    ) -> String {
        let (id, count, hook) = {
            let mut inner = lock(&self.inner);
            inner.next += 1;
            let id = format!("q{}", inner.next);
            inner.open.insert(id.clone(), OpenQuestion { sender, choices, allow_free_text, multi_select_options });
            (id, inner.open.len(), inner.on_change.clone())
        };
        if let Some(hook) = hook {
            hook(count);
        }
        id
    }

    /// Opens a free-text question: keeps `sender` under a fresh id and reports the new count.
    pub fn open(&self, sender: tokio::sync::oneshot::Sender<String>) -> String {
        self.open_with(sender, Vec::new(), true)
    }

    /// Whether `id` is currently open.
    pub fn is_open(&self, id: &str) -> bool {
        lock(&self.inner).open.contains_key(id)
    }

    /// Validates `choice` against `id`'s allowed choices before removing the sender, without
    /// firing the change hook so the caller can record the answer event before status changes.
    pub fn answer_quiet(&self, id: &str, choice: &str) -> Result<tokio::sync::oneshot::Sender<String>, AnswerError> {
        let mut inner = lock(&self.inner);
        let Some(open) = inner.open.get(id) else {
            return Err(AnswerError::AlreadyAnswered);
        };
        let trimmed = choice.trim();
        let option_count = open.multi_select_options.min(open.choices.len());
        let valid = (open.allow_free_text && !trimmed.is_empty() && (option_count == 0 || trimmed.split(',').any(|p| !p.trim().is_empty())))
            || open.choices.iter().any(|c| c == choice)
            || (option_count > 0 && valid_multi_select_input(choice, &open.choices[..option_count]));
        if !valid {
            return Err(AnswerError::InvalidChoice);
        }
        Ok(inner.open.remove(id).expect("checked above").sender)
    }

    /// Reports the current open question count to the change hook.
    pub fn notify_change(&self) {
        let (count, hook) = {
            let inner = lock(&self.inner);
            (inner.open.len(), inner.on_change.clone())
        };
        if let Some(hook) = hook {
            hook(count);
        }
    }

    /// Takes the sender of `id` out, if the question is still open, and reports the new count.
    pub fn take(&self, id: &str) -> Option<tokio::sync::oneshot::Sender<String>> {
        let (sender, count, hook) = {
            let mut inner = lock(&self.inner);
            let open = inner.open.remove(id)?;
            (open.sender, inner.open.len(), inner.on_change.clone())
        };
        if let Some(hook) = hook {
            hook(count);
        }
        Some(sender)
    }

    /// How many questions are open.
    pub fn open_count(&self) -> usize {
        lock(&self.inner).open.len()
    }

    /// Drops every open question, when the turn ended without answering them, reports
    /// the new count once if there were any, and returns the abandoned question IDs so callers
    /// can emit `PartyEvent::QuestionWithdrawn`.
    pub fn abandon_all(&self) -> Vec<String> {
        let (ids, hook) = {
            let mut inner = lock(&self.inner);
            let ids: Vec<String> = inner.open.keys().cloned().collect();
            inner.open.clear();
            (ids, inner.on_change.clone())
        };
        if !ids.is_empty() {
            if let Some(hook) = hook {
                hook(0);
            }
        }
        ids
    }
}

fn valid_multi_select_input(text: &str, option_labels: &[String]) -> bool {
    if !text.contains(',') {
        return false;
    }
    let parts: Vec<&str> = text.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    !parts.is_empty()
        && parts.iter().all(|part| {
            part.parse::<usize>().ok().is_some_and(|n| n >= 1 && n <= option_labels.len())
                || option_labels.iter().any(|label| label.eq_ignore_ascii_case(part))
        })
}

fn decline_choice_label(q: &Question) -> String {
    if !q.options.iter().any(|o| o.label.eq_ignore_ascii_case("decline")) {
        "decline".into()
    } else {
        "decline question".into()
    }
}

fn open_model_question(
    questions: &PartyQuestions,
    feed: &TaskFeed,
    q: &Question,
) -> (String, tokio::sync::oneshot::Receiver<String>) {
    let mut choices: Vec<String> = q.options.iter().map(|o| o.label.clone()).collect();
    choices.push(decline_choice_label(q));
    let mut summary = q.text.clone();
    let descs: Vec<String> = q
        .options
        .iter()
        .enumerate()
        .filter(|(_, o)| !o.description.trim().is_empty())
        .map(|(i, o)| format!("{}. {} — {}", i + 1, o.label, o.description.trim()))
        .collect();
    if !descs.is_empty() {
        if !summary.is_empty() {
            summary.push('\n');
        }
        summary.push_str(&descs.join("\n"));
    }
    if q.multi_select {
        if !summary.is_empty() {
            summary.push('\n');
        }
        summary.push_str("(Multiple allowed: e.g. /answer 1,3)");
    }
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let multi_count = if q.multi_select { q.options.len() } else { 0 };
    let id = questions.open_multi(sender, choices.clone(), q.allow_other, multi_count);
    feed.push(PartyEvent::Question {
        id: id.clone(),
        ask: q.header.clone(),
        summary,
        choices,
    });
    (id, receiver)
}

fn map_question_choice(q: &Question, choice: Option<String>) -> Option<QuestionAnswer> {
    let text = choice?;
    let decline = decline_choice_label(q);
    if text == decline {
        return None;
    }
    if let Some(opt) = q.options.iter().find(|o| o.label == text) {
        return Some(QuestionAnswer::Picked { labels: vec![opt.value.clone()], other: None });
    }
    if q.multi_select && text.contains(',') {
        let mut labels = Vec::new();
        let mut extras = Vec::new();
        for part in text.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(n) = part.parse::<usize>().ok().filter(|&n| n >= 1 && n <= q.options.len()) {
                let val = &q.options[n - 1].value;
                if !labels.contains(val) {
                    labels.push(val.clone());
                }
            } else if let Some(opt) = q.options.iter().find(|o| o.label.eq_ignore_ascii_case(part)) {
                if !labels.contains(&opt.value) {
                    labels.push(opt.value.clone());
                }
            } else if q.allow_other {
                extras.push(part.to_string());
            }
        }
        let other = (!extras.is_empty()).then(|| extras.join(", "));
        if !labels.is_empty() || other.is_some() {
            return Some(QuestionAnswer::Picked { labels, other });
        }
        return None;
    }
    if q.allow_other {
        Some(QuestionAnswer::Picked { labels: Vec::new(), other: Some(text) })
    } else {
        None
    }
}

/// Outcome when `PartyHost` dequeues a turn and checks whether it was already absorbed mid-turn
/// by the previous steerable turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeginTurn {
    Run,
    AlreadySteered,
}

#[derive(Default)]
struct SteeringInner {
    active_tx: Option<tokio::sync::mpsc::UnboundedSender<String>>,
    pending: VecDeque<(u64, String, Cancel)>,
    steered_ids: HashSet<u64>,
}

/// Shared mid-turn steering state between [`PartyTask`](crate::infrastructure::party_host::PartyHost)
/// and the active turn's [`PartyUi`]. Messages sent while a turn is running are offered immediately
/// to steerable backends (Claude Code, Codex); any message confirmed via [`Event::Steered`] is
/// skipped when the FIFO queue later pops its queued entry, while unsteered messages fall back cleanly
/// to running as the next turn.
#[derive(Default)]
pub struct PartySteering {
    inner: Mutex<SteeringInner>,
}

impl PartySteering {
    /// Registers a queued message that arrived while a turn is already running, and immediately
    /// forwards it if the active turn has an open steerable channel.
    pub fn enqueue(&self, id: u64, text: String, cancel: Cancel) {
        let mut inner = lock(&self.inner);
        inner.pending.push_back((id, text.clone(), cancel));
        if let Some(tx) = inner.active_tx.as_ref() {
            let _ = tx.send(text);
        }
    }

    /// Called when the task worker pops `id` from its FIFO queue. Returns `AlreadySteered` if
    /// the previous turn already absorbed it via `Event::Steered`, otherwise removes `id` from
    /// `pending` so it is never steered into itself.
    pub fn begin_turn(&self, id: u64) -> BeginTurn {
        let mut inner = lock(&self.inner);
        inner.pending.retain(|(entry_id, _, _)| *entry_id != id);
        if inner.steered_ids.remove(&id) {
            BeginTurn::AlreadySteered
        } else {
            BeginTurn::Run
        }
    }

    /// Opens a fresh steering channel for the active steerable backend attempt and replays any
    /// still-pending, non-cancelled queued messages into it.
    pub fn open_channel(&self) -> tokio::sync::mpsc::UnboundedReceiver<String> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let mut inner = lock(&self.inner);
        for (_, text, cancel) in &inner.pending {
            if !cancel.is_cancelled() {
                let _ = tx.send(text.clone());
            }
        }
        inner.active_tx = Some(tx);
        rx
    }

    /// Closes the active steering channel when the turn's UI finishes or drops.
    pub fn close_channel(&self) {
        lock(&self.inner).active_tx = None;
    }

    /// Returns true iff `text` still corresponds to a non-cancelled pending message.
    pub fn is_wanted(&self, text: &str) -> bool {
        let inner = lock(&self.inner);
        inner.pending.iter().any(|(_, msg, cancel)| !cancel.is_cancelled() && (msg == text || msg.trim() == text.trim()))
    }

    /// Records that the active backend confirmed taking `text` mid-turn (`Event::Steered`),
    /// so the FIFO queue skips running a duplicate turn for it later.
    pub fn note_steered(&self, text: &str) {
        let mut inner = lock(&self.inner);
        if let Some(pos) = inner.pending.iter().position(|(_, msg, _)| msg == text || msg.trim() == text.trim()) {
            if let Some((id, _, _)) = inner.pending.remove(pos) {
                inner.steered_ids.insert(id);
            }
        }
    }

    /// Cleans up tracking state for `id` when its turn finishes, cancels, or is drained on shutdown.
    pub fn finish_id(&self, id: u64) {
        let mut inner = lock(&self.inner);
        inner.pending.retain(|(entry_id, _, _)| *entry_id != id);
        inner.steered_ids.remove(&id);
    }
}

pub struct PartyUi {
    feed: Arc<TaskFeed>,
    translator: Translator,
    questions: Arc<PartyQuestions>,
    steering: Option<Arc<PartySteering>>,
    /// The party question opened for each request still waiting, by the request's id.
    asked: Arc<Mutex<HashMap<String, (String, usize)>>>,
    /// Approvals answered in Flashboard awaiting `permission_settled` to emit `Answered`.
    elsewhere: Arc<Mutex<HashMap<String, String>>>,
}

impl PartyUi {
    pub fn new(feed: Arc<TaskFeed>, answers: Arc<AtomicU64>, questions: Arc<PartyQuestions>) -> Self {
        Self::with_steering(feed, answers, questions, None)
    }

    pub fn with_steering(
        feed: Arc<TaskFeed>,
        answers: Arc<AtomicU64>,
        questions: Arc<PartyQuestions>,
        steering: Option<Arc<PartySteering>>,
    ) -> Self {
        Self {
            feed,
            translator: Translator::counting(answers),
            questions,
            steering,
            asked: Arc::default(),
            elsewhere: Arc::default(),
        }
    }

    /// The party question opened for `req_id`, if it is still tracked.
    fn forget(&self, req_id: &str) -> Option<String> {
        lock(&self.asked).remove(req_id).map(|(id, _)| id)
    }

    /// Takes the question for `req_id` down: its answer channel closes and every terminal
    /// hears that it was withdrawn.
    fn withdrawn(&self, req_id: &str) {
        if let Some(id) = self.forget(req_id) {
            if self.questions.take(&id).is_some() {
                self.feed.push(PartyEvent::QuestionWithdrawn { id });
            }
        }
    }
}

impl Drop for PartyUi {
    fn drop(&mut self) {
        if let Some(steering) = &self.steering {
            steering.close_channel();
        }
        let stale: Vec<String> = lock(&self.asked).drain().map(|(_, (id, _))| id).collect();
        for id in stale {
            if self.questions.take(&id).is_some() {
                self.feed.push(PartyEvent::QuestionWithdrawn { id });
            }
        }
    }
}

impl Ui for PartyUi {
    fn route(&mut self, line: &str) {
        self.feed.push(PartyEvent::Route { text: line.to_string(), provider: None, model: None });
    }

    fn route_facts(&mut self, facts: &RouteFacts) {
        self.feed.push(PartyEvent::Route {
            text: facts.reason.clone(),
            provider: Some(facts.provider.clone()),
            model: Some(facts.model.clone()),
        });
    }

    fn event(&mut self, e: &Event) {
        if let Event::Steered(text) = e {
            if let Some(steering) = &self.steering {
                steering.note_steered(text);
            }
        }
        if let Some(event) = self.translator.event(e) {
            self.feed.push(event);
        }
    }

    fn steering(&mut self) -> Option<tokio::sync::mpsc::UnboundedReceiver<String>> {
        self.steering.as_ref().map(|s| s.open_channel())
    }

    fn steer_wanted(&mut self) -> Option<SteerFilter> {
        let steering = Arc::clone(self.steering.as_ref()?);
        Some(Box::new(move |text| steering.is_wanted(text)))
    }

    fn note(&mut self, line: &str) {
        self.feed.push(PartyEvent::Note { text: line.to_string() });
    }

    fn failover(&mut self, f: &Failover) {
        let answer = self.translator.attempt_first().filter(|_| f.discarded);
        self.translator.end_attempt();
        self.feed.push(PartyEvent::Failover {
            text: f.text.to_string(),
            will_retry: f.will_retry,
            discarded: f.discarded,
            answer,
            provider: Some(f.provider.to_string()),
            model: Some(f.model.to_string()),
        });
    }

    fn moved(&mut self, text: &str) {
        let dropped = self.translator.attempt_first();
        self.translator.end_attempt();
        self.feed.push(PartyEvent::Moved { text: text.to_string(), dropped });
    }

    /// Asks every terminal on the task: `allow`, `always` when the engine offers it, and
    /// `deny`. With no terminal the future stays open until one joins and answers (R10).
    fn ask_permission(&mut self, req: &PermissionRequest, offer: &Offer) -> Answer {
        let allow_always = offer.is_ok();
        let mut choices = vec!["allow".to_string()];
        if allow_always {
            choices.push("always".into());
        }
        choices.push("deny".into());
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let id = self.questions.open_with(sender, choices.clone(), false);
        self.feed.push(PartyEvent::Question {
            id: id.clone(),
            ask: req.tool.clone(),
            summary: req.summary.clone(),
            choices,
        });
        lock(&self.asked).insert(req.id.clone(), (id, 0));
        let asked = Arc::clone(&self.asked);
        let req_id = req.id.clone();
        let denied = DENIED_IN_PARTY.to_string();
        Box::pin(async move {
            let choice = receiver.await.ok();
            lock(&asked).remove(&req_id);
            match choice.as_deref() {
                Some("allow") => Some(Decision::Allow),
                Some("always") if allow_always => Some(Decision::AllowAlways),
                Some("deny") => Some(Decision::Deny { reason: denied }),
                _ => None,
            }
        })
    }

    /// The question for `req` was dropped unanswered: take it off every terminal.
    fn permission_withdrawn(&mut self, req: &PermissionRequest) {
        self.withdrawn(&req.id);
    }

    /// Auto mode settled `req` while its question was open: take it off every terminal.
    fn permission_settled_by_mode(&mut self, req: &PermissionRequest) {
        self.withdrawn(&req.id);
    }

    /// The approval was answered in another app (Flashboard): close the terminals' copy
    /// quietly and wait for `permission_settled` to emit the answer event.
    fn permission_answered_elsewhere(&mut self, req: &PermissionRequest) {
        if let Some(id) = self.forget(&req.id) {
            let _ = self.questions.take(&id);
            lock(&self.elsewhere).insert(req.id.clone(), id);
        }
    }

    fn permission_settled(&mut self, req: &PermissionRequest, settled: &Settled) {
        if let Some(id) = lock(&self.elsewhere).remove(&req.id) {
            let choice = match settled {
                Settled::Allowed | Settled::NotSaved(_) => Some("allow"),
                Settled::Remembered(_) => Some("always"),
                Settled::Denied(_) => Some("deny"),
                Settled::Stopped => None,
            };
            match choice {
                Some(choice) => {
                    self.feed.push(PartyEvent::Answered { id, choice: choice.into(), by: "flashboard".into() });
                }
                None => {
                    self.feed.push(PartyEvent::QuestionWithdrawn { id });
                }
            }
        }
        if let Settled::NotSaved(e) = settled {
            self.note(&format!("[permissions] {e}; allowed this once, nothing was saved"));
        }
    }

    /// Asks every terminal each of the model's questions in order, with `decline` always offered.
    fn ask_questions(&mut self, req: &QuestionRequest) -> QuestionReply {
        if req.questions.is_empty() {
            return Box::pin(std::future::ready(Vec::new()));
        }
        let count = req.questions.len();
        let first = req.questions[0].clone();
        let rest: Vec<Question> = req.questions[1..].to_vec();
        let (first_id, first_rx) = open_model_question(&self.questions, &self.feed, &first);
        lock(&self.asked).insert(req.id.clone(), (first_id, 0));
        let feed = Arc::clone(&self.feed);
        let questions = Arc::clone(&self.questions);
        let asked = Arc::clone(&self.asked);
        let req_id = req.id.clone();
        Box::pin(async move {
            let mut answers = Vec::with_capacity(count);
            let Some(answer) = map_question_choice(&first, first_rx.await.ok()) else {
                lock(&asked).remove(&req_id);
                return vec![QuestionAnswer::Declined; count];
            };
            answers.push(answer);
            for (offset, q) in rest.into_iter().enumerate() {
                let (id, rx) = open_model_question(&questions, &feed, &q);
                lock(&asked).insert(req_id.clone(), (id, offset + 1));
                let Some(answer) = map_question_choice(&q, rx.await.ok()) else {
                    lock(&asked).remove(&req_id);
                    return vec![QuestionAnswer::Declined; count];
                };
                answers.push(answer);
            }
            lock(&asked).remove(&req_id);
            answers
        })
    }

    /// The questions for `req` were answered in another app: the terminals' copy closes
    /// with the label (or free text / `decline`) that was picked.
    fn questions_answered_elsewhere(&mut self, req: &QuestionRequest, answers: &[QuestionAnswer]) {
        if let Some((id, index)) = lock(&self.asked).remove(&req.id) {
            if self.questions.take(&id).is_some() {
                let choice = req
                    .questions
                    .get(index)
                    .zip(answers.get(index))
                    .and_then(|(q, a)| match a {
                        QuestionAnswer::Picked { labels, other } => labels
                            .first()
                            .map(|val| {
                                q.options
                                    .iter()
                                    .find(|o| o.value == *val)
                                    .map_or_else(|| val.clone(), |o| o.label.clone())
                            })
                            .or_else(|| other.clone().filter(|s| !s.is_empty())),
                        _ => None,
                    })
                    .unwrap_or_else(|| "decline".into());
                self.feed.push(PartyEvent::Answered { id, choice, by: "flashboard".into() });
            }
        }
    }

    /// The questions for `req` were dropped unanswered: take them off every terminal.
    fn questions_withdrawn(&mut self, req: &QuestionRequest) {
        self.withdrawn(&req.id);
    }

    /// Asks every terminal what a server wants to know: `accept` when defaults satisfy the
    /// request, plus `decline` and `cancel`.
    fn elicit(&mut self, req: &backend::ElicitationRequest) -> ElicitationReply {
        let (can_accept, summary, defaults) = match &req.kind {
            backend::ElicitationKind::Form(fields) => {
                let can_accept = fields.iter().all(|f| !f.required || (!f.default.is_empty() && f.parse(&f.default).is_ok()));
                let titles = fields.iter().map(|f| f.title.clone()).collect::<Vec<_>>().join(", ");
                let summary = if req.message.is_empty() {
                    titles
                } else if titles.is_empty() {
                    req.message.clone()
                } else {
                    format!("{} — {titles}", req.message)
                };
                let defaults: Vec<(String, Option<backend::ElicitationValue>)> =
                    fields.iter().map(|f| (f.name.clone(), f.parse(&f.default).ok().flatten())).collect();
                (can_accept, summary, defaults)
            }
            backend::ElicitationKind::Url(url) => {
                let summary = if req.message.is_empty() { url.clone() } else { format!("{} — {url}", req.message) };
                (true, summary, Vec::new())
            }
            backend::ElicitationKind::Unsupported(reason) => (false, reason.clone(), Vec::new()),
        };
        let choices = if can_accept {
            vec!["accept".to_string(), "decline".into(), "cancel".into()]
        } else {
            vec!["decline".to_string(), "cancel".into()]
        };
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let id = self.questions.open_with(sender, choices.clone(), false);
        self.feed.push(PartyEvent::Question { id: id.clone(), ask: req.server.clone(), summary, choices });
        lock(&self.asked).insert(req.id.clone(), (id, 0));
        let asked = Arc::clone(&self.asked);
        let req_id = req.id.clone();
        Box::pin(async move {
            let choice = receiver.await.ok();
            lock(&asked).remove(&req_id);
            match choice.as_deref() {
                Some("accept") if can_accept => backend::ElicitationAnswer::Accept(
                    defaults.iter().filter_map(|(name, value)| value.clone().map(|value| (name.clone(), value))).collect(),
                ),
                Some("decline") => backend::ElicitationAnswer::Decline,
                _ => backend::ElicitationAnswer::Cancel,
            }
        })
    }

    fn elicitation_withdrawn(&mut self, req: &backend::ElicitationRequest) {
        self.withdrawn(&req.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::party_feed::Joined;
    use crate::domain::party_event::Numbered;
    use kael_approval::domain::always_plan::Always;
    use kael_approval::domain::question::{Question, QuestionOption};
    use kael_approval::domain::refusal::Refusal;

    fn setup() -> (Arc<TaskFeed>, Arc<PartyQuestions>) {
        (Arc::new(TaskFeed::new("t".into(), Arc::new(|| 0))), Arc::default())
    }

    fn drain_join(joined: &mut Joined) -> Vec<PartyEvent> {
        std::iter::from_fn(|| joined.live.try_recv().ok()).map(|n: Numbered| n.event).collect()
    }

    fn approval_req() -> PermissionRequest {
        PermissionRequest { id: "cli-1".into(), tool: "Bash".into(), summary: "rm -rf x".into(), input: Default::default(), blocked_path: None }
    }

    fn offer_ok() -> Offer {
        Ok(Always { rules: vec!["Bash(rm:*)".into()], folder: None })
    }

    fn question_request() -> QuestionRequest {
        QuestionRequest {
            id: "cli-q".into(),
            questions: vec![Question {
                id: "release".into(),
                header: "Release".into(),
                text: "Release as 1.41.0?".into(),
                options: vec![QuestionOption { value: "release-yes".into(), label: "Yes".into(), description: String::new() }],
                multi_select: false,
                allow_other: true,
            }],
            input: Default::default(),
        }
    }

    fn pushed(ui: &PartyUi) -> Vec<PartyEvent> {
        ui.feed.join(0).missed.into_iter().map(|n| n.event).collect()
    }

    #[tokio::test]
    async fn an_approval_question_offers_always_only_when_it_is_allowed_and_the_choice_decides() {
        let (feed, questions) = setup();
        let mut joined = feed.join(0);
        let mut ui = PartyUi::new(feed.clone(), Arc::new(AtomicU64::new(0)), questions.clone());
        let answer = ui.ask_permission(&approval_req(), &offer_ok());
        let seen = drain_join(&mut joined);
        assert_eq!(
            seen,
            [PartyEvent::Question {
                id: "q1".into(),
                ask: "Bash".into(),
                summary: "rm -rf x".into(),
                choices: vec!["allow".into(), "always".into(), "deny".into()],
            }]
        );
        questions.take("q1").unwrap().send("always".into()).unwrap();
        assert_eq!(answer.await, Some(Decision::AllowAlways));
    }

    #[tokio::test]
    async fn without_an_offer_there_is_no_always_and_a_deny_tells_the_model_why() {
        let (feed, questions) = setup();
        let mut ui = PartyUi::new(feed, Arc::new(AtomicU64::new(0)), questions.clone());
        let answer = ui.ask_permission(&approval_req(), &Err(Refusal::TooBroad));
        assert_eq!(
            pushed(&ui),
            [PartyEvent::Question {
                id: "q1".into(),
                ask: "Bash".into(),
                summary: "rm -rf x".into(),
                choices: vec!["allow".into(), "deny".into()],
            }]
        );
        questions.take("q1").unwrap().send("deny".into()).unwrap();
        assert_eq!(answer.await, Some(Decision::Deny { reason: DENIED_IN_PARTY.into() }));
    }

    #[tokio::test]
    async fn a_withdrawn_approval_closes_its_channel_and_says_so_on_every_terminal() {
        let (feed, questions) = setup();
        let mut ui = PartyUi::new(feed, Arc::new(AtomicU64::new(0)), questions.clone());
        let answer = ui.ask_permission(&approval_req(), &offer_ok());
        drop(answer);
        ui.permission_withdrawn(&approval_req());
        assert_eq!(
            pushed(&ui)[1..],
            [PartyEvent::QuestionWithdrawn { id: "q1".into() }],
            "the question, then its withdrawal"
        );
        assert_eq!(questions.open_count(), 0);
    }

    #[tokio::test]
    async fn a_model_question_offers_choices_with_decline_and_maps_the_label_back() {
        let (feed, questions) = setup();
        let mut ui = PartyUi::new(feed, Arc::new(AtomicU64::new(0)), questions.clone());
        let req = question_request();
        let answer = ui.ask_questions(&req);
        assert_eq!(
            pushed(&ui),
            [PartyEvent::Question {
                id: "q1".into(),
                ask: "Release".into(),
                summary: "Release as 1.41.0?".into(),
                choices: vec!["Yes".into(), "decline".into()],
            }]
        );
        questions.take("q1").unwrap().send("Yes".into()).unwrap();
        assert_eq!(answer.await, vec![QuestionAnswer::Picked { labels: vec!["release-yes".into()], other: None }]);
        let declined = ui.ask_questions(&req);
        questions.take("q2").unwrap().send("decline".into()).unwrap();
        assert_eq!(declined.await, vec![QuestionAnswer::Declined], "an answered question is never withdrawn");
        let taken_back = ui.ask_questions(&req);
        drop(taken_back);
        ui.questions_withdrawn(&req);
        assert!(matches!(pushed(&ui).last(), Some(PartyEvent::QuestionWithdrawn { id }) if id == "q3"));
    }

    #[tokio::test]
    async fn an_elicitation_offers_accept_decline_and_cancel_and_accept_takes_the_defaults() {
        let (feed, questions) = setup();
        let mut ui = PartyUi::new(feed, Arc::new(AtomicU64::new(0)), questions.clone());
        let req = backend::ElicitationRequest {
            id: "cli-e".into(),
            server: "docs".into(),
            message: "Sign in?".into(),
            kind: backend::ElicitationKind::Form(vec![backend::ElicitationField {
                name: "token".into(),
                title: "Token".into(),
                description: String::new(),
                required: false,
                kind: backend::FieldKind::Text,
                default: "abc".into(),
                min: None,
                max: None,
                min_length: None,
                max_length: None,
            }]),
        };
        let answer = ui.elicit(&req);
        assert_eq!(
            pushed(&ui),
            [PartyEvent::Question {
                id: "q1".into(),
                ask: "docs".into(),
                summary: "Sign in? — Token".into(),
                choices: vec!["accept".into(), "decline".into(), "cancel".into()],
            }]
        );
        questions.take("q1").unwrap().send("accept".into()).unwrap();
        assert_eq!(
            answer.await,
            backend::ElicitationAnswer::Accept(vec![("token".into(), backend::ElicitationValue::Text("abc".into()))])
        );
        let cancelled = ui.elicit(&req);
        questions.take("q2").unwrap().send("cancel".into()).unwrap();
        assert_eq!(cancelled.await, backend::ElicitationAnswer::Cancel);
    }

    #[tokio::test]
    async fn flashboard_permission_answer_emits_answered_by_flashboard_on_settle() {
        let (feed, questions) = setup();
        let mut ui = PartyUi::new(feed, Arc::new(AtomicU64::new(0)), questions.clone());
        let req = approval_req();

        let answer = ui.ask_permission(&req, &offer_ok());
        drop(answer);
        ui.permission_answered_elsewhere(&req);
        assert_eq!(questions.open_count(), 0);
        assert_eq!(pushed(&ui).len(), 1, "no QuestionWithdrawn before settlement");
        ui.permission_settled(&req, &Settled::Remembered(Always { rules: vec!["Bash(rm:*)".into()], folder: None }));
        assert_eq!(
            pushed(&ui).last(),
            Some(&PartyEvent::Answered { id: "q1".into(), choice: "always".into(), by: "flashboard".into() })
        );

        let req2 = PermissionRequest { id: "cli-2".into(), ..approval_req() };
        let answer2 = ui.ask_permission(&req2, &offer_ok());
        drop(answer2);
        ui.permission_answered_elsewhere(&req2);
        ui.permission_settled(
            &req2,
            &Settled::NotSaved(kael_approval::domain::settings_document::SettingsError("disk full".into())),
        );
        let events = pushed(&ui);
        assert_eq!(
            events[events.len() - 2..],
            [
                PartyEvent::Answered { id: "q2".into(), choice: "allow".into(), by: "flashboard".into() },
                PartyEvent::Note { text: "[permissions] disk full; allowed this once, nothing was saved".into() },
            ]
        );

        let req3 = PermissionRequest { id: "cli-3".into(), ..approval_req() };
        let answer3 = ui.ask_permission(&req3, &offer_ok());
        drop(answer3);
        ui.permission_answered_elsewhere(&req3);
        ui.permission_settled(&req3, &Settled::Stopped);
        assert_eq!(pushed(&ui).last(), Some(&PartyEvent::QuestionWithdrawn { id: "q3".into() }));

        let req4 = PermissionRequest { id: "cli-4".into(), ..approval_req() };
        let answer4 = ui.ask_permission(&req4, &offer_ok());
        drop(answer4);
        ui.permission_settled_by_mode(&req4);
        assert_eq!(pushed(&ui).last(), Some(&PartyEvent::QuestionWithdrawn { id: "q4".into() }));
    }

    #[tokio::test]
    async fn multi_question_allow_other_and_elicit_variants_behave_as_specified() {
        let (feed, questions) = setup();
        let mut ui = PartyUi::new(feed, Arc::new(AtomicU64::new(0)), questions.clone());

        let empty = QuestionRequest { id: "empty".into(), questions: Vec::new(), input: Default::default() };
        assert!(ui.ask_questions(&empty).await.is_empty());
        assert!(pushed(&ui).is_empty());

        let multi = QuestionRequest {
            id: "multi".into(),
            questions: vec![
                Question {
                    id: "env".into(),
                    header: "Env".into(),
                    text: "Target environment?".into(),
                    options: vec![QuestionOption { value: "prod-val".into(), label: "Production".into(), description: String::new() }],
                    multi_select: false,
                    allow_other: false,
                },
                Question {
                    id: "tag".into(),
                    header: "Tag".into(),
                    text: "Release tag?".into(),
                    options: vec![QuestionOption { value: "latest-val".into(), label: "latest".into(), description: String::new() }],
                    multi_select: false,
                    allow_other: true,
                },
            ],
            input: Default::default(),
        };
        let reply = ui.ask_questions(&multi);
        assert_eq!(questions.answer_quiet("q1", "bogus").unwrap_err(), AnswerError::InvalidChoice);
        let s1 = questions.answer_quiet("q1", "Production").unwrap();
        s1.send("Production".into()).unwrap();
        let handle = tokio::spawn(reply);
        for _ in 0..50 {
            if questions.is_open("q2") {
                break;
            }
            tokio::task::yield_now().await;
        }
        let s2 = questions.answer_quiet("q2", "v1.42.0-rc1").unwrap();
        s2.send("v1.42.0-rc1".into()).unwrap();
        assert_eq!(
            handle.await.unwrap(),
            vec![
                QuestionAnswer::Picked { labels: vec!["prod-val".into()], other: None },
                QuestionAnswer::Picked { labels: Vec::new(), other: Some("v1.42.0-rc1".into()) },
            ]
        );

        let remote_q = question_request();
        let pending = ui.ask_questions(&remote_q);
        drop(pending);
        ui.questions_answered_elsewhere(
            &remote_q,
            &[QuestionAnswer::Picked { labels: vec!["release-yes".into()], other: None }],
        );
        assert_eq!(
            pushed(&ui).last(),
            Some(&PartyEvent::Answered { id: "q3".into(), choice: "Yes".into(), by: "flashboard".into() })
        );

        let url_req = backend::ElicitationRequest {
            id: "url-1".into(),
            server: "oauth".into(),
            message: "Open login".into(),
            kind: backend::ElicitationKind::Url("https://example.test/auth".into()),
        };
        let url_ans = ui.elicit(&url_req);
        assert_eq!(
            pushed(&ui).last(),
            Some(&PartyEvent::Question {
                id: "q4".into(),
                ask: "oauth".into(),
                summary: "Open login — https://example.test/auth".into(),
                choices: vec!["accept".into(), "decline".into(), "cancel".into()],
            })
        );
        questions.answer_quiet("q4", "accept").unwrap().send("accept".into()).unwrap();
        assert_eq!(url_ans.await, backend::ElicitationAnswer::Accept(Vec::new()));

        let required_form = backend::ElicitationRequest {
            id: "form-req".into(),
            server: "db".into(),
            message: "Credentials".into(),
            kind: backend::ElicitationKind::Form(vec![backend::ElicitationField {
                name: "password".into(),
                title: "Password".into(),
                description: String::new(),
                required: true,
                kind: backend::FieldKind::Text,
                default: String::new(),
                min: None,
                max: None,
                min_length: None,
                max_length: None,
            }]),
        };
        let req_ans = ui.elicit(&required_form);
        assert_eq!(
            pushed(&ui).last(),
            Some(&PartyEvent::Question {
                id: "q5".into(),
                ask: "db".into(),
                summary: "Credentials — Password".into(),
                choices: vec!["decline".into(), "cancel".into()],
            })
        );
        assert_eq!(questions.answer_quiet("q5", "accept").unwrap_err(), AnswerError::InvalidChoice);
        questions.answer_quiet("q5", "decline").unwrap().send("decline".into()).unwrap();
        assert_eq!(req_ans.await, backend::ElicitationAnswer::Decline);

        let unsupported = backend::ElicitationRequest {
            id: "unsup-1".into(),
            server: "mcp".into(),
            message: "ignored".into(),
            kind: backend::ElicitationKind::Unsupported("binary upload unsupported".into()),
        };
        let unsup_ans = ui.elicit(&unsupported);
        assert_eq!(
            pushed(&ui).last(),
            Some(&PartyEvent::Question {
                id: "q6".into(),
                ask: "mcp".into(),
                summary: "binary upload unsupported".into(),
                choices: vec!["decline".into(), "cancel".into()],
            })
        );
        questions.answer_quiet("q6", "cancel").unwrap().send("cancel".into()).unwrap();
        assert_eq!(unsup_ans.await, backend::ElicitationAnswer::Cancel);
    }

    #[test]
    fn every_change_in_open_questions_reaches_the_hook() {
        let questions = PartyQuestions::default();
        let seen: Arc<Mutex<Vec<usize>>> = Arc::default();
        let log = Arc::clone(&seen);
        questions.watch(Arc::new(move |open| lock(&log).push(open)));
        let id = questions.open(tokio::sync::oneshot::channel().0);
        assert_eq!(id, "q1");
        let second = questions.open(tokio::sync::oneshot::channel().0);
        assert_eq!(second, "q2");
        assert_eq!(questions.open_count(), 2);
        drop(questions.take(&id));
        drop(questions.take("q9"));
        questions.abandon_all();
        assert_eq!(*lock(&seen), [1, 2, 1, 0], "the second take found nothing and reported nothing");
    }

    #[test]
    fn party_steering_forwards_mid_turn_messages_skips_taken_and_rejects_cancelled() {
        let (feed, questions) = setup();
        let steering = Arc::new(PartySteering::default());
        let mut ui = PartyUi::with_steering(feed.clone(), Arc::new(AtomicU64::new(0)), questions, Some(Arc::clone(&steering)));

        let mut rx = ui.steering().expect("steering channel should open");
        let wanted = ui.steer_wanted().expect("steer_wanted filter should exist");

        let c1 = Cancel::new();
        let c2 = Cancel::new();
        steering.enqueue(1, "also check clippy".into(), c1.clone());
        steering.enqueue(2, "never mind".into(), c2.clone());
        assert_eq!(rx.try_recv().unwrap(), "also check clippy");
        assert_eq!(rx.try_recv().unwrap(), "never mind");

        assert!(wanted("also check clippy"));
        c2.cancel();
        assert!(!wanted("never mind"), "cancelled queued messages must not be steered");

        ui.event(&Event::Steered("also check clippy".into()));
        assert_eq!(steering.begin_turn(1), BeginTurn::AlreadySteered, "taken message must not run again");
        assert_eq!(steering.begin_turn(2), BeginTurn::Run, "unsteered message remains runnable (until cancel check)");
        assert!(pushed(&ui).contains(&PartyEvent::Steered { text: "also check clippy".into() }));
    }
}
