//! The copies of the session that ask a model for its name: by itself after an answer, or because
//! the person asked for a new one (`/rename` alone). Nothing waits for them.

use kael_turn::application::engine::{AskedName, NewName, NoName};
use tokio::task::{AbortHandle, Id, JoinSet};

use crate::app::screen_state::App;
use crate::repl::session::Repl;

/// A copy that has asked. No name with it: Kael asked by itself, and the copy holds what came of it.
type Asked = (Repl, Option<AskedName>);

/// What ended: which one, and what it asked for (`None`: it was stopped).
pub(super) type Ended = (Id, Option<Asked>);

/// A name the person asked for that has not come yet, and the conversation it is for.
struct Awaited {
    of: Option<String>,
    asking: AbortHandle,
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
        if repl.engine.guards.privacy.local_only() || self.unasked.contains(&of) || self.awaits(&of) {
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
    /// chat. One that is on its way is enough.
    pub(super) fn rename(&mut self, repl: &Repl) {
        let of = repl.engine.conversation_key();
        if repl.engine.guards.privacy.local_only() {
            return repl.say_no_name(&local_only());
        }
        if self.awaits(&of) {
            return repl.say_naming();
        }
        let mut copy = repl.beside();
        let asking = self.asking.spawn(async move {
            let asked = copy.ask_for_a_name().await;
            (copy, Some(asked))
        });
        self.awaited.push(Awaited { of, asking });
    }

    fn awaits(&self, of: &Option<String>) -> bool {
        self.awaited.iter().any(|a| a.of == *of)
    }

    /// The person names the session of `repl` themselves: the name they asked for before is not
    /// wanted any more.
    pub(super) fn given(&mut self, repl: &Repl) {
        let of = repl.engine.conversation_key();
        self.awaited.retain(|a| {
            if a.of == of {
                a.asking.abort();
            }
            a.of != of
        });
        for (copy, asked) in std::mem::take(&mut self.answered) {
            if copy.engine.conversation_key() == of {
                self.spent.push(copy);
            } else {
                self.answered.push((copy, asked));
            }
        }
    }

    /// The next copy that has asked, or never.
    pub(super) async fn ended(&mut self) -> Ended {
        match self.asking.join_next_with_id().await {
            Some(Ok((id, asked))) => (id, Some(asked)),
            Some(Err(stopped)) => (stopped.id(), None),
            None => std::future::pending().await,
        }
    }

    pub(super) fn take(&mut self, (id, asked): Ended) {
        let awaited = self.awaited.iter().position(|a| a.asking.id() == id).map(|at| self.awaited.remove(at));
        match asked {
            Some((copy, None)) => {
                let of = copy.engine.conversation_key();
                self.unasked.retain(|u| *u != of);
                self.named.push(copy);
            }
            Some((copy, Some(asked))) if awaited.is_some() => self.answered.push((copy, asked)),
            Some((copy, Some(_))) => self.spent.push(copy),
            None => {}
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
    /// the person hears of it when they wait for one for the conversation of `repl`.
    pub(super) fn keep_private(&mut self, repl: &Repl) {
        self.asking.abort_all();
        self.unasked.clear();
        if self.awaits(&repl.engine.conversation_key()) {
            repl.say_no_name(&local_only());
        }
        self.awaited.clear();
    }

    /// Leave no model running.
    pub(super) async fn end(&mut self) {
        self.asking.shutdown().await;
    }
}

fn local_only() -> NoName {
    NoName::Private("local-only mode is on".into())
}

#[cfg(test)]
#[path = "names_tests.rs"]
mod tests;
