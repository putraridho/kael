//! What is searched for, how a name answers it, and the search among what was said, which only
//! the store can do.

use std::ops::Range;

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

pub(in crate::domain) fn folded(text: &str) -> String {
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

    /// Each of them.
    pub(super) fn iter(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(String::as_str)
    }

    /// All of them as one, a space between.
    pub(super) fn phrase(&self) -> String {
        self.0.join(" ")
    }

    /// Whether they are enough to look for in what was said: one Latin letter is in all of it.
    fn enough(&self) -> bool {
        self.0.len() > 1 || self.iter().any(|w| w.len() > 1)
    }

    /// Where they stand in `text`, in order and apart; `None` unless every one does.
    pub(super) fn marks(&self, text: &str) -> Option<Vec<Range<usize>>> {
        let plain: Vec<char> = text.chars().map(plain).collect();
        let at: Vec<usize> = text.char_indices().map(|(i, _)| i).chain([text.len()]).collect();
        let mut marks = Vec::new();
        for word in self.iter() {
            let word: Vec<char> = word.chars().collect();
            let found = plain.windows(word.len().max(1)).position(|w| w == word)?;
            marks.push(at[found]..at[found + word.len()]);
        }
        marks.sort_by_key(|m| m.start);
        let mut apart: Vec<Range<usize>> = Vec::new();
        for mark in marks {
            match apart.last_mut().filter(|last| mark.start <= last.end) {
                Some(last) => last.end = last.end.max(mark.end),
                None => apart.push(mark),
            }
        }
        Some(apart)
    }
}

/// Whether a word can start before `c`, `before` being what stands there: after anything that is
/// no letter, and anywhere in a script that writes no spaces.
fn starts_word(before: Option<char>, c: char) -> bool {
    let spaceless = |c: char| matches!(c, '\u{2e80}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}' | '\u{f900}'..='\u{faff}');
    before.is_none_or(|b| !b.is_alphanumeric() || spaceless(b)) || spaceless(c)
}

/// Where the words of a folded `name` start.
fn word_starts(name: &str) -> impl Iterator<Item = &str> {
    let mut before = None;
    name.char_indices().filter_map(move |(i, c)| {
        let starts = c.is_alphanumeric() && starts_word(before, c);
        before = Some(c);
        starts.then(|| &name[i..])
    })
}

/// How well a name answers, best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Fit {
    /// It is what is typed.
    Whole,
    /// It starts with it.
    Starts,
    /// Every word typed starts one of its own, in any order.
    Words,
    /// Every word typed is in it somewhere.
    Parts,
}

/// How the folded `name` answers `words`; `None` unless every one is in it.
pub(super) fn fit(words: &Words, name: &str) -> Option<Fit> {
    if words.is_empty() || !words.iter().all(|w| name.contains(w)) {
        return None;
    }
    let phrase = words.phrase();
    Some(if name == phrase {
        Fit::Whole
    } else if name.starts_with(&phrase) {
        Fit::Starts
    } else if words.iter().all(|w| starts_one(w, name)) {
        Fit::Words
    } else {
        Fit::Parts
    })
}

/// Whether a word of the folded `name` starts with `word`.
pub(super) fn starts_one(word: &str, name: &str) -> bool {
    word_starts(name).any(|rest| rest.starts_with(word)) || name.starts_with(word)
}

/// Whether the folded `name` is what the person may have meant, when nothing has what they typed:
/// its initials, or its words but for one slip in each.
pub(super) fn nearly(words: &Words, name: &str) -> bool {
    if words.is_empty() {
        return false;
    }
    let mut all = words.iter();
    if let (Some(only), None) = (all.next(), all.next()) {
        if initials(only, name) {
            return true;
        }
    }
    words.iter().all(|w| name.contains(w) || word_starts(name).any(|rest| slipped(w, rest)))
}

/// Whether `typed`, three letters or more, is the first letters of the words of `name`, from its
/// first word on, with the small ones ("the", "in") left out or not.
fn initials(typed: &str, name: &str) -> bool {
    const SMALL: [&str; 12] = [
        "a", "an", "the", "in", "on", "of", "to", "for", "and", "or", "by", "with",
    ];
    if typed.chars().count() < 3 {
        return false;
    }
    let mut words = name.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    typed.chars().enumerate().all(|(i, c)| {
        let next = words.by_ref().find(|w| w.starts_with(c) || i == 0 || !SMALL.contains(w));
        next.is_some_and(|w| w.starts_with(c))
    })
}

