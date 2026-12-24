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
    Name,
}

/// A row to pick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Chat(Found),
    /// A command.
    Command(Entry),
    /// Gives the chat on screen this name.
    Name(String),
}

impl Row {
    /// Which row it is.
    pub fn id(&self) -> RowId {
        match self {
            Row::Chat(found) => RowId::Chat(found.chat.id.clone()),
            Row::Command(entry) => RowId::Command(entry.action),
            Row::Name(_) => RowId::Name,
        }
    }

    /// Whether Enter may have it without the person going to it first.
    pub fn at_hand(&self) -> bool {
        !matches!(self, Row::Command(entry) if entry.careful)
    }

    /// Whether it leads to something in Settings.
    pub fn is_setting(&self) -> bool {
        matches!(self, Row::Command(entry) if entry.group == Group::Settings)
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
        // All of Settings would bury them: it has a list of its own.
        let these = offered.iter().filter(|e| e.group != Group::Settings);
        let these = these.filter(move |e| (e.group == Group::App) == app);
        these.map(|e| Row::Command(*e))
    };
    chats.chain(of(true)).chain(of(false)).collect()
}

/// How a command answers a search, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Asked {
    /// All of its name is typed.
    ByName,
    /// Its name or its label starts with what is typed.
    Starts,
    /// The words are in what it says.
    Words,
    /// Some are only in what it is found by.
    Unsaid,
}

/// How `entry` answers `words`, if it does.
pub(super) fn asked(entry: &Entry, words: &Words) -> Option<Asked> {
    /// So many letters of a name are meant for it; fewer start half of the words there are.
    const MEANT: usize = 3;
    let phrase = words.phrase();
    // As the message box takes them.
    let (slash, name) = phrase.strip_prefix('/').map_or((false, phrase.as_str()), |n| (true, n));
    let label = folded(entry.label);
    if name.is_empty() {
        return Some(Asked::Words);
    }
    let meant = slash || name.chars().count() >= MEANT;
    if entry.group == Group::Settings {
        // Under all else: a command does at once what a setting only leads to.
        let said = folded(&format!("{} {}", entry.slug, entry.words));
        let found = meant && !slash && name.split_whitespace().all(|w| starts_one(w, &said));
        return found.then_some(Asked::Unsaid);
    }
    let on = entry.names().filter_map(|n| goes_on(n, &label, name)).min();
    if name == label || entry.names().any(|n| n == name) || on == Some(Asked::ByName) {
        return Some(if meant { Asked::ByName } else { Asked::Starts });
    }
    if (meant || !entry.careful) && label.starts_with(name)
        || meant && entry.names().any(|n| n.starts_with(name))
        || on.is_some()
    {
        return Some(Asked::Starts);
    }
    if !meant && entry.careful {
        return None;
    }
    let has = |w: &str, all: &str| starts_one(w, all) || slash && label.contains(w);
    let mut said = format!("{label} {} {}", folded(entry.hint), entry.slug);
    if name.split_whitespace().all(|w| has(w, &said)) {
        return Some(Asked::Words);
    }
    said = format!("{said} {}", entry.words);
    (meant && !slash && name.split_whitespace().all(|w| has(w, &said))).then_some(Asked::Unsaid)
}

/// What it is for a command when `typed` is its `name` and then words of its `label`: "rename
/// chat" is all of "Rename this chat", "rename ch" the start of it.
fn goes_on(name: &str, label: &str, typed: &str) -> Option<Asked> {
    let rest = typed.strip_prefix(name)?.strip_prefix(' ')?;
    let label: Vec<&str> = label.split(' ').collect();
    let (before, last) = rest.rsplit_once(' ').unwrap_or(("", rest));
    if !before.split_whitespace().all(|w| label.contains(&w)) {
        return None;
    }
    if label.last() == Some(&last) {
        return Some(Asked::ByName);
    }
    label.iter().any(|w| w.starts_with(last)).then_some(Asked::Starts)
}

/// The words after "rename" in `query`: the new title.
fn new_title(query: &str) -> Option<String> {
    let (name, title) = query.trim().split_once(char::is_whitespace)?;
    let name = name.strip_prefix('/').unwrap_or(name);
    name.eq_ignore_ascii_case("rename").then(|| title.trim().to_owned())
}

/// The commands that answer, by where they go.
#[derive(Default)]
struct Commands {
    /// Typed by all of their name: over everything.
    named: Vec<Row>,
    /// Only started, and harmless: under the chats whose titles start so too, over the others.
    started: Vec<Row>,
    /// Found by a word, or careful and not typed out: under every chat found by its names.
    others: Vec<Row>,
    /// Found only by a word they don't show: under every chat, also where it was said.
    unsaid: Vec<Row>,
}

