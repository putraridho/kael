//! Going on in a copy of the chat: the whole of it, from the commands and the chat's menu, or up
//! to an answer, from the button under it. The store makes the copy, so the chat it is made from
//! stays as it is, with whatever runs in it, and no file is touched.

use gpui::{Context, Task};
use turnout_core::application::{ForkEnd, Steer};
use turnout_core::domain::live::ChatId;
use turnout_core::domain::session::Session;
use turnout_core::domain::transcript::{is_kaels, shell_command, Turn};

use crate::window::Workspace;

/// A copy on its way: being made, then being read.
pub(crate) struct Forking {
    /// What it is called in the store, once it is there, and what to say when it opens.
    opens: Option<(String, String)>,
    _made: Task<()>,
}

/// Where a copy of the chat ends.
struct Cut {
    end: ForkEnd,
    /// An answered turn is left out.
    leaves_out: bool,
    /// So is what `!commands` printed right before that: it goes with the next message.
    printed: bool,
}

/// Whether a turn is one that a model gets, and the store keeps.
fn asks_ai(turn: &Turn) -> bool {
    shell_command(&turn.prompt).is_none() && !turn.sums_up()
}

/// The end of a copy whose last turn is `index`; `None` when it isn't known when the next was
/// asked. One that still runs is no part of any copy.
fn cut_after(session: &Session, index: usize) -> Option<Cut> {
    let after = || session.turns.numbered().filter(|(n, _)| *n > index).map(|(_, t)| t);
    let printed = after().take_while(|t| !asks_ai(t)).any(|t| shell_command(&t.prompt).is_some());
    let next = after().find(|t| asks_ai(t));
    if next.is_some_and(|t| t.asked_ms == 0) {
        return None;
    }
    let works = |t: &Turn| t.running() && t.route.is_some();
    let end = ForkEnd {
        until_ms: next.map(|t| t.asked_ms),
        one_runs: next.map_or(session.elsewhere.turn.is_some(), works),
    };
    Some(Cut { end, leaves_out: next.is_some_and(|t| !t.running()), printed })
}

/// What the copy says of itself as it opens: which chat it is, and what is not in it.
fn says(from: &str, cut: &Cut) -> String {
    let part = if cut.leaves_out { " up to that answer" } else { "" };
    let printed = if cut.printed { " What your !commands printed after that isn\u{2019}t in the copy." } else { "" };
    format!("You\u{2019}re in a copy of \u{201c}{from}\u{201d}{part}. That chat stays as it was, in the list, and your files stay as they are now.{printed}")
}

impl Workspace {
    /// Whether the button under turn `index` can offer a copy up to it. Summing up the chat is no
    /// turn of it.
    pub(crate) fn can_fork_at(&self, index: usize) -> bool {
        let turn = self.session.turns.get(index);
        self.session.key.is_some()
            && turn.is_some_and(|t| asks_ai(t) && !t.running() && !t.answer.trim().is_empty())
            && cut_after(&self.session, index).is_some()
    }

    /// Goes on in a copy of the chat that ends with turn `index`.
    pub(crate) fn fork_at(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(cut) = cut_after(&self.session, index).filter(|_| self.can_fork_at(index)) {
            self.fork_chat(cut, cx);
        }
    }

    /// The turn of the person's message `number`, counted from 1 as the terminal's `/fork` counts,
    /// or why no copy can end there.
    pub(crate) fn message_to_fork(&self, number: usize) -> Result<usize, String> {
        if !self.session.turns.whole() {
            return Err("The first messages of this chat are still coming in. Try again in a moment.".into());
        }
        let mut asked = self.session.turns.numbered().filter(|(_, t)| asks_ai(t) && !is_kaels(&t.prompt));
        let count = asked.clone().count();
        let Some((index, _)) = asked.nth(number - 1) else {
            let noun = if count == 1 { "message" } else { "messages" };
            return Err(format!("This chat has only {count} {noun} so far."));
        };
        match self.can_fork_at(index) {
            true => Ok(index),
            false => Err(format!("Message {number} has no finished answer to end a copy with.")),
        }
    }

    /// Goes on in a copy of the whole chat, but for a turn that still runs.
    pub(crate) fn fork_here(&mut self, cx: &mut Context<Self>) {
        let last = self.session.turns.numbered().rfind(|(_, t)| asks_ai(t) && !t.running());
        let whole = Cut { end: ForkEnd::default(), leaves_out: false, printed: false };
        let cut = last.and_then(|(index, _)| cut_after(&self.session, index)).unwrap_or(whole);
        self.fork_chat(cut, cx);
    }

    /// Has the store copy the chat, then opens the copy with the choices made in this one.
    fn fork_chat(&mut self, cut: Cut, cx: &mut Context<Self>) {
        let on_its_way = |f: &Forking| f.opens.is_none() || self.opening_key() == f.opens.as_ref().map(|(key, _)| key.as_str());
        let Some(key) = self.session.key.clone().filter(|_| !self.chats.forking.as_ref().is_some_and(on_its_way)) else {
            return;
        };
        let (history, folder, steer) = (self.history.clone(), self.session.folder.clone(), self.steer());
        let (from, here) = (self.session.title.clone(), self.chat_here());
        let made = cx.background_executor().spawn(async move { history.fork(&key, cut.end) });
        let task = cx.spawn(async move |this, cx| {
            let made = made.await;
            let _ = this.update(cx, |this, cx| {
                this.forked(made, here, steer, folder, says(&from, &cut), cx);
                cx.notify();
            });
        });
        self.chats.forking = Some(Forking { opens: None, _made: task });
    }

    /// The copy of chat `from` is made, or can't be. It opens unless the person went on to
    /// another chat meanwhile: then it waits in the list, and the first chat says so.
    fn forked(
        &mut self,
        made: Result<String, String>,
        from: ChatId,
        steer: Steer,
        folder: String,
        says: String,
        cx: &mut Context<Self>,
    ) {
        let copy = match made {
            Ok(copy) => copy,
            Err(why) => {
                self.chats.forking = None;
                let why = format!("Couldn\u{2019}t fork the chat: {why}.");
                self.with_chat(from, cx, |this, _| this.notice = Some(why));
                return;
            }
        };
        self.chats.copied_in.insert(copy.clone(), steer.mode);
        self.chats.choices.set(&copy, steer);
        if self.chat_here() == from {
            if let Some(forking) = &mut self.chats.forking {
                forking.opens = Some((copy.clone(), says));
            }
            self.open(folder, Some(copy), cx);
        } else {
            self.chats.forking = None;
            self.with_chat(from, cx, |this, _| {
                this.notice = Some("The copy of this chat is in the list.".into());
            });
        }
        self.reload_saved(cx);
    }

    /// The chat saved under `key` is on screen now: when it is the copy just made, says so.
    pub(crate) fn fork_opened(&mut self, key: &str) {
        let is_it = |f: &Forking| f.opens.as_ref().is_some_and(|(copy, _)| copy == key);
        if self.chats.forking.as_ref().is_some_and(is_it) {
            self.notice = self.chats.forking.take().and_then(|f| f.opens).map(|(_, says)| says);
        }
    }
}
