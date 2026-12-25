//! The copies of the session that ask a model for its name: by itself after an answer, or because
//! the person asked for a new one (`/rename` alone). Nothing waits for them.

use kael_session::domain::session_name::SessionName;
use kael_turn::application::engine::{AskedName, NewName, NoName};
use tokio::task::{AbortHandle, JoinSet};

use crate::app::screen_state::App;
use crate::console::terminal_ui::Console;
use crate::repl::session::{say_no_name, Repl};

/// A copy that has asked. No name with it: Kael asked by itself, and the copy holds what came of it.
pub(super) type Asked = (Repl, Option<AskedName>);

/// A name the person asked for that has not come yet.
struct Awaited {
    /// The conversation, and what it was called when they asked.
    of: Option<String>,
    was: Option<SessionName>,
    console: Console,
    stop: AbortHandle,
}

#[derive(Default)]
pub(super) struct Names {
    asking: JoinSet<Asked>,
    /// The conversations Kael itself is having named.
    unasked: Vec<Option<String>>,
    awaited: Vec<Awaited>,
    /// Kael asked, and has an answer: the session takes the name once it is back.
    named: Vec<Repl>,
    /// The person asked, and there is an answer: whoever stands for the session takes it.
    answered: Vec<(Repl, AskedName)>,
    /// What these used is still to be counted, by the session once it is back.
    spent: Vec<Repl>,
}

impl Names {
    /// Have a copy of `repl` ask a model for the session's first name.
    pub(super) fn name(&mut self, repl: &Repl) {
        let of = repl.engine.conversation_key();
        if repl.engine.guards.privacy.local_only() || self.unasked.contains(&of) || self.awaited.iter().any(|a| a.of == of) {
            return;
        }
        self.unasked.push(of);
        let mut copy = repl.beside();
        self.asking.spawn(async move {
            copy.name_session().await;
            (copy, None)
        });
    }

    /// The person asked for a new name: have a copy of `repl` ask a model for one from the whole
    /// chat. One that is on its way is enough, unless they named the session since.
    pub(super) fn rename(&mut self, repl: &Repl) {
        let of = repl.engine.conversation_key();
        let was = repl.engine.sessions.full_name().cloned();
        if repl.engine.guards.privacy.local_only() {
            return say_no_name(&repl.console, repl.engine.sessions.name(), &local_only());
        }
        if let Some(at) = self.awaited.iter().position(|a| a.of == of) {
            if self.awaited[at].was == was {
                return repl.say_naming();
            }
            self.awaited.remove(at).stop.abort();
        }
        let mut copy = repl.beside();
        let console = copy.console.clone();
        let stop = self.asking.spawn(async move {
            let asked = copy.ask_for_a_name().await;
            (copy, Some(asked))
        });
        self.awaited.push(Awaited { of, was, console, stop });
    }

    /// The next copy that has asked (`None`: it was stopped), or never.
    pub(super) async fn asked(&mut self) -> Option<Asked> {
        match self.asking.join_next().await {
            Some(asked) => asked.ok(),
            None => std::future::pending().await,
        }
    }

    pub(super) fn take(&mut self, asked: Option<Asked>) {
        let Some((copy, asked)) = asked else { return };
        let of = copy.engine.conversation_key();
        match asked {
            None => {
                self.unasked.retain(|u| *u != of);
                self.named.push(copy);
            }
            Some(asked) => {
                let was = copy.engine.sessions.full_name();
                match self.awaited.iter().position(|a| a.of == of && a.was.as_ref() == was) {
                    Some(at) => {
                        self.awaited.remove(at);
                        self.answered.push((copy, asked));
                    }
                    None => self.spent.push(copy),
                }
            }
        }
    }

    /// Give `to`, the session or the copy that stands in for it, the names the person asked for.
    /// `true` when it has a new one.
    pub(super) fn give(&mut self, app: &mut App, to: &mut Repl) -> bool {
        let mut renamed = false;
        for (copy, asked) in self.answered.drain(..) {
            if let Some(NewName::Taken { .. }) = to.take_asked_name(&copy, asked) {
                app.session_name = to.engine.sessions.name().map(String::from);
                renamed = true;
            }
            self.spent.push(copy);
        }
        renamed
    }

    /// The session is back: it takes the names that have come, and counts what they used.
    pub(super) fn settle(&mut self, app: &mut App, repl: &mut Repl) {
        self.give(app, repl);
        for copy in self.spent.drain(..) {
            repl.engine.take_naming_spend(&copy.engine);
        }
        for copy in self.named.drain(..) {
            if let Some(name) = repl.engine.take_name(&copy.engine) {
                app.session_name = Some(name.to_string());
            }
        }
    }

    /// Only local models may be sent anything from now on: none is asked for a name any more, and
    /// a person who waits for one hears of it.
    pub(super) fn keep_private(&mut self) {
        self.asking.abort_all();
        self.unasked.clear();
        for awaited in self.awaited.drain(..) {
            say_no_name(&awaited.console, awaited.was.as_ref().map(SessionName::text), &local_only());
        }
    }

    /// Leave no model running.
    pub(super) async fn end(&mut self) {
        self.asking.shutdown().await;
    }
}

fn local_only() -> NoName {
    NoName::Private("local-only mode is on".into())
}
