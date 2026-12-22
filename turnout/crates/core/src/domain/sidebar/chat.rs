//! One chat as the list shows it, whether it is saved, open in this window, or both.

use std::collections::HashMap;

use super::folder::tidy;
use super::lines::LineId;
use crate::domain::elsewhere::Place;
use crate::domain::live::{ChatId, LiveChat};
use crate::domain::session::{SessionRow, Status};

/// How a draft's line starts: a new chat that was left with words in its message box.
pub const DRAFT: &str = "Draft: ";

/// What a chat is up to, for the mark at the end of its row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Doing {
    /// Nothing: its row shows its age.
    #[default]
    Nothing,
    /// A turn runs.
    Running,
    /// A turn waits for the person.
    NeedsYou,
    /// Its last turn failed.
    Failed,
    /// Its last turn is over.
    Finished,
    /// The person stopped its last turn.
    Stopped,
}

/// A chat of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatLine {
    /// Which line it is.
    pub id: LineId,
    /// Which chat of this window it is, while it's open in it.
    pub live: Option<ChatId>,
    /// The engine's key, once saved.
    pub key: Option<String>,
    /// Its title.
    pub title: String,
    /// The folder it works in.
    pub folder: String,
    /// When it was last saved, or, before that, last did something; in ms since the epoch.
    pub when_ms: u64,
    /// Whether it's pinned.
    pub pinned: bool,
    /// Its tags.
    pub tags: Vec<String>,
    /// Another program that has it open too.
    pub also_open: Option<Place>,
    /// Another program that runs a turn of it now.
    pub runs_in: Option<Place>,
    /// It is the one on screen.
    pub open: bool,
    /// What it's up to.
    pub doing: Doing,
    /// That in a few words ("Step 4", "Wants to run a command").
    pub says: String,
    /// It is a new chat with nothing in it but an unsent message, which is its title here.
    pub draft: bool,
    /// Its message box holds a message that wasn't sent, while another chat is on screen.
    pub unsent: bool,
}

impl ChatLine {
    /// A saved chat that isn't open in this window.
    pub fn saved(row: &SessionRow) -> Self {
        Self {
            id: LineId::Chat(row.key.clone()),
            live: None,
            key: Some(row.key.clone()),
            title: named(&row.title),
            folder: tidy(&row.folder).to_owned(),
            when_ms: row.saved_ms,
            pinned: row.pinned,
            tags: row.tags.clone(),
            also_open: row.also_open,
            runs_in: row.runs_in,
            open: false,
            doing: row.runs_in.map_or(Doing::Nothing, |_| Doing::Running),
            says: row.runs_in.map(runs_there).unwrap_or_default(),
            draft: false,
            unsent: false,
        }
    }

    /// Whether a turn of it runs, here or in another program, waiting for the person or not.
    pub fn busy(&self) -> bool {
        matches!(self.doing, Doing::Running | Doing::NeedsYou)
    }

    /// Whether this window runs a turn of it.
    pub fn runs_here(&self) -> bool {
        self.busy() && self.live.is_some() && self.runs_in.is_none()
    }
}

/// What a chat whose turn runs in `place` is doing.
fn runs_there(place: Place) -> String {
    format!("Running {}", place.phrase())
}

/// `title` as a row shows it: on one line, and never empty.
fn named(title: &str) -> String {
    let one: Vec<&str> = title.split_whitespace().collect();
    if one.is_empty() {
        "Untitled chat".to_owned()
    } else {
        one.join(" ")
    }
}

/// Whether nothing was ever said in it: the new chat a window starts with.
pub fn blank(chat: &LiveChat) -> bool {
    chat.key.is_none() && chat.status == Status::Idle && chat.since_ms == 0
}

/// What `chat` is up to.
pub fn doing(chat: &LiveChat) -> Doing {
    match chat.status {
        Status::Working => Doing::Running,
        Status::NeedsYou => Doing::NeedsYou,
        Status::Failed => Doing::Failed,
        Status::Idle if blank(chat) => Doing::Nothing,
        Status::Idle if chat.line == "Stopped" => Doing::Stopped,
        Status::Idle => Doing::Finished,
    }
}

