//! Answering a terminal turn from another app: [`RemoteAnswers`] wraps the terminal's [`Ui`].
//! Each approval and each set of model questions is asked on the terminal as always and also
//! posted on an [`AskBoard`]; whichever answer arrives first settles it, and the other side
//! closes. The turn is the only judge, so two answers can never both win.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use kael_approval::domain::always_plan::{Offer, Settled};
use kael_approval::domain::mode::Mode;
use kael_approval::domain::question::{Answer as QuestionAnswer, QuestionRequest};
use kael_backend::{self as backend, Event, PermissionRequest};

use crate::application::ports::{Answer, AskBoard, ElicitationReply, PlanNews, QuestionReply, SteerFilter, Ui};
use crate::domain::failover::{Failover, NoRouteInfo};
use crate::domain::open_ask::{AnsweredBy, AskId, OpenAsk};
use crate::domain::route_facts::RouteFacts;

/// How often the board is looked at while a question is open: one small file check, so a
/// person who answers elsewhere waits at most this long for the terminal to move on.
pub const POLL: Duration = Duration::from_millis(250);

/// The clock the posted questions are stamped with (ms since the epoch).
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// The terminal's [`Ui`], with every question also posted on a board another app can answer.
pub struct RemoteAnswers<U: Ui + 'static> {
    inner: Arc<Mutex<U>>,
    board: Arc<dyn AskBoard>,
    clock: Clock,
    mode: Mode,
    pid: u32,
    next: Arc<AtomicU64>,
    /// The approvals answered elsewhere and not yet settled on screen, by the CLI's id.
    elsewhere: Arc<Mutex<Vec<String>>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<U: Ui + 'static> RemoteAnswers<U> {
    /// Wraps `inner` for a turn in `mode`; this process's (`pid`) questions are numbered
    /// from [`AskId::first_of_run`] now, so none reuses an earlier run's number.
    pub fn new(inner: U, board: Arc<dyn AskBoard>, clock: Clock, mode: Mode, pid: u32) -> Self {
        let first = AskId::first_of_run(pid, clock()).n;
        Self::with_counter(inner, board, clock, mode, pid, Arc::new(AtomicU64::new(first)))
    }

    /// Like [`Self::new`], sharing `next` across turns in one process so concurrent turns keep
    /// the real `pid` without colliding on `<pid>-<n>.json`.
    pub fn with_counter(inner: U, board: Arc<dyn AskBoard>, clock: Clock, mode: Mode, pid: u32, next: Arc<AtomicU64>) -> Self {
        Self { inner: Arc::new(Mutex::new(inner)), board, clock, mode, pid, next, elsewhere: Arc::default() }
    }

    fn next_id(&self) -> AskId {
        AskId { pid: self.pid, n: self.next.fetch_add(1, Ordering::Relaxed) }
    }

    fn with<R>(&self, f: impl FnOnce(&mut U) -> R) -> R {
        f(&mut lock(&self.inner))
    }
}

/// Resolves with the board's answer to `id`, looking every [`POLL`].
async fn board_answer(board: &dyn AskBoard, id: &AskId) -> crate::domain::open_ask::RemoteAnswer {
    loop {
        if let Some(answer) = board.answer(id) {
            return answer;
        }
        tokio::time::sleep(POLL).await;
    }
}

/// Resolves with the board's answers to the `asked` questions of `id`. An answer of another
/// kind (an approval's) cannot settle questions, so it waits for a real one.
async fn board_question_answers(board: &dyn AskBoard, id: &AskId, req: &QuestionRequest) -> Vec<QuestionAnswer> {
    loop {
        if let Some(answers) = board_answer(board, id).await.question_answers(req.questions.len()) {
            return req.questions.iter().zip(answers).map(|(q, answer)| {
                let QuestionAnswer::Picked { labels, other } = answer else { return answer };
                let values = labels.into_iter().map(|label| {
                    let mut matches = q.options.iter().filter(|o| o.label == label);
                    let choice = matches.next()?;
                    matches.next().is_none().then(|| choice.value.clone())
                }).collect::<Option<Vec<_>>>();
                match values {
                    Some(labels) => QuestionAnswer::Picked { labels, other },
                    None => QuestionAnswer::Declined,
                }
            }).collect();
        }
        tokio::time::sleep(POLL).await;
    }
}

/// Takes the question down when the answer is dropped unanswered (the CLI withdrew it, the
/// turn stopped): whatever ends the wait, the board never keeps a question nobody waits on.
struct Posted {
    board: Arc<dyn AskBoard>,
    id: Option<AskId>,
}

impl Posted {
    fn settle(mut self, by: AnsweredBy) {
        if let Some(id) = self.id.take() {
            self.board.settle(&id, by);
        }
    }
}

