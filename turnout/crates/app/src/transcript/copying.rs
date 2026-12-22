//! Copying the text selected in the chat. What is on screen is copied at once. The turns that
//! are not laid out are gone through a few milliseconds a frame, so copying thousands of them
//! neither stops the window nor keeps what they are made of.

use std::time::{Duration, Instant};

use gpui::{ClipboardItem, Context, Window};
use turnout_core::domain::live::ChatId;

use super::Key;
use crate::selection::Copied;
use crate::window::Workspace;

/// How long a frame may go on gathering text.
const A_FRAME: Duration = Duration::from_millis(16);

/// A copy under way: the chat, the text so far, and the part that comes next.
pub(crate) struct Copying {
    chat: ChatId,
    copied: Copied,
    next: Key,
}

impl Workspace {
    /// Copies the text selected in the chat, on screen or not. False when none is.
    pub(crate) fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(copied) = self.selection.borrow().copied() else {
            return false;
        };
        let copying = Copying {
            chat: self.chat_here(),
            next: copied.keys().0,
            copied,
        };
        self.copying = self.gather(copying, None, cx);
        cx.notify();
        true
    }

    /// Goes on with a copy, at the start of a frame: what is built for it goes with the frame.
    pub(crate) fn go_on_copying(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(copying) = self.copying.take() else {
            return;
        };
        let until = Instant::now() + A_FRAME;
        let chat = copying.chat;
        let left = self.with_chat(chat, cx, |this, cx| this.gather(copying, Some(until), cx));
        self.copying = left.flatten();
        if self.copying.is_some() {
            window.request_animation_frame();
        }
    }

    /// Gathers the text of one part after the other `until` then, or for as long as they are on
    /// screen. Gives back what is left to do; with nothing left, the text is on the clipboard.
    fn gather(
        &mut self,
        mut copying: Copying,
        until: Option<Instant>,
        cx: &mut Context<Self>,
    ) -> Option<Copying> {
        let t = Self::t(cx);
        let (_, end) = copying.copied.keys();
        let last = self.session.turns.last_number()?;
        while copying.next.turn <= end.turn.min(last) {
            let key = copying.next;
            if key.part >= self.part_count(key.turn) {
                copying.next = Key {
                    turn: key.turn + 1,
                    part: 0,
                };
                // Only the turns near the screen are kept read.
                if until.is_some() && !self.selection.borrow().shows_turn(key.turn) {
                    self.answers.get_mut().keep(|kept| kept != key.turn);
                }
                continue;
            }
            if key > end {
                break;
            }
            let shown = self.selection.borrow().shown_texts(key);
            let texts = match (shown, until) {
                (Some(texts), _) => texts,
                (None, Some(until)) if Instant::now() < until => {
                    self.selection.borrow_mut().begin_part(key);
                    drop(self.part_view(key, t, cx));
                    self.selection.borrow_mut().take_part()
                }
                (None, _) => return Some(copying),
            };
            copying.copied.add(key, texts);
            copying.next.part += 1;
        }
        if let Some(text) = copying.copied.text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            self.notice = Some("Copied selection.".into());
        }
        None
    }
}
