//! An interactive view a command opened over the full screen (`/diff`, `/mcp add`,
//! `/skill`, `/resume`): it takes every key until it is done, then the screen is as it was.
//! Inline there is no such view: it is dropped, and the command prints what it always did.

use super::*;
use crate::views::interactive::ViewBox;

impl App {
    pub(super) fn open_view(&mut self, view: ViewBox) {
        if self.fullscreen {
            self.sheet = None;
            self.view = Some((view, Instant::now()));
        }
    }

    /// Let an open view take in what it waits for.
    pub fn poll_view(&mut self) {
        if let Some((view, _)) = self.view.as_mut() {
            view.0.poll();
        }
    }

    /// A key while a view is open: `Some` when the view took it. Keys in the first moments
    /// were typed before the view could be read (an Enter must not answer it), except Ctrl-C.
    pub(super) fn view_key(&mut self, k: &KeyEvent, now: Instant) -> Option<Vec<Action>> {
        let (view, shown) = self.view.as_mut()?;
        let stop = k.code == KeyCode::Char('c') && ctrl(k);
        if !stop && now.saturating_duration_since(*shown) < CARD_GRACE {
            return Some(Vec::new());
        }
        if view.0.key(k) {
            self.view = None;
        }
        Some(Vec::new())
    }
}