impl Drop for Posted {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            self.board.withdraw(&id);
        }
    }
}

impl<U: Ui + 'static> Ui for RemoteAnswers<U> {
    fn route(&mut self, line: &str) {
        self.with(|u| u.route(line));
    }
    fn event(&mut self, e: &Event) {
        self.with(|u| u.event(e));
    }
    fn note(&mut self, line: &str) {
        self.with(|u| u.note(line));
    }
    fn route_facts(&mut self, facts: &RouteFacts) {
        self.with(|u| u.route_facts(facts));
    }
    fn switch_cost(&mut self, line: &str) {
        self.with(|u| u.switch_cost(line));
    }
    fn failover(&mut self, f: &Failover) {
        self.with(|u| u.failover(f));
    }
    fn moved(&mut self, text: &str) {
        self.with(|u| u.moved(text));
    }
    fn no_route(&mut self, info: &NoRouteInfo, text: &str) {
        self.with(|u| u.no_route(info, text));
    }
    fn plan(&mut self, news: PlanNews<'_>) {
        self.with(|u| u.plan(news));
    }
    fn cancelled(&mut self, text: &str) {
        self.with(|u| u.cancelled(text));
    }
    fn steering(&mut self) -> Option<tokio::sync::mpsc::UnboundedReceiver<String>> {
        self.with(|u| u.steering())
    }
    fn steer_wanted(&mut self) -> Option<SteerFilter> {
        self.with(|u| u.steer_wanted())
    }

    /// A worker's merge is asked about here only: the board has no place for the changes it brings.
    fn ask_permission(&mut self, req: &PermissionRequest, offer: &Offer) -> Answer {
        let here = self.with(|u| u.ask_permission(req, offer));
        if req.tool == crate::application::approve_tool::MERGES_WORK {
            return here;
        }
        let ask = OpenAsk::approval(self.next_id(), req, offer, self.mode, (self.clock)());
        if !self.board.post(&ask) {
            return here;
        }
        let posted = Posted { board: Arc::clone(&self.board), id: Some(ask.id.clone()) };
        let (board, elsewhere, cli_id) = (Arc::clone(&self.board), Arc::clone(&self.elsewhere), req.id.clone());
        Box::pin(async move {
            tokio::select! {
                biased;
                answer = here => {
                    posted.settle(AnsweredBy::Terminal);
                    answer
                }
                remote = board_answer(board.as_ref(), &ask.id) => {
                    posted.settle(AnsweredBy::Flashboard);
                    lock(&elsewhere).push(cli_id);
                    remote.decision(&ask)
                }
            }
        })
    }

    fn permission_settled(&mut self, req: &PermissionRequest, settled: &Settled) {
        let elsewhere = {
            let mut list = lock(&self.elsewhere);
            list.iter().position(|id| *id == req.id).map(|at| list.swap_remove(at)).is_some()
        };
        self.with(|u| {
            if elsewhere {
                u.permission_answered_elsewhere(req);
            }
            u.permission_settled(req, settled);
        });
    }

    /// The board's copy was already taken down when the engine dropped the answer.
    fn permission_withdrawn(&mut self, req: &PermissionRequest) {
        self.with(|u| u.permission_withdrawn(req));
    }

    fn permission_settled_by_mode(&mut self, req: &PermissionRequest) {
        self.with(|u| u.permission_settled_by_mode(req));
    }

    fn elicit(&mut self, req: &backend::ElicitationRequest) -> ElicitationReply {
        self.with(|u| u.elicit(req))
    }
    fn elicitation_withdrawn(&mut self, req: &backend::ElicitationRequest) {
        self.with(|u| u.elicitation_withdrawn(req));
    }

    fn ask_questions(&mut self, req: &QuestionRequest) -> QuestionReply {
        let here = self.with(|u| u.ask_questions(req));
        let ask = OpenAsk::questions(self.next_id(), req, (self.clock)());
        if req.questions.is_empty() || !self.board.post(&ask) {
            return here;
        }
        let posted = Posted { board: Arc::clone(&self.board), id: Some(ask.id.clone()) };
        let (board, inner, req) = (Arc::clone(&self.board), Arc::clone(&self.inner), req.clone());
        Box::pin(async move {
            tokio::select! {
                biased;
                answers = here => {
                    posted.settle(AnsweredBy::Terminal);
                    answers
                }
                answers = board_question_answers(board.as_ref(), &ask.id, &req) => {
                    posted.settle(AnsweredBy::Flashboard);
                    lock(&inner).questions_answered_elsewhere(&req, &answers);
                    answers
                }
            }
        })
    }

    fn questions_withdrawn(&mut self, req: &QuestionRequest) {
        self.with(|u| u.questions_withdrawn(req));
    }

    fn permission_answered_elsewhere(&mut self, req: &PermissionRequest) {
        self.with(|u| u.permission_answered_elsewhere(req));
    }

    fn questions_answered_elsewhere(&mut self, req: &QuestionRequest, answers: &[QuestionAnswer]) {
        self.with(|u| u.questions_answered_elsewhere(req, answers));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::open_ask::{AskKind, RemoteAnswer};
    use kael_approval::domain::permission_request::Decision;
    use kael_approval::domain::refusal::Refusal;

    /// A board in memory: what was posted, settled and withdrawn, and answers set by the test.
    #[derive(Default)]
    struct Board {
        posted: Mutex<Vec<OpenAsk>>,
        answers: Mutex<Vec<(AskId, RemoteAnswer)>>,
        settled: Mutex<Vec<(AskId, AnsweredBy)>>,
        withdrawn: Mutex<Vec<AskId>>,
        refuse: bool,
    }

    impl AskBoard for Board {
        fn post(&self, ask: &OpenAsk) -> bool {
            if self.refuse {
                return false;
            }
            lock(&self.posted).push(ask.clone());
            true
        }
        fn answer(&self, id: &AskId) -> Option<RemoteAnswer> {
            lock(&self.answers).iter().find(|(a, _)| a == id).map(|(_, r)| r.clone())
        }
        fn settle(&self, id: &AskId, by: AnsweredBy) {
            lock(&self.settled).push((id.clone(), by));
        }
        fn withdraw(&self, id: &AskId) {
            lock(&self.withdrawn).push(id.clone());
        }
    }

    /// A terminal that answers when the test sends a key, and records what it was told.
    struct Term {
        keys: Arc<Mutex<Option<tokio::sync::oneshot::Receiver<Option<Decision>>>>>,
        log: Arc<Mutex<Vec<String>>>,
    }

    impl Ui for Term {
        fn route(&mut self, _: &str) {}
        fn event(&mut self, _: &Event) {}
        fn note(&mut self, line: &str) {
            lock(&self.log).push(format!("note {line}"));
        }
        fn plan(&mut self, news: PlanNews<'_>) {
            lock(&self.log).push(format!("plan begins {}", matches!(news, PlanNews::Begins(_))));
        }
        fn ask_permission(&mut self, _: &PermissionRequest, _: &Offer) -> Answer {
            let rx = lock(&self.keys).take().expect("asked once");
            Box::pin(async move { rx.await.unwrap_or(None) })
        }
        fn permission_settled(&mut self, _: &PermissionRequest, settled: &Settled) {
            lock(&self.log).push(format!("settled {settled:?}"));
        }
        fn permission_answered_elsewhere(&mut self, _: &PermissionRequest) {
            lock(&self.log).push("elsewhere".into());
        }
        fn ask_questions(&mut self, _: &QuestionRequest) -> QuestionReply {
            Box::pin(std::future::pending())
        }
        fn questions_answered_elsewhere(&mut self, _: &QuestionRequest, answers: &[QuestionAnswer]) {
            lock(&self.log).push(format!("questions elsewhere {}", answers.len()));
        }
    }

    fn req() -> PermissionRequest {
        PermissionRequest { id: "cli-1".into(), tool: "Bash".into(), summary: "rm -rf x".into(), input: Default::default(), blocked_path: None }
    }

    /// The wrapped terminal, the key it waits for, and what it was told.
    type Rig = (RemoteAnswers<Term>, tokio::sync::oneshot::Sender<Option<Decision>>, Arc<Mutex<Vec<String>>>);

    fn rig(board: Arc<Board>) -> Rig {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let log = Arc::new(Mutex::new(Vec::new()));
        let term = Term { keys: Arc::new(Mutex::new(Some(rx))), log: Arc::clone(&log) };
        (RemoteAnswers::new(term, board, Arc::new(|| 42), Mode::Auto, 9), tx, log)
    }

    /// The first question of the rig's run: process 9, started at 42 ms.
    fn first() -> AskId {
        AskId::first_of_run(9, 42)
    }

    fn no_offer() -> Offer {
        Err(Refusal::TooBroad)
    }

    #[test]
    fn the_terminal_hears_of_the_plan() {
        let (mut ui, _key, log) = rig(Arc::new(Board::default()));
        ui.plan(PlanNews::Begins(&Default::default()));
        ui.plan(PlanNews::Is(&Default::default()));
        assert_eq!(*lock(&log), ["plan begins true", "plan begins false"]);
    }

    #[tokio::test]
    async fn the_terminal_answering_first_settles_it_there() {
        let board = Arc::new(Board::default());
        let (mut ui, key, log) = rig(Arc::clone(&board));
        let answer = ui.ask_permission(&req(), &no_offer());
        let posted = lock(&board.posted).clone();
        assert_eq!(posted.len(), 1);
        assert_eq!(posted[0].id, first());
        assert_eq!(posted[0].asked_ms, 42);
        assert!(matches!(&posted[0].kind, AskKind::Approval { summary, always: None, mode: Mode::Auto, .. } if summary == "rm -rf x"));
        key.send(Some(Decision::Allow)).unwrap();
        assert_eq!(answer.await, Some(Decision::Allow));
        assert_eq!(*lock(&board.settled), vec![(first(), AnsweredBy::Terminal)]);
        ui.permission_settled(&req(), &Settled::Allowed);
        assert_eq!(*lock(&log), vec!["settled Allowed".to_string()], "no 'elsewhere' for a terminal answer");
        assert!(lock(&board.withdrawn).is_empty());
    }

    #[tokio::test]
    async fn an_answer_from_the_board_wins_and_the_terminal_hears_where_it_came_from() {
        let board = Arc::new(Board::default());
        let (mut ui, _key, log) = rig(Arc::clone(&board));
        let answer = ui.ask_permission(&req(), &no_offer());
        lock(&board.answers).push((first(), RemoteAnswer::Deny { note: "use /tmp".into() }));
        assert_eq!(answer.await, Some(Decision::Deny { reason: "use /tmp".into() }));
        assert_eq!(*lock(&board.settled), vec![(first(), AnsweredBy::Flashboard)]);
        ui.permission_settled(&req(), &Settled::Allowed);
        assert_eq!(*lock(&log), vec!["elsewhere".to_string(), "settled Allowed".to_string()]);
    }

    #[tokio::test]
    async fn an_answer_left_for_an_earlier_run_with_the_same_pid_settles_nothing() {
        let board = Arc::new(Board::default());
        let earlier = AskId::first_of_run(9, 41);
        lock(&board.answers).push((earlier.clone(), RemoteAnswer::AllowAlways));
        lock(&board.answers).push((AskId { pid: 9, n: 1 }, RemoteAnswer::AllowAlways));
        let (mut ui, key, _) = rig(Arc::clone(&board));
        let mut answer = ui.ask_permission(&req(), &no_offer());
        assert_ne!(lock(&board.posted)[0].id, earlier, "a new run never reuses a number");
        assert!(tokio::time::timeout(POLL * 2, &mut answer).await.is_err(), "the leftover answers are not this question's");
        assert!(lock(&board.settled).is_empty());
        key.send(Some(Decision::Allow)).unwrap();
        assert_eq!(answer.await, Some(Decision::Allow));
        assert_eq!(*lock(&board.settled), vec![(first(), AnsweredBy::Terminal)]);
    }

    #[tokio::test]
    async fn a_dropped_question_is_taken_down() {
        let board = Arc::new(Board::default());
        let (mut ui, _key, _) = rig(Arc::clone(&board));
        drop(ui.ask_permission(&req(), &no_offer()));
        assert_eq!(*lock(&board.withdrawn), vec![first()]);
        assert!(lock(&board.settled).is_empty());
    }

    #[tokio::test]
    async fn a_board_that_cannot_post_leaves_the_terminal_alone() {
        let board = Arc::new(Board { refuse: true, ..Board::default() });
        let (mut ui, key, _) = rig(Arc::clone(&board));
        let answer = ui.ask_permission(&req(), &no_offer());
        key.send(Some(Decision::Allow)).unwrap();
        assert_eq!(answer.await, Some(Decision::Allow));
        assert!(lock(&board.settled).is_empty() && lock(&board.withdrawn).is_empty());
    }

    #[tokio::test]
    async fn questions_answered_on_the_board_close_the_terminal_card() {
        use kael_approval::domain::question::{Question, QuestionOption};
        let board = Arc::new(Board::default());
        let (mut ui, _key, log) = rig(Arc::clone(&board));
        let q = Question { id: "release".into(), allow_other: true, header: "Release".into(), text: "Release as 1.41.0?".into(), options: vec![QuestionOption { value: "release-yes".into(), label: "Yes".into(), description: String::new() }], multi_select: false };
        let request = QuestionRequest { id: "q".into(), questions: vec![q], input: Default::default() };
        let reply = ui.ask_questions(&request);
        assert!(matches!(&lock(&board.posted)[0].kind, AskKind::Questions(qs) if qs[0].choices == vec!["Yes".to_string()]));
        lock(&board.answers).push((first(), RemoteAnswer::Questions(vec![QuestionAnswer::label("Yes")])));
        assert_eq!(reply.await, vec![QuestionAnswer::label("release-yes")]);
        assert_eq!(*lock(&log), vec!["questions elsewhere 1".to_string()]);
        assert_eq!(*lock(&board.settled), vec![(first(), AnsweredBy::Flashboard)]);
    }
}
