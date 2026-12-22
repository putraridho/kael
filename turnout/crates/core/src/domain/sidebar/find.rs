//! Finding a chat: by its title, its folder and its tags at once, and by what was said in it once
//! the store has looked.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use super::chat::ChatLine;
use super::folder::Label;
use crate::domain::session::SessionRow;

/// `c` as search compares it: small, and without the accent of a Latin letter, so "naive" finds
/// "naïve". One letter in, one out, so places in the text stay the same.
fn plain(c: char) -> char {
    let small = c.to_lowercase().next().unwrap_or(c);
    match small {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'è'..='ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
        'ğ' => 'g',
        'ì'..='ï' | 'ī' | 'į' | 'ı' => 'i',
        'ł' => 'l',
        'ñ' | 'ń' | 'ň' => 'n',
        'ò'..='ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ř' => 'r',
        'ś' | 'š' | 'ş' | 'ș' => 's',
        'ť' | 'ţ' | 'ț' => 't',
        'ù'..='ü' | 'ū' | 'ů' | 'ű' | 'ų' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        other => other,
    }
}

fn folded(text: &str) -> String {
    text.chars().map(plain).collect()
}

/// `word` without what only stands around it: quotes, brackets, the end of a sentence, the mark
/// of a tag. What belongs to a name stays ("C++", ".env", "main.rs").
fn bare(word: &str) -> &str {
    let around = |c: char| {
        matches!(
            c,
            '"' | '\'' | '\u{201c}' | '\u{201d}' | '\u{2018}' | '\u{2019}' | '`' | ',' | ';' | ':' | '!'
                | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>'
        )
    };
    let inner = word
        .trim_start_matches(|c| around(c) || c == '#')
        .trim_end_matches(|c| around(c) || c == '.');
    if inner.is_empty() {
        word
    } else {
        inner
    }
}

/// What is searched for, as words that all have to be there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Words(Vec<String>);

impl Words {
    /// The words of `query`, each without the quotes and the punctuation around it, unless it
    /// is nothing else.
    pub fn of(query: &str) -> Self {
        Self(query.split_whitespace().map(|w| folded(bare(w))).collect())
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// What in a chat answers the search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum By {
    /// Its title.
    Title,
    /// Its folder or a tag, with its title perhaps.
    Folder,
    /// Something said in it.
    Said,
}

/// Where in a chat the words were said: the turn that holds most of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Said {
    /// What stands there, on one line, from a word or two before the first one found.
    pub text: String,
    /// The words found in `text`.
    pub marks: Vec<Range<usize>>,
    /// When the turn was asked, in ms since the epoch; 0 when unknown.
    pub asked_ms: u64,
    /// How many turns the store has from that one on, itself among them.
    pub from_end: usize,
}

/// A chat the store found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub row: SessionRow,
    /// Where in it; `None` when only its title answers.
    pub said: Option<Said>,
}

/// A chat found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The chat.
    pub chat: ChatLine,
    /// What answers the search.
    pub by: By,
    /// The tag that does, when neither its title nor its folder has the word.
    pub tag: Option<String>,
    /// Where the words were said, when that is what answers.
    pub said: Option<Said>,
}

/// The chats that answer `words`, best first: by title, then by folder or tag, then those of
/// `said`, the store's own finds; the newest first in each. The one on screen is not among them.
pub fn found<'a>(
    words: &Words,
    chats: impl IntoIterator<Item = &'a ChatLine>,
    names: &HashMap<String, Label>,
    said: &[Hit],
) -> Vec<Found> {
    if words.is_empty() {
        return Vec::new();
    }
    let hits: HashMap<&str, &Hit> = said.iter().map(|h| (h.row.key.as_str(), h)).collect();
    let mut chats: Vec<Cow<ChatLine>> = chats.into_iter().map(Cow::Borrowed).collect();
    let known: HashSet<String> = chats.iter().filter_map(|c| c.key.clone()).collect();
    let more = said.iter().filter(|h| !known.contains(&h.row.key));
    chats.extend(more.map(|h| Cow::Owned(ChatLine::saved(&h.row))));
    let answers = |chat: &ChatLine| {
        if let Some((by, tag)) = named(words, chat, names) {
            return Some((by, tag, None));
        }
        let hit = hits.get(chat.key.as_deref()?)?;
        Some((By::Said, None, hit.said.clone()))
    };
    let mut all: Vec<Found> = chats
        .into_iter()
        .filter(|c| !c.open)
        .filter_map(|chat| {
            let (by, tag, said) = answers(&chat)?;
            Some(Found {
                chat: chat.into_owned(),
                by,
                tag,
                said,
            })
        })
        .collect();
    all.sort_by_key(|f| (f.by, Reverse(f.chat.when_ms)));
    all
}

