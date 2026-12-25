//! `/agents` on the full screen: the list of this conversation's workers and its keys. What it
//! lists and how it is drawn are in [`crate::views::agent_view`]; this only acts on a key.

use super::*;
use crate::views::agent_view::{At, Group, Row, State};
use kael_orchestration::domain::worker_pilot::PilotMessage;

/// A second `s` sooner than this after the last one is a key held down (or typing), not a yes.
const HELD_KEY: Duration = Duration::from_millis(600);
/// Enter does nothing to the switch for this long after the list opened: it may be the Enter that
/// opened it, pressed twice.
const SETTLES_IN: Duration = Duration::from_millis(500);
/// How long the switch waits for the session to do what the person set, and takes no other press.
const SWITCH_SETTLES: Duration = Duration::from_secs(2);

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
        self.notice = None;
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

    /// A key at `now` while the list has the keys; `None` lets it through: Ctrl and Alt keys,
    /// Shift-Tab, and a letter that does nothing here, which starts a message in the box (with the
    /// `s` before it, when that was its first letter).
    pub(super) fn agent_view_key(&mut self, k: &KeyEvent, now: Instant) -> Option<Vec<Action>> {
        if !self.agents_have_keys() || ctrl(k) || alt(k) || k.code == KeyCode::BackTab {
            return None;
        }
        if self.agent_view.as_ref()?.finding {
            return Some(self.agents_find_key(k));
        }
        if self.answers_twice(k, now) {
            return Some(Vec::new());
        }
        let page = self.pane_rows.max(4) / 2;
        let rows = self.agent_view.as_ref()?.listed(&self.workers);
        let on = self.orchestrate;
        let view = self.agent_view.as_mut()?;
        let (runs, asks) = view.current(&rows).map_or((false, false), |r| (r.running, r.group == Group::NeedsYou));
        let armed = k.code != KeyCode::Char('s') && view.stop_asked.take().is_some();
        if armed {
            self.notice = None;
        }
        match k.code {
            KeyCode::Up => view.step(&rows, -1),
            KeyCode::Down => view.step(&rows, 1),
            KeyCode::Home => view.step(&rows, isize::MIN),
            KeyCode::End => view.step(&rows, isize::MAX),
            KeyCode::PageUp | KeyCode::PageDown => self.agents_scroll(if k.code == KeyCode::PageUp { page as isize } else { -(page as isize) }),
            KeyCode::Char('/') => view.finding = true,
            KeyCode::Enter | KeyCode::Char(' ') if view.at == At::Switch => {
                let recent = |at: Instant, within: Duration| now.saturating_duration_since(at) < within;
                if view.opened.is_some_and(|at| recent(at, SETTLES_IN)) || view.switched.is_some_and(|(_, at)| recent(at, SWITCH_SETTLES)) {
                    return Some(Vec::new());
                }
                view.switched = Some((!on, now));
                self.orchestrate = !on;
                return Some(vec![Action::Submit(if on { "/agents off" } else { "/agents on" }.into())]);
            }
            KeyCode::Enter | KeyCode::Right => {
                if let Some(id) = view.current(&rows).map(|r| r.id.clone()) {
                    self.open_worker(&id);
                }
            }
            KeyCode::Char(c @ ('y' | 'n' | 'Y' | 'N')) if asks => return Some(self.agents_answer(c.eq_ignore_ascii_case(&'y'), now)),
            KeyCode::Char('s') if runs => return Some(self.agents_stop(&rows, now)),
            KeyCode::Char(' ') => {}
            KeyCode::Esc if !view.find.is_empty() => {
                view.find.clear();
                let rows = view.listed(&self.workers);
                view.found(&rows);
            }
            KeyCode::Esc | KeyCode::Left => self.close_agents(),
            KeyCode::Char(_) => {
                if armed {
                    self.editor.insert_char('s');
                }
                return None;
            }
            _ => {}
        }
        Some(Vec::new())
    }

    /// The details beside the list go `by` rows back (positive) or towards the newest step.
    pub(super) fn agents_scroll(&mut self, by: isize) {
        if let Some(peek) = self.agent_view.as_mut().and_then(|v| v.peek.as_mut()) {
            peek.scroll = peek.scroll.saturating_add_signed(by);
        }
    }

    /// The session says at `now` whether workers are on. What the person has just set in the list
    /// stands until the session has done it.
    pub fn workers_are(&mut self, on: bool, now: Instant) {
        if let Some(view) = self.agent_view.as_mut() {
            if view.switched.is_some_and(|(set, at)| set != on && now.saturating_duration_since(at) < SWITCH_SETTLES) {
                return;
            }
            view.switched = None;
        }
        self.orchestrate = on;
    }

    /// What the screen calls worker `id`: its short id, or the whole one where another worker the
    /// person can see has the same.
    pub fn worker_name(&self, id: &str) -> String {
        let open: Vec<&str> = self.workers.iter().map(|w| w.id.as_str()).collect();
        if let Some(i) = open.iter().position(|w| *w == id) {
            return crate::render::text::worker_names(open.iter().copied()).swap_remove(i);
        }
        let earlier = self.agent_view.as_ref().and_then(|v| v.earlier.as_ref()).into_iter().flatten().map(|e| e.id.as_str()).filter(|e| !open.contains(e));
        let past: Vec<&str> = earlier.clone().chain((!earlier.clone().any(|e| e == id)).then_some(id)).collect();
        let at = past.iter().position(|p| *p == id).unwrap_or(0);
        crate::render::text::past_names(&open, past.into_iter()).swap_remove(at)
    }

    /// Note at `now` which worker's question is on the screen with nothing over it, and since when.
    pub fn note_question(&mut self, now: Instant) {
        let covered = self.question_up() || self.desk_card().is_some() || self.confirm.is_some() || self.sheet.is_some() || self.view.is_some() || self.picker.is_some() || self.stop_menu.is_some();
        let shown = match (&self.worker_view, &self.agent_view) {
            _ if covered || !self.editor.is_empty() => None,
            (Some(v), _) => v.question.as_ref().map(|q| (&v.id, q)),
            (None, Some(v)) => v.peek.as_ref().filter(|p| v.at == At::Worker(p.id.clone())).and_then(|p| p.question.as_ref().map(|q| (&p.id, q))),
            (None, None) => None,
        };
        let same = matches!((&shown, &self.asking_worker), (Some((id, q)), Some(was)) if **id == was.worker && **q == was.question);
        if !same {
            self.asking_worker = shown.map(|(id, q)| WorkerAsks { worker: id.clone(), question: q.clone(), since: now, from: 0, seen: 0, width: 0, read: false });
        }
    }

    /// The last frame showed a worker's question in `room`. It is read once every row was on the
    /// screen; at another width the rows are others, and while something covers them nobody reads, so
    /// then reading starts again.
    pub fn question_drawn(&mut self, room: QuestionRoom) {
        self.question_room = room;
        if room.covered {
            if let Some(asks) = self.asking_worker.as_mut() {
                (asks.since, asks.seen) = (Instant::now(), 0);
                asks.from = if asks.read { asks.from } else { 0 };
            }
            return;
        }
        let Some(asks) = self.asking_worker.as_mut().filter(|_| room.cut && self.worker_view.is_some()) else { return };
        if asks.width != room.width {
            (asks.width, asks.seen) = (room.width, 0);
        }
        asks.from = room.from;
        if room.from <= asks.seen {
            asks.seen = asks.seen.max(room.from + room.page);
        }
        asks.read |= asks.seen >= room.all;
    }

    /// Scroll a question that does not fit the opened worker by `by` rows (down is positive), never
    /// past what the next frame can show without a gap. False when there is none, so the steps
    /// scroll.
    pub(super) fn scroll_question(&mut self, by: isize) -> bool {
        let room = self.question_room;
        let Some(asks) = self.asking_worker.as_mut().filter(|_| room.cut && self.worker_view.is_some()) else { return false };
        asks.from = asks.from.saturating_add_signed(by).min(if asks.read { room.all } else { asks.seen }).min(room.all.saturating_sub(room.page));
        true
    }

    /// Whether `k` is a y or n so soon after an answer that it was meant for that question.
    pub(super) fn answers_twice(&mut self, k: &KeyEvent, now: Instant) -> bool {
        let again = matches!(k.code, KeyCode::Char('y' | 'n' | 'Y' | 'N')) && self.editor.is_empty() && self.worker_answered.is_some_and(|at| now.saturating_duration_since(at) < HELD_KEY);
        if again {
            self.worker_answered = Some(now);
        }
        again
    }

    /// The question of worker `id` that the person answers with a key at `now`: it has been on the
    /// screen long enough that the key is meant for it.
    pub(super) fn answerable(&mut self, id: &str, now: Instant) -> Option<kael_orchestration::domain::worker_pilot::PilotQuestion> {
        let asks = self.asking_worker.as_mut().filter(|a| a.worker == id)?;
        if now.saturating_duration_since(asks.since) < CARD_GRACE {
            asks.since = now;
            return None;
        }
        Some(asks.question.clone())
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
        view.found(&rows);
        Vec::new()
    }

    /// `y` allows and `n` refuses what the selected worker asks. A question that does not fit
    /// beside the list opens instead, so nobody allows what they could not read.
    fn agents_answer(&mut self, allow: bool, now: Instant) -> Vec<Action> {
        let Some(At::Worker(worker)) = self.agent_view.as_ref().map(|v| v.at.clone()) else { return Vec::new() };
        if self.question_room.cut {
            self.open_worker(&worker);
            self.notice = Some(("read all of it first, then y allows it".into(), now));
            return Vec::new();
        }
        let Some(q) = self.answerable(&worker, now) else { return Vec::new() };
        if let Some(peek) = self.agent_view.as_mut().and_then(|v| v.peek.as_mut()) {
            peek.question = None;
        }
        (self.asking_worker, self.worker_answered) = (None, Some(now));
        self.notice = Some((format!("{}: {}", self.worker_name(&worker), if allow { "allowed, this once" } else { "refused" }), now));
        let question = q.number;
        self.agent_answered.insert(worker.clone(), q);
        vec![Action::Pilot { worker, message: PilotMessage::Answer { question, allow } }]
    }

    /// `s` stops the selected worker once it is pressed again, while the warning shows: its work is
    /// thrown away. A key held down is one press.
    fn agents_stop(&mut self, rows: &[Row], now: Instant) -> Vec<Action> {
        let Some(view) = self.agent_view.as_mut() else { return Vec::new() };
        let Some(row) = view.current(rows) else { return Vec::new() };
        let since = view.stop_asked.as_ref().filter(|(id, _)| *id == row.id).map(|(_, at)| now.saturating_duration_since(*at));
        if since.is_some_and(|since| since >= HELD_KEY && since < NOTICE_FOR) {
            view.stop_asked = None;
            self.notice = Some((format!("stopping {}: its work will not be kept", row.name), now));
            return vec![Action::Pilot { worker: row.id.clone(), message: PilotMessage::Stop }];
        }
        view.stop_asked = Some((row.id.clone(), now));
        self.notice = Some((format!("stopping {} throws its work away: press s again to stop it", row.name), now));
        Vec::new()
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
        if line.starts_with('/') {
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
