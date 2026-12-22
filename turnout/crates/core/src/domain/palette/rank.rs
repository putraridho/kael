//! What Cmd-K shows, and in what order. Everything known at once (names and commands) comes
//! first; what the store finds a moment later goes under it, so nothing on screen moves for it.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

use super::commands::{Action, Entry, Group};
use super::find::{fit, folded, nearly, starts_one, Fit, Hit, Said, Words};
use crate::domain::sidebar::folder::Label;
use crate::domain::sidebar::{ChatLine, Doing, LineId};

/// How many chats show before anything is typed.
const FIRST: usize = 8;

/// The most chats found by name that show, and the most by what was said in them.
pub const MOST: usize = 30;

/// A chat found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The chat.
    pub chat: ChatLine,
    /// The tag that answers, when neither its title nor its folder has the word.
    pub tag: Option<String>,
    /// Where the words were said, when that is what answers.
    pub said: Option<Said>,
}

/// A row, whatever comes and goes around it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowId {
    Chat(LineId),
    Command(Action),
}

/// A row to pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Chat(Found),
    /// A command, and the words typed after its name, if it takes some.
    Command(Entry, Option<String>),
}

impl Row {
    /// Which row it is.
    pub fn id(&self) -> RowId {
        match self {
            Row::Chat(found) => RowId::Chat(found.chat.id.clone()),
            Row::Command(entry, _) => RowId::Command(entry.action),
        }
    }
}

/// The names of a chat as a search compares them.
#[derive(Debug, Clone)]
struct Names {
    chat: ChatLine,
    title: String,
    folder: String,
    tags: Vec<String>,
}

/// Every chat there is to find by its names, read once so that a keystroke only compares.
#[derive(Debug, Clone, Default)]
pub struct Index {
    chats: Vec<Names>,
}

/// What a chat's names say to a search.
enum Named {
    Title(Fit),
    /// Its folder or a tag has a word that the title hasn't; the tag, when the folder hasn't
    /// it either.
    Folder(Option<String>),
}

impl Names {
    fn of(chat: &ChatLine, names: &HashMap<String, Label>) -> Self {
        Self {
            title: folded(&chat.title),
            folder: folded(&names.get(&chat.folder).map(Label::full).unwrap_or_default()),
            tags: chat.tags.iter().map(|t| folded(t)).collect(),
            chat: chat.clone(),
        }
    }

    fn answer(&self, words: &Words) -> Option<Named> {
        if let Some(fit) = fit(words, &self.title) {
            return Some(Named::Title(fit));
        }
        let mut tagged = None;
        for word in words.iter() {
            if self.title.contains(word) || self.folder.contains(word) {
                continue;
            }
            let at = self.tags.iter().position(|t| t.contains(word))?;
            tagged = tagged.or_else(|| self.chat.tags.get(at).cloned());
        }
        Some(Named::Folder(tagged))
    }

    fn found(&self, tag: Option<String>, said: Option<Said>) -> Found {
        Found {
            chat: self.chat.clone(),
            tag,
            said,
        }
    }
}

impl Index {
    /// The index of `chats`, whose folders are called `names`.
    pub fn new<'a>(
        chats: impl IntoIterator<Item = &'a ChatLine>,
        names: &HashMap<String, Label>,
    ) -> Self {
        Self {
            chats: chats.into_iter().map(|c| Names::of(c, names)).collect(),
        }
    }

    /// The chat as it is now, if there still is one.
    pub fn chat(&self, was: &ChatLine) -> Option<&ChatLine> {
        // One saved since goes by its key now.
        let same = |c: &&ChatLine| c.id == was.id || (c.live.is_some() && c.live == was.live);
        self.chats.iter().map(|n| &n.chat).find(same)
    }
}

/// How soon a chat is wanted before anything is typed: one that waits for the person, one that
/// ended behind their back, one that runs, any other.
fn wanted(chat: &ChatLine) -> u8 {
    match chat.doing {
        Doing::NeedsYou => 0,
        Doing::Finished | Doing::Failed => 1,
        Doing::Running => 2,
        Doing::Stopped | Doing::Nothing => 3,
    }
}