/// Whether `typed` is how `rest`, the rest of a name from a word on, starts but for one slip: a
/// letter missed, doubled or added, two swapped, or, in a longer word, one wrong. The first
/// letter is right, or half of all short words would do.
fn slipped(typed: &str, rest: &str) -> bool {
    let typed: Vec<char> = typed.chars().collect();
    let word: Vec<char> = rest
        .chars()
        .take_while(|c| c.is_alphanumeric())
        .take(typed.len() + 1)
        .collect();
    if typed.len() < 4 || typed.first() != word.first() {
        return false;
    }
    let same = typed.iter().zip(&word).take_while(|(a, b)| a == b).count();
    let (left, there) = (&typed[same..], &word[same..]);
    let starts = |long: &[char], short: &[char]| long.starts_with(short);
    let missed = !there.is_empty() && starts(&there[1..], left);
    // At its end only when the word is over: else any last letter would do.
    let added = !left.is_empty()
        && (left.len() > 1) != there.is_empty()
        && starts(there, &left[1..]);
    let swapped = left.len() > 1
        && there.len() > 1
        && (left[0], left[1]) == (there[1], there[0])
        && starts(&there[2..], &left[2..]);
    let wrong = typed.len() > 5
        && !left.is_empty()
        && !there.is_empty()
        && starts(&there[1..], &left[1..]);
    missed || added || swapped || wrong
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

/// The search among what was said, as it goes: what is typed, and what the store found for it.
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

    /// Notes what is typed now. Returns the number of the look into the chats it asks for, or
    /// `None` when the words are the same as before or there are none.
    pub fn typed(&mut self, text: &str) -> Option<u64> {
        let same = self.text.split_whitespace().eq(text.split_whitespace());
        text.clone_into(&mut self.text);
        if same {
            return None;
        }
        self.asked += 1;
        if !Words::of(text).enough() {
            self.landed = self.asked;
            self.said = Vec::new();
            return None;
        }
        Some(self.asked)
    }

    /// The store's finds for look number `look`; ones for words since changed are dropped.
    /// Returns whether they were taken.
    pub fn land(&mut self, look: u64, said: Vec<Hit>) -> bool {
        if !self.waiting() || !self.wants(look) {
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

    /// The store's finds. While it looks they are the ones for the words before, of which only
    /// those that hold the words typed now are any good (see [`super::rank`]).
    pub fn said(&self) -> &[Hit] {
        &self.said
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::sidebar::shelf::tests::row;

    fn fits(query: &str, name: &str) -> Option<Fit> {
        fit(&Words::of(query), &folded(name))
    }

    fn near(query: &str, name: &str) -> bool {
        nearly(&Words::of(query), &folded(name))
    }

    #[test]
    fn a_name_answers_better_the_more_of_it_is_typed() {
        let name = "Fix the parser";
        assert_eq!(fits("fix the PARSER", name), Some(Fit::Whole));
        assert_eq!(fits("fix th", name), Some(Fit::Starts));
        assert_eq!(fits("pars fix", name), Some(Fit::Words), "in any order");
        assert_eq!(fits("arse", name), Some(Fit::Parts));
        assert_eq!(fits("fix lexer", name), None);
        assert_eq!(fits("", name), None);
        assert_eq!(fits("x-ray", "The x-ray"), Some(Fit::Words));
    }

    #[test]
    fn accents_and_other_scripts_are_found() {
        assert_eq!(fits("naive cafe", "na\u{ef}ve caf\u{e9}"), Some(Fit::Whole));
        assert_eq!(fits("解析器", "修复解析器的空行问题"), Some(Fit::Words));
        assert_eq!(fits("空行 修复", "修复解析器的空行问题"), Some(Fit::Words));
    }

    #[test]
    fn a_slip_of_the_finger_is_forgiven() {
        let name = "Fix blank lines in the parser";
        for typed in ["parsr", "prser", "paarser", "paresr", "balnk", "blnk pars", "lines prser"] {
            assert!(near(typed, name), "{typed}");
        }
        assert!(near("refca", "Refactor the store"), "while it is being typed");
        assert!(near("refaktor", "Refactor the store"));
    }

    #[test]
    fn what_is_only_a_little_like_it_is_not_found() {
        let name = "Fix blank lines in the parser";
        for typed in ["parton", "liner", "zarser", "fux", "the lexer", "xqzz", "plan", "pasr1"] {
            assert!(!near(typed, name), "{typed}");
        }
        assert!(!near("lexer", "Lever arms"), "a short word with a wrong letter is another word");
    }

    #[test]
    fn initials_find_a_title() {
        let name = "Fix blank lines in the parser";
        for typed in ["fbl", "fblp", "fblitp"] {
            assert!(near(typed, name), "{typed}");
        }
        assert!(!near("fb", name) && !near("blp", name) && !near("fpl", name));
    }

    #[test]
    fn quotes_and_punctuation_around_a_word_are_not_part_of_it() {
        for query in ["parser\"", "\u{201c}Parser\u{201d}", "(parser)?", "`parser`,", "parser."] {
            assert_eq!(Words::of(query).phrase(), "parser", "{query}");
        }
        assert_eq!(Words::of("#release").phrase(), "release", "a tag as it is written");
        assert_eq!(Words::of("C++ .env {} don\u{2019}t C# main.rs a, b").0, [
            "c++", ".env", "{}", "don\u{2019}t", "c#", "main.rs", "a", "b"
        ]);
    }

    #[test]
    fn words_are_marked_where_they_stand() {
        let marks = |query: &str, text: &str| Words::of(query).marks(text);
        assert_eq!(marks("zeb the", "the Z\u{e9}bra"), Some(vec![0..3, 4..8]));
        assert_eq!(marks("on zebra ebr", "zebra on"), Some(vec![0..5, 6..8]), "one inside another");
        assert_eq!(marks("zebra lion", "a zebra"), None);
        assert_eq!(marks("zebra", ""), None);
    }

    #[test]
    fn finds_for_other_words_are_dropped() {
        let finds = |key: &str| vec![Hit { row: row(key, "/w", 1), said: None }];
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
        assert!(!s.waiting() && s.said().is_empty() && !s.land(4, finds("c")));
        assert_eq!(s.typed("z"), None, "one letter is in everything");
        assert_eq!(s.typed("空"), Some(6), "but not one of a script like this");
    }
}
