//! What auto mode skipped in the conversation that is open, for `/skipped`: the list, and the one
//! call the person allowed from it. Kept in memory only.

use std::sync::{Arc, Mutex, PoisonError};

use kael_approval::domain::auto_skip::Skipped;
use kael_approval::domain::permission_request::PermissionRequest;

#[derive(Debug, Default)]
struct List {
    /// Each with its number, oldest first.
    rows: Vec<(usize, Skipped)>,
    /// The highest number given so far. None is given twice while Kael runs, so a `/skipped 2` that
    /// waited in the queue is still what the person read next to the 2, or nothing.
    last: usize,
    /// The number of the call that may run once.
    allowed: Option<usize>,
    /// The call that did, until its turn is over.
    ran: Option<Skipped>,
    /// Its yes also covered a second time without the CLI's sandbox, which had stopped it.
    retried: bool,
    /// How many of the oldest had to make room.
    dropped: usize,
    /// The call the person was shown whole, to say yes to by asking for it once more.
    shown: Option<usize>,
}

/// How many calls are kept: a night of them, and not more than a person can look through.
const KEPT: usize = 200;

/// Shared by a session and the copies that answer commands while it runs a turn.
#[derive(Debug, Clone, Default)]
pub struct Skips(Arc<Mutex<List>>);

