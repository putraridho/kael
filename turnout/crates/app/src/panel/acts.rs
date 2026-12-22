//! What is done to chats from the panel: archived and brought back, deleted, pinned. The rows
//! change at once; the store is written off the UI thread and read again after.

use std::time::{Duration, Instant};

use gpui::{Context, Pixels, Point, Window};
use turnout_core::domain::live::ChatId;
use turnout_core::domain::session::{SessionMark, SessionRow};
use turnout_core::domain::sidebar::say::Asked;
use turnout_core::domain::sidebar::{ChatLine, LineId};

use super::{Bar, Undo};
use crate::window::Workspace;

/// How long the panel says what was done.
const SAID: Duration = Duration::from_secs(8);

/// How often it looks after that whether the pointer or the keyboard is still on it, and how many
/// looks without either it stays.
const LOOK: Duration = Duration::from_millis(800);
const LOOKS: u8 = 3;

/// A frame has surely been drawn within this.
const FRAME: Duration = Duration::from_millis(200);

/// How long after it went a press where it was still is for it.
const LATE: Duration = Duration::from_millis(400);

impl Workspace {
    /// The chats saved under `keys`, sorted by whether they can be archived or deleted now.
    fn asked(&self, keys: &[String]) -> Asked {
        let chats: Vec<ChatLine> = keys.iter().filter_map(|k| self.panel.chat(k)).collect();
        let refs: Vec<&ChatLine> = chats.iter().collect();
        Asked::of(&refs, |c| {
            c.key.as_deref().is_some_and(|k| self.chat_busy(k))
        })
    }

    /// Takes the rows of `keys` out of every list at once, and gives the saved ones back.
    fn take_out(&mut self, keys: &[String]) -> Vec<SessionRow> {
        let (out, stay): (Vec<SessionRow>, Vec<SessionRow>) = std::mem::take(&mut self.saved)
            .into_iter()
            .partition(|r| keys.contains(&r.key));
        self.saved = stay;
        let p = &mut self.panel;
        p.archived_rows.retain(|r| !keys.contains(&r.key));
        p.picked.retain(|k| !keys.iter().any(|gone| gone == k));
        p.changed_by_hand();
        out
    }

    /// Lets go of the chats saved under `keys`; the one on screen makes way for a new chat of its
    /// folder. Returns which that was, as its folder and key.
    fn leave_chats(&mut self, keys: &[String], cx: &mut Context<Self>) -> Option<(String, String)> {
        let on_screen = self
            .session
            .key
            .clone()
            .filter(|k| keys.contains(k))
            .map(|k| (self.session.folder.clone(), k));
        for key in keys {
            self.forget_chat(key, cx);
        }
        on_screen
    }

    /// Archives the chats saved under `keys`, all but the running ones, and offers to bring them
    /// back.
    pub(crate) fn archive_chats(&mut self, keys: &[String], cx: &mut Context<Self>) {
        let asked = self.asked(keys);
        if let Some(why) = asked.refusal() {
            self.say(Bar::Problem(why), cx);
            return;
        }
        if asked.ready.is_empty() {
            return;
        }
        let on_screen = self.leave_chats(&asked.ready, cx);
        let undo = Undo {
            rows: self.take_out(&asked.ready),
            keys: asked.ready.clone(),
            on_screen,
        };
        self.panel.picked.clear();
        self.panel.any_archived = true;
        self.say(
            Bar::Done {
                text: asked.done("Archived"),
                undo: Some(undo),
            },
            cx,
        );
        self.mark_chats(asked.ready, SessionMark::Archive(true), cx);
    }

    /// Undoes what the panel offers to at its foot.
    pub(super) fn undo_offered(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let back = match &self.panel.bar {
            Some(Bar::Done { undo: Some(undo), .. }) => undo.keys.first().cloned().map(LineId::Chat),
            _ => None,
        };
        if self.undo_archived(cx) {
            self.back_to_list(window, cx);
            if window.last_input_was_keyboard() && back.is_some() {
                let pane = self.panel.pane_mut();
                pane.at.clone_from(&back);
                pane.reveal = back;
            }
        }
    }

    /// Brings back the chats just archived, and the one that was on screen onto it, while the
    /// panel offers that. False when it doesn't.
    pub(super) fn undo_archived(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(Bar::Done { undo: Some(undo), .. }) = &self.panel.bar else {
            return false;
        };
        let undo = undo.clone();
        self.panel.bar = None;
        self.saved.extend(undo.rows);
        self.panel.changed_by_hand();
        self.mark_chats(undo.keys, SessionMark::Archive(false), cx);
        if let Some((folder, key)) = undo.on_screen {
            // Only onto the empty chat that took its place, never away from something else or
            // from a message being written.
            let writing = !self.composer.read(cx).text().trim().is_empty();
            if self.session.untouched() && !writing && self.attachments.is_empty() {
                self.open(folder, Some(key), cx);
            }
        }
        true
    }