/// What shows before anything is typed: the chats most likely wanted, without the one on screen,
/// then the commands, the ones that aren't about this chat first.
pub fn before_typing(index: &Index, offered: &[Entry]) -> Vec<Row> {
    let mut chats: Vec<&Names> = index.chats.iter().filter(|n| !n.chat.open).collect();
    chats.sort_by_key(|n| (wanted(&n.chat), Reverse(n.chat.when_ms)));
    let chats = chats.into_iter().take(FIRST).map(|n| Row::Chat(n.found(None, None)));
    let of = |app: bool| {
        let these = offered.iter().filter(move |e| (e.group == Group::App) == app);
        these.map(|e| Row::Command(*e, None))
    };
    chats.chain(of(true)).chain(of(false)).collect()
}

/// How a command answers a search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Asked {
    /// Its whole name is typed.
    ByName,
    /// Its name or its label starts with what is typed.
    Starts,
    /// The words are in what it says.
    Words,
}

fn asked(entry: &Entry, words: &Words) -> Option<Asked> {
    /// So many letters of a name are meant for it; fewer start half of the words there are.
    const MEANT: usize = 3;
    let phrase = words.phrase();
    // As the message box takes them.
    let name = phrase.strip_prefix('/').unwrap_or(&phrase);
    let label = folded(entry.label);
    if name.is_empty() {
        return Some(Asked::Words);
    }
    if entry.names().any(|n| n == name) {
        return Some(Asked::ByName);
    }
    let long = name.chars().count() >= MEANT;
    let labelled = (long || !entry.careful) && label.starts_with(name);
    if labelled || (long && entry.names().any(|n| n.starts_with(name))) {
        return Some(Asked::Starts);
    }
    let all = format!("{label} {} {}", folded(entry.hint), entry.slug);
    let there = !entry.careful && words.iter().all(|w| starts_one(w, &all));
    there.then_some(Asked::Words)
}

/// The words after "rename" in `query`: the new title.
fn new_title(query: &str) -> Option<String> {
    let (name, title) = query.trim().split_once(char::is_whitespace)?;
    let name = name.strip_prefix('/').unwrap_or(name);
    name.eq_ignore_ascii_case("rename").then(|| title.trim().to_owned())
}

/// What answers `query`, best first: a command typed by its name; the chats with it in their
/// titles, the ones that start with it first; in their folders and tags; other commands; then
/// what the store found in what was said (`hits`). The newest first in each, and the chat on
/// screen after the others. `waiting`: the store still looks, and `hits` are for the words typed
/// before, of which only those that hold the new ones too stay.
///
/// Only once the store has answered, and with nothing at all, come names that are nearly it.
pub fn typed(
    index: &Index,
    offered: &[Entry],
    query: &str,
    hits: &[Hit],
    waiting: bool,
) -> Vec<Row> {
    let words = Words::of(query);
    let newest = |n: &Names| Reverse(n.chat.when_ms);
    let (mut titles, mut folders) = (Vec::new(), Vec::new());
    for names in &index.chats {
        match names.answer(&words) {
            Some(Named::Title(fit)) => titles.push((fit, names)),
            Some(Named::Folder(tag)) => folders.push((tag, names)),
            None => {}
        }
    }
    titles.sort_by_key(|(fit, n)| (n.chat.open, *fit, newest(n)));
    folders.sort_by_key(|(_, n)| (n.chat.open, newest(n)));

    let mut commands: Vec<(Asked, &Entry)> =
        offered.iter().filter_map(|e| Some((asked(e, &words)?, e))).collect();
    commands.sort_by_key(|(asked, _)| *asked);
    let rename = offered.iter().find(|e| e.action == Action::Rename);
    let rename = rename.and_then(|e| Some(Row::Command(*e, Some(new_title(query)?))));
    let row = |(_, e): &(Asked, &Entry)| Row::Command(**e, None);
    let named = commands.iter().filter(|(asked, _)| *asked != Asked::Words).map(row);
    let others = commands.iter().filter(|(asked, _)| *asked == Asked::Words).map(row);

    let mut rows: Vec<Row> = named.collect();
    let titles = titles.into_iter().map(|(_, n)| n.found(None, None));
    let folders = folders.into_iter().map(|(tag, n)| n.found(tag, None));
    rows.extend(titles.chain(folders).take(MOST).map(Row::Chat));
    // Under any chat of that name: "rename token" may look for one called "Rename Token".
    rows.extend(rename);
    rows.extend(others);
    rows.extend(said(index, &words, hits, waiting, &rows));
    if rows.is_empty() && !waiting {
        rows = near(index, offered, &words);
    }
    rows
}

