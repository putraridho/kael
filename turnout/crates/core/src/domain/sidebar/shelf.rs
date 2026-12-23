//! The Active section's memory: a chat goes in when it runs, waits for the person, or ended while
//! they were elsewhere, and leaves only once it has been seen and another chat is on screen, so
//! nothing moves while the person reads.

use super::chat::{blank, DRAFT};
use crate::domain::live::{ChatId, LiveChat};
use crate::domain::session::Status;

/// The chats in Active, and the new ones that have a row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shelf {
    /// The last one in first.
    active: Vec<ChatId>,
    /// New chats that had a row while another was on screen (one with a draft): they keep it
    /// when they are opened.
    rows: Vec<ChatId>,
}

/// Whether it is a new chat left with an unsent message.
fn drafted(chat: &LiveChat) -> bool {
    blank(chat) && !chat.on_screen && chat.line.starts_with(DRAFT)
}

impl Shelf {
    /// Notes how the open chats are now.
    pub fn note(&mut self, live: &[LiveChat]) {
        let wants = |c: &LiveChat| matches!(c.status, Status::Working | Status::NeedsYou) || c.unseen;
        self.active
            .retain(|id| live.iter().any(|c| c.id == *id && (wants(c) || c.on_screen)));
        for chat in live.iter().filter(|c| wants(c)) {
            if !self.active.contains(&chat.id) {
                self.active.insert(0, chat.id);
            }
        }
        self.rows
            .retain(|id| live.iter().any(|c| c.id == *id && blank(c)));
        for chat in live.iter().filter(|c| drafted(c)) {
            if !self.rows.contains(&chat.id) {
                self.rows.push(chat.id);
            }
        }
    }

    /// Its place in Active, if it is there.
    pub fn place(&self, id: Option<ChatId>) -> Option<usize> {
        let id = id?;
        self.active.iter().position(|a| *a == id)
    }

    /// Whether the open chat `chat` has a row. The empty chat a window or the + button starts
    /// has none until something is sent: opening a chat would otherwise take a row away above
    /// the one pressed.
    pub fn has_row(&self, chat: &LiveChat) -> bool {
        !blank(chat) || self.rows.contains(&chat.id)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::domain::session::SessionRow;

    pub(crate) fn live(id: u64, key: Option<&str>, status: Status) -> LiveChat {
        LiveChat {
            id: ChatId(id),
            key: key.map(str::to_owned),
            title: format!("chat {id}"),
            folder: "/w/x".into(),
            status,
            line: String::new(),
            on_screen: false,
            unseen: false,
            since_ms: 0,
        }
    }

    pub(crate) fn row(key: &str, folder: &str, saved_ms: u64) -> SessionRow {
        SessionRow {
            key: key.into(),
            title: key.into(),
            folder: folder.into(),
            saved_ms,
            turns: 1,
            pinned: false,
            tags: Vec::new(),
            also_open: None,
            runs_in: None,
        }
    }

    fn on_screen(mut chat: LiveChat) -> LiveChat {
        chat.on_screen = true;
        chat
    }

    #[test]
    fn a_finished_chat_stays_until_another_is_on_screen() {
        let mut shelf = Shelf::default();
        shelf.note(&[on_screen(live(1, Some("a"), Status::Working))]);
        assert_eq!(shelf.place(Some(ChatId(1))), Some(0));
        let done = live(1, Some("a"), Status::Idle);
        shelf.note(&[on_screen(done.clone())]);
        assert_eq!(shelf.place(Some(ChatId(1))), Some(0), "still being read");
        shelf.note(&[done, on_screen(live(2, Some("b"), Status::Idle))]);
        assert_eq!(shelf.place(Some(ChatId(1))), None);
        assert_eq!(shelf.place(Some(ChatId(2))), None, "opening is no activity");
    }

    #[test]
    fn one_that_ended_elsewhere_stays_until_it_is_seen_and_left() {
        let mut shelf = Shelf::default();
        let mut ended = live(1, Some("a"), Status::Failed);
        ended.unseen = true;
        let other = live(2, Some("b"), Status::Idle);
        shelf.note(&[ended.clone(), on_screen(other.clone())]);
        assert_eq!(shelf.place(Some(ChatId(1))), Some(0));
        ended.unseen = false;
        shelf.note(&[on_screen(ended.clone()), other.clone()]);
        assert_eq!(shelf.place(Some(ChatId(1))), Some(0));
        shelf.note(&[ended, on_screen(other)]);
        assert_eq!(shelf.place(Some(ChatId(1))), None);
    }

    #[test]
    fn the_last_one_in_is_first_and_stays_in_place() {
        let mut shelf = Shelf::default();
        let (a, b) = (
            live(1, Some("a"), Status::Working),
            live(2, Some("b"), Status::Working),
        );
        shelf.note(std::slice::from_ref(&a));
        shelf.note(&[a.clone(), b.clone()]);
        shelf.note(&[b, a]);
        assert_eq!(shelf.place(Some(ChatId(2))), Some(0));
        assert_eq!(shelf.place(Some(ChatId(1))), Some(1));
        assert_eq!(shelf.place(None), None);
    }

    #[test]
    fn an_empty_new_chat_has_no_row_but_a_draft_keeps_its_own() {
        let mut shelf = Shelf::default();
        let new = on_screen(live(1, None, Status::Idle));
        shelf.note(std::slice::from_ref(&new));
        assert!(!shelf.has_row(&new));
        let mut left = live(1, None, Status::Idle);
        shelf.note(std::slice::from_ref(&left));
        assert!(!shelf.has_row(&left), "left with nothing in it, it is no chat");
        left.line = format!("{DRAFT}fix it");
        shelf.note(std::slice::from_ref(&left));
        assert!(shelf.has_row(&left));
        shelf.note(std::slice::from_ref(&new));
        assert!(shelf.has_row(&new), "opened again it stays where it was");
    }
}
