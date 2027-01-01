//! The STOP menu Esc opens while workers run: this turn, everything, or keep going. Esc again,
//! or Ctrl-C, stops the running turn; without one, Esc closes the menu. Without the full
//! screen there is no room for it, so Esc twice stops the workers when no turn runs.

use kael_shared::domain::kbd::cap;
use super::*;
use crate::input::list_cursor::ListCursor;
use crate::views::agent_orch::stop::{choices, Choice};

/// Esc again within this long stops the workers, where the menu cannot open.
const ESC_AGAIN_WITHIN: Duration = Duration::from_secs(5);

impl App {
    /// Stop the running turn now; what was typed goes first, right after the stop.
    pub(super) fn stop_now(&mut self) -> Vec<Action> {
        self.stop_menu = None;
        let text = self.editor.take();
        if !text.trim().is_empty() {
            self.history.remember(&text);
            self.queue.push_front(text);
        }
        self.edited();
        self.stop_once().into_iter().collect()
    }

    /// What the STOP menu offers now.
    pub fn stop_choices(&self) -> &'static [Choice] {
        choices(self.working.is_some(), self.workers_outlive_turns)
    }

    /// How many workers of this conversation run.
    pub fn running_workers(&self) -> usize {
        let open = self.open_tasks.as_ref().map_or(0, |open| open.running);
        self.workers.iter().filter(|w| w.running).count().max(open)
    }

    /// Esc on an empty box while workers run and no turn does.
    pub(super) fn esc_with_workers(&mut self, now: Instant) -> Vec<Action> {
        self.clear_plan_auto();
        if self.fullscreen {
            self.stop_menu = Some(0);
        } else if self.stop_workers_asked.take().is_some_and(|at| now.duration_since(at) <= ESC_AGAIN_WITHIN) {
            return vec![Action::StopWorkers];
        } else {
            let n = self.running_workers();
            self.stop_workers_asked = Some(now);
            self.notice = Some((format!("{esc} again stops {}", if n == 1 { "the worker".into() } else { format!("all {n} workers") }, esc = cap::ESC), now));
        }
        Vec::new()
    }

    /// A key while the STOP menu is open: `None` when it is closed.
    pub(super) fn stop_menu_key(&mut self, k: &KeyEvent) -> Option<Vec<Action>> {
        let selected = self.stop_menu?;
        let choices = self.stop_choices();
        let mut cursor = ListCursor::at(selected);
        if cursor.key(k, choices.len(), choices.len()) {
            self.stop_menu = Some(cursor.selected);
            return Some(Vec::new());
        }
        let busy = self.working.is_some();
        match k.code {
            KeyCode::Esc if busy => return Some(self.stop_now()),
            KeyCode::Char('c') if busy && ctrl(k) => return Some(self.stop_now()),
            KeyCode::Esc => self.stop_menu = None,
            KeyCode::Char('c') if ctrl(k) => self.stop_menu = None,
            KeyCode::Enter => {
                self.stop_menu = None;
                return Some(match choices.get(selected) {
                    Some(Choice::Turn) => self.stop_now(),
                    Some(Choice::Everything) if busy => {
                        let mut actions = self.stop_now();
                        actions.push(Action::StopWorkers);
                        actions
                    }
                    Some(Choice::Everything) => vec![Action::StopWorkers],
                    Some(Choice::KeepGoing) | None => Vec::new(),
                });
            }
            _ => {}
        }
        Some(Vec::new())
    }
}