/// The chats of `hits` that aren't among `rows`: the ones with the words in their titles first,
/// which are older than those the index knows.
fn said(index: &Index, words: &Words, hits: &[Hit], waiting: bool, rows: &[Row]) -> Vec<Row> {
    let listed: HashSet<&LineId> = rows
        .iter()
        .filter_map(|r| match r {
            Row::Chat(found) => Some(&found.chat.id),
            Row::Command(..) => None,
        })
        .collect();
    let known: HashMap<&str, &ChatLine> = index
        .chats
        .iter()
        .filter_map(|n| Some((n.chat.key.as_deref()?, &n.chat)))
        .collect();
    let mut found: Vec<(bool, Found)> = hits
        .iter()
        .filter_map(|hit| {
            let mut said = hit.said.clone();
            if waiting {
                let said = said.as_mut()?;
                said.marks = words.marks(&said.text)?;
            }
            let chat = known.get(hit.row.key.as_str()).map(|c| (*c).clone());
            let chat = chat.unwrap_or_else(|| ChatLine::saved(&hit.row));
            if listed.contains(&chat.id) {
                return None;
            }
            let titled = fit(words, &folded(&chat.title)).is_some();
            let said = said.filter(|_| !titled);
            Some((titled, Found { chat, tag: None, said }))
        })
        .collect();
    found.sort_by_key(|(titled, f)| (f.chat.open, !titled, Reverse(f.chat.when_ms)));
    found.into_iter().take(MOST).map(|(_, f)| Row::Chat(f)).collect()
}

/// What the person may have meant when nothing answers: see [`nearly`].
fn near(index: &Index, offered: &[Entry], words: &Words) -> Vec<Row> {
    let mut chats: Vec<&Names> = index.chats.iter().filter(|n| nearly(words, &n.title)).collect();
    chats.sort_by_key(|n| (n.chat.open, Reverse(n.chat.when_ms)));
    let chats = chats.into_iter().take(MOST).map(|n| Row::Chat(n.found(None, None)));
    let commands = offered.iter().filter(|e| {
        !e.careful && (nearly(words, &folded(e.label)) || nearly(words, e.slug))
    });
    chats.chain(commands.map(|e| Row::Command(*e, None))).collect()
}

