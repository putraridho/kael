//! Unsent drafts in the message box, kept for each session while another one is open: a saved
//! session's by its key, and a new session's (which has no key until its first turn) by its
//! folder, so switching sessions never throws typed text away.

use std::collections::HashMap;

/// Whose draft it is.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Slot {
    /// A saved session, by its key.
    Saved(String),
    /// The new session of a folder.
    New(String),
}

impl Slot {
    /// The slot of the session with `key` (none while it is new) in `folder`.
    pub(crate) fn of(key: Option<&str>, folder: &str) -> Self {
        match key {
            Some(k) => Self::Saved(k.to_owned()),
            None => Self::New(folder.to_owned()),
        }
    }
}

/// The drafts of the sessions that aren't open.
#[derive(Debug, Default)]
pub(crate) struct Drafts {
    kept: HashMap<Slot, String>,
}

impl Drafts {
    /// Another session opens: `left`, what the box held for `from`, is kept (unless it's blank)
    /// and the draft kept for `to` comes back. Opening the same session again keeps the box as
    /// it is.
    pub(crate) fn switch(&mut self, from: Slot, left: String, to: &Slot) -> String {
        if from == *to {
            return left;
        }
        if left.trim().is_empty() {
            self.kept.remove(&from);
        } else {
            self.kept.insert(from, left);
        }
        self.kept.remove(to).unwrap_or_default()
    }

    /// The new sessions that hold a draft, as (folder, draft), by folder: the sessions list
    /// keeps a row for each, so the draft can be found again.
    pub(crate) fn new_sessions(&self) -> Vec<(&str, &str)> {
        let mut found: Vec<(&str, &str)> = self
            .kept
            .iter()
            .filter_map(|(slot, text)| match slot {
                Slot::New(folder) => Some((folder.as_str(), text.as_str())),
                Slot::Saved(_) => None,
            })
            .collect();
        found.sort_unstable();
        found
    }
}

/// A draft's first line with words, for the sessions list.
pub(crate) fn first_line(draft: &str) -> &str {
    draft
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(k: &str) -> Slot {
        Slot::Saved(k.into())
    }

    #[test]
    fn a_new_sessions_draft_is_kept_when_another_session_opens() {
        let mut d = Drafts::default();
        let new = Slot::of(None, "/repo");
        let back = d.switch(new.clone(), "half a question".into(), &saved("s1"));
        assert_eq!(back, "", "the saved session had no draft");
        assert_eq!(d.new_sessions(), vec![("/repo", "half a question")]);
        // A new session in that folder brings it back, and it's no longer kept apart.
        let back = d.switch(saved("s1"), String::new(), &new);
        assert_eq!(back, "half a question");
        assert!(d.new_sessions().is_empty());
    }

    #[test]
    fn each_saved_session_keeps_its_own_draft() {
        let mut d = Drafts::default();
        assert_eq!(d.switch(saved("a"), "for a".into(), &saved("b")), "");
        assert_eq!(d.switch(saved("b"), "for b".into(), &saved("a")), "for a");
        assert_eq!(d.switch(saved("a"), "  ".into(), &saved("b")), "for b");
        assert_eq!(d.switch(saved("b"), String::new(), &saved("a")), "", "blank isn't kept");
    }

    #[test]
    fn opening_the_same_session_again_keeps_the_box() {
        let mut d = Drafts::default();
        let new = Slot::of(None, "/repo");
        assert_eq!(d.switch(new.clone(), "typed".into(), &new), "typed");
        assert!(d.new_sessions().is_empty());
    }

    #[test]
    fn new_sessions_are_kept_per_folder() {
        let mut d = Drafts::default();
        d.switch(Slot::of(None, "/b"), "in b".into(), &saved("s"));
        d.switch(Slot::of(None, "/a"), "in a".into(), &saved("s"));
        assert_eq!(d.new_sessions(), vec![("/a", "in a"), ("/b", "in b")]);
    }

    #[test]
    fn the_list_shows_the_first_line_with_words() {
        assert_eq!(first_line("\n  \n  fix the parser\nthen more"), "fix the parser");
        assert_eq!(first_line("   "), "");
    }
}
