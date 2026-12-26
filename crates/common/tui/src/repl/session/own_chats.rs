//! The chats that were started in the providers' own apps (Claude Code, Codex, Antigravity, Grok),
//! in `/resume` beside Kael's own. Opening one only shows it: the files stay the app's, nothing is
//! saved, and the first message from here goes on in a copy.

use std::path::Path;

use kael_session::domain::own_chat::OwnChat;
use kael_session::domain::saved_session::{ResumeError, SessionEntry, SessionInfo};
use kael_session::infrastructure::session_file;
use kael_session::infrastructure::session_import::{self, Found, Homes, Source, MAX_FOUND};
use kael_shared::infrastructure::env_file;

use crate::render::look::Look;
use crate::render::{truncate_to_width, wrap_to_width};
use crate::repl::session::Repl;
use crate::tty::terminal_guard as terminal;
use crate::views::status_facts::startup::human_ago;

/// What `/resume` offers: Kael's saved sessions and the apps' own chats, as one list, and the
/// latter again as they were found.
pub(in crate::repl) struct Offered {
    pub all: Vec<SessionEntry>,
    own: Vec<Found>,
}

impl Offered {
    /// Whether an app has more chats than are listed.
    pub fn is_cut(&self) -> bool {
        Source::ALL.iter().any(|app| self.own.iter().filter(|chat| chat.source == *app).count() >= MAX_FOUND)
    }

    /// The chat of an app's own that is kept at `path`, when it is one.
    pub fn own(&self, path: &Path) -> Option<&Found> {
        self.own.iter().find(|chat| chat.path == path)
    }
}

fn entry_of(chat: &Found) -> SessionEntry {
    let provider = chat.source.provider();
    SessionEntry { path: chat.path.clone(), info: SessionInfo { turns: 0, last_used_ms: chat.modified_ms, providers: vec![provider], current: None }, app: Some(provider), title: chat.title.clone() }
}

/// Where the apps keep their files. Of what `~/.kael.env` has, only Grok's folder reaches its CLI.
fn homes(home: &Path) -> Homes {
    Homes::of(home, &|name| if name == "GROK_HOME" { env_file::lookup(name) } else { std::env::var(name).ok() })
}

impl Repl {
    /// The chats of this folder that were started in `apps`, newest first.
    pub(in crate::repl) fn own_chats(&self, apps: &[Source]) -> Vec<Found> {
        let Some(home) = self.home.as_deref() else { return Vec::new() };
        let kaels = self.engine.state_dir().map(|state| session_file::cli_threads(state, self.engine.dir())).unwrap_or_default();
        session_import::discover(&homes(Path::new(home)), self.engine.dir(), apps, &kaels)
    }

    /// Every chat `/resume` can open: the pinned sessions, then all the others, newest first. The
    /// chat that is being read is left out, as the open session is.
    pub(in crate::repl) fn offered(&self) -> Result<Offered, ResumeError> {
        let mut own = self.own_chats(&Source::ALL);
        let reading = Source::ALL.into_iter().filter(|_| self.engine.sessions.is_only_read()).find_map(|s| self.engine.sessions.own_chat_of(s.provider()).cloned());
        own.retain(|chat| reading.as_ref().is_none_or(|open| (open.provider, &open.thread) != (chat.source.provider(), &chat.id)));
        let mut all = match self.engine.resumable() {
            Ok(saved) => saved,
            Err(ResumeError::Disabled) if !own.is_empty() => Vec::new(),
            Err(e) => return Err(e),
        };
        let marks = self.engine.state_dir().map(session_file::marks).unwrap_or_default();
        all.extend(own.iter().map(entry_of));
        all.sort_by_key(|e| (e.app.is_some() || !marks.is_pinned(&e.path), std::cmp::Reverse(e.info.last_used_ms)));
        Ok(Offered { all, own })
    }

    /// Show a chat of an app's own and get ready to go on with it in a copy.
    pub(in crate::repl) fn read_own_chat(&mut self, chat: &Found) {
        if self.hands_over(&format!("/resume {}", chat.path.display())) {
            return;
        }
        let (style, app) = (self.out_style(), chat.source.label());
        let turns = match session_import::load(chat.source, &chat.path, self.engine.dir()) {
            Ok(turns) => turns,
            Err(e) => return self.console.out(&crate::render::problem_block(&format!("That {app} chat can't be read"), &[e], &["You are still in the same chat".to_string()], style)),
        };
        let own = OwnChat { provider: chat.source.provider(), thread: chat.id.clone(), path: chat.path.clone(), turns: turns.len() };
        let info = self.engine.read_own_chat(own, turns, chat.named.then_some(chat.title.as_str()), chat.modified_ms);
        self.last_summary = None;
        self.log = kael_session::domain::session_log::SessionLog::resumed(self.engine.sessions.records());
        self.carry.clear();
        self.leave_chat_mode();
        self.console.out(&crate::views::resumed_history::history_block(self.engine.sessions.records(), style, terminal::width()));
        self.console.out("");
        self.console.out(&reading_lines(app, &info, self.now(), self.console.width(), &Look::new(style)));
    }
}

/// What is said under a chat that was just opened: whose it is, and what the next message does.
fn reading_lines(app: &str, info: &SessionInfo, now_ms: u64, width: usize, lk: &Look) -> String {
    let turns = crate::render::text::plural(info.turns, "turn", "turns");
    let head = format!("{} {} {}", lk.ink("✓"), lk.secondary(&format!("reading a chat from {app}")), lk.faint(&format!("{turns}, {}", human_ago(now_ms.saturating_sub(info.last_used_ms)))));
    let next = format!("Nothing is copied yet. When you send a message, it goes on here in a copy, or as text when another AI takes it. The chat in {app} stays as it is.");
    let mut lines = vec![truncate_to_width(&head, width)];
    lines.extend(wrap_to_width(&next, width.saturating_sub(2).max(1)).iter().map(|l| format!("  {}", lk.faint(l))));
    lines.join("\n")
}

#[cfg(test)]
#[path = "own_chats_tests.rs"]
pub(crate) mod tests;