/// Whether the names of `chat` answer `words`: its title alone, or that with its folder and its
/// tags, and then the first tag that has a word neither of the other two has.
fn named(
    words: &Words,
    chat: &ChatLine,
    names: &HashMap<String, Label>,
) -> Option<(By, Option<String>)> {
    let title = folded(&chat.title);
    if words.0.iter().all(|w| title.contains(w.as_str())) {
        return Some((By::Title, None));
    }
    let folder = folded(&names.get(&chat.folder).map(Label::full).unwrap_or_default());
    let mut tagged = None;
    for word in &words.0 {
        if title.contains(word.as_str()) || folder.contains(word.as_str()) {
            continue;
        }
        let tag = chat.tags.iter().find(|t| folded(t).contains(word.as_str()))?;
        tagged = tagged.or_else(|| Some(tag.clone()));
    }
    Some((By::Folder, tagged))
}

/// The `n` newest of `chats`, for when nothing is searched for yet, without the one on screen.
pub fn newest<'a>(chats: impl IntoIterator<Item = &'a ChatLine>, n: usize) -> Vec<Found> {
    let mut newest: Vec<&ChatLine> = chats.into_iter().filter(|c| !c.open).collect();
    newest.sort_by_key(|c| Reverse(c.when_ms));
    let found = |chat: &ChatLine| Found {
        chat: chat.clone(),
        by: By::Title,
        tag: None,
        said: None,
    };
    newest.into_iter().take(n).map(found).collect()
}

/// The search as it goes: what is typed, and what the store found in the chats for it.
#[derive(Debug, Clone, Default)]
pub struct Search {
    text: String,
    asked: u64,
    landed: u64,
    said: Vec<Hit>,
}

impl Search {
    /// What is typed.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether anything is searched for.
    pub fn on(&self) -> bool {
        !self.text.trim().is_empty()
    }

    /// Notes what is typed now. Returns the number of the look into the chats it asks for, or
    /// `None` when the words are the same as before or there are none.
    pub fn typed(&mut self, text: &str) -> Option<u64> {
        let same = self.text.split_whitespace().eq(text.split_whitespace());
        text.clone_into(&mut self.text);
        if same {
            return None;
        }
        self.asked += 1;
        if !self.on() {
            self.landed = self.asked;
            self.said = Vec::new();
            return None;
        }
        Some(self.asked)
    }

    /// The store's finds for look number `look`; ones for words since changed are dropped.
    /// Returns whether they were taken.
    pub fn land(&mut self, look: u64, said: Vec<Hit>) -> bool {
        if !self.wants(look) || !self.on() {
            return false;
        }
        self.landed = look;
        self.said = said;
        true
    }

    /// Whether `look` is still the one wanted, once its short wait is over.
    pub fn wants(&self, look: u64) -> bool {
        look == self.asked
    }

    /// Whether the store hasn't answered yet.
    pub fn waiting(&self) -> bool {
        self.landed != self.asked
    }

    /// The store's finds. Those for the words before stay until the new ones are in, so the
    /// list doesn't empty and fill again at every letter.
    pub fn said(&self) -> &[Hit] {
        &self.said
    }
}

#[cfg(test)]
mod tests {
    use super::super::folder::labels;
    use super::super::shelf::tests::row;
    use super::*;

    fn chat(key: &str, title: &str, folder: &str, when: u64) -> ChatLine {
        let mut r = row(key, folder, when);
        r.title = title.into();
        ChatLine::saved(&r)
    }

    fn hit(row: SessionRow) -> Hit {
        Hit { row, said: None }
    }

    fn keys(query: &str, chats: &[ChatLine], said: &[Hit]) -> Vec<String> {
        let names = labels(chats.iter().map(|c| c.folder.as_str()));
        found(&Words::of(query), chats, &names, said)
            .into_iter()
            .map(|f| format!("{}:{:?}", f.chat.key.unwrap_or_default(), f.by))
            .collect()
    }

    fn some() -> Vec<ChatLine> {
        let mut tagged = chat("t", "Bump it", "/tmp/w/site", 9);
        tagged.tags = vec!["release".into()];
        vec![
            chat("a", "Fix the parser", "/tmp/w/kael", 3),
            chat("b", "Parser again", "/tmp/w/site", 5),
            chat("c", "naïve café", "/tmp/w/parser", 1),
            tagged,
        ]
    }

