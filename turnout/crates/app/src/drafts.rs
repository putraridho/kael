//! Unsent drafts, the text in the message box and the files attached to it, of the sessions this
//! window doesn't hold: a saved session's by its key, and a new session's (which has no key until
//! its first turn) by its folder, so going to another session never throws typed text away. A
//! session held behind the one on screen keeps its own (see `crate::chats`). All of them outlast
//! the window in a file: see [`crate::draft_file`].

use std::collections::HashMap;

use turnout_core::domain::session::Mode;

/// Whose draft it is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Slot {
    /// A saved session, by its key.
    Saved(String),
    /// The new session of a folder.
    New(String),
    /// A session whose first turn runs, so it has no key yet: its folder, when that turn was asked,
    /// and with what.
    Begun {
        folder: String,
        asked_ms: u64,
        prompt: String,
    },
}

impl Slot {
    /// The slot of the session with `key` (none while nothing was asked in it) in `folder`.
    pub(crate) fn of(key: Option<&str>, folder: &str) -> Self {
        match key {
            Some(k) => Self::Saved(k.to_owned()),
            None => Self::New(folder.to_owned()),
        }
    }
}

/// A message not sent yet.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Draft {
    pub(crate) text: String,
    pub(crate) files: Vec<String>,
    /// The mode it was written in: the chat may be put in a looser one before it is opened again.
    pub(crate) mode: Option<Mode>,
}

impl Draft {
    /// Whether it holds nothing to send.
    pub(crate) fn blank(&self) -> bool {
        self.text.trim().is_empty() && self.files.is_empty()
    }

    /// Puts `more` under what it holds. The mode is then the one that asks more.
    ///
    /// A `!command` goes last, or what is under it would run in the shell with it.
    pub(crate) fn add(&mut self, mut more: Draft) {
        let command = |text: &str| text.trim_start().starts_with('!');
        if command(&self.text) && !more.text.trim().is_empty() && !command(&more.text) {
            std::mem::swap(&mut self.text, &mut more.text);
        }
        if self.text.trim().is_empty() {
            self.text = more.text;
        } else if !more.text.trim().is_empty() {
            self.text.push_str("\n\n");
            self.text.push_str(&more.text);
        }
        self.files.extend(more.files);
        self.mode = match (self.mode, more.mode) {
            (Some(a), Some(b)) => Some(a.stricter(b)),
            (a, b) => a.or(b),
        };
    }
}

/// The drafts of the sessions that aren't held.
#[derive(Debug, Default)]
pub(crate) struct Drafts {
    kept: HashMap<Slot, Draft>,
}

impl Drafts {
    /// Keeps `draft` for `slot`; with a blank one, nothing is kept for it any more.
    pub(crate) fn keep(&mut self, slot: Slot, draft: Draft) {
        if draft.blank() {
            self.kept.remove(&slot);
        } else {
            self.kept.insert(slot, draft);
        }
    }

    /// Hands back what was kept for `slot`, which is open now.
    pub(crate) fn take(&mut self, slot: &Slot) -> Draft {
        self.kept.remove(slot).unwrap_or_default()
    }

    /// Every one, with whose it is.
    pub(crate) fn all(&self) -> impl Iterator<Item = (&Slot, &Draft)> {
        self.kept.iter()
    }

    /// The keys of the saved chats that have a draft kept.
    pub(crate) fn saved_chats(&self) -> impl Iterator<Item = &str> {
        self.kept.keys().filter_map(|slot| match slot {
            Slot::Saved(key) => Some(key.as_str()),
            Slot::New(_) | Slot::Begun { .. } => None,
        })
    }

    /// The new sessions that hold a draft, as (folder, draft), by folder: the sessions list
    /// keeps a row for each, so the draft can be found again. One with only files attached
    /// goes by the first file's name.
    pub(crate) fn new_sessions(&self) -> Vec<(&str, &str)> {
        let mut found: Vec<(&str, &str)> = self
            .kept
            .iter()
            .filter_map(|(slot, draft)| {
                let Slot::New(folder) = slot else { return None };
                let text = match draft.files.first() {
                    Some(file) if draft.text.trim().is_empty() => {
                        file.rsplit(['/', '\\']).next().unwrap_or(file)
                    }
                    _ => draft.text.as_str(),
                };
                Some((folder.as_str(), text))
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

    fn draft(text: &str, files: &[&str]) -> Draft {
        Draft {
            text: text.into(),
            files: files.iter().map(|&f| f.into()).collect(),
            mode: None,
        }
    }

    #[test]
    fn a_new_sessions_draft_comes_back_with_its_files_and_is_listed_meanwhile() {
        let mut d = Drafts::default();
        let new = Slot::of(None, "/repo");
        d.keep(new.clone(), draft("half a question", &["/a.png"]));
        assert_eq!(d.new_sessions(), vec![("/repo", "half a question")]);
        assert_eq!(d.take(&new), draft("half a question", &["/a.png"]));
        assert!(d.new_sessions().is_empty());
        assert_eq!(d.take(&new), Draft::default(), "taken once");
    }

    #[test]
    fn each_saved_session_keeps_its_own_draft_and_a_blank_one_is_dropped() {
        let mut d = Drafts::default();
        d.keep(saved("a"), draft("for a", &[]));
        d.keep(saved("b"), draft("for b", &[]));
        assert!(d.new_sessions().is_empty(), "their rows are the sessions' own");
        assert_eq!(d.take(&saved("a")).text, "for a");
        d.keep(saved("b"), draft("  ", &[]));
        assert_eq!(d.take(&saved("b")).text, "");
    }

    #[test]
    fn new_sessions_are_kept_per_folder_and_files_alone_go_by_name() {
        let mut d = Drafts::default();
        d.keep(Slot::of(None, "/b"), draft("in b", &[]));
        d.keep(Slot::of(None, "/a"), draft("", &["/x/shot.png"]));
        assert_eq!(d.new_sessions(), vec![("/a", "shot.png"), ("/b", "in b")]);
    }

    #[test]
    fn two_drafts_for_one_chat_are_both_kept_in_the_mode_that_asks_more() {
        let mut first = Draft {
            mode: Some(Mode::Auto),
            ..draft("one", &["/a"])
        };
        first.add(Draft {
            mode: Some(Mode::Ask),
            ..draft("two", &["/b"])
        });
        let both = Draft {
            mode: Some(Mode::Ask),
            ..draft("one\n\ntwo", &["/a", "/b"])
        };
        assert_eq!(first, both);
        let mut shell = draft("!npm test", &[]);
        shell.add(draft("then fix what fails", &[]));
        assert_eq!(shell.text, "then fix what fails\n\n!npm test", "no words run in the shell");
        first.add(draft(" ", &[]));
        assert_eq!(first, both, "nothing to add");
    }

    #[test]
    fn the_list_shows_the_first_line_with_words() {
        assert_eq!(first_line("\n  \n  fix the parser\nthen more"), "fix the parser");
        assert_eq!(first_line("   "), "");
    }
}