impl Commands {
    fn of(offered: &[Entry], words: &Words) -> Self {
        let phrase = words.phrase();
        let mut found: Vec<(Asked, Entry)> = offered
            .iter()
            .filter_map(|e| {
                let asked = asked(e, words)?;
                // "pr" is all of a name, though it starts many words.
                let named = asked == Asked::ByName || e.names().any(|n| n == phrase);
                Some((asked, Entry { careful: e.careful && !named, ..*e }))
            })
            .collect();
        found.sort_by_key(|(asked, _)| *asked);
        let mut all = Self::default();
        for (asked, entry) in found {
            let to = match asked {
                Asked::ByName => &mut all.named,
                Asked::Starts if !entry.careful => &mut all.started,
                Asked::Unsaid => &mut all.unsaid,
                _ => &mut all.others,
            };
            to.push(Row::Command(entry));
        }
        all
    }
}

/// What answers `query`, best first: a command typed by all of its name; the chats whose titles
/// start with it; the harmless commands that do; the chats with it in their titles, then in
/// their folders and tags; other commands; then what the store found in what was said (`hits`),
/// and last the commands that don't show the words they are found by. The newest first in each,
/// and the chat on screen after the others. `waiting`: the store still looks, and `hits` are for
/// the words typed before, of which only those that hold the new ones too stay.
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
    let starts = |(fit, _): &(Fit, &Names)| *fit <= Fit::Starts;
    // The one on screen isn't gone to, but its first letters are not for a command either.
    let here = titles.iter().any(|t| t.1.chat.open && starts(t));
    let (start, titles): (Vec<_>, Vec<_>) =
        titles.into_iter().partition(|t| starts(t) && !t.1.chat.open);
    let start: Vec<Row> =
        start.into_iter().take(MOST).map(|(_, n)| Row::Chat(n.found(None, None))).collect();
    let titles = titles.into_iter().map(|(_, n)| n.found(None, None));
    let folders = folders.into_iter().map(|(tag, n)| n.found(tag, None));
    let chats = titles.chain(folders).take(MOST - start.len()).map(Row::Chat);
    let renames = offered.iter().any(|e| e.action == Action::Rename);

    let commands = Commands::of(offered, &words);
    let mut rows = commands.named;
    rows.extend(start);
    if here {
        rows.extend(chats);
        rows.extend(commands.started);
    } else {
        rows.extend(commands.started);
        rows.extend(chats);
    }
    // Under any chat of that name: "rename token" may look for one called "Rename Token".
    rows.extend(new_title(query).filter(|_| renames).map(Row::Name));
    rows.extend(commands.others);
    rows.extend(said(index, &words, hits, waiting, &rows));
    rows.extend(commands.unsaid);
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
            Row::Command(_) | Row::Name(_) => None,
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
        let label = if e.group == Group::Settings { e.slug } else { e.label };
        !e.careful && (nearly(words, &folded(label)) || nearly(words, e.slug))
    });
    chats.chain(commands.map(|e| Row::Command(*e))).collect()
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
            Row::Command(e) => format!("/{}", e.slug),
            Row::Name(title) => format!("name it {title}"),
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
            to_compact: true,
            answered: true,
            saved: true,
            ..State::default()
        };
        let mut all = offered(&now);
        all.retain(|e| e.group != Group::Settings);
        all
    }

    #[test]
    fn a_setting_comes_under_everything_else() {
        let chats = [chat("t", "A dark theme", "/w/x", 1)];
        let all = offered(&State::default());
        let find = |query| names(&typed(&index(&chats), &all, query, &[], false));
        assert_eq!(find("theme"), ["/theme", "t", "/Theme"]);
        assert_eq!(find("yolo"), ["/Start in", "/Never asks about these"]);
        assert!(!find("th").contains(&"/Theme".to_owned()), "two letters are in half of all words");
        assert!(!find("/theme").contains(&"/Theme".to_owned()), "a slash is for the commands");
        assert!(before_typing(&index(&chats), &all).iter().all(|row| !row.is_setting()));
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
        assert_eq!(finds("set", &chats, &[]), ["s", "/settings"], "a title that starts so first");
        assert_eq!(finds("page set", &chats, &[]), ["s"]);
        assert_eq!(finds("sett", &chats[..1], &[]), ["/settings"]);
        assert_eq!(finds("new", &[chat("n", "Say new", "/w/x", 1)], &[]), ["/new", "n"]);
        assert_eq!(finds("open an", &chats, &[]), ["/folder"], "by its label");
        assert_eq!(finds("/arch", &chats, &[]), ["/archive"], "as in the message box");
        assert_eq!(finds("archive the", &chats, &[]), ["a"], "words that aren't for it");
    }

    #[test]
    fn a_word_in_a_label_finds_the_command_under_the_chats() {
        let chats = [chat("a", "Answer the mail", "/w/x", 1)];
        assert_eq!(finds("answer", &chats, &[]), ["a", "/copy"]);
        assert_eq!(finds("panel", &chats, &[]), ["/sessions", "/sessions list", "/details"]);
    }

    /// Of [`finds`], what Enter may have without the person going to it.
    fn at_hand(query: &str, chats: &[ChatLine]) -> Vec<String> {
        let mut rows = typed(&index(chats), &entries(), query, &[], false);
        rows.retain(Row::at_hand);
        names(&rows)
    }

    const CAREFUL: [&str; 7] =
        ["/compact", "/archive", "/delete", "/commit", "/pr", "/edit mode", "/full auto"];

    #[test]
    fn a_careful_command_is_at_hand_only_by_all_of_its_name() {
        for word in [
            "changes", "request", "turn", "co", "com", "commi", "un", "ar", "archiv", "del", "remove",
            "auto", "full", "edit", "the", "chat",
        ] {
            let all = at_hand(word, &[]);
            assert!(!all.iter().any(|r| CAREFUL.contains(&r.as_str())), "{word}: {all:?}");
        }
        for (typed, slug) in [
            ("commit", "/commit"),
            ("Commit the changes", "/commit"),
            ("commit changes", "/commit"),
            ("pr", "/pr"),
            ("pull request", "/pr"),
            ("open a pull request", "/pr"),
            ("delete", "/delete"),
            ("delete this chat", "/delete"),
            ("full auto", "/full auto"),
            ("full auto mode", "/full auto"),
            ("edit mode", "/edit mode"),
        ] {
            assert_eq!(at_hand(typed, &[]).first().map(String::as_str), Some(slug), "{typed}");
        }
        assert!(finds("comm", &[], &[]).contains(&"/commit".to_owned()), "it shows, to go to");
        assert_eq!(finds("commit the", &[chat("a", "Commit the docs", "/w", 1)], &[])[0], "a");
    }

    #[test]
    fn letters_that_start_a_title_are_for_the_chat() {
        let chats = [
            chat("pricing", "Pricing page copy", "/w/x", 9),
            chat("compare", "Compare Postgres and SQLite", "/w/x", 8),
            chat("style", "Commit message style guide", "/w/x", 7),
            chat("arch", "Architecture notes", "/w/x", 6),
            chat("the", "The copy on the token page", "/w/x", 5),
            chat("cop", "Copy the old theme", "/w/x", 4),
        ];
        for (typed, first) in [
            ("pr", "pricing"),
            ("com", "compare"),
            ("comm", "style"),
            ("arc", "arch"),
            ("the", "the"),
            ("cop", "cop"),
        ] {
            assert_eq!(finds(typed, &chats, &[])[0], first, "{typed}");
        }
        let mut here = chats[..1].to_vec();
        here[0].open = true;
        assert_eq!(finds("pr", &here, &[])[..2], ["pricing", "/pr"], "nor when it is on screen");
    }

    #[test]
    fn a_command_is_found_by_other_words_for_it() {
        for (typed, slug) in [
            ("dark mode", "/theme"),
            ("sidebar", "/sessions"),
            ("close", "/sessions"),
            ("find", "/archived"),
            ("bigger", "/larger text"),
            ("text size", "/larger text"),
            ("mode", "/mode"),
            ("plan", "/plan mode"),
        ] {
            let now = State { any_archived: true, saved: true, started: true, ..State::default() };
            let rows = typed_with(&offered(&now), typed);
            assert_eq!(rows.first().map(String::as_str), Some(slug), "{typed}: {rows:?}");
        }
        let running = State { busy: true, ..State::default() };
        assert_eq!(typed_with(&offered(&running), "stop"), ["/stop"]);
    }

    fn typed_with(offered: &[Entry], query: &str) -> Vec<String> {
        let mut rows = typed(&index(&[]), offered, query, &[], false);
        rows.retain(Row::at_hand);
        names(&rows)
    }

    #[test]
    fn a_slash_finds_what_it_finds_in_the_message_box() {
        let here = finds("/co", &[], &[]);
        let there = super::super::commands::matching("/co", &entries());
        let mut there: Vec<String> =
            there.map(|(all, _)| all.iter().map(|e| format!("/{}", e.slug)).collect()).unwrap_or_default();
        assert_eq!(here[0], "/copy");
        let mut all = here.clone();
        all.sort();
        there.sort();
        assert_eq!(all, there);
        assert_eq!(finds("/", &[], &[]).len(), entries().len());
    }

    #[test]
    fn rename_takes_the_new_title_unless_a_chat_is_called_so() {
        assert_eq!(finds("rename", &some(), &[]), ["/rename"]);
        assert_eq!(finds("rename Router Retries", &some(), &[]), ["name it Router Retries"]);
        let one = [chat("a", "Rename Token to Lexeme", "/w/x", 1)];
        assert_eq!(finds("rename token", &one, &[]), ["a", "name it token"]);
    }

    #[test]
    fn rename_chat_does_not_name_it_chat() {
        for query in ["rename chat", "rename this chat", "Rename This Chat", "/rename chat"] {
            assert_eq!(finds(query, &some(), &[])[0], "/rename", "{query}");
        }
        assert_eq!(finds("rename chat", &some(), &[]), ["/rename", "name it chat"]);
        // Two rows, each to be gone to.
        let one = [chat("a", "Rename Token to Lexeme", "/w/x", 1)];
        let rows = typed(&index(&one), &entries(), "rename c", &[], false);
        assert_eq!(names(&rows), ["/rename", "name it c"]);
        assert_ne!(rows[0].id(), rows[1].id());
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
            _ => None,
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
                _ => None,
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
