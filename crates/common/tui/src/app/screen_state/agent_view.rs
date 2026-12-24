//! `/agents` on the full screen: the list of this conversation's workers and its keys. What it
//! lists and how it is drawn are in [`crate::views::agent_view`]; this only acts on a key.

use super::*;
use crate::views::agent_view::{At, Row, State};
use kael_orchestration::domain::worker_pilot::PilotMessage;

/// A second `s` this soon after the first stops the worker.
const STOP_AGAIN_WITHIN: Duration = Duration::from_secs(10);

impl App {
    /// The `/agents` list is on screen and has the keys: no worker is open over it, and nothing
    /// is typed in the box or its menu.
    pub fn agents_listed(&self) -> bool {
        self.fullscreen && self.agent_view.is_some() && self.worker_view.is_none()
    }

    /// The list has the keys: with something in the box, the box has them.
    pub fn agents_have_keys(&self) -> bool {
        self.agents_listed() && self.editor.is_empty() && self.menu.is_none()
    }

    /// `/agents`, or a name it took over, on the full screen: opens the list, or with a worker's
    /// name that worker. `None` for any other line, `/agents on` and `/agents off` included: those
    /// are the session's.
    pub fn agents_command(&mut self, line: &str) -> Option<Vec<Action>> {
        if !self.fullscreen {
            return None;
        }
        let now = crate::command::retired::renamed(line);
        let crate::command::Command::Agents(worker) = crate::command::parse(line) else { return None };
        match worker {
            Some(name) => self.open_named_worker(&name),
            None => {
                let watched = self.worker_view.take().map(|v| At::Worker(v.id));
                let mut state = State::open(&self.workers);
                state.at = watched.unwrap_or(state.at);
                self.agent_view = Some(state);
                self.team_focus = None;
                self.sheet = None;
            }
        }
        if now.is_some() && self.notice.is_none() {
            let old = line.split_whitespace().next().unwrap_or_default();
            self.notice = Some((format!("{old} is now /agents"), Instant::now()));
        }
        Some(Vec::new())
    }

    /// A key while the list has the keys; `None` lets it through (Ctrl and Alt keys, and Shift-Tab).
    pub(super) fn agent_view_key(&mut self, k: &KeyEvent) -> Option<Vec<Action>> {
        if !self.agents_have_keys() || ctrl(k) || alt(k) || k.code == KeyCode::BackTab {
            return None;
        }
        if self.agent_view.as_ref()?.finding {
            return Some(self.agents_find_key(k));
        }
        let page = self.pane_rows.max(4) / 2;
        let rows = self.agent_view.as_ref()?.listed(&self.workers);
        let on = self.orchestrate;
        let view = self.agent_view.as_mut()?;
        if !matches!(k.code, KeyCode::Char('s')) {
            view.stop_asked = None;
        }
        match k.code {
            KeyCode::Up | KeyCode::Char('k') => view.step(&rows, -1),
            KeyCode::Down | KeyCode::Char('j') => view.step(&rows, 1),
            KeyCode::Home => view.step(&rows, isize::MIN),
            KeyCode::End => view.step(&rows, isize::MAX),
            KeyCode::PageUp | KeyCode::PageDown => {
                if let Some(peek) = view.peek.as_mut() {
                    peek.scroll = if k.code == KeyCode::PageUp { peek.scroll + page } else { peek.scroll.saturating_sub(page) };
                }
            }
            KeyCode::Char('/') => view.finding = true,
            KeyCode::Enter | KeyCode::Char(' ') if view.at == At::Switch => {
                self.orchestrate = !on;
                return Some(vec![Action::Submit(if on { "/agents off" } else { "/agents on" }.into())]);
            }
            KeyCode::Enter | KeyCode::Right => {
                if let Some(id) = view.current(&rows).map(|r| r.id.clone()) {
                    self.open_worker(&id);
                }
            }
            KeyCode::Char(c @ ('y' | 'n' | 'Y' | 'N')) => return Some(self.agents_answer(c.eq_ignore_ascii_case(&'y'))),
            KeyCode::Char('s') => return Some(self.agents_stop(&rows)),
            KeyCode::Esc if !view.find.is_empty() => view.find.clear(),
            KeyCode::Esc | KeyCode::Left | KeyCode::Char('q') => self.close_agents(),
            _ => {}
        }
        Some(Vec::new())
    }

