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
}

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
            }
        });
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
    /// list.
    pub(super) fn passes(&self, req: &PermissionRequest) -> bool {
        self.with(|list| {
            let Some(at) = list.rows.iter().position(|(n, skipped)| list.allowed == Some(*n) && skipped.is_call(req)) else { return false };
            list.rows.remove(at);
            list.allowed = None;
            true
        })
    }

    /// The turn that was to make the allowed call is over: a yes does not wait for some later one.
    pub fn end_pass(&self) {
        self.with(|list| list.allowed = None);
    }

    /// Empty the list, and how many were on it.
    pub fn clear(&self) -> usize {
        self.with(|list| {
            list.allowed = None;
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
