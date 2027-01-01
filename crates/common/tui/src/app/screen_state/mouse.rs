//! The mouse on the full screen: the wheel scrolls, a drag selects and copies, a double-click
//! takes a word, a click opens a link or a worker. Works on the rows drawn last
//! ([`App::screen_rows`]), so what is selected is exactly what is on screen.

use kael_shared::domain::kbd::cap;
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

use super::*;
use crate::views::screen_selection::{self as sel, Selection};
use kael_orchestration::domain::worker_pilot::{PilotMessage, MAX_MESSAGE_BYTES};

/// Rows one wheel notch scrolls.
pub const WHEEL_LINES: isize = 4;
/// A second `/stop` this soon after the first stops the worker.
const STOP_AGAIN_WITHIN: Duration = Duration::from_secs(10);
/// Two presses on one cell this close together are a double-click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

impl App {
    /// New frame geometry invalidates a drag anchored to the old pane boundaries.
    pub fn set_screen_panes(&mut self, panes: &[sel::Pane]) {
        if self.screen_panes != panes {
            self.selection = None;
            self.dragging = false;
        }
        self.screen_panes.clear();
        self.screen_panes.extend_from_slice(panes);
    }

    /// One mouse event at `now`.
    pub fn on_mouse(&mut self, m: MouseEvent, now: Instant) -> Vec<Action> {
        let cell = (usize::from(m.row), usize::from(m.column));
        match m.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let by = if m.kind == MouseEventKind::ScrollUp { WHEEL_LINES } else { -WHEEL_LINES };
                self.selection = None;
                if let Some((view, _)) = self.view.as_mut() {
                    let code = if by > 0 { KeyCode::Up } else { KeyCode::Down };
                    for _ in 0..WHEEL_LINES / 2 {
                        view.0.key(&KeyEvent::new(code, KeyModifiers::NONE));
                    }
                } else if let Some(sheet) = self.sheet.as_mut() {
                    sheet.scroll_by(-by);
                } else if self.agents_have_keys() {
                    if self.screen_panes.len() > 1 && sel::pane_at(&self.screen_panes, cell).as_ref() == self.screen_panes.get(1) {
                        self.agents_scroll(by);
                    } else {
                        let code = if by > 0 { KeyCode::Up } else { KeyCode::Down };
                        self.agent_view_key(&KeyEvent::new(code, KeyModifiers::NONE), now);
                    }
                } else if self.scroll_question(-by) {
                } else if let Some(view) = self.worker_view.as_mut() {
                    view.scroll = if by > 0 { view.scroll.saturating_add(by as usize) } else { view.scroll.saturating_sub(by.unsigned_abs()) };
                } else {
                    self.scroll_chat(by);
                }
                Vec::new()
            }
            MouseEventKind::Down(MouseButton::Left) => {
                let double = self.last_press.is_some_and(|(at, c)| c == cell && now.duration_since(at) <= DOUBLE_CLICK);
                self.last_press = Some((now, cell));
                if double {
                    self.dragging = false;
                    return self.select_word(cell);
                }
                self.selection = Some(Selection::within(sel::pane_at(&self.screen_panes, cell), cell));
                self.dragging = true;
                Vec::new()
            }
            MouseEventKind::Drag(MouseButton::Left) if self.dragging => {
                if let Some(s) = self.selection.as_mut() {
                    s.drag_to(cell);
                }
                Vec::new()
            }
            MouseEventKind::Up(MouseButton::Left) if self.dragging => {
                self.dragging = false;
                let Some(s) = self.selection else { return Vec::new() };
                if s.is_click() {
                    self.selection = None;
                    return self.click(cell);
                }
                self.copy(&s)
            }
            _ => Vec::new(),
        }
    }

    /// A double-click: select the word under it and copy it.
    fn select_word(&mut self, (r, c): (usize, usize)) -> Vec<Action> {
        let Some(row) = self.screen_rows.get(r) else { return Vec::new() };
        let Some((from, to)) = sel::word_at(row, c) else { return Vec::new() };
        let s = Selection { anchor: (r, from), head: (r, to.saturating_sub(1)), pane: sel::pane_at(&self.screen_panes, (r, c)) };
        self.selection = Some(s);
        self.copy(&s)
    }

    /// A click: a worker's id opens its view, a link opens in the browser.
    fn click(&mut self, (r, c): (usize, usize)) -> Vec<Action> {
        let Some(row) = self.screen_rows.get(r) else { return Vec::new() };
        if self.agents_have_keys() {
            let list = self.screen_panes.first().copied();
            if list.is_some_and(|p| (p.top..p.bottom).contains(&r) && c < p.right) {
                let line = sel::text_between(row, 0, list.map_or(usize::MAX, |p| p.right));
                return self.agents_click(&line);
            }
        }
        let word = sel::word_text(row, c);
        let named = word.and_then(|w| self.worker_named(&w)).or_else(|| self.worker_row_at((r, c)));
        if let Some(id) = named {
            self.open_worker(&id);
            return Vec::new();
        }
        if self.fullscreen
            && self.worker_view.is_none()
            && !self.agents_listed()
            && self.sheet.is_none()
            && self.stop_menu.is_none()
            && self.view.is_none()
            && self.picker.is_none()
        {
            let chat_pane = self.screen_panes.first().copied();
            let in_chat = chat_pane.is_none_or(|p| (p.top..p.bottom).contains(&r) && c < p.right);
            let chat_top = chat_pane.map_or(0, |p| p.top);
            let following = self.transcript.scrolled() == 0;
            let has_preview = following && self.live_answer.as_deref().is_some_and(|t| !t.trim().is_empty());
            let run_h = if following && !has_preview { self.run_rows.len().min(self.pane_rows) } else { 0 };
            let transcript_h = self.pane_rows.saturating_sub(run_h);
            if in_chat && !has_preview && r >= chat_top {
                let rel = r - chat_top;
                if rel < transcript_h && self.transcript.toggle_fold_at_row(rel, transcript_h) {
                    return Vec::new();
                }
            }
        }
        sel::url_at(row, c).map(|url| vec![Action::Open(url)]).unwrap_or_default()
    }

    fn copy(&mut self, s: &Selection) -> Vec<Action> {
        let text = sel::selected_text(&self.screen_rows, s);
        if text.is_empty() {
            return Vec::new();
        }
        vec![Action::Copy(text)]
    }

    /// A key while a worker is watched: Esc goes back to the chat, ← and → (on an empty box)
    /// go to the worker before or after it (← from the first goes back to the chat), the other
    /// arrows and pages scroll its steps. `None` lets the key through to the box.
    pub(super) fn worker_view_key(&mut self, k: &KeyEvent, now: Instant) -> Option<Vec<Action>> {
        let page = self.pane_rows.max(2) - 1;
        let at = self.worker_view.as_ref().map(|v| self.workers.iter().position(|w| w.id == v.id))?;
        if self.answers_twice(k, now) {
            return Some(Vec::new());
        }
        let switch = self.editor.is_empty() && k.modifiers.is_empty();
        match (k.code, at) {
            (KeyCode::Left, Some(i)) if switch => match i.checked_sub(1) {
                Some(before) => {
                    let id = self.workers[before].id.clone();
                    self.open_worker(&id);
                }
                None => self.leave_worker_view(),
            },
            (KeyCode::Right, Some(i)) if switch && i + 1 < self.workers.len() => {
                let id = self.workers[i + 1].id.clone();
                self.open_worker(&id);
            }
            _ => {
                let asks = self.worker_view.as_ref().filter(|v| v.question.is_some()).map(|v| v.id.clone());
                if let (Some(worker), KeyCode::Char(c @ ('y' | 'n' | 'Y' | 'N'))) = (asks, k.code) {
                    if self.editor.is_empty() && (k.modifiers - KeyModifiers::SHIFT).is_empty() {
                        let Some(q) = self.answerable(&worker, now) else { return Some(Vec::new()) };
                        let allow = c.eq_ignore_ascii_case(&'y');
                        if allow && self.question_room.cut && !self.asking_worker.as_ref().is_some_and(|a| a.read) {
                            self.notice = Some(("read all of it first: ↓ or page down to its end".into(), now));
                            return Some(Vec::new());
                        }
                        let message = PilotMessage::Answer { question: q.number, allow };
                        self.worker_view.as_mut()?.question = None;
                        (self.asking_worker, self.worker_answered) = (None, Some(now));
                        self.agent_answered.insert(worker.clone(), q);
                        return Some(vec![Action::Pilot { worker, message }]);
                    }
                }
                let shown = self.question_room.page.max(1) as isize;
                let by = match k.code {
                    KeyCode::Up => -1,
                    KeyCode::Down => 1,
                    KeyCode::PageUp => -shown,
                    KeyCode::PageDown => shown,
                    _ => 0,
                };
                if by != 0 && self.scroll_question(by) {
                    return Some(Vec::new());
                }
                let view = self.worker_view.as_mut()?;
                match k.code {
                    KeyCode::Esc => self.leave_worker_view(),
                    KeyCode::Up => view.scroll += 1,
                    KeyCode::Down => view.scroll = view.scroll.saturating_sub(1),
                    KeyCode::PageUp => view.scroll += page,
                    KeyCode::PageDown => view.scroll = view.scroll.saturating_sub(page),
                    KeyCode::End => view.scroll = 0,
                    _ => return None,
                }
            }
        }
        Some(Vec::new())
    }

    /// Ctrl-T: watch the first worker that waits on the person ([`App::needs_you`]), else the
    /// newest running one, else the newest.
    pub(super) fn watch_next_worker(&mut self) {
        let first = self.needs_you().first().map(|n| n.worker()).or_else(|| self.workers.iter().rev().find(|x| x.running)).or_else(|| self.workers.last()).map(|x| x.id.clone());
        match first {
            Some(id) => self.open_worker(&id),
            None => self.notice = Some(("no worker to watch: this conversation has none open".to_string(), Instant::now())),
        }
    }

    /// Ctrl-. : jump to the next item waiting on the person — first an obscured approval,
    /// question, form or confirm card, then workers in [`App::needs_you`], then `/skipped`.
    pub(super) fn jump_needs_you(&mut self) -> Vec<Action> {
        let has_card = self.approval.is_some() || self.asking.is_some() || self.elicitation.is_some() || self.confirm.is_some();
        if has_card && (self.command_over_card || self.worker_view.is_some() || self.open_tasks.is_some() || self.agent_view.is_some()) {
            self.command_over_card = false;
            self.menu = None;
            self.worker_view = None;
            self.open_tasks = None;
            self.agent_view = None;
            return Vec::new();
        }
        let needs = self.needs_you();
        if let Some(first) = needs.first().map(|n| n.worker().id.clone()) {
            self.menu = None;
            self.open_tasks = None;
            self.agent_view = None;
            self.open_worker(&first);
            return Vec::new();
        }
        if self.skipped_count > 0 {
            self.menu = None;
            self.open_tasks = None;
            self.agent_view = None;
            self.sheet = None;
            self.view = None;
            let action = if self.working.is_some() { Action::RunNow("/skipped".into()) } else { Action::Submit("/skipped".into()) };
            return vec![action];
        }
        if self.worker_view.is_some() {
            self.worker_view = None;
            return Vec::new();
        }
        if !has_card {
            self.notice = Some(("nothing needs you right now".into(), Instant::now()));
        }
        Vec::new()
    }

    /// `/agents <worker>` on the full screen: watch the worker that `name` names.
    pub(super) fn open_named_worker(&mut self, name: &str) {
        match self.workers_named(name).as_slice() {
            [one] => {
                let id = one.clone();
                self.agent_view = None;
                self.open_worker(&id);
            }
            [] => self.notice = Some((format!("no worker {name} in this conversation: /agents lists its workers"), Instant::now())),
            many => self.notice = Some((format!("{name} names {} workers here: {}. Type the whole name", many.len(), many.join(", ")), Instant::now())),
        }
    }

    /// This conversation's workers that `w` names: the one whose whole id it is, else the open one
    /// with that short id (`w3`) or number (`3`), else every one that is over with it.
    fn workers_named(&self, w: &str) -> Vec<String> {
        let known = self
            .workers
            .iter()
            .map(|x| x.id.as_str())
            .chain(self.collected.iter().map(String::as_str))
            .chain(self.dismissed_workers.iter().map(String::as_str));
        if let Some(whole) = known.clone().find(|x| *x == w) {
            return vec![whole.to_string()];
        }
        let short = |x: &str| short_worker_id(x) == w || x.ends_with(&format!("-{w}"));
        let open: Vec<String> = self.workers.iter().filter(|x| short(&x.id)).map(|x| x.id.clone()).collect();
        if !open.is_empty() {
            return open;
        }
        let mut found: Vec<String> = Vec::new();
        for id in known.filter(|x| short(x)) {
            if !found.iter().any(|f| f == id) {
                found.push(id.to_string());
            }
        }
        found
    }

    /// What the person types in a worker's view goes to that worker: a message, or `/stop` and
    /// `/restart` (any case; words after `/restart` go with it as a message). A chat command
    /// closes the view and runs where its answer shows; `None` when this is not for the worker.
    pub(super) fn pilot_command(&mut self, text: &str) -> Option<Vec<Action>> {
        let view = self.worker_view.as_ref()?;
        let short = self.worker_name(&view.id);
        let (head, rest) = text.split_once(char::is_whitespace).map_or((text, ""), |(h, r)| (h, r.trim()));
        if text.len() > MAX_MESSAGE_BYTES {
            self.editor.set(text);
            self.notice = Some((format!("too long for {short}: {} KB, and a message to a worker can be {} KB at most", text.len().div_ceil(1024), MAX_MESSAGE_BYTES / 1024), Instant::now()));
            return Some(Vec::new());
        }
        let mut messages = Vec::new();
        match head.to_ascii_lowercase().as_str() {
            "/stop" => messages.push(PilotMessage::Stop),
            "/restart" => {
                if !rest.is_empty() {
                    messages.push(PilotMessage::Say(rest.to_string()));
                }
                messages.push(PilotMessage::Restart);
            }
            _ => match crate::command::parse(text) {
                crate::command::Command::Prompt(_) => messages.push(PilotMessage::Say(text.to_string())),
                crate::command::Command::Unknown { typed, .. } => {
                    self.editor.set(text);
                    self.notice = Some((format!("unknown command {typed}: here /stop and /restart reach {short}, and {esc} goes back to the chat", esc = cap::ESC), Instant::now()));
                    return Some(Vec::new());
                }
                _ => {
                    self.worker_view = None;
                    self.agent_view = None;
                    return None;
                }
            },
        }
        if !self.workers.iter().any(|w| w.id == view.id && w.running) {
            if messages.iter().any(|m| matches!(m, PilotMessage::Say(_))) {
                self.editor.set(text);
            }
            self.notice = Some((format!("{short} is not running, so nothing can reach it; {esc} goes back to the chat", esc = cap::ESC), Instant::now()));
            return Some(Vec::new());
        }
        if messages.last() == Some(&PilotMessage::Stop) {
            let view = self.worker_view.as_mut()?;
            if view.stop_asked.take().is_none_or(|at| at.elapsed() > STOP_AGAIN_WITHIN) {
                view.stop_asked = Some(Instant::now());
                self.notice = Some((format!("stopping {short} throws its work away: send /stop again to stop it"), Instant::now()));
                return Some(Vec::new());
            }
        }
        let view = self.worker_view.as_ref()?;
        let said = match messages.last() {
            Some(PilotMessage::Stop) => format!("stopping {short}: its work will not be kept"),
            Some(PilotMessage::Restart) if messages.len() > 1 => format!("restarting {short} with your message; its changes stay"),
            Some(PilotMessage::Restart) => format!("restarting {short} from its brief; its changes stay"),
            _ => format!("sent to {short}"),
        };
        self.notice = Some((said, Instant::now()));
        let worker = view.id.clone();
        Some(messages.into_iter().map(|message| Action::Pilot { worker: worker.clone(), message }).collect())
    }

    /// Watch worker `id` in the chat pane's place. What the list just showed of it stands until it is
    /// read again, so a y right after still meets its question and not the box.
    pub fn open_worker(&mut self, id: &str) {
        self.selection = None;
        self.asking_worker = None;
        self.away_seen.insert(id.to_string());
        if let Some(w) = self.workers.iter_mut().find(|w| w.id == id) {
            w.away = None;
        }
        let shown = self.agent_view.as_ref().and_then(|v| v.peek.as_ref()).filter(|p| p.id == id);
        let (steps, question) = shown.map(|p| (p.steps.clone(), p.question.clone())).unwrap_or_default();
        let question = question.filter(|q| self.agent_answered.get(id) != Some(q));
        self.worker_view = Some(WorkerView { id: id.to_string(), steps, scroll: 0, question, stop_asked: None });
    }
}