/// Every chat there is: the saved ones, each with what its open copy is doing, and the open ones
/// that were never saved.
pub fn gather(saved: &[SessionRow], live: &[LiveChat]) -> Vec<ChatLine> {
    let mut all: Vec<ChatLine> = saved.iter().map(ChatLine::saved).collect();
    let at: HashMap<&str, usize> = saved
        .iter()
        .enumerate()
        .map(|(i, r)| (r.key.as_str(), i))
        .collect();
    for chat in live {
        let known = chat.key.as_deref().and_then(|k| at.get(k)).copied();
        let line = match known.and_then(|i| all.get_mut(i)) {
            Some(line) => line,
            None => {
                all.push(ChatLine {
                    id: chat
                        .key
                        .clone()
                        .map_or(LineId::Unsaved(chat.id), LineId::Chat),
                    live: None,
                    key: chat.key.clone(),
                    title: String::new(),
                    folder: tidy(&chat.folder).to_owned(),
                    when_ms: chat.since_ms,
                    pinned: false,
                    tags: Vec::new(),
                    also_open: None,
                    runs_in: None,
                    open: false,
                    doing: Doing::Nothing,
                    says: String::new(),
                    draft: false,
                    unsent: false,
                });
                match all.last_mut() {
                    Some(line) => line,
                    None => continue,
                }
            }
        };
        line.live = Some(chat.id);
        line.title = named(&chat.title);
        line.open = chat.on_screen;
        line.doing = doing(chat);
        line.says.clone_from(&chat.line);
        if line.busy() {
            // One turn at a time: what the store read a moment ago is over.
            line.runs_in = None;
        } else if let Some(place) = line.runs_in {
            line.doing = Doing::Running;
            line.says = runs_there(place);
        }
        if let Some(words) = chat.line.strip_prefix(DRAFT).filter(|_| blank(chat)) {
            line.draft = true;
            line.title = named(words);
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::super::shelf::tests::{live, row};
    use super::*;

    #[test]
    fn an_open_chat_is_one_line_with_its_saved_copy() {
        let mut chat = live(1, Some("b"), Status::Working);
        chat.title = "New name".into();
        let all = gather(&[row("a", "/w/x", 5), row("b", "/w/x", 4)], &[chat]);
        assert_eq!(all.len(), 2);
        assert_eq!(all[1].title, "New name");
        assert_eq!(all[1].doing, Doing::Running);
        assert_eq!(all[1].when_ms, 4, "its age is its last save");
        assert_eq!(all[0].doing, Doing::Nothing);
    }

    #[test]
    fn a_turn_in_another_program_shows_whether_the_chat_is_open_here_or_not() {
        let mut there = row("a", "/w/x", 5);
        there.runs_in = Some(Place::Terminal);
        let all = gather(&[there.clone(), row("b", "/w/x", 4)], &[]);
        assert!(all[0].busy() && !all[0].runs_here() && !all[1].busy());
        let all = gather(&[there.clone()], &[live(1, Some("a"), Status::Idle)]);
        assert_eq!(all[0].doing, Doing::Running);
        assert_eq!(all[0].says, "Running in the terminal");
        assert!(!all[0].runs_here());
        let all = gather(&[there], &[live(1, Some("a"), Status::NeedsYou)]);
        assert_eq!(all[0].doing, Doing::NeedsYou, "what runs here counts first");
        assert!(all[0].runs_here());
    }

    #[test]
    fn a_chat_not_saved_yet_is_there_too() {
        let mut chat = live(7, None, Status::Working);
        chat.since_ms = 9;
        let all = gather(&[], &[chat]);
        assert_eq!(all[0].id, LineId::Unsaved(ChatId(7)));
        assert_eq!(all[0].when_ms, 9);
        assert!(all[0].busy());
    }

    #[test]
    fn a_draft_goes_by_its_words() {
        let mut chat = live(7, None, Status::Idle);
        chat.line = format!("{DRAFT}fix the  parser");
        let all = gather(&[], &[chat]);
        assert!(all[0].draft);
        assert_eq!(all[0].title, "fix the parser");
        assert_eq!(all[0].doing, Doing::Nothing);
    }

    #[test]
    fn a_stopped_chat_is_not_a_finished_one() {
        let mut chat = live(1, Some("a"), Status::Idle);
        assert_eq!(doing(&chat), Doing::Finished);
        chat.line = "Stopped".into();
        assert_eq!(doing(&chat), Doing::Stopped);
    }

    #[test]
    fn a_title_is_one_line_and_never_empty() {
        let mut r = row("a", "/w/x/", 1);
        r.title = " one\n two\t ".into();
        assert_eq!(ChatLine::saved(&r).title, "one two");
        assert_eq!(ChatLine::saved(&r).folder, "/w/x");
        r.title = "  ".into();
        assert_eq!(ChatLine::saved(&r).title, "Untitled chat");
    }
}
