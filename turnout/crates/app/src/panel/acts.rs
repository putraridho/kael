//! What is done to chats from the panel: archived and brought back, deleted, pinned. The rows
//! change at once; the store is written off the UI thread and read again after.

use gpui::{Context, Window};
use turnout_core::domain::session::{SessionMark, SessionRow};
use turnout_core::domain::sidebar::say::Asked;
use turnout_core::domain::sidebar::ChatLine;

use super::{Bar, Undo};
use crate::window::Workspace;

impl Workspace {
    /// Changes the store off the UI thread, then reads it again; what shows was changed already.
    /// `then` gets the outcome.
    fn write_store(
        &mut self,
        write: impl FnOnce(&(dyn turnout_core::application::HistoryPort + Send + Sync)) -> Result<(), String>
            + Send
            + 'static,
        then: impl FnOnce(&mut Self, Result<(), String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.panel.writes += 1;
        self.panel.writing += 1;
        let history = self.history.clone();
        let task = cx
            .background_executor()
            .spawn(async move { write(history.as_ref()) });
        cx.spawn(async move |this, cx| {
            let did = task.await;
            let _ = this.update(cx, |this, cx| {
                this.panel.writes += 1;
                this.panel.writing -= 1;
                then(this, did, cx);
                this.reload_saved(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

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
        p.search.forget(keys);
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
        self.mark_all(asked.ready, SessionMark::Archive(true), cx);
    }

    /// Undo: brings back the chats just archived, and the one that was on screen onto it.
    pub(crate) fn undo_archive(&mut self, undo: Undo, cx: &mut Context<Self>) {
        self.panel.bar = None;
        self.saved.extend(undo.rows);
        self.panel.changed_by_hand();
        self.mark_all(undo.keys, SessionMark::Archive(false), cx);
        if let Some((folder, key)) = undo.on_screen {
            // Only onto the empty chat that took its place, never away from something else.
            if self.session.untouched() {
                self.open(folder, Some(key), cx);
            }
        }
    }

    /// Restore, in the archived chats.
    pub(crate) fn restore_chats(&mut self, keys: &[String], cx: &mut Context<Self>) {
        let asked = self.asked(keys);
        let back: Vec<SessionRow> = self
            .panel
            .archived_rows
            .iter()
            .filter(|r| keys.contains(&r.key))
            .cloned()
            .collect();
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
        self.mark_all(keys.to_vec(), SessionMark::Archive(false), cx);
    }

    /// Pins the chats saved under `keys`, or takes the pins off.
    pub(crate) fn pin_chats(&mut self, keys: &[String], on: bool, cx: &mut Context<Self>) {
        for row in self.saved.iter_mut().filter(|r| keys.contains(&r.key)) {
            row.pinned = on;
        }
        self.panel.picked.clear();
        self.panel.changed_by_hand();
        self.mark_all(keys.to_vec(), SessionMark::Pin(on), cx);
    }

    fn mark_all(&mut self, keys: Vec<String>, mark: SessionMark, cx: &mut Context<Self>) {
        self.write_store(
            move |store| keys.iter().try_for_each(|k| store.mark(k, mark.clone())),
            |this, did, cx| {
                if let Err(e) = did {
                    this.say(Bar::Problem(format!("Couldn\u{2019}t save that: {e}.")), cx);
                }
            },
            cx,
        );
    }

    /// Asks once before deleting the chats saved under `keys`. Asked for with the keyboard, the
    /// keyboard goes to Keep.
    pub(crate) fn ask_delete(
        &mut self,
        keys: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let asked = self.asked(keys);
        if let Some(why) = asked.refusal() {
            self.say(Bar::Problem(why), cx);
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

    /// Delete, after the question.
    pub(crate) fn delete_chats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Bar::Delete(asked)) = self.panel.bar.take() else {
            return;
        };
        self.back_to_list(window, cx);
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
            move |store| store.delete(&keys).map(|_| ()),
            move |this, did, cx| {
                let bar = match did {
                    Ok(()) => Bar::Done {
                        text: done.done("Deleted"),
                        undo: None,
                    },
                    Err(e) => Bar::Problem(format!("Couldn\u{2019}t delete that: {e}.")),
                };
                this.say(bar, cx);
            },
            cx,
        );
    }

    /// Keep, after the question.
    pub(crate) fn keep_chats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel.bar = None;
        self.back_to_list(window, cx);
        cx.notify();
    }

    /// The keyboard goes from the question back to the list it came from.
    fn back_to_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.last_input_was_keyboard() {
            window.focus(&self.panel.list, cx);
        }
    }

    /// Shows `bar` at the panel's foot: a question stays until it's answered, anything else goes
    /// by itself.
    pub(crate) fn say(&mut self, bar: Bar, cx: &mut Context<Self>) {
        let stays = matches!(bar, Bar::Delete(_));
        self.panel.bar = Some(bar);
        self.panel.bar_ends = (!stays).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(8))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.panel.bar = None;
                    cx.notify();
                });
            })
        });
        cx.notify();
    }
}
