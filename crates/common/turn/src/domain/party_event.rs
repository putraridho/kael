//! The party protocol (NEXT.md, section 6). JSON lives in `infrastructure::party_wire`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use kael_backend::{Event, SubAgentKind, SubAgentStep, Todo};

pub const VERSION: u64 = 1;

/// Stable key of the pinned Chief-of-Staff coordinator chat (`e` / `/everything`).
pub const EVERYTHING_KEY: &str = "everything";

/// What a terminal asks for when it starts: the channel of the repo that it is in, or `Everything`.
pub const HERE: &str = "here";

/// Starts the key of every channel: the lasting chat of one repo, whose tasks are those in its folder.
pub const CHANNEL_PREFIX: &str = "channel-";

pub fn is_channel(key: &str) -> bool {
    key.starts_with(CHANNEL_PREFIX)
}

/// Whether chat `key` hands work out to others and hears how it goes: `Everything` and the channels.
pub fn hands_out(key: &str) -> bool {
    key == EVERYTHING_KEY || is_channel(key)
}

#[derive(Debug, Clone, PartialEq)]
pub enum PartyEvent {
    User { text: String },
    TurnStarted { turn: u64 },
    Route { text: String, provider: Option<String>, model: Option<String> },
    TextDelta { answer: u64, text: String },
    /// Replaces the pieces of its answer.
    Text { answer: u64, text: String },
    Thinking { text: String },
    Tool { call: Option<String>, text: String },
    Edit { call: Option<String>, path: String, removed: Vec<String>, added: Vec<String> },
    ToolResult { call: Option<String>, ok: bool, text: String, exit: Option<i32> },
    Hint { text: String },
    Note { text: String },
    /// `answer`: the first dropped answer; every answer from it on is taken back.
    Failover {
        text: String,
        will_retry: bool,
        discarded: bool,
        answer: Option<u64>,
        provider: Option<String>,
        model: Option<String>,
    },
    /// Same rule as `Failover::answer`.
    Moved { text: String, dropped: Option<u64> },
    SubAgent {
        agent_id: String,
        nickname: Option<String>,
        model: Option<String>,
        prompt: Option<String>,
        /// `spawned`, `running`, `done` or `stopped`.
        state: String,
        message: Option<String>,
    },
    BackgroundGroup { pgid: u32, command: String },
    Todos { items: Vec<Todo> },
    Steered { text: String },
    /// `status`: `answered`, `no_route`, `failed` or `cancelled`.
    TurnEnded { turn: u64, status: String, text: String },
    Terminals { count: usize },
    /// The task's permission mode from here on, by its name (`ask`, `edit`, `plan`, `auto`).
    Mode { mode: String },
    Status { status: String },
    Question { id: String, ask: String, summary: String, choices: Vec<String> },
    Answered { id: String, choice: String, by: String },
    QuestionWithdrawn { id: String },
}

