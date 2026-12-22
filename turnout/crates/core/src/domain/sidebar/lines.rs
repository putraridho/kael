//! The list, top to bottom: Active, Pinned, then a group for each folder, and the way to the
//! archived chats at the end. A chat is in it once.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use super::chat::{ChatLine, Doing};
use super::folder::{labels, tidy, Label};
use super::shelf::Shelf;
use crate::domain::live::{ChatId, LiveChat};

/// How many chats of a folder show until the person asks for the rest.
pub const NEWEST: usize = 5;

/// A heading that isn't a folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    /// Chats that run, wait, or ended unseen.
    Active,
    /// Chats the person pinned.
    Pinned,
}

impl Section {
    /// Its heading.
    pub fn title(self) -> &'static str {
        match self {
            Section::Active => "Active",
            Section::Pinned => "Pinned",
        }
    }
}

/// Which line of the list, whatever moves around it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LineId {
    /// A heading.
    Heading(Section),
    /// A folder's own line.
    Folder(String),
    /// A saved chat, by its key.
    Chat(String),
    /// A chat of this window that was never saved.
    Unsaved(ChatId),
    /// "Show more" under a folder.
    More(String),
    /// The way to the archived chats.
    Archived,
}

/// A folder's own line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderLine {
    /// Its path.
    pub path: String,
    /// What it is called.
    pub label: Label,
    /// Whether its chats show.
    pub open: bool,
    /// How many of its chats are not shown because it is closed.
    pub hidden: usize,
}

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// A heading.
    Heading(Section),
    /// A folder.
    Folder(FolderLine),
    /// A chat: `tall` with what it is doing on a second line.
    Chat { chat: ChatLine, tall: bool },
    /// Shows the rest of a folder's chats, or (`all`) only the newest again.
    More {
        folder: String,
        hidden: usize,
        all: bool,
    },
    /// Opens the archived chats.
    Archived,
}

impl Line {
    /// Which line it is.
    pub fn id(&self) -> LineId {
        match self {
            Line::Heading(s) => LineId::Heading(*s),
            Line::Folder(f) => LineId::Folder(f.path.clone()),
            Line::Chat { chat, .. } => chat.id.clone(),
            Line::More { folder, .. } => LineId::More(folder.clone()),
            Line::Archived => LineId::Archived,
        }
    }

    /// The chat on it.
    pub fn chat(&self) -> Option<&ChatLine> {
        match self {
            Line::Chat { chat, .. } => Some(chat),
            _ => None,
        }
    }
}

/// What the person did to the folders.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fold {
    /// Folders whose chats are hidden.
    pub closed: HashSet<String>,
    /// Folders that show all their chats, not only the newest.
    pub all: HashSet<String>,
}

/// The list for `chats`: see the module. `live` and `shelf` say which of them are in Active.
pub fn arrange(chats: &[ChatLine], live: &[LiveChat], shelf: &Shelf, fold: &Fold) -> Vec<Line> {
    let rowless: HashSet<ChatId> = live
        .iter()
        .filter(|c| !shelf.has_row(c))
        .map(|c| c.id)
        .collect();
    let mut lines = Vec::new();
    let mut active: Vec<(bool, usize, &ChatLine)> = Vec::new();
    let mut pinned: Vec<&ChatLine> = Vec::new();
    let mut folders: HashMap<&str, Vec<&ChatLine>> = HashMap::new();
    let mut used: HashMap<&str, u64> = HashMap::new();
    for chat in chats {
        // A folder is as recent as the newest save in it, wherever that chat is listed.
        let saved = if chat.key.is_some() { chat.when_ms } else { 0 };
        let newest = used.entry(chat.folder.as_str()).or_default();
        *newest = (*newest).max(saved);
        if chat.live.is_some_and(|id| rowless.contains(&id)) {
            continue;
        }
        if let Some(at) = shelf.place(chat.live) {
            active.push((chat.doing != Doing::NeedsYou, at, chat));
        } else if chat.pinned {
            pinned.push(chat);
        } else {
            folders.entry(chat.folder.as_str()).or_default().push(chat);
        }
    }
    let row = |chat: &ChatLine, tall: bool| Line::Chat {
        chat: chat.clone(),
        tall,
    };
    if !active.is_empty() {
        active.sort_by_key(|(quiet, at, _)| (*quiet, *at));
        lines.push(Line::Heading(Section::Active));
        lines.extend(active.iter().map(|(_, _, c)| row(c, true)));
    }
    let newest_first = |list: &mut Vec<&ChatLine>| {
        list.sort_by(|a, b| {
            // A chat with nothing saved yet is newer than any that has.
            (b.key.is_none(), b.when_ms, &a.title).cmp(&(a.key.is_none(), a.when_ms, &b.title))
        });
    };
    if !pinned.is_empty() {
        newest_first(&mut pinned);
        lines.push(Line::Heading(Section::Pinned));
        lines.extend(pinned.iter().map(|c| row(c, false)));
    }
    let names = labels(used.keys().copied());
    let mut order: Vec<(&str, Vec<&ChatLine>)> = folders.into_iter().collect();
    order.sort_by_key(|(path, _)| {
        let saved = used.get(path).copied().unwrap_or(0);
        // A folder with nothing saved in it yet was just opened.
        (Reverse(if saved == 0 { u64::MAX } else { saved }), *path)
    });
    for (path, mut list) in order {
        newest_first(&mut list);
        let open = !fold.closed.contains(path);
        let all = fold.all.contains(path);
        let (mut shown, mut past) = (Vec::new(), 0);
        for (i, chat) in list.iter().enumerate() {
            if chat.open || (open && (all || i < NEWEST)) {
                shown.push(row(chat, false));
            } else {
                past += 1;
            }
        }
        lines.push(Line::Folder(FolderLine {
            path: path.to_owned(),
            label: names.get(path).cloned().unwrap_or_default(),
            open,
            hidden: if open { 0 } else { past },
        }));
        lines.extend(shown);
        let more = Line::More {
            folder: path.to_owned(),
            hidden: past,
            all,
        };
        if open && (past > 0 || (all && list.len() > NEWEST)) {
            lines.push(more);
        }
    }
    lines
}

