//! Finding a chat: by its title, its folder and its tags at once, and by what was said in it once
//! the store has looked.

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

/// What is typed in the search field, as words that all have to be there.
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

    /// The stretches of `text` that are one of the words, in order and apart, to mark them.
    pub fn marks(&self, text: &str) -> Vec<Range<usize>> {
        let chars: Vec<(usize, char)> = text.char_indices().map(|(i, c)| (i, plain(c))).collect();
        let mut hit = vec![false; chars.len()];
        for word in &self.0 {
            let word: Vec<char> = word.chars().collect();
            if word.is_empty() {
                continue;
            }
            for (at, stretch) in chars.windows(word.len()).enumerate() {
                if stretch.iter().map(|(_, c)| *c).eq(word.iter().copied()) {
                    hit[at..at + word.len()].fill(true);
                }
            }
        }
        let mut marks: Vec<Range<usize>> = Vec::new();
        for (i, (start, _)) in chars.iter().enumerate().filter(|(i, _)| hit[*i]) {
            let end = chars.get(i + 1).map_or(text.len(), |(next, _)| *next);
            match marks.last_mut() {
                Some(m) if m.end == *start => m.end = end,
                _ => marks.push(*start..end),
            }
        }
        marks
    }
}

/// `text` for a line too short to show the find at `mark` from its start: from the first word on
/// from which the find `fits`, or, when none does, from the find itself.
pub fn from_near(text: &str, mark: &Range<usize>, fits: impl Fn(&str) -> bool) -> String {
    let words = text.char_indices().filter(|(i, c)| {
        let after_space = text[..*i].chars().next_back().is_some_and(char::is_whitespace);
        after_space && !c.is_whitespace() && *i <= mark.start
    });
    let mut last = format!("\u{2026}{}", &text[mark.start..]);
    for (i, _) in words {
        if fits(&format!("\u{2026}{}", &text[i..mark.end])) {
            last = format!("\u{2026}{}", &text[i..]);
            break;
        }
    }
    last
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

/// A chat found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// The chat.
    pub chat: ChatLine,
    /// What answers the search.
    pub by: By,
}

/// The chats that answer `words`, best first: by title, then by folder or tag, the newest first
/// in each, then those among `said`, the store's own finds.
pub fn found<'a>(
    words: &Words,
    chats: impl IntoIterator<Item = &'a ChatLine> + Clone,
    names: &HashMap<String, Label>,
    said: &[SessionRow],
) -> Vec<Found> {
    if words.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<Found> = chats
        .clone()
        .into_iter()
        .filter_map(|chat| {
            let title = folded(&chat.title);
            if words.0.iter().all(|w| title.contains(w.as_str())) {
                return Some((chat, By::Title));
            }
            let folder = names.get(&chat.folder).map(Label::full).unwrap_or_default();
            let mut rest = folded(&folder);
            for tag in &chat.tags {
                rest.push(' ');
                rest.push_str(&folded(tag));
            }
            words
                .0
                .iter()
                .all(|w| title.contains(w.as_str()) || rest.contains(w.as_str()))
                .then_some((chat, By::Folder))
        })
        .map(|(chat, by)| Found {
            chat: chat.clone(),
            by,
        })
        .collect();
    let have: HashSet<&str> = hits.iter().filter_map(|h| h.chat.key.as_deref()).collect();
    let known: HashMap<&str, &ChatLine> = chats
        .into_iter()
        .filter_map(|c| Some((c.key.as_deref()?, c)))
        .collect();
    let more: Vec<Found> = said
        .iter()
        .filter(|r| !have.contains(r.key.as_str()))
        .map(|r| Found {
            chat: known
                .get(r.key.as_str())
                .map_or_else(|| ChatLine::saved(r), |c| (*c).clone()),
            by: By::Said,
        })
        .collect();
    hits.extend(more);
    hits.sort_by_key(|h| (h.by, Reverse(h.chat.when_ms)));
    hits
}

/// The search as it goes: what is typed, and what the store found in the chats for it.
#[derive(Debug, Clone, Default)]
pub struct Search {
    text: String,
    asked: u64,
    landed: u64,
    said: Vec<SessionRow>,
}

impl Search {
    /// What is typed.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Whether the person searches.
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
            self.said.clear();
            return None;
        }
        Some(self.asked)
    }

    /// The store's finds for look number `look`; ones for words since changed are dropped.
    /// Returns whether they were taken.
    pub fn land(&mut self, look: u64, said: Vec<SessionRow>) -> bool {
        if look != self.asked || !self.on() {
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
    pub fn said(&self) -> &[SessionRow] {
        &self.said
    }

    /// Lets go of a chat that was archived or deleted.
    pub fn forget(&mut self, keys: &[String]) {
        self.said.retain(|r| !keys.contains(&r.key));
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

    fn keys(query: &str, chats: &[ChatLine], said: &[SessionRow]) -> Vec<String> {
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
    fn accents_and_other_scripts_are_found() {
        assert_eq!(keys("naive cafe", &some(), &[]), ["c:Title"]);
        let han = [chat("z", "修复解析器的空行问题", "/w/x", 1)];
        assert_eq!(keys("解析器", &han, &[]), ["z:Title"]);
    }

    #[test]
    fn what_was_said_comes_last_and_no_chat_twice() {
        let said = [
            row("a", "/tmp/w/kael", 3),
            row("old", "/w/y", 0),
            row("older", "/w/y", 2),
            row("t", "/tmp/w/site", 9),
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
        assert_eq!(Words::of("\"parser\"").marks("the parser\", parser"), [4..10, 13..19]);
    }

    #[test]
    fn the_words_are_marked_where_they_are() {
        let w = Words::of("ne ive");
        assert_eq!(w.marks("naïve nine"), [2..6, 9..11]);
        assert_eq!(Words::of("ab ba").marks("xabax ab"), [1..4, 6..8], "overlaps join");
        assert!(Words::of("").marks("abc").is_empty());
        assert!(Words::of("long word").marks("ab").is_empty());
    }

    #[test]
    fn a_long_title_can_start_near_what_was_found() {
        let text = "find out which part takes the longest";
        let at = |n: usize| from_near(text, &(15..19), |s| s.chars().count() <= n);
        assert_eq!(at(15), "\u{2026}out which part takes the longest");
        assert_eq!(at(11), "\u{2026}which part takes the longest");
        assert_eq!(at(5), "\u{2026}part takes the longest");
        assert_eq!(at(1), "\u{2026}part takes the longest");
        let han = from_near("解析器的空行", &(9..18), |_| false);
        assert_eq!(han, "\u{2026}的空行");
    }

    #[test]
    fn finds_for_other_words_are_dropped() {
        let mut s = Search::default();
        let first = s.typed("zeb");
        let second = s.typed("zebra");
        assert_eq!((first, second), (Some(1), Some(2)));
        assert!(!s.wants(1) && s.wants(2) && s.waiting());
        assert!(!s.land(1, vec![row("a", "/w", 1)]));
        assert!(s.said().is_empty());
        assert!(s.land(2, vec![row("b", "/w", 1)]));
        assert!(!s.waiting());
        assert_eq!(s.typed("zebra "), None, "a space asks for nothing new");
        assert_eq!(s.typed("zebras"), Some(3));
        assert_eq!(s.said().len(), 1, "kept until the new ones are in");
        s.forget(&["b".into()]);
        assert!(s.said().is_empty());
        assert_eq!(s.typed(""), None);
        assert!(!s.on() && !s.waiting() && !s.land(3, vec![row("c", "/w", 1)]));
    }
}
