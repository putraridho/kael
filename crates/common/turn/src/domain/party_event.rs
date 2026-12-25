//! What a party terminal and the daemon say to each other about one task (NEXT.md, section 6).
//! Pure: `infrastructure::party_wire` turns these into JSON lines and back.

use kael_backend::{Event, Todo};

/// The version every line carries.
pub const VERSION: u64 = 1;

/// One thing that happened in a task.
#[derive(Debug, Clone, PartialEq)]
pub enum PartyEvent {
    /// A terminal's message was accepted.
    User { text: String },
    /// A turn begins; turns of a task count from 1.
    TurnStarted { turn: u64 },
    Route { text: String },
    /// One piece of answer number `answer`, as it is written.
    TextDelta { answer: u64, text: String },
    /// The whole of answer number `answer`: it replaces the pieces drawn for it.
    Text { answer: u64, text: String },
    Thinking { text: String },
    Tool { call: Option<String>, text: String },
    Edit { call: Option<String>, path: String, removed: Vec<String>, added: Vec<String> },
    ToolResult { call: Option<String>, ok: bool, text: String, exit: Option<i32> },
    Hint { text: String },
    Note { text: String },
    Failover { text: String, will_retry: bool },
    Todos { items: Vec<Todo> },
    Steered { text: String },
    /// The turn is over: `status` is `answered`, `no_route`, `failed` or `cancelled`.
    TurnEnded { turn: u64, status: String, text: String },
    /// A terminal joined or left: how many are on the task now.
    Terminals { count: usize },
}

impl PartyEvent {
    /// The events a terminal's own drawing code is given for this one; none for the kinds
    /// that have no [`Event`] (the terminal draws those itself).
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
            _ => Vec::new(),
        }
    }
}

/// An event of `task` with its number, counted from 1 per task.
#[derive(Debug, Clone, PartialEq)]
pub struct Numbered {
    pub task: String,
    pub n: u64,
    /// When it happened, ms since 1970.
    pub at_ms: u64,
    pub event: PartyEvent,
}

/// A line the daemon sends a terminal.
#[derive(Debug, Clone, PartialEq)]
pub enum PartyLine {
    /// The first line: the task joined, and the numbers of the events the daemon keeps.
    Joined { task: String, dir: String, mode: String, first: u64, last: u64, terminals: usize },
    Event(Numbered),
    /// The command `id` was done; `n` is the last event number at that moment.
    Ack { id: String, n: u64 },
    Refused { id: String, why: String },
}

/// A line a terminal sends the daemon. `id` is the terminal's own; the answer carries it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PartyCommand {
    Send { id: String, text: String },
    Stop { id: String },
}

/// Turns the engine's events into a task's, remembering which call and which answer the
/// next one is of.
#[derive(Debug, Default)]
pub struct Translator {
    call: Option<String>,
    answers: u64,
    open: bool,
}

impl Translator {
    /// The number of the answer being written, opening the next one when none is.
    fn answer(&mut self) -> u64 {
        if !self.open {
            self.answers += 1;
            self.open = true;
        }
        self.answers
    }

    /// What a terminal is told for `event`; `None` for an event that is not shown.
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
            _ => return None,
        })
    }

    /// An attempt's text was dropped (a failover): the next piece starts a new answer.
    pub fn close_answer(&mut self) {
        self.open = false;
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
    fn a_call_id_goes_into_the_next_tool_event_only() {
        let mut t = Translator::default();
        assert_eq!(t.event(&Event::Call("c1".into())), None);
        assert_eq!(t.event(&Event::Tool("Bash ls".into())), Some(PartyEvent::Tool { call: Some("c1".into()), text: "Bash ls".into() }));
        assert_eq!(t.event(&Event::ToolResult { ok: true, text: "a".into(), exit: Some(0) }), Some(PartyEvent::ToolResult { call: None, ok: true, text: "a".into(), exit: Some(0) }));
    }

    #[test]
    fn a_tool_event_goes_back_to_the_engines_events_led_by_its_call() {
        let tool = PartyEvent::Tool { call: Some("c1".into()), text: "Bash ls".into() };
        assert_eq!(tool.to_events(), [Event::Call("c1".into()), Event::Tool("Bash ls".into())]);
        assert!(PartyEvent::User { text: "hi".into() }.to_events().is_empty());
    }
}