/// `shown` as it was laid out, with each chat as it is now in `chats`: what the list shows while
/// the pointer is on it, so nothing moves from under a click. `None` when a line of it is gone,
/// or a folder's name changed: then the list has to be laid out again.
pub fn hold(shown: &[Line], chats: &[ChatLine]) -> Option<Vec<Line>> {
    let by_id: HashMap<&LineId, &ChatLine> = chats.iter().map(|c| (&c.id, c)).collect();
    let by_live: HashMap<ChatId, &ChatLine> =
        chats.iter().filter_map(|c| Some((c.live?, c))).collect();
    let names = labels(chats.iter().map(|c| c.folder.as_str()));
    shown
        .iter()
        .map(|line| match line {
            Line::Chat { chat, tall } => {
                let now = by_id
                    .get(&chat.id)
                    .or_else(|| chat.live.and_then(|id| by_live.get(&id)))?;
                let mut now = (*now).clone();
                // It leaves Active once the list is laid out again; until then it says there how
                // it ended.
                if *tall && now.doing == Doing::Nothing {
                    now.doing = chat.doing;
                    now.says.clone_from(&chat.says);
                }
                Some(Line::Chat {
                    chat: now,
                    tall: *tall,
                })
            }
            Line::Folder(f) => names
                .get(tidy(&f.path))
                .is_some_and(|n| *n == f.label)
                .then(|| line.clone()),
            _ => Some(line.clone()),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::chat::gather;
    use super::super::shelf::tests::{live, row};
    use super::*;
    use crate::domain::session::{SessionRow, Status};

    /// The list in words: "# Active", "[kael]", "title", "title*" when open, "+12".
    fn words(lines: &[Line]) -> Vec<String> {
        lines
            .iter()
            .map(|l| match l {
                Line::Heading(s) => format!("# {}", s.title()),
                Line::Folder(f) => format!(
                    "[{}]{}",
                    f.label.full(),
                    if f.open { String::new() } else { format!(" {}", f.hidden) }
                ),
                Line::Chat { chat, tall } => format!(
                    "{}{}{}",
                    if *tall { "= " } else { "" },
                    chat.title,
                    if chat.open { "*" } else { "" }
                ),
                Line::More { hidden, all, .. } => {
                    if *all { "-".into() } else { format!("+{hidden}") }
                }
                Line::Archived => "archived".into(),
            })
            .collect()
    }

    fn list(saved: &[SessionRow], chats: &[LiveChat], shelf: &mut Shelf, fold: &Fold) -> Vec<Line> {
        shelf.note(chats);
        arrange(&gather(saved, chats), chats, shelf, fold)
    }

    fn eight() -> Vec<SessionRow> {
        (0..8)
            .map(|i| row(&format!("k{i}"), "/w/kael", 100 - i))
            .collect()
    }

    fn opened(id: u64, key: &str, folder: &str) -> LiveChat {
        let mut c = live(id, Some(key), Status::Idle);
        c.title = key.into();
        c.folder = folder.into();
        c.on_screen = true;
        c
    }

    #[test]
    fn folders_go_by_their_newest_chat_and_show_five() {
        let mut saved = eight();
        saved.push(row("s", "/w/site", 500));
        let lines = list(&saved, &[], &mut Shelf::default(), &Fold::default());
        assert_eq!(
            words(&lines),
            ["[site]", "s", "[kael]", "k0", "k1", "k2", "k3", "k4", "+3"]
        );
    }

    #[test]
    fn show_more_shows_them_all_and_can_be_undone() {
        let fold = Fold {
            all: HashSet::from(["/w/kael".to_owned()]),
            ..Fold::default()
        };
        let lines = list(&eight(), &[], &mut Shelf::default(), &fold);
        assert_eq!(lines.len(), 10);
        assert_eq!(words(&lines).last().map(String::as_str), Some("-"));
        let few = &eight()[..5];
        let lines = list(few, &[], &mut Shelf::default(), &fold);
        assert_eq!(lines.len(), 6, "five or fewer have nothing to fold");
    }

    #[test]
    fn opening_a_chat_moves_nothing() {
        let saved = [row("a", "/w/x", 9), row("b", "/w/y", 8), row("c", "/w/y", 7)];
        let mut shelf = Shelf::default();
        let mut new = live(1, None, Status::Idle);
        new.on_screen = true;
        let before = words(&list(&saved, &[new], &mut shelf, &Fold::default()));
        let after = words(&list(
            &saved,
            &[opened(2, "c", "/w/y")],
            &mut shelf,
            &Fold::default(),
        ));
        assert_eq!(before, ["[x]", "a", "[y]", "b", "c"]);
        assert_eq!(after, ["[x]", "a", "[y]", "b", "c*"]);
    }

    #[test]
    fn the_open_chat_shows_past_the_five_and_in_a_closed_folder() {
        let mut shelf = Shelf::default();
        let far = [opened(1, "k7", "/w/kael")];
        let lines = list(&eight(), &far, &mut shelf, &Fold::default());
        assert_eq!(
            words(&lines),
            ["[kael]", "k0", "k1", "k2", "k3", "k4", "k7*", "+2"]
        );
        let closed = Fold {
            closed: HashSet::from(["/w/kael".to_owned()]),
            ..Fold::default()
        };
        let lines = list(&eight(), &far, &mut shelf, &closed);
        assert_eq!(words(&lines), ["[kael] 7", "k7*"]);
    }

    #[test]
    fn active_chats_come_first_the_ones_that_wait_before_the_rest_and_are_listed_once() {
        let mut saved = eight();
        saved[1].pinned = true;
        saved[2].pinned = true;
        let mut runs = live(1, Some("k0"), Status::Working);
        runs.title = "k0".into();
        let mut asks = live(2, Some("k1"), Status::NeedsYou);
        asks.title = "k1".into();
        let mut shelf = Shelf::default();
        shelf.note(std::slice::from_ref(&asks));
        let lines = list(&saved, &[runs, asks], &mut shelf, &Fold::default());
        assert_eq!(
            words(&lines),
            [
                "# Active", "= k1", "= k0", "# Pinned", "k2", "[kael]", "k3", "k4", "k5", "k6",
                "k7"
            ]
        );
    }

    #[test]
    fn a_new_folder_comes_first_and_an_opened_one_stays_in_place() {
        let mut runs = live(1, None, Status::Working);
        runs.folder = "/w/new".into();
        runs.on_screen = true;
        let mut shelf = Shelf::default();
        let mut lines = list(&eight(), &[runs.clone()], &mut shelf, &Fold::default());
        assert_eq!(words(&lines)[..3], ["# Active", "= chat 1*", "[kael]"]);
        // A shell command's chat is never saved: it is in its folder once it's left.
        runs.status = Status::Idle;
        runs.on_screen = false;
        runs.since_ms = 5;
        lines = list(&eight(), &[runs], &mut shelf, &Fold::default());
        assert_eq!(words(&lines)[..3], ["[new]", "chat 1", "[kael]"]);
    }

    #[test]
    fn a_held_list_keeps_its_places_and_takes_what_is_new_in_each_chat() {
        let saved = eight();
        let mut shelf = Shelf::default();
        let before = list(&saved, &[], &mut shelf, &Fold::default());
        let mut runs = live(1, Some("k3"), Status::NeedsYou);
        runs.title = "renamed".into();
        let now = gather(&saved, &[runs]);
        let held = hold(&before, &now).unwrap_or_default();
        assert_eq!(held.len(), before.len());
        assert_eq!(words(&held)[4], "renamed");
        assert_eq!(held[4].chat().map(|c| c.doing), Some(Doing::NeedsYou));
        assert_eq!(hold(&before, &now[1..]), None, "a chat that's gone isn't kept");
    }

    #[test]
    fn a_held_chat_in_active_goes_on_saying_how_it_ended() {
        let mut shelf = Shelf::default();
        let mut ended = opened(1, "k0", "/w/kael");
        ended.unseen = true;
        ended.line = "Stopped".into();
        let shown = list(&eight(), &[ended], &mut shelf, &Fold::default());
        let held = hold(&shown, &gather(&eight(), &[])).unwrap_or_default();
        let first = held.get(1).and_then(Line::chat);
        assert_eq!(first.map(|c| (c.doing, c.open)), Some((Doing::Stopped, false)));
    }

    #[test]
    fn a_held_new_chat_is_followed_when_it_is_first_saved() {
        let mut new = live(4, None, Status::Working);
        let shown = list(&[], std::slice::from_ref(&new), &mut Shelf::default(), &Fold::default());
        new.key = Some("k".into());
        let held = hold(&shown, &gather(&[row("k", "/w/x", 1)], &[new])).unwrap_or_default();
        assert_eq!(held.get(1).map(Line::id), Some(LineId::Chat("k".into())));
    }
}