impl PartyEvent {
    pub fn to_events(&self) -> Vec<Event> {
        let led = |call: &Option<String>, e: Event| call.iter().cloned().map(Event::Call).chain([e]).collect();
        match self {
            PartyEvent::TextDelta { text, .. } => vec![Event::TextDelta(text.clone())],
            PartyEvent::Text { text, .. } => vec![Event::Text(text.clone())],
            PartyEvent::Thinking { text } => vec![Event::Thinking(text.clone())],
            PartyEvent::Tool { call, text } => led(call, Event::Tool(text.clone())),
            PartyEvent::Edit { call, path, removed, added } => led(call, Event::Edit { path: path.clone(), removed: removed.clone(), added: added.clone() }),
            PartyEvent::ToolResult { call, ok, text, exit } => led(call, Event::ToolResult { ok: *ok, text: text.clone(), exit: *exit }),
            PartyEvent::Hint { text } => vec![Event::Hint(text.clone())],
            PartyEvent::Todos { items } => vec![Event::Todos(items.clone())],
            PartyEvent::Steered { text } => vec![Event::Steered(text.clone())],
            PartyEvent::SubAgent { agent_id, nickname, model, prompt, state, message } => {
                let kind = match state.as_str() {
                    "spawned" => SubAgentKind::Spawned,
                    "running" => SubAgentKind::Running,
                    "done" => SubAgentKind::Done { message: message.clone().unwrap_or_default() },
                    "stopped" => SubAgentKind::Stopped { message: message.clone() },
                    _ => return Vec::new(),
                };
                vec![Event::SubAgent(SubAgentStep {
                    agent_id: agent_id.clone(),
                    nickname: nickname.clone(),
                    model: model.clone(),
                    prompt: prompt.clone(),
                    kind,
                })]
            }
            PartyEvent::BackgroundGroup { pgid, command } => vec![Event::BackgroundGroup { pgid: *pgid, command: command.clone() }],
            _ => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Numbered {
    pub task: String,
    /// Counted from 1 per task.
    pub n: u64,
    pub at_ms: u64,
    pub event: PartyEvent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardQuestion {
    pub id: String,
    pub ask: String,
    pub summary: String,
    pub choices: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardSchedule {
    pub id: String,
    pub title: String,
    pub dir: String,
    pub every: String,
    pub prompt: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardWorker {
    pub id: String,
    pub title: String,
    pub provider: String,
    pub model: String,
    /// `running`, `grilling`, `done`, `merged`, `failed`, or `stopped`.
    pub state: String,
    pub activity: Option<String>,
    pub started_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardTask {
    pub task: String,
    pub title: String,
    pub dir: String,
    pub status: String,
    pub group: String,
    pub updated_ms: u64,
    /// Key of the channel whose repo it works in.
    pub channel: Option<String>,
    /// A suggested task's first message, shown before the person accepts it.
    pub prompt: Option<String>,
    /// Live 1-line subtitle (open question, latest tool/thought, last answer/error, or suggestion prompt).
    pub summary: Option<String>,
    /// Populated when the task has an open question, so any terminal can show and answer it from the board.
    pub question: Option<BoardQuestion>,
    /// Latest `PartyEvent::Todos` checklist for the task.
    pub todos: Vec<Todo>,
    /// Live/recent `delegate_mcp` workers spawned by this task.
    pub workers: Vec<BoardWorker>,
    /// Grill status badge when active or waiting (`"grill on"`, `"grill asking"`, `"grill stuck"`, `"N grilling"`).
    pub grill: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PartyLine {
    /// `epoch` names the daemon run the event numbers count in; empty from an older daemon.
    Joined { task: String, dir: String, mode: String, first: u64, last: u64, terminals: usize, epoch: String },
    Board { tasks: Vec<BoardTask> },
    Schedules { schedules: Vec<BoardSchedule> },
    Event(Numbered),
    Ack { id: String, n: u64 },
    Refused { id: String, why: String },
    /// A web page to open in a browser; `code` pairs the page with the terminal that asked.
    WebLink { id: String, url: String, code: String },
    /// The daemon is leaving and why.
    Bye { why: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartyCommand {
    Send { id: String, text: String },
    /// Queues a message onto `task` (opening it if needed) without switching the terminal's active task.
    SendTask { id: String, task: String, text: String },
    Stop { id: String },
    Answer { id: String, question: String, choice: String },
    /// Answers `question` on `task` directly from the board.
    AnswerTask { id: String, task: String, question: String, choice: String },
    NewTask { id: String, dir: String, text: String },
    Open { id: String, task: String },
    Resolve { id: String, task: String },
    Reopen { id: String, task: String },
    Delete { id: String, task: String },
    Accept { id: String, task: String },
    Dismiss { id: String, task: String },
    /// Show the web page whose address comes back as a [`PartyLine::WebLink`].
    WebLink { id: String },
    /// Change the permission mode of `task`, its running turn too. With `task` empty: of the
    /// tasks this terminal starts from now on.
    SetMode { id: String, task: String, mode: String },
    /// Rename `task` to `title` (`Some`), or ask a model to generate a new name from the whole
    /// conversation (`None`).
    Rename { id: String, task: String, title: Option<String> },
}

/// Engine events to party events. The answer counter is shared by the task's turns; each
/// number is taken once and kept, so another translator counting cannot change it.
#[derive(Debug, Default)]
pub struct Translator {
    call: Option<String>,
    answers: Arc<AtomicU64>,
    open: bool,
    current: u64,
    attempt_first: Option<u64>,
}

impl Translator {
    pub fn counting(answers: Arc<AtomicU64>) -> Self {
        Self { answers, ..Self::default() }
    }

    fn answer(&mut self) -> u64 {
        if !self.open {
            self.current = self.answers.fetch_add(1, Ordering::Relaxed) + 1;
            self.open = true;
            self.attempt_first.get_or_insert(self.current);
        }
        self.current
    }

    pub fn attempt_first(&self) -> Option<u64> {
        self.attempt_first
    }

    pub fn event(&mut self, event: &Event) -> Option<PartyEvent> {
        Some(match event {
            Event::Call(id) => {
                self.call = Some(id.clone());
                return None;
            }
            Event::TextDelta(text) => PartyEvent::TextDelta { answer: self.answer(), text: text.clone() },
            Event::Text(text) => {
                let answer = self.answer();
                self.open = false;
                PartyEvent::Text { answer, text: text.clone() }
            }
            Event::Thinking(text) => PartyEvent::Thinking { text: text.clone() },
            Event::Tool(text) => PartyEvent::Tool { call: self.call.take(), text: text.clone() },
            Event::Edit { path, removed, added } => PartyEvent::Edit { call: self.call.take(), path: path.clone(), removed: removed.clone(), added: added.clone() },
            Event::ToolResult { ok, text, exit } => PartyEvent::ToolResult { call: self.call.take(), ok: *ok, text: text.clone(), exit: *exit },
            Event::Hint(text) => PartyEvent::Hint { text: text.clone() },
            Event::Todos(items) => PartyEvent::Todos { items: items.clone() },
            Event::Steered(text) => PartyEvent::Steered { text: text.clone() },
            Event::SubAgent(step) => PartyEvent::SubAgent {
                agent_id: step.agent_id.clone(),
                nickname: step.nickname.clone(),
                model: step.model.clone(),
                prompt: step.prompt.clone(),
                state: sub_agent_state(&step.kind).into(),
                message: sub_agent_message(&step.kind),
            },
            Event::BackgroundGroup { pgid, command } => PartyEvent::BackgroundGroup { pgid: *pgid, command: command.clone() },
            _ => return None,
        })
    }

    /// After a failover or moved turn: the next piece opens a new answer, and the failed
    /// attempt's call id is forgotten.
    pub fn end_attempt(&mut self) {
        self.open = false;
        self.call = None;
        self.attempt_first = None;
    }
}

pub fn sub_agent_state(kind: &SubAgentKind) -> &'static str {
    match kind {
        SubAgentKind::Spawned => "spawned",
        SubAgentKind::Running => "running",
        SubAgentKind::Done { .. } => "done",
        SubAgentKind::Stopped { .. } => "stopped",
    }
}

pub fn sub_agent_message(kind: &SubAgentKind) -> Option<String> {
    match kind {
        SubAgentKind::Done { message } => Some(message.clone()),
        SubAgentKind::Stopped { message } => message.clone(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_and_their_whole_text_share_an_answer_number_and_the_next_answer_gets_the_next() {
        let mut t = Translator::default();
        let seen: Vec<PartyEvent> = [Event::TextDelta("Hel".into()), Event::TextDelta("lo".into()), Event::Text("Hello".into()), Event::TextDelta("B".into())].iter().filter_map(|e| t.event(e)).collect();
        assert_eq!(
            seen,
            [
                PartyEvent::TextDelta { answer: 1, text: "Hel".into() },
                PartyEvent::TextDelta { answer: 1, text: "lo".into() },
                PartyEvent::Text { answer: 1, text: "Hello".into() },
                PartyEvent::TextDelta { answer: 2, text: "B".into() },
            ]
        );
    }

    #[test]
    fn answers_keep_counting_across_translators_of_one_task() {
        let answers = Arc::new(AtomicU64::new(0));
        let mut first = Translator::counting(answers.clone());
        assert_eq!(first.event(&Event::Text("one".into())), Some(PartyEvent::Text { answer: 1, text: "one".into() }));
        let mut second = Translator::counting(answers);
        assert_eq!(second.event(&Event::TextDelta("two".into())), Some(PartyEvent::TextDelta { answer: 2, text: "two".into() }));
    }

    #[test]
    fn a_call_id_goes_into_the_next_tool_event_only() {
        let mut t = Translator::default();
        assert_eq!(t.event(&Event::Call("c1".into())), None);
        assert_eq!(t.event(&Event::Tool("Bash ls".into())), Some(PartyEvent::Tool { call: Some("c1".into()), text: "Bash ls".into() }));
        assert_eq!(t.event(&Event::ToolResult { ok: true, text: "a".into(), exit: Some(0) }), Some(PartyEvent::ToolResult { call: None, ok: true, text: "a".into(), exit: Some(0) }));
    }

    #[test]
    fn a_dropped_attempt_takes_its_failed_call_with_it() {
        let mut t = Translator::default();
        assert_eq!(t.event(&Event::Call("c1".into())), None);
        assert_eq!(t.attempt_first(), None);
        t.event(&Event::TextDelta("go".into()));
        assert_eq!(t.attempt_first(), Some(1));
        t.end_attempt();
        assert_eq!(t.attempt_first(), None);
        assert_eq!(t.event(&Event::Tool("Bash ls".into())), Some(PartyEvent::Tool { call: None, text: "Bash ls".into() }));
        assert_eq!(t.event(&Event::TextDelta("back".into())), Some(PartyEvent::TextDelta { answer: 2, text: "back".into() }));
    }

    #[test]
    fn an_attempt_remembers_its_first_answer_across_the_answers_it_writes() {
        let mut t = Translator::default();
        t.event(&Event::Text("one".into()));
        t.event(&Event::Tool("Bash ls".into()));
        t.event(&Event::TextDelta("two".into()));
        assert_eq!(t.attempt_first(), Some(1), "the attempt wrote answers 1 and 2");
    }

    #[test]
    fn an_answer_number_does_not_change_when_another_translator_counts_meanwhile() {
        let answers = Arc::new(AtomicU64::new(0));
        let (mut a, mut b) = (Translator::counting(answers.clone()), Translator::counting(answers));
        assert_eq!(a.event(&Event::TextDelta("a".into())), Some(PartyEvent::TextDelta { answer: 1, text: "a".into() }));
        assert_eq!(b.event(&Event::TextDelta("b".into())), Some(PartyEvent::TextDelta { answer: 2, text: "b".into() }));
        assert_eq!(a.event(&Event::Text("a!".into())), Some(PartyEvent::Text { answer: 1, text: "a!".into() }));
    }

    #[test]
    fn a_tool_event_goes_back_to_the_engines_events_led_by_its_call() {
        let tool = PartyEvent::Tool { call: Some("c1".into()), text: "Bash ls".into() };
        assert_eq!(tool.to_events(), [Event::Call("c1".into()), Event::Tool("Bash ls".into())]);
        assert!(PartyEvent::User { text: "hi".into() }.to_events().is_empty());
    }

    #[test]
    fn a_sub_agent_step_and_a_background_group_come_back_as_their_engine_events() {
        let step = PartyEvent::SubAgent {
            agent_id: "t7".into(),
            nickname: Some("scout".into()),
            model: Some("codex gpt-5".into()),
            prompt: Some("look".into()),
            state: "done".into(),
            message: Some("found it".into()),
        };
        assert_eq!(
            step.to_events(),
            [Event::SubAgent(SubAgentStep {
                agent_id: "t7".into(),
                nickname: Some("scout".into()),
                model: Some("codex gpt-5".into()),
                prompt: Some("look".into()),
                kind: SubAgentKind::Done { message: "found it".into() },
            })]
        );
        let group = PartyEvent::BackgroundGroup { pgid: 42, command: "npm run dev".into() };
        assert_eq!(group.to_events(), [Event::BackgroundGroup { pgid: 42, command: "npm run dev".into() }]);
    }
}
