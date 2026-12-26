//! `kael party`: a line-based terminal onto the daemon's party task. It runs nothing itself,
//! so closing it stops nothing.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kael_orchestration::interface::mcp::daemon::PartyHello;
use kael_orchestration::interface::mcp::proxy::connect_party;
use kael_turn::domain::party_event::{Numbered, PartyCommand, PartyEvent, PartyLine};
use kael_turn::infrastructure::party_wire::{parse_line, write_command};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

use crate::render::Style;

const RECONNECT_TRIES: u32 = 5;

pub struct Drawer {
    style: Style,
    /// Survives other output, so the answer's whole text is not drawn twice.
    answer: Option<(u64, String)>,
    mid_line: bool,
    /// A turn's end often repeats the note just shown; it is said once.
    last_note: Option<String>,
    /// A reconnect asks for events after this.
    pub last: u64,
}

impl Drawer {
    pub fn new(style: Style) -> Self {
        Self { style, answer: None, mid_line: false, last_note: None, last: 0 }
    }

    fn close(&mut self) -> &'static str {
        if std::mem::take(&mut self.mid_line) {
            "\n"
        } else {
            ""
        }
    }

    fn answer_text(&mut self, text: &str) -> String {
        if !text.is_empty() {
            self.mid_line = !text.ends_with('\n');
        }
        text.to_string()
    }

    pub fn draw(&mut self, line: &PartyLine) -> String {
        match line {
            PartyLine::Joined { task, dir, mode, terminals, .. } => {
                let others = match terminals.saturating_sub(1) {
                    0 => String::new(),
                    1 => ", 1 other terminal on it".into(),
                    n => format!(", {n} other terminals on it"),
                };
                let close = self.close();
                format!("{close}{}\n", self.style.dim(&format!("Kael Party · task {task} in {dir} · {mode} mode{others}. Type a message; /stop stops the turn, /quit leaves.")))
            }
            PartyLine::Event(Numbered { n, .. }) if *n <= self.last => String::new(),
            PartyLine::Event(Numbered { n, event, .. }) => {
                self.last = *n;
                self.event(event)
            }
            PartyLine::Ack { .. } => String::new(),
            PartyLine::Refused { why, .. } => {
                let close = self.close();
                format!("{close}{}\n", self.style.dim(&format!("  (not done: {why})")))
            }
        }
    }

    fn event(&mut self, event: &PartyEvent) -> String {
        let style = self.style;
        let dim = |s: &str| style.dim(s);
        match event {
            PartyEvent::TextDelta { answer, text } => {
                if let Some((_, drawn)) = self.answer.as_mut().filter(|(open, _)| open == answer) {
                    drawn.push_str(text);
                    return self.answer_text(text);
                }
                let close = self.close();
                self.answer = Some((*answer, text.clone()));
                format!("{close}{}", self.answer_text(text))
            }
            PartyEvent::Text { answer, text } => {
                let drawn = self.answer.take().filter(|(open, _)| open == answer).map(|(_, drawn)| drawn);
                match drawn {
                    Some(drawn) if text.trim_end() == drawn.trim_end() => self.close().to_string(),
                    Some(drawn) if text.starts_with(&drawn) => {
                        let rest = &text[drawn.len()..];
                        let mut shown = self.answer_text(rest);
                        shown.push_str(self.close());
                        shown
                    }
                    Some(_) => {
                        let close = self.close();
                        let ends = if text.ends_with('\n') { "" } else { "\n" };
                        format!("{}{text}{ends}", if close.is_empty() { "\n" } else { close })
                    }
                    None => {
                        let close = self.close();
                        let ends = if text.ends_with('\n') { "" } else { "\n" };
                        format!("{close}{text}{ends}")
                    }
                }
            }
            other => {
                let shown = match other {
                    PartyEvent::User { text } => format!("{} {text}", style.bold("›")),
                    PartyEvent::TurnStarted { .. } | PartyEvent::Terminals { .. } | PartyEvent::Todos { .. } => return String::new(),
                    PartyEvent::Route { text, .. } => dim(&format!("  {text}")),
                    PartyEvent::Thinking { text } => dim(&format!("  thinking: {}", text.lines().next().unwrap_or_default())),
                    PartyEvent::Tool { text, .. } => dim(&format!("  · {text}")),
                    PartyEvent::Edit { path, removed, added, .. } => dim(&format!("  · edit {path} (-{} +{})", removed.len(), added.len())),
                    PartyEvent::ToolResult { ok: false, text, .. } => dim(&format!("  ✗ {}", text.lines().next().unwrap_or_default())),
                    PartyEvent::ToolResult { .. } => return String::new(),
                    PartyEvent::Hint { text } | PartyEvent::Note { text } => dim(&format!("  {text}")),
                    PartyEvent::Failover { text, answer: Some(_), .. } => dim(&format!("  {text} (the text above was taken back)")),
                    PartyEvent::Failover { text, .. } => dim(&format!("  {text}")),
                    PartyEvent::Moved { text, .. } => dim(&format!("  → {text}")),
                    PartyEvent::SubAgent { agent_id, nickname, state, .. } => dim(&format!("  · agent {} {state}", nickname.as_deref().unwrap_or(agent_id))),
                    PartyEvent::BackgroundGroup { command, .. } => dim(&format!("  · left running: {command}")),
                    PartyEvent::Steered { text } => dim(&format!("  (added to the turn: {text})")),
                    PartyEvent::TurnEnded { status, .. } if status == "answered" => return self.close().to_string(),
                    PartyEvent::TurnEnded { status, text, .. } => {
                        let (status, why) = (status.replace('_', " "), text.lines().next().unwrap_or_default());
                        match self.last_note.take() {
                            Some(note) if note == why => dim(&format!("  turn {status}")),
                            _ => dim(&format!("  turn {status}: {why}")),
                        }
                    }
                    PartyEvent::TextDelta { .. } | PartyEvent::Text { .. } => unreachable!("drawn above"),
                };
                if let PartyEvent::Hint { text } | PartyEvent::Note { text } = other {
                    self.last_note = Some(text.lines().next().unwrap_or_default().to_string());
                }
                let close = self.close();
                format!("{close}{shown}\n")
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Typed {
    Send(String),
    Stop,
    Quit,
    Nothing,
}

pub fn typed(line: &str) -> Typed {
    match line.trim() {
        "" => Typed::Nothing,
        "/stop" => Typed::Stop,
        "/quit" | "/exit" => Typed::Quit,
        text => Typed::Send(text.to_string()),
    }
}

fn delegate_bin() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok();
    kael_orchestration::domain::orchestration_gate::Setup::detect(Some(PathBuf::new()), kael_shared::infrastructure::env_file::lookup("JEV_DELEGATE_BIN"), exe.as_deref(), &|p| p.is_file())?.bin
}

/// A plain thread, not Tokio's stdin: the runtime waits on that read at exit, so `/quit`
/// would hang until one more line was typed.
fn typed_lines() -> tokio::sync::mpsc::UnboundedReceiver<String> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    rx
}

pub async fn party_command(dir: &Path, mode: &str, style: Style) -> i32 {
    let Some(state) = kael_shared::infrastructure::jsonl_log::state_dir() else {
        eprintln!("kael party: no state folder (HOME is not set)");
        return 1;
    };
    let Some(bin) = delegate_bin() else {
        eprintln!("kael party: the delegate_mcp program was not found beside kael (set JEV_DELEGATE_BIN to its path)");
        return 1;
    };
    let dir = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut typed_rx = typed_lines();
    let mut drawer = Drawer::new(style);
    let mut next_id = 0u64;
    let mut task: Option<String> = None;
    let mut tries = 0;
    loop {
        let hello = PartyHello { after: drawer.last, mode: mode.to_string() };
        let Some((read, mut write)) = connect_party(&state, &dir, task.clone(), hello, &bin).await else {
            tries += 1;
            if tries > RECONNECT_TRIES {
                eprintln!("kael party: the daemon cannot be reached");
                return 1;
            }
            tokio::time::sleep(Duration::from_millis(300 * u64::from(tries))).await;
            continue;
        };
        tries = 0;
        let mut lines = read.lines();
        let mut out = std::io::stdout();
        let lost = loop {
            tokio::select! {
                line = lines.next_line() => match line {
                    Ok(Some(text)) => {
                        let Some(line) = parse_line(&text) else { continue };
                        if let PartyLine::Joined { task: key, .. } = &line {
                            task = Some(key.clone());
                        }
                        let shown = drawer.draw(&line);
                        let _ = out.write_all(shown.as_bytes());
                        let _ = out.flush();
                    }
                    _ => break true,
                },
                typed_line = typed_rx.recv() => {
                    let command = match typed_line.as_deref().map(typed) {
                        None | Some(Typed::Quit) => break false,
                        Some(Typed::Nothing) => continue,
                        Some(Typed::Send(text)) => PartyCommand::Send { id: format!("c{next_id}"), text },
                        Some(Typed::Stop) => PartyCommand::Stop { id: format!("c{next_id}") },
                    };
                    next_id += 1;
                    if write.write_all(format!("{}\n", write_command(&command)).as_bytes()).await.is_err() {
                        break true;
                    }
                }
            }
        };
        if !lost {
            return 0;
        }
        let _ = writeln!(out, "\n{}", style.dim("  (the connection to the daemon was lost; joining again)"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(n: u64, event: PartyEvent) -> PartyLine {
        PartyLine::Event(Numbered { task: "t".into(), n, at_ms: 0, event })
    }

    fn drawn(lines: &[PartyLine]) -> String {
        let mut drawer = Drawer::new(Style::off());
        lines.iter().map(|l| drawer.draw(l)).collect()
    }

    #[test]
    fn pieces_are_drawn_as_they_come_and_the_whole_text_only_ends_the_line() {
        let shown = drawn(&[
            event(1, PartyEvent::User { text: "hi".into() }),
            event(2, PartyEvent::TextDelta { answer: 1, text: "Hel".into() }),
            event(3, PartyEvent::TextDelta { answer: 1, text: "lo".into() }),
            event(4, PartyEvent::Text { answer: 1, text: "Hello".into() }),
            event(5, PartyEvent::Tool { call: None, text: "Bash ls".into() }),
        ]);
        assert_eq!(shown, "› hi\nHello\n  · Bash ls\n");
    }

    #[test]
    fn a_tool_call_in_the_middle_of_an_answer_starts_on_its_own_line() {
        let shown = drawn(&[event(1, PartyEvent::TextDelta { answer: 1, text: "Let me look".into() }), event(2, PartyEvent::Tool { call: None, text: "Read a.rs".into() }), event(3, PartyEvent::TextDelta { answer: 2, text: "Done".into() })]);
        assert_eq!(shown, "Let me look\n  · Read a.rs\nDone");
    }

    #[test]
    fn an_event_that_shows_nothing_does_not_make_the_whole_text_drawn_again() {
        let shown = drawn(&[
            event(1, PartyEvent::TextDelta { answer: 1, text: "1. one\n".into() }),
            event(2, PartyEvent::Terminals { count: 1 }),
            event(3, PartyEvent::TextDelta { answer: 1, text: "2. two".into() }),
            event(4, PartyEvent::Text { answer: 1, text: "1. one\n2. two".into() }),
        ]);
        assert_eq!(shown, "1. one\n2. two\n", "found live: a terminal leaving mid-answer made the list appear twice");
    }

    #[test]
    fn a_tool_call_between_the_pieces_and_the_whole_text_does_not_draw_it_again() {
        let shown = drawn(&[
            event(1, PartyEvent::TextDelta { answer: 1, text: "Looking".into() }),
            event(2, PartyEvent::Tool { call: None, text: "Read a.rs".into() }),
            event(3, PartyEvent::Text { answer: 1, text: "Looking".into() }),
        ]);
        assert_eq!(shown, "Looking\n  · Read a.rs\n");
    }

    #[test]
    fn a_whole_text_that_differs_from_its_pieces_is_drawn_whole_on_its_own_line() {
        let shown = drawn(&[event(1, PartyEvent::TextDelta { answer: 1, text: "draft".into() }), event(2, PartyEvent::Text { answer: 1, text: "final".into() })]);
        assert_eq!(shown, "draft\nfinal\n");
    }

    #[test]
    fn an_answer_that_was_not_streamed_is_drawn_whole() {
        assert_eq!(drawn(&[event(1, PartyEvent::Text { answer: 1, text: "All at once".into() })]), "All at once\n");
    }

    #[test]
    fn an_event_already_drawn_is_not_drawn_again_after_a_reconnect() {
        let mut drawer = Drawer::new(Style::off());
        let first = event(1, PartyEvent::User { text: "hi".into() });
        assert_eq!(drawer.draw(&first), "› hi\n");
        assert_eq!(drawer.draw(&first), "", "the daemon sent it again: it is shown once");
        assert_eq!(drawer.last, 1);
    }

    #[test]
    fn a_failed_turn_and_a_refusal_are_said_in_plain_words() {
        let shown = drawn(&[
            event(1, PartyEvent::TurnEnded { turn: 1, status: "no_route".into(), text: "No model can take this turn".into() }),
            PartyLine::Refused { id: "c1".into(), why: "nothing is running".into() },
        ]);
        assert_eq!(shown, "  turn no route: No model can take this turn\n  (not done: nothing is running)\n");
    }

    #[test]
    fn a_stopped_turn_says_why_once() {
        let why = "[cancelled] stopped by the user; the turn was not retried";
        let shown = drawn(&[
            event(1, PartyEvent::TextDelta { answer: 1, text: "1. one".into() }),
            event(2, PartyEvent::Note { text: why.into() }),
            event(3, PartyEvent::TurnEnded { turn: 1, status: "cancelled".into(), text: why.into() }),
        ]);
        assert_eq!(shown, format!("1. one\n  {why}\n  turn cancelled\n"), "found live: the reason was printed twice");
    }

    #[test]
    fn the_first_line_says_where_it_joined_and_how_to_use_it() {
        let shown = drawn(&[PartyLine::Joined { task: "party-1".into(), dir: "/repo".into(), mode: "auto".into(), first: 0, last: 0, terminals: 2 }]);
        assert!(shown.contains("task party-1 in /repo · auto mode, 1 other terminal on it") && shown.contains("/stop"), "{shown}");
    }

    #[test]
    fn typed_lines() {
        assert_eq!(typed("  add dark mode "), Typed::Send("add dark mode".into()));
        assert_eq!(typed("/stop"), Typed::Stop);
        assert_eq!(typed("/quit"), Typed::Quit);
        assert_eq!(typed("   "), Typed::Nothing);
    }
}
