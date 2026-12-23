//! Going on in a copy of the chat: the whole of it, from the commands and the chat's menu, or up
//! to an answer, from the button under it. The store makes the copy, so the chat it is made from
//! stays as it is, with whatever runs in it, and no file is touched.

use gpui::{Context, Task};
use turnout_core::domain::session::Session;
use turnout_core::domain::transcript::shell_command;
use turnout_core::infrastructure::engine::now_ms;

use crate::window::{Workspace, COMPACTS};

/// A copy on its way: being made, then being read.
pub(crate) struct Forking {
    /// What it is called in the store, once it is there, and what to say when it opens.
    opens: Option<(String, String)>,
    _made: Task<()>,
}

/// From when on the turns of the chat are left out of a copy that ends with turn `index`: when
/// the next one was asked. `None` in it copies all of them; `None` when it can't be told.
fn until(session: &Session, index: usize) -> Option<Option<u64>> {
    match session.turns.get(index + 1) {
        None => Some(None),
        Some(next) => (next.asked_ms > 0).then_some(Some(next.asked_ms)),
    }
}

/// The same for a copy of all that is answered: a turn that still runs is no part of it.
fn until_now(session: &Session) -> Option<u64> {
    let asks_ai = |prompt: &str| shell_command(prompt).is_none() && prompt != COMPACTS;
    let last = session.turns.last().filter(|t| t.running() && asks_ai(&t.prompt));
    let there = session.elsewhere.turn.is_some().then(now_ms);
    last.map(|t| t.asked_ms).or(there)
}

impl Workspace {
    /// Whether the button under turn `index` can offer a copy up to it. Summing up the chat is no
    /// turn of it.
    pub(crate) fn can_fork_at(&self, index: usize) -> bool {
        let turn = self.session.turns.get(index);
        self.session.key.is_some()
            && turn.is_some_and(|t| t.prompt != COMPACTS && !t.answer.trim().is_empty())
            && until(&self.session, index).is_some()
    }

    /// Goes on in a copy of the chat that ends with turn `index`.
    pub(crate) fn fork_at(&mut self, index: usize, cx: &mut Context<Self>) {
        let whole = self.session.turns.last_number() == Some(index);
        if let Some(until) = until(&self.session, index).filter(|_| self.can_fork_at(index)) {
            self.fork_chat(until, if whole { "" } else { " up to that answer" }, cx);
        }
    }

    /// Goes on in a copy of the whole chat.
    pub(crate) fn fork_here(&mut self, cx: &mut Context<Self>) {
        self.fork_chat(until_now(&self.session), "", cx);
    }

    /// Has the store copy the chat, then opens the copy with the choices made in this one.
    fn fork_chat(&mut self, until_ms: Option<u64>, part: &'static str, cx: &mut Context<Self>) {
        let Some(key) = self.session.key.clone().filter(|_| !self.chats.forking.as_ref().is_some_and(|f| f.opens.is_none())) else {
            return;
        };
        let (history, folder, steer) = (self.history.clone(), self.session.folder.clone(), self.steer());
        let from = self.session.title.clone();
        let made = cx.background_executor().spawn(async move { history.fork(&key, until_ms) });
        let task = cx.spawn(async move |this, cx| {
            let made = made.await;
            let _ = this.update(cx, |this, cx| {
                match made {
                    Ok(copy) => {
                        this.chats.choices.set(&copy, steer);
                        let says = format!("You\u{2019}re in a copy of \u{201c}{from}\u{201d}{part}. That chat stays as it was, in the list, and your files stay as they are now.");
                        if let Some(forking) = &mut this.chats.forking {
                            forking.opens = Some((copy.clone(), says));
                        }
                        this.open(folder, Some(copy), cx);
                        this.reload_saved(cx);
                    }
                    Err(why) => {
                        this.chats.forking = None;
                        this.notice = Some(format!("Couldn\u{2019}t fork the chat: {why}."));
                    }
                }
                cx.notify();
            });
        });
        self.chats.forking = Some(Forking { opens: None, _made: task });
    }

    /// The chat saved under `key` is on screen now: when it is the copy just made, says so.
    pub(crate) fn fork_opened(&mut self, key: &str) {
        let is_it = |f: &Forking| f.opens.as_ref().is_some_and(|(copy, _)| copy == key);
        if self.chats.forking.as_ref().is_some_and(is_it) {
            self.notice = self.chats.forking.take().and_then(|f| f.opens).map(|(_, says)| says);
        }
    }
}