    /// Restore, in the archived chats.
    pub(crate) fn restore_chats(&mut self, keys: &[String], cx: &mut Context<Self>) {
        let asked = self.asked(keys);
        let archived = self.panel.archived_rows.iter();
        let back: Vec<SessionRow> = archived.filter(|r| keys.contains(&r.key)).cloned().collect();
        self.take_out(keys);
        self.saved.extend(back);
        self.panel.picked.clear();
        self.say(
            Bar::Done {
                text: asked.done("Restored"),
                undo: None,
            },
            cx,
        );
        self.mark_chats(keys.to_vec(), SessionMark::Archive(false), cx);
    }

    /// Pins the chats saved under `keys`, or takes the pins off.
    pub(crate) fn pin_chats(&mut self, keys: &[String], on: bool, cx: &mut Context<Self>) {
        self.panel.picked.clear();
        self.mark_chats(keys.to_vec(), SessionMark::Pin(on), cx);
    }

    /// Lets go of chat `id`, which was never saved and runs nothing; on screen, a new chat of its
    /// folder takes its place.
    pub(super) fn discard_unsaved(&mut self, id: ChatId, cx: &mut Context<Self>) {
        let idle = self.panel.loaded(id).is_some_and(|c| c.key.is_none() && !c.busy());
        if idle {
            self.drop_chat(id, cx);
            self.panel.changed_by_hand();
        }
    }

    /// Asks once before deleting the chats saved under `keys`. Asked for with the keyboard, the
    /// keyboard goes to Keep.
    pub(crate) fn ask_delete(
        &mut self,
        keys: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.panel.from_box = false;
        let asked = self.asked(keys);
        if let Some(why) = asked.refusal() {
            self.say(Bar::Problem(why), cx);
            self.back_to_list(window, cx);
            return;
        }
        if asked.ready.is_empty() {
            return;
        }
        if window.last_input_was_keyboard() {
            window.focus(&self.panel.keep, cx);
        }
        self.say(Bar::Delete(asked), cx);
    }

    /// Asks before deleting the chat on screen, in the panel, which is opened for it.
    pub(crate) fn ask_delete_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.session.key.clone() {
            self.show_sessions(cx);
            self.ask_delete(&[key], window, cx);
            self.panel.from_box = true;
        }
    }

    /// The question is answered: the keyboard goes back to where it was asked from.
    fn back_from_question(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel.from_box {
            self.type_message(window, cx);
        } else {
            self.back_to_list(window, cx);
        }
    }

    /// Delete, after the question.
    pub(crate) fn delete_chats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Bar::Delete(asked)) = self.panel.bar.take() else {
            return;
        };
        self.back_from_question(window, cx);
        // A turn may have started since the question was asked.
        let now = self.asked(&asked.ready);
        if let Some(why) = now.refusal() {
            self.say(Bar::Problem(why), cx);
            return;
        }
        self.leave_chats(&now.ready, cx);
        self.take_out(&now.ready);
        self.panel.picked.clear();
        let done = Asked {
            title: asked.title,
            ..now
        };
        let keys = done.ready.clone();
        self.write_store(
            move |store| store.delete(&keys),
            move |this, did, cx| match did {
                Ok(_) => {
                    this.forget_choices(&done.ready, cx);
                    let text = done.done("Deleted");
                    this.say(Bar::Done { text, undo: None }, cx);
                }
                Err(e) => this.couldnt("delete", &e, cx),
            },
            cx,
        );
    }

    /// Keep, after the question.
    pub(crate) fn keep_chats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel.bar = None;
        self.back_from_question(window, cx);
        cx.notify();
    }

    /// The keyboard goes from the foot, which now says something else or nothing, back to the
    /// list: from there Tab leads to what it says.
    pub(super) fn back_to_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.last_input_was_keyboard() {
            window.focus(&self.panel.list, cx);
        }
    }

    /// Shows `bar` at the panel's foot: a question stays until it's answered, anything else goes
    /// by itself, but never from under the pointer or the keyboard.
    pub(crate) fn say(&mut self, bar: Bar, cx: &mut Context<Self>) {
        let stays = matches!(bar, Bar::Delete(_));
        self.panel.bar = Some(bar);
        self.panel.bar_went = None;
        self.panel.bar_ends = (!stays).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SAID).await;
                let mut alone = LOOKS;
                loop {
                    // The frame says what the pointer is on.
                    if this.update(cx, |_, cx| cx.notify()).is_err() {
                        return;
                    }
                    cx.background_executor().timer(FRAME).await;
                    let gone = this.update(cx, |this, cx| {
                        let p = &mut this.panel;
                        if p.bar_held || p.on_undo {
                            alone = 0;
                        } else if alone < LOOKS {
                            alone += 1;
                        } else {
                            p.bar = None;
                            p.bar_went = Some(Instant::now());
                            cx.notify();
                            return true;
                        }
                        false
                    });
                    if gone.unwrap_or(true) {
                        return;
                    }
                    cx.background_executor().timer(LOOK).await;
                }
            })
        });
        cx.notify();
    }

    /// Whether a press at `at` in the list was for what the panel said there until just now.
    pub(super) fn meant_for_notice(&self, at: Point<Pixels>, cx: &gpui::App) -> bool {
        let p = &self.panel;
        let list = p.pane().scroll.bounds();
        let over = list.bottom() - Self::t(cx).len(60.0);
        p.bar_went.is_some_and(|went| went.elapsed() < LATE) && at.y > over
    }
}
