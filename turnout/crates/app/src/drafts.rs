//! Unsent drafts, the text in the message box and the files attached to it, of the sessions this
//! window doesn't hold: a saved session's by its key, and a new session's (which has no key until
//! its first turn) by its folder, so going to another session never throws typed text away. A
//! session held behind the one on screen keeps its own (see `crate::chats`).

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

/// A message not sent yet.
#[derive(Debug, Default)]
struct Draft {
    text: String,
    files: Vec<String>,
}

/// The drafts of the sessions that aren't held.
#[derive(Debug, Default)]
pub(crate) struct Drafts {
    kept: HashMap<Slot, Draft>,
}

impl Drafts {
    /// Keeps `text` and `files` for `slot`; with neither, nothing is kept for it any more.
    pub(crate) fn keep(&mut self, slot: Slot, text: String, files: Vec<String>) {
        if text.trim().is_empty() && files.is_empty() {
            self.kept.remove(&slot);
        } else {
            self.kept.insert(slot, Draft { text, files });
        }
    }

    /// Hands back what was kept for `slot`, which is open now.
    pub(crate) fn take(&mut self, slot: &Slot) -> (String, Vec<String>) {
        let draft = self.kept.remove(slot).unwrap_or_default();
        (draft.text, draft.files)
    }

    /// The keys of the saved chats that have a draft kept.
    pub(crate) fn saved_chats(&self) -> impl Iterator<Item = &str> {
        self.kept.keys().filter_map(|slot| match slot {
            Slot::Saved(key) => Some(key.as_str()),
            Slot::New(_) => None,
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

    #[test]
    fn a_new_sessions_draft_comes_back_with_its_files_and_is_listed_meanwhile() {
        let mut d = Drafts::default();
        let new = Slot::of(None, "/repo");
        d.keep(new.clone(), "half a question".into(), vec!["/a.png".into()]);
        assert_eq!(d.new_sessions(), vec![("/repo", "half a question")]);
        assert_eq!(d.take(&new), ("half a question".into(), vec!["/a.png".into()]));
        assert!(d.new_sessions().is_empty());
        assert_eq!(d.take(&new), Default::default(), "taken once");
    }

    #[test]
    fn each_saved_session_keeps_its_own_draft_and_a_blank_one_is_dropped() {
        let mut d = Drafts::default();
        d.keep(saved("a"), "for a".into(), vec![]);
        d.keep(saved("b"), "for b".into(), vec![]);
        assert!(d.new_sessions().is_empty(), "their rows are the sessions' own");
        assert_eq!(d.take(&saved("a")).0, "for a");
        d.keep(saved("b"), "  ".into(), vec![]);
        assert_eq!(d.take(&saved("b")).0, "");
    }

    #[test]
    fn new_sessions_are_kept_per_folder_and_files_alone_go_by_name() {
        let mut d = Drafts::default();
        d.keep(Slot::of(None, "/b"), "in b".into(), vec![]);
        d.keep(Slot::of(None, "/a"), String::new(), vec!["/x/shot.png".into()]);
        assert_eq!(d.new_sessions(), vec![("/a", "shot.png"), ("/b", "in b")]);
    }

    #[test]
    fn the_list_shows_the_first_line_with_words() {
        assert_eq!(first_line("\n  \n  fix the parser\nthen more"), "fix the parser");
        assert_eq!(first_line("   "), "");
    }
}
