//! The copies of the session that ask a model for its name: by itself after an answer, or because
//! the person asked for a new one (`/rename` alone). Nothing waits for them.

use kael_turn::application::engine::{Chat, NoName};
use tokio::task::{AbortHandle, Id, JoinSet};

use crate::app::screen_state::App;
use crate::repl::session::Repl;

/// What the person's asking for a name came to; `None` when Kael asked by itself, and the copy
/// holds the name.
type Answer = Option<Result<String, NoName>>;

/// What ended: which one, and its copy with the answer (`None`: it was stopped).
pub(super) type Ended = (Id, Option<(Repl, Answer)>);

/// A copy that asks, and the conversation the name is for.
struct Asking {
    of: Chat,
    by_person: bool,
    task: AbortHandle,
}

#[derive(Default)]
pub(super) struct Names {
    tasks: JoinSet<(Repl, Answer)>,
    /// Those whose answer is still wanted.
    asking: Vec<Asking>,
    /// Kael asked, and has an answer: the session takes the name once it is back.
    named: Vec<Repl>,
    /// The person asked, and there is an answer: whoever stands for the session takes it.
    answered: Vec<(Repl, Result<String, NoName>)>,
    /// What these used is still to be counted, by the session once it is back.
    spent: Vec<Repl>,
}

impl Names {
    /// Have a copy of `repl` ask a model for the session's first name.
    pub(super) fn name(&mut self, repl: &Repl) {
        let of = repl.engine.chat();
        if repl.engine.guards.privacy.local_only() || self.asking.iter().any(|a| a.of.is(&of)) {
            return;
        }
        let mut copy = repl.beside();
        let task = self.tasks.spawn(async move {
            copy.name_session().await;
            (copy, None)
        });
        self.asking.push(Asking { of, by_person: false, task });
    }

    /// The person asked for a new name: have a copy of `repl` ask a model for one from the whole
    /// chat. One that is on its way is enough.
    pub(super) fn rename(&mut self, repl: &Repl) {
        let of = repl.engine.chat();
        if repl.engine.guards.privacy.local_only() {
            return repl.say_no_name(&of, &local_only());
        }
        if self.asking.iter().any(|a| a.by_person && a.of.is(&of)) {
            return repl.say_naming();
        }
        let mut copy = repl.beside();
        let task = self.tasks.spawn(async move {
            let answer = copy.ask_for_a_name().await;
            (copy, Some(answer))
        });
        self.asking.push(Asking { of, by_person: true, task });
    }

    /// The person names the session of `repl` themselves: the name they asked for before is not
    /// wanted any more.
    pub(super) fn given(&mut self, repl: &Repl) {
        let of = repl.engine.chat();
        self.asking.retain(|a| {
            let unwanted = a.by_person && a.of.is(&of);
            if unwanted {
                a.task.abort();
            }
            !unwanted
        });
        let (unwanted, wanted): (Vec<_>, Vec<_>) = std::mem::take(&mut self.answered).into_iter().partition(|(copy, _)| copy.engine.chat().is(&of));
        self.answered = wanted;
        self.spent.extend(unwanted.into_iter().map(|(copy, _)| copy));
    }

    /// The next copy that has asked, or never.
    pub(super) async fn ended(&mut self) -> Ended {
        match self.tasks.join_next_with_id().await {
            Some(Ok((id, asked))) => (id, Some(asked)),
            Some(Err(stopped)) => (stopped.id(), None),
            None => std::future::pending().await,
        }
    }

    pub(super) fn take(&mut self, (id, asked): Ended) {
        let wanted = self.asking.iter().position(|a| a.task.id() == id).map(|at| self.asking.remove(at)).is_some();
        match asked {
            Some((copy, None)) => self.named.push(copy),
            Some((copy, Some(answer))) if wanted => self.answered.push((copy, answer)),
            Some((copy, Some(_))) => self.spent.push(copy),
            None => {}
        }
    }

    /// Give `to`, the session or the copy that stands in for it, the names the person asked for.
    pub(super) fn give(&mut self, app: &mut App, to: &mut Repl) {
        for (copy, answer) in self.answered.drain(..) {
            to.take_asked_name(&copy, answer);
            app.session_name = to.engine.sessions.name().map(String::from);
            self.spent.push(copy);
        }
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
    /// the person hears of each one they wait for. `repl` is the session or its copy.
    pub(super) fn keep_private(&mut self, repl: &Repl) {
        for asking in self.asking.drain(..) {
            asking.task.abort();
            if asking.by_person {
                repl.say_no_name(&asking.of, &local_only());
            }
        }
    }

    /// Leave no model running. `true` when the person still waited for a name.
    pub(super) async fn end(&mut self) -> bool {
        self.tasks.shutdown().await;
        !self.answered.is_empty() || self.asking.iter().any(|a| a.by_person)
    }
}

fn local_only() -> NoName {
    NoName::Private("local-only mode is on".into())
}

#[cfg(test)]
#[path = "names_tests.rs"]
mod tests;
