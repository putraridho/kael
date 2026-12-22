//! What the panel writes to the session store: off the UI thread, one after the other in the
//! order it was asked for, so what is undone right after stays undone.

use std::time::Duration;

use gpui::Context;
use tokio::sync::{mpsc, oneshot};
use turnout_core::application::HistoryPort;
use turnout_core::domain::session::SessionMark;

use super::Bar;
use crate::window::Workspace;

type Store = dyn HistoryPort + Send + Sync;
type Write = Box<dyn FnOnce(&Store) + Send>;

/// How long the window waits, as it closes, for what is still to be written.
const AT_THE_END: Duration = Duration::from_secs(2);

/// The changes on their way to the store.
#[derive(Default)]
pub(super) struct Writes {
    /// To the task that makes them, once there was a first.
    to: Option<mpsc::UnboundedSender<Write>>,
    /// Counts the changes begun and ended, so rows read before one are not shown after it.
    pub(super) count: u64,
    pub(super) under_way: usize,
}

impl Workspace {
    /// Changes the store after everything asked for before, then reads it again; what shows was
    /// changed already. `then` gets the outcome.
    pub(super) fn write_store<R: Send + 'static>(
        &mut self,
        write: impl FnOnce(&Store) -> Result<R, String> + Send + 'static,
        then: impl FnOnce(&mut Self, Result<R, String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.panel.writes.count += 1;
        self.panel.writes.under_way += 1;
        let (tell, told) = oneshot::channel();
        self.queue_write(
            Box::new(move |store| {
                let _ = tell.send(write(store));
            }),
            cx,
        );
        cx.spawn(async move |this, cx| {
            let did = told.await;
            let did = did.unwrap_or_else(|_| Err("the store stopped answering".into()));
            let _ = this.update(cx, |this, cx| {
                this.panel.writes.count += 1;
                this.panel.writes.under_way -= 1;
                then(this, did, cx);
                this.reload_saved(cx);
                this.search_again(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn queue_write(&mut self, write: Write, cx: &mut Context<Self>) {
        let history = &self.history;
        let to = self.panel.writes.to.get_or_insert_with(|| {
            let (to, mut writes) = mpsc::unbounded_channel::<Write>();
            let history = history.clone();
            cx.background_executor()
                .spawn(async move {
                    while let Some(write) = writes.recv().await {
                        write(history.as_ref());
                    }
                })
                .detach();
            to
        });
        let _ = to.send(write);
    }

    /// The window is closing: waits for what is still to be written, which was already shown as
    /// done.
    pub(crate) fn finish_writes(&mut self, cx: &mut Context<Self>) {
        if self.panel.writes.under_way == 0 {
            return;
        }
        let (tell, told) = oneshot::channel();
        self.queue_write(
            Box::new(move |_| {
                let _ = tell.send(());
            }),
            cx,
        );
        let _ = cx
            .foreground_executor()
            .block_with_timeout(AT_THE_END, told);
    }

    /// Marks the chats saved under `keys`, all of them or none. Pins and tags show at once.
    pub(crate) fn mark_chats(
        &mut self,
        keys: Vec<String>,
        mark: SessionMark,
        cx: &mut Context<Self>,
    ) {
        if let SessionMark::Pin(on) = mark {
            for row in self.saved.iter_mut().filter(|r| keys.contains(&r.key)) {
                row.pinned = on;
            }
            self.panel.changed_by_hand();
        }
        self.write_store(
            move |store| store.mark(&keys, mark),
            |this, did, cx| {
                if let Err(e) = did {
                    this.couldnt("save", &e, cx);
                }
            },
            cx,
        );
    }

    /// A message goes out in the chat in the window's fields: one that was archived has new work
    /// in it, so it comes back into the list.
    pub(crate) fn unarchive_sent(&mut self, cx: &mut Context<Self>) {
        // It is in no list of archived ones from now on, and may not be what was searched for.
        let here = self.chat_here();
        self.back_unless_found(|c| c.live == Some(here), cx);
        let Some(key) = self.session.key.clone() else {
            return;
        };
        if self.saved.iter().any(|r| r.key == key) {
            return;
        }
        let title = self.session.title.clone();
        self.write_store(
            move |store| store.restore(&key),
            move |this, did, cx| match did {
                Ok(true) => this.say(
                    Bar::Done {
                        text: format!("Restored \u{201c}{title}\u{201d}"),
                        undo: None,
                    },
                    cx,
                ),
                Ok(false) => {}
                Err(e) => this.couldnt("restore", &e, cx),
            },
            cx,
        );
    }

    /// Says why something couldn't be done to a chat: in the panel, or over the message box
    /// while the panel is hidden.
    pub(super) fn couldnt(&mut self, what: &str, why: &str, cx: &mut Context<Self>) {
        let why = why.trim_end_matches('.');
        let line = format!("Couldn\u{2019}t {what} that: {why}.");
        if self.panel.shown {
            self.say(Bar::Problem(line), cx);
        } else {
            self.notice = Some(line);
            cx.notify();
        }
    }
}