/// `rows`, that the store has just added to, with nothing new over the picked one: what stood
/// over it in `was` stays over it, and what is new goes under it.
pub fn under_pick(rows: Vec<Row>, was: &[Row], picked: &RowId) -> Vec<Row> {
    let Some(at) = was.iter().position(|r| r.id() == *picked) else {
        return rows;
    };
    let over: Vec<RowId> = was[..=at].iter().map(Row::id).collect();
    let (stay, mut under): (Vec<Row>, Vec<Row>) =
        rows.into_iter().partition(|r| over.contains(&r.id()));
    let mut all: Vec<Row> = was[..=at]
        .iter()
        .filter_map(|old| {
            let now = stay.iter().find(|r| r.id() == old.id()).cloned();
            // The pick itself was found for these words, whatever the store says now.
            now.or_else(|| (old.id() == *picked).then(|| old.clone()))
        })
        .collect();
    all.append(&mut under);
    all
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::commands::{offered, State};
    use super::*;
    use crate::domain::session::SessionRow;
    use crate::domain::sidebar::folder::labels;
    use crate::domain::sidebar::shelf::tests::row;

    pub(crate) fn chat(key: &str, title: &str, folder: &str, when: u64) -> ChatLine {
        let mut r = row(key, folder, when);
        r.title = title.into();
        ChatLine::saved(&r)
    }

    pub(crate) fn hit(row: SessionRow, text: &str) -> Hit {
        Hit {
            row,
            said: Some(Said { text: text.into(), asked_ms: 7, ..Said::default() }),
        }
    }

    pub(crate) fn index(chats: &[ChatLine]) -> Index {
        Index::new(chats, &labels(chats.iter().map(|c| c.folder.as_str())))
    }

    /// Chats as "key", with what was said "key…", commands as "/slug".
    pub(crate) fn names(rows: &[Row]) -> Vec<String> {
        let name = |r: &Row| match r {
            Row::Chat(f) if f.said.is_some() => format!("{}\u{2026}", f.chat.key.as_deref().unwrap_or("-")),
            Row::Chat(f) => f.chat.key.clone().unwrap_or_default(),
            Row::Command(e, None) => format!("/{}", e.slug),
            Row::Command(e, Some(arg)) => format!("/{} {arg}", e.slug),
        };
        rows.iter().map(name).collect()
    }

    pub(crate) fn some() -> Vec<ChatLine> {
        let mut tagged = chat("t", "Bump it", "/tmp/w/site", 9);
        tagged.tags = vec!["release".into()];
        vec![
            chat("a", "Fix the parser", "/tmp/w/kael", 3),
            chat("b", "Parser again", "/tmp/w/site", 2),
            chat("c", "Something else", "/tmp/w/parser", 1),
            tagged,
        ]
    }

    /// What a chat with one saved, finished turn offers.
    pub(crate) fn entries() -> Vec<Entry> {
        let now = State {
            started: true,
            answered: true,
            saved: true,
            ..State::default()
        };
        offered(&now)
    }

    fn finds(query: &str, chats: &[ChatLine], hits: &[Hit]) -> Vec<String> {
        names(&typed(&index(chats), &entries(), query, hits, false))
    }

    #[test]
    fn titles_come_first_then_folders_and_tags_the_newest_first() {
        assert_eq!(finds("PARSER", &some(), &[]), ["b", "a", "c"], "it starts with it");
        assert_eq!(finds("release", &some(), &[]), ["t"]);
        assert_eq!(finds("kael fix", &some(), &[]), ["a"], "every word somewhere");
        assert!(finds("tmp", &some(), &[]).is_empty(), "the path above is no name");
        let two = [chat("old", "Parser", "/w/x", 1), chat("new", "Parser", "/w/x", 2)];
        assert_eq!(finds("parser", &two, &[]), ["new", "old"]);
    }

    #[test]
    fn a_command_typed_by_its_name_is_on_top() {
        let chats = [chat("a", "Archive the logs", "/w/x", 1), chat("s", "Settings page", "/w/x", 2)];
        assert_eq!(finds("archive", &chats, &[]), ["/archive", "a"]);
        assert_eq!(finds("set", &chats, &[]), ["/settings", "s"]);
        assert_eq!(finds("open an", &chats, &[]), ["/folder"], "by its label");
        assert_eq!(finds("/arch", &chats, &[]), ["/archive"], "as in the message box");
        assert_eq!(finds("archive the", &chats, &[]), ["a"], "words that aren't for it");
    }

    #[test]
    fn a_word_in_a_label_finds_the_command_under_the_chats() {
        let chats = [chat("a", "Answer the mail", "/w/x", 1)];
        assert_eq!(finds("answer", &chats, &[]), ["a", "/copy"]);
        assert_eq!(finds("panel", &chats, &[]), ["/sessions"]);
    }

    #[test]
    fn a_letter_or_two_or_a_word_in_a_label_does_nothing_much() {
        for word in ["changes", "request", "chat older", "turn", "co", "un", "ar"] {
            let all = finds(word, &[], &[]);
            let asks = ["/commit", "/pr", "/compact", "/undo", "/archive"];
            assert!(!all.iter().any(|r| asks.contains(&r.as_str())), "{word}: {all:?}");
        }
        assert_eq!(finds("commit", &[], &[]), ["/commit"]);
        assert_eq!(finds("pull request", &[], &[]), Vec::<String>::new());
        assert_eq!(finds("open a pull", &[], &[]), ["/pr"]);
    }

    #[test]
    fn rename_takes_the_new_title_unless_a_chat_is_called_so() {
        assert_eq!(finds("rename", &some(), &[]), ["/rename"]);
        assert_eq!(finds("rename Router Retries", &some(), &[]), ["/rename Router Retries"]);
        let one = [chat("a", "Rename Token to Lexeme", "/w/x", 1)];
        assert_eq!(finds("rename token", &one, &[]), ["a", "/rename token"]);
    }

    #[test]
    fn what_was_said_comes_last_and_no_chat_twice() {
        let hits = [
            hit(row("a", "/tmp/w/kael", 3), "the parser"),
            hit(row("t", "/tmp/w/site", 9), "the parser"),
            hit(row("old", "/w/y", 1), "a parser"),
        ];
        assert_eq!(finds("parser", &some(), &hits), ["b", "a", "c", "t\u{2026}", "old\u{2026}"]);
        let mut far = hit(row("far", "/w/y", 0), "x");
        far.row.title = "The parser of old".into();
        let with = [hits[1].clone(), far];
        assert_eq!(finds("parser", &some()[..1], &with), ["a", "far", "t\u{2026}"], "a title the panel is too short for");
    }

    #[test]
    fn while_the_store_looks_only_finds_that_hold_the_words_stay() {
        let hits = [
            hit(row("a", "/tmp/w/kael", 3), "one Zebra crossing"),
            hit(row("t", "/tmp/w/site", 9), "a zebu"),
        ];
        let rows = typed(&index(&some()), &entries(), "zebra", &hits, true);
        assert_eq!(names(&rows), ["a\u{2026}"]);
        let marks = match &rows[0] {
            Row::Chat(f) => f.said.as_ref().and_then(|s| s.marks.first().cloned()),
            Row::Command(..) => None,
        };
        assert_eq!(marks, Some(4..9), "marked anew");
    }

    #[test]
    fn a_slip_is_forgiven_only_when_nothing_answers() {
        let look = |hits: &[Hit], waiting| {
            names(&typed(&index(&some()), &entries(), "parsr", hits, waiting))
        };
        assert_eq!(look(&[], false), ["a", "b"]);
        assert!(look(&[], true).is_empty(), "the store may have it");
        assert_eq!(look(&[hit(row("t", "/tmp/w/site", 9), "parsr")], false), ["t\u{2026}"]);
        assert_eq!(finds("setings", &some(), &[]), ["/settings"]);
        assert!(finds("comit", &some(), &[]).is_empty(), "a careful one has to be spelled out");
    }

    #[test]
    fn a_find_says_why_when_the_row_would_not() {
        let mut both = chat("b", "Crash on open", "/tmp/w/kael", 9);
        both.tags = vec!["ui".into(), "Parser".into()];
        let tag = |query: &str| {
            let rows = typed(&index(&[both.clone()]), &[], query, &[], false);
            rows.first().map(|r| match r {
                Row::Chat(f) => f.tag.clone(),
                Row::Command(..) => None,
            })
        };
        assert_eq!(tag("crash pars"), Some(Some("Parser".into())));
        assert_eq!(tag("kael"), Some(None), "the folder is on the row");
        assert_eq!(tag("kael nothing"), None);
    }

    #[test]
    fn the_chat_on_screen_comes_after_the_others() {
        let mut chats = some();
        chats[1].open = true;
        assert_eq!(finds("parser", &chats, &[]), ["a", "b", "c"]);
        let first = names(&before_typing(&index(&chats), &[]));
        assert_eq!(first, ["t", "a", "c"], "and isn't there before");
    }

    #[test]
    fn first_the_chats_that_want_something_then_the_newest() {
        let mut chats: Vec<ChatLine> =
            (0..12).map(|i| chat(&format!("{i}"), "x", "/w/x", 100 + i)).collect();
        chats[0].doing = Doing::Running;
        chats[1].doing = Doing::Finished;
        chats[2].doing = Doing::NeedsYou;
        chats[3].doing = Doing::Stopped;
        let rows = names(&before_typing(&index(&chats), &entries()));
        assert_eq!(rows[..8], ["2", "1", "0", "11", "10", "9", "8", "7"]);
        assert_eq!(rows[8..10], ["/new", "/folder"]);
    }

    #[test]
    fn nothing_comes_in_over_the_pick() {
        let ix = index(&some());
        let old = [hit(row("x", "/w", 5), "zebra a"), hit(row("y", "/w", 4), "zebra b")];
        let was = typed(&ix, &[], "zebra", &old, true);
        assert_eq!(names(&was), ["x\u{2026}", "y\u{2026}"]);
        let new = [hit(row("n", "/w", 9), "zebra"), old[1].clone()];
        let now = typed(&ix, &[], "zebra", &new, false);
        let pick = |key: &str| RowId::Chat(LineId::Chat(key.into()));
        let y = under_pick(now.clone(), &was, &pick("y"));
        assert_eq!(names(&y), ["y\u{2026}", "n\u{2026}"]);
        let x = under_pick(now.clone(), &was, &pick("x"));
        assert_eq!(names(&x), ["x\u{2026}", "n\u{2026}", "y\u{2026}"], "the pick itself stays");
        assert_eq!(under_pick(now.clone(), &was, &pick("gone")), now);
    }
}