impl Skips {
    fn with<T>(&self, f: impl FnOnce(&mut List) -> T) -> T {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Another conversation is open: nothing skipped, and nothing allowed. The copies of the one
    /// that was left keep theirs.
    pub(super) fn leave(&mut self) {
        let last = self.with(|list| list.last);
        *self = Self(Arc::new(Mutex::new(List { last, ..List::default() })));
    }

    /// Put `skipped` on the list, unless the same is there already.
    pub fn add(&self, skipped: Skipped) {
        self.with(|list| {
            if !list.rows.iter().any(|(_, there)| *there == skipped) {
                list.last += 1;
                list.rows.push((list.last, skipped));
                let too_many = list.rows.len().saturating_sub(KEPT);
                list.rows.drain(..too_many);
                list.dropped += too_many;
            }
        });
    }

    /// Call `number` is on the screen, all of it. `true` when it was already the last time.
    pub fn show_whole(&self, number: usize) -> bool {
        self.with(|list| list.shown.replace(number) == Some(number))
    }

    /// Whether `number` was the last call to be shown whole ([`Skips::show_whole`]). Once: a later
    /// yes to it needs a look again.
    pub fn was_shown_whole(&self, number: usize) -> bool {
        self.with(|list| list.shown.take_if(|shown| *shown == number).is_some())
    }

    /// How many the list has no room for any more, the oldest ones.
    pub fn dropped(&self) -> usize {
        self.with(|list| list.dropped)
    }

    /// The list, each with its number, newest last.
    pub fn rows(&self) -> Vec<(usize, Skipped)> {
        self.with(|list| list.rows.clone())
    }

    pub fn get(&self, number: usize) -> Option<Skipped> {
        self.with(|list| list.rows.iter().find(|(n, _)| *n == number).map(|(_, skipped)| skipped.clone()))
    }

    /// The person allows call `number` once, until [`Skips::end_pass`]. `None` when it is not on
    /// the list, or cannot run from it.
    pub fn allow(&self, number: usize) -> Option<Skipped> {
        self.with(|list| {
            let skipped = list.rows.iter().find(|(n, skipped)| *n == number && skipped.can_run())?.1.clone();
            list.allowed = Some(number);
            Some(skipped)
        })
    }

    /// Whether the person allowed this very call. The first time only: it is used up, and off the
    /// list. When the CLI's own sandbox stops the call then, the same yes covers one more time
    /// without it, for that is what they allowed.
    pub(super) fn passes(&self, req: &PermissionRequest) -> bool {
        self.with(|list| {
            if req.is_sandbox_retry() && list.ran.as_ref().is_some_and(|ran| ran.is_call(req)) {
                return !std::mem::replace(&mut list.retried, true);
            }
            let Some(at) = list.rows.iter().position(|(n, skipped)| list.allowed == Some(*n) && skipped.is_call(req)) else { return false };
            (list.ran, list.retried, list.allowed) = (Some(list.rows.remove(at).1), false, None);
            true
        })
    }

    /// Whether `req` is the call that ran with the person's yes in this turn.
    pub(super) fn ran_already(&self, req: &PermissionRequest) -> bool {
        self.with(|list| list.ran.as_ref().is_some_and(|ran| ran.is_call(req)))
    }

    /// The turn that was to make the allowed call is over: a yes does not wait for some later one.
    pub fn end_pass(&self) {
        self.with(|list| (list.allowed, list.ran) = (None, None));
    }

    /// Empty the list, and how many were on it.
    pub fn clear(&self) -> usize {
        self.with(|list| {
            (list.allowed, list.dropped) = (None, 0);
            std::mem::take(&mut list.rows).len()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_approval::domain::auto_skip::{Refusal, Why};
    use kael_approval::domain::tool_input::{InputValue, ToolInput};

    fn call(command: &str) -> PermissionRequest {
        PermissionRequest { id: "1".into(), tool: "Bash".into(), summary: command.into(), input: ToolInput::from_fields(vec![("command".into(), InputValue::Text(command.into()))]), blocked_path: None }
    }

    fn skipped(command: &str) -> Skipped {
        Skipped::of(&call(command), &Refusal::new(Why::CannotUndo, "cannot be undone"))
    }

    fn numbers(skips: &Skips) -> Vec<usize> {
        skips.rows().iter().map(|(n, _)| *n).collect()
    }

    #[test]
    fn an_allowed_call_passes_once_and_leaves_the_list() {
        let skips = Skips::default();
        for command in ["a", "b", "a"] {
            skips.add(skipped(command));
        }
        assert_eq!(numbers(&skips), [1, 2], "the same call is listed once");
        assert!(!skips.passes(&call("b")), "nobody allowed it");
        assert_eq!(skips.allow(2), Some(skipped("b")));
        assert!(!skips.passes(&call("a")) && !skips.passes(&call("b --more")), "only that very call");
        assert!(skips.passes(&call("b")));
        assert!(!skips.passes(&call("b")), "once");
        assert_eq!(numbers(&skips), [1]);
    }

    #[test]
    fn a_yes_covers_the_one_retry_without_the_sandbox() {
        use kael_approval::domain::auto_skip::ASKED_AGAIN;
        let again = |command: &str| {
            let input = ToolInput::from_fields(vec![("command".into(), InputValue::Text(command.into())), (ASKED_AGAIN.into(), InputValue::Text("the sandbox stopped it".into()))]);
            PermissionRequest { input, ..call(command) }
        };
        let skips = Skips::default();
        skips.add(skipped("a"));
        assert!(!skips.passes(&again("a")), "nobody allowed it");
        skips.allow(1);
        assert!(skips.passes(&call("a")) && !skips.passes(&again("b")));
        assert!(skips.passes(&again("a")));
        assert!(!skips.passes(&again("a")) && !skips.passes(&call("a")), "once");
        assert!(skips.ran_already(&call("a")) && !skips.ran_already(&call("b")));
        skips.end_pass();
        assert!(!skips.passes(&again("a")) && !skips.ran_already(&call("a")));
    }

    #[test]
    fn the_list_keeps_the_newest() {
        let skips = Skips::default();
        for n in 0..KEPT + 5 {
            skips.add(skipped(&n.to_string()));
        }
        assert_eq!((skips.rows().len(), skips.rows()[0].0, skips.dropped()), (KEPT, 6, 5));
        skips.clear();
        assert_eq!(skips.dropped(), 0);
    }

    #[test]
    fn a_yes_ends_with_its_turn_with_clear_and_with_the_conversation() {
        for end in [Skips::end_pass as fn(&Skips), |s| { s.clear(); }] {
            let skips = Skips::default();
            skips.add(skipped("a"));
            skips.allow(1);
            end(&skips);
            assert!(!skips.passes(&call("a")));
        }
        let mut skips = Skips::default();
        skips.add(skipped("a"));
        skips.allow(1);
        let copy = skips.clone();
        skips.leave();
        assert!(!skips.passes(&call("a")) && skips.rows().is_empty());
        assert_eq!(numbers(&copy), [1], "the copy of the conversation that was left keeps its own");
        skips.add(skipped("b"));
        assert_eq!(numbers(&skips), [2], "no number means two things");
        assert_eq!(skips.allow(1), None);
    }

    #[test]
    fn what_cannot_run_from_the_list_is_not_allowed() {
        let skips = Skips::default();
        skips.add(Skipped::request("linear", "Sign in"));
        skips.add(skipped("a").by_worker("Release"));
        assert_eq!((skips.allow(1), skips.allow(2)), (None, None));
        assert_eq!(numbers(&skips), [1, 2]);
    }
}
