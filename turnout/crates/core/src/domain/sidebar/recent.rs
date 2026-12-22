//! How recently each folder was used, which says where its group goes. A folder moves only when
//! a chat is saved in it: archiving, deleting or bringing one back while the window is open
//! leaves every folder where it is.

use std::collections::HashMap;

use super::folder::tidy;
use crate::domain::session::SessionRow;

/// The newest save seen in each folder, of chats that are gone since too.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recent {
    /// When the saved chats were first looked at: what is saved later is a save, what is older
    /// and only comes back isn't.
    since_ms: Option<u64>,
    saved: HashMap<String, u64>,
}

impl Recent {
    /// Notes the saved chats as they are at `now_ms`.
    pub fn note(&mut self, rows: &[SessionRow], now_ms: u64) {
        if rows.is_empty() {
            return;
        }
        let first = self.since_ms.is_none();
        let since = *self.since_ms.get_or_insert(now_ms);
        // Folders not seen before go by all that is in them now.
        let known: Vec<bool> = rows
            .iter()
            .map(|r| self.saved.contains_key(tidy(&r.folder)))
            .collect();
        for (row, known) in rows.iter().zip(known) {
            if first || !known || row.saved_ms > since {
                let newest = self.saved.entry(tidy(&row.folder).to_owned()).or_default();
                *newest = (*newest).max(row.saved_ms);
            }
        }
    }

    /// The newest save seen in `folder`; `None` for one just opened, with nothing saved in it.
    pub fn of(&self, folder: &str) -> Option<u64> {
        self.saved.get(folder).copied()
    }
}

#[cfg(test)]
mod tests {
    use super::super::shelf::tests::row;
    use super::*;

    fn order(recent: &Recent) -> Vec<&str> {
        let mut folders: Vec<&String> = recent.saved.keys().collect();
        folders.sort_by_key(|f| std::cmp::Reverse(recent.of(f)));
        folders.into_iter().map(String::as_str).collect()
    }

    #[test]
    fn a_folder_keeps_its_place_when_its_newest_chat_goes_and_comes_back() {
        let mut recent = Recent::default();
        let (new, old, other) = (row("a", "/kael", 90), row("b", "/kael/", 10), row("c", "/site", 50));
        recent.note(&[new.clone(), old.clone(), other.clone()], 100);
        assert_eq!(order(&recent), ["/kael", "/site"]);
        recent.note(&[old.clone(), other.clone()], 110);
        assert_eq!(order(&recent), ["/kael", "/site"], "archived");
        recent.note(&[new, old, other], 120);
        assert_eq!(order(&recent), ["/kael", "/site"], "and back");
    }

    #[test]
    fn a_chat_brought_back_moves_no_folder_and_a_save_does() {
        let mut recent = Recent::default();
        recent.note(&[row("a", "/kael", 50), row("c", "/site", 40)], 100);
        // Archived before the window opened, newer than all that shows.
        let back = row("z", "/site", 80);
        recent.note(&[row("a", "/kael", 50), row("c", "/site", 40), back.clone()], 110);
        assert_eq!(order(&recent), ["/kael", "/site"]);
        recent.note(&[row("a", "/kael", 50), row("c", "/site", 130), back], 140);
        assert_eq!(order(&recent), ["/site", "/kael"]);
    }

    #[test]
    fn a_folder_that_only_had_archived_chats_goes_by_the_newest_brought_back() {
        let mut recent = Recent::default();
        recent.note(&[], 5);
        recent.note(&[row("a", "/kael", 50)], 100);
        assert_eq!(recent.of("/site"), None);
        recent.note(&[row("a", "/kael", 50), row("y", "/site", 10), row("z", "/site", 60)], 110);
        assert_eq!(recent.of("/site"), Some(60));
    }
}