    /// Close the list. It said what ran on or finished while the conversation was away, so that no
    /// longer waits on the person.
    pub(super) fn close_agents(&mut self) {
        self.agent_view = None;
        for w in &mut self.workers {
            if w.away.take().is_some() {
                self.away_seen.insert(w.id.clone());
            }
        }
    }

    /// A key while `/` finds: text narrows the list at once, Enter keeps what was typed, Esc drops
    /// it, and the arrows go back to the list.
    fn agents_find_key(&mut self, k: &KeyEvent) -> Vec<Action> {
        let Some(view) = self.agent_view.as_mut() else { return Vec::new() };
        match k.code {
            KeyCode::Esc => {
                view.find.clear();
                view.finding = false;
            }
            KeyCode::Enter | KeyCode::Up | KeyCode::Down => view.finding = false,
            KeyCode::Backspace => {
                view.find.pop();
            }
            KeyCode::Char(c) => view.find.extend(c.to_lowercase()),
            _ => {}
        }
        let rows = view.listed(&self.workers);
        view.settle(&rows);
        Vec::new()
    }

    /// `y` allows and `n` refuses what the selected worker asks, as its details show it.
    fn agents_answer(&mut self, allow: bool) -> Vec<Action> {
        let peek = self.agent_view.as_mut().and_then(|v| {
            let At::Worker(id) = &v.at else { return None };
            v.peek.as_mut().filter(|p| p.id == *id)
        });
        let Some((worker, q)) = peek.and_then(|p| p.question.take().map(|q| (p.id.clone(), q))) else {
            self.notice = Some(("this worker isn't asking anything".into(), Instant::now()));
            return Vec::new();
        };
        self.agent_answered.insert(worker.clone(), q.number);
        let short = short_worker_id(&worker);
        self.notice = Some((format!("{short}: {}", if allow { "allowed, this once" } else { "refused" }), Instant::now()));
        vec![Action::Pilot { worker, message: PilotMessage::Answer { question: q.number, allow } }]
    }

    /// `s` stops the selected worker, once it was pressed twice: its work is thrown away.
    fn agents_stop(&mut self, rows: &[Row]) -> Vec<Action> {
        let Some(view) = self.agent_view.as_mut() else { return Vec::new() };
        let Some(row) = view.current(rows).filter(|r| r.running) else {
            self.notice = Some(("only a worker that runs can be stopped".into(), Instant::now()));
            return Vec::new();
        };
        let asked = view.stop_asked.take().is_some_and(|(id, at)| id == row.id && at.elapsed() < STOP_AGAIN_WITHIN);
        if !asked {
            view.stop_asked = Some((row.id.clone(), Instant::now()));
            self.notice = Some((format!("stopping {} throws its work away: press s again to stop it", row.name), Instant::now()));
            return Vec::new();
        }
        self.notice = Some((format!("stopping {}: its work will not be kept", row.name), Instant::now()));
        vec![Action::Pilot { worker: row.id.clone(), message: PilotMessage::Stop }]
    }

    /// A click on the list: the switch, or a worker's row, which opens it. `line` is the text of the
    /// list's row under the pointer.
    pub(super) fn agents_click(&mut self, line: &str) -> Vec<Action> {
        let line = line.trim_start().trim_start_matches(['▸', ' ']);
        if line.starts_with("Split ") && crate::views::agent_view::SWITCH.starts_with(line.chars().take(9).collect::<String>().as_str()) {
            if let Some(view) = self.agent_view.as_mut() {
                view.at = At::Switch;
            }
            return Vec::new();
        }
        let name = line.split_whitespace().nth(1).unwrap_or_default();
        let rows = self.agent_view.as_ref().map(|v| v.listed(&self.workers)).unwrap_or_default();
        if let Some(row) = rows.iter().find(|r| r.name == name) {
            self.open_worker(&row.id);
        }
        Vec::new()
    }
}
