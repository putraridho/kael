//! Agent View on the full screen: `/agentview` opens the list of every agent and saved
//! session; these are its rows and its keys. The grouping and the drawing are in
//! [`crate::views::agent_view`]; this only gathers the rows and acts on a key.

use super::*;
use crate::views::agent_view::{Filter, Kind, Layout, Row, State};
use kael_orchestration::domain::worker_pilot::PilotMessage;

impl App {
    /// The rows of Agent View: this conversation's workers, then the saved sessions.
    pub fn agent_rows(&self) -> Vec<Row> {
        let place = self.place.rsplit('/').next().unwrap_or_default().to_string();
        let mut rows: Vec<Row> = self
            .workers
            .iter()
            .map(|w| {
                let finished = !w.status().live();
                Row::from_worker(w, finished && !self.away_seen.contains(&w.id), false, &place)
            })
            .collect();
        rows.extend(self.agent_saved.iter().flatten().cloned());
        rows
    }

    /// How many agents wait on the person: the footer's `⚑ N need you`.
    pub fn agents_needing_you(&self) -> usize {
        self.workers.iter().filter(|w| w.asks.is_some()).count()
    }

    /// The latest step of the selected row, when `Space` asked to preview it.
    pub fn agent_preview_text(&self) -> Option<&str> {
        let view = self.agent_view.as_ref().filter(|v| v.preview)?;
        let (key, text) = self.agent_preview.as_ref()?;
        (view.selected.as_deref() == Some(key.as_str())).then_some(text.as_str())
    }

    /// `/agentview [filter]` on the full screen; `None` when it is not this command.
    pub(super) fn agent_view_command(&mut self, line: &str) -> Option<Vec<Action>> {
        let rest = line.strip_prefix("/agentview")?;
        if !self.fullscreen || !(rest.is_empty() || rest.starts_with(char::is_whitespace)) {
            return None;
        }
        let mut state = State { filter: Filter::parse(rest), ..State::default() };
        state.step(&self.agent_rows(), 0);
        self.worker_view = None;
        self.agent_view = Some(state);
        self.agent_saved = None;
        Some(Vec::new())
    }

    /// A key while Agent View is open: layouts on Alt+[ and Alt+], and, while the list has
    /// the keys, moving, folding, opening, previewing, answering and searching. `None` lets
    /// the key through to the chat and the box.
    pub(super) fn agent_view_key(&mut self, k: &KeyEvent) -> Option<Vec<Action>> {
        let layout = self.agent_view.as_ref()?.layout;
        let empty = self.editor.is_empty();
        match k.code {
            KeyCode::Char('[') if alt(k) => return Some(self.agent_layout(Layout::prev)),
            KeyCode::Char(']') if alt(k) => return Some(self.agent_layout(Layout::next)),
            _ => {}
        }
        if matches!(layout, Layout::SplitChat | Layout::Chat) {
            if k.code == KeyCode::Esc && self.worker_view.is_none() && self.menu.is_none() {
                self.agent_layout(|_| Layout::SplitList);
                return Some(Vec::new());
            }
            return None;
        }
        if self.agent_view.as_ref().is_some_and(|v| v.search.is_some()) {
            return Some(self.agent_search_key(k));
        }
        if !empty || ctrl(k) || alt(k) {
            return None;
        }
        let rows = self.agent_rows();
        let view = self.agent_view.as_mut()?;
        match k.code {
            KeyCode::Up | KeyCode::Char('k') => view.step(&rows, -1),
            KeyCode::Down | KeyCode::Char('j') => view.step(&rows, 1),
            KeyCode::Left | KeyCode::Right | KeyCode::Char('h' | 'l') => view.toggle_selected_group(&rows),
            KeyCode::Char('[') => return Some(self.agent_layout(Layout::prev)),
            KeyCode::Char(']') => return Some(self.agent_layout(Layout::next)),
            KeyCode::Char(' ') => view.preview = !view.preview,
            KeyCode::Char('/') => view.search = Some(String::new()),
            KeyCode::Char('?') => {
                self.notice = Some(("↑↓ move  ←→ fold  ⏎ open  space preview  1/2 allow/deny  / search (s:needs s:running s:unread s:pinned w:name)  [ ] layout  esc close".into(), Instant::now()));
            }
            KeyCode::Char(c @ ('1' | '2')) => return Some(self.agent_answer(&rows, c == '1')),
            KeyCode::Enter => return Some(self.agent_open(&rows)),
            KeyCode::Esc | KeyCode::Char('q') => {
                if view.filter.is_empty() || k.code != KeyCode::Esc {
                    self.agent_view = None;
                } else {
                    view.filter = Filter::default();
                }
            }
            _ => return None,
        }
        Some(Vec::new())
    }

    fn agent_layout(&mut self, step: fn(Layout) -> Layout) -> Vec<Action> {
        if let Some(v) = self.agent_view.as_mut() {
            v.layout = step(v.layout);
        }
        Vec::new()
    }

    /// A key in the search box (`/`): text narrows the list live, Enter keeps the filter,
    /// Esc drops what was typed.
    fn agent_search_key(&mut self, k: &KeyEvent) -> Vec<Action> {
        let rows = self.agent_rows();
        let Some(view) = self.agent_view.as_mut() else { return Vec::new() };
        let Some(text) = view.search.as_mut() else { return Vec::new() };
        match k.code {
            KeyCode::Esc => view.search = None,
            KeyCode::Enter => {
                view.filter = Filter::parse(text);
                view.search = None;
            }
            KeyCode::Backspace => {
                text.pop();
            }
            KeyCode::Char(c) if !ctrl(k) => text.push(c),
            _ => {}
        }
        if view.current(&rows).is_none() {
            view.selected = None;
            view.step(&rows, 0);
        }
        Vec::new()
    }

    /// `1` allows and `2` denies the question the selected worker waits on.
    fn agent_answer(&mut self, rows: &[Row], allow: bool) -> Vec<Action> {
        let Some(row) = self.agent_view.as_ref().and_then(|v| v.current(rows)) else { return Vec::new() };
        let worker = row.key.clone();
        match self.agent_questions.remove(&worker) {
            Some(q) => {
                let short = short_worker_id(&worker);
                self.agent_answered.insert(worker.clone(), q.number);
                self.notice = Some((format!("{short}: {}", if allow { "allowed once" } else { "denied" }), Instant::now()));
                vec![Action::Pilot { worker, message: PilotMessage::Answer { question: q.number, allow } }]
            }
            None => {
                self.notice = Some(("nothing waits on an answer in this row".into(), Instant::now()));
                Vec::new()
            }
        }
    }

    /// Enter: a worker opens in the chat's place beside the list; a saved session resumes.
    fn agent_open(&mut self, rows: &[Row]) -> Vec<Action> {
        let Some(row) = self.agent_view.as_ref().and_then(|v| v.current(rows)).cloned() else { return Vec::new() };
        match row.kind {
            Kind::Worker => {
                self.open_worker(&row.key);
                if let Some(v) = self.agent_view.as_mut() {
                    v.layout = Layout::SplitChat;
                }
                Vec::new()
            }
            Kind::Saved if self.working.is_some() => {
                self.notice = Some(("a turn is running: resume once it ends".into(), Instant::now()));
                Vec::new()
            }
            Kind::Saved => {
                self.agent_view = None;
                vec![Action::Submit(format!("/resume {}", row.title))]
            }
        }
    }
}