    #[test]
    fn titles_come_before_folders_and_tags_the_newest_first() {
        assert_eq!(keys("PARSER", &some(), &[]), ["b:Title", "a:Title", "c:Folder"]);
        assert_eq!(keys("release", &some(), &[]), ["t:Folder"]);
        assert_eq!(keys("fix kael", &some(), &[]), ["a:Folder"], "every word somewhere");
        assert!(keys("tmp", &some(), &[]).is_empty(), "the path above is no name");
        assert!(keys("  ", &some(), &[]).is_empty());
    }

    #[test]
    fn a_find_says_why_when_the_row_would_not() {
        let mut both = chat("b", "Crash on open", "/tmp/w/kael", 9);
        both.tags = vec!["ui".into(), "parser".into()];
        let chats = [both];
        let names = labels(chats.iter().map(|c| c.folder.as_str()));
        let tag = |query: &str| {
            let all = found(&Words::of(query), &chats, &names, &[]);
            all.first().map(|f| f.tag.clone())
        };
        assert_eq!(tag("parser"), Some(Some("parser".into())));
        assert_eq!(tag("crash pars"), Some(Some("parser".into())));
        assert_eq!(tag("kael"), Some(None), "the folder is on the row");
        assert_eq!(tag("kael nothing"), None);
        let said = Said {
            text: "\u{2026}the lexer".into(),
            asked_ms: 7,
            ..Said::default()
        };
        let hits = [Hit {
            said: Some(said.clone()),
            row: row("b", "/tmp/w/kael", 9),
        }];
        let all = found(&Words::of("lexer"), &chats, &names, &hits);
        assert_eq!(all.first().and_then(|f| f.said.clone()), Some(said));
    }

    #[test]
    fn accents_and_other_scripts_are_found() {
        assert_eq!(keys("naive cafe", &some(), &[]), ["c:Title"]);
        let han = [chat("z", "修复解析器的空行问题", "/w/x", 1)];
        assert_eq!(keys("解析器", &han, &[]), ["z:Title"]);
    }

    #[test]
    fn what_was_said_comes_last_and_no_chat_twice() {
        let said = [
            hit(row("a", "/tmp/w/kael", 3)),
            hit(row("old", "/w/y", 0)),
            hit(row("older", "/w/y", 2)),
            hit(row("t", "/tmp/w/site", 9)),
        ];
        assert_eq!(
            keys("parser", &some(), &said),
            ["b:Title", "a:Title", "c:Folder", "t:Said", "older:Said", "old:Said"],
            "the newest first there too"
        );
    }

    #[test]
    fn quotes_and_punctuation_around_a_word_are_not_part_of_it() {
        let all = ["b:Title", "a:Title", "c:Folder"];
        for query in ["parser\"", "\u{201c}Parser\u{201d}", "(parser)?", "`parser`,", "parser."] {
            assert_eq!(keys(query, &some(), &[]), all, "{query}");
        }
        assert_eq!(keys("#release", &some(), &[]), ["t:Folder"], "a tag as it is written");
        assert_eq!(Words::of("C++ .env {} don\u{2019}t C# main.rs a, b").0, [
            "c++", ".env", "{}", "don\u{2019}t", "c#", "main.rs", "a", "b"
        ]);
    }

    #[test]
    fn the_chat_on_screen_is_not_among_the_finds() {
        let mut chats = some();
        chats[0].open = true;
        let said = [hit(row("a", "/tmp/w/kael", 3))];
        assert_eq!(keys("parser", &chats, &said), ["b:Title", "c:Folder"]);
        let newest: Vec<String> = newest(&chats, 2).into_iter().map(|f| f.chat.title).collect();
        assert_eq!(newest, ["Bump it", "Parser again"]);
    }

    #[test]
    fn a_chat_only_the_store_knows_ranks_by_its_title_too() {
        let mut far = row("far", "/w/y", 0);
        far.title = "The parser of old".into();
        assert_eq!(keys("parser", &some()[..1], &[hit(far)]), ["a:Title", "far:Title"]);
    }

    #[test]
    fn finds_for_other_words_are_dropped() {
        let finds = |key: &str| vec![hit(row(key, "/w", 1))];
        let mut s = Search::default();
        let first = s.typed("zeb");
        let second = s.typed("zebra");
        assert_eq!((first, second), (Some(1), Some(2)));
        assert!(!s.wants(1) && s.wants(2) && s.waiting());
        assert!(!s.land(1, finds("a")));
        assert!(s.said().is_empty());
        assert!(s.land(2, finds("b")));
        assert!(!s.waiting());
        assert_eq!(s.typed("zebra "), None, "a space asks for nothing new");
        assert_eq!(s.typed("zebras"), Some(3));
        assert_eq!(s.said().len(), 1, "kept until the new ones are in");
        assert_eq!(s.typed(""), None);
        assert!(!s.on() && !s.waiting() && s.said().is_empty() && !s.land(4, finds("c")));
    }
}
