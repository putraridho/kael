//! Which turn of a session the words of a search were said in, and what stands around them.
//!
//! The search text's index finds a session when every word typed is somewhere in it, each as the
//! start of a word there. This goes by the same rule, on one turn or one text at a time: a word
//! is letters and digits (anything else parts two), compared small and without accents, and one
//! typed with a mark inside ("don't") is its parts next to each other.

use std::ops::Range;

use super::turn_record::TurnRecord;

/// About how many letters of a turn are quoted.
const QUOTED: usize = 140;

/// How many words are quoted before the first one found.
const BEFORE: usize = 2;

/// The words of a search.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sought(Vec<Vec<String>>);

/// Where the words of a search were said in a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    /// What stands there, on one line, from a word or two before the first one found.
    pub text: String,
    /// The words found in `text`, in order and apart.
    pub marks: Vec<Range<usize>>,
    /// When the turn was asked, in ms since 1970; 0 when unknown.
    pub asked_ms: u64,
    /// How many logged turns there are from this one on, itself among them.
    pub from_end: usize,
}

/// How a word of a text answers one of the search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Fit {
    /// It starts with it.
    Starts,
    Same,
}

/// The letter an accented Latin one is found by, as the index has it.
const BARE: [(char, &str); 23] = [
    ('a', "àáâãäåāăąǎȁȃȧḁạả"),
    ('b', "ḃḅḇ"),
    ('c', "çćĉċč"),
    ('d', "ďḋḍḏḑḓ"),
    ('e', "èéêëēĕėęěȅȇȩḙḛẹẻẽ"),
    ('f', "ḟ"),
    ('g', "ĝğġģǧǵḡ"),
    ('h', "ĥȟḣḥḧḩḫẖ"),
    ('i', "ìíîïĩīĭįǐȉȋḭỉị"),
    ('j', "ĵǰ"),
    ('k', "ķǩḱḳḵ"),
    ('l', "ĺļľḷḻḽ"),
    ('m', "ḿṁṃ"),
    ('n', "ñńņňǹṅṇṉṋ"),
    ('o', "òóôõöōŏőơǒǫȍȏȯọỏ"),
    ('p', "ṕṗ"),
    ('r', "ŕŗřȑȓṙṛṟ"),
    ('s', "śŝşšșṡṣſẛ"),
    ('t', "ţťțṫṭṯṱẗ"),
    ('u', "ùúûüũūŭůűųưǔȕȗṳṵṷụủ"),
    ('w', "ŵẁẃẅẇẉẘ"),
    ('y', "ýÿŷȳẏẙỳỵỷỹ"),
    ('z', "źżžẑẓẕ"),
];

/// `c` as the index compares it.
fn bare(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let small = c.to_lowercase().next().unwrap_or(c);
    match small {
        'ṽ' | 'ṿ' => 'v',
        'ẋ' | 'ẍ' => 'x',
        'ς' => 'σ',
        '\u{b5}' => 'μ',
        '\u{c0}'..='\u{24f}' | '\u{1e00}'..='\u{1eff}' => {
            BARE.iter().find(|(_, of)| of.contains(small)).map_or(small, |(to, _)| *to)
        }
        _ => small,
    }
}

/// An accent written after its letter, which is part of the word and not compared.
fn accent(c: char) -> bool {
    ('\u{300}'..='\u{36f}').contains(&c)
}

/// The words of `text`, each by its place.
fn words(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        let start = at + text[at..].find(char::is_alphanumeric)?;
        let len = text[start..].find(|c: char| !c.is_alphanumeric() && !accent(c));
        at = len.map_or(text.len(), |len| start + len);
        Some(start..at)
    })
}

fn fit(word: &str, sought: &str) -> Option<Fit> {
    let mut word = word.chars().filter(|c| !accent(*c)).map(bare);
    for c in sought.chars() {
        if word.next() != Some(c) {
            return None;
        }
    }
    Some(if word.next().is_none() { Fit::Same } else { Fit::Starts })
}

impl Sought {
    /// The words of `query`, as the search takes them.
    pub fn of(query: &str) -> Self {
        let parts = |typed: &str| {
            let bared = |at: Range<usize>| typed[at].chars().filter(|c| !accent(*c)).map(bare).collect();
            words(typed).map(bared).collect::<Vec<String>>()
        };
        Self(query.split_whitespace().map(parts).filter(|p| !p.is_empty()).collect())
    }

    /// Whether there are none to look for.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The places in `text` that answer the search, each with which of its words that is and how
    /// well it fits, in the order they stand there.
    fn found(&self, text: &str) -> Vec<(usize, Fit, Range<usize>)> {
        let mut found = Vec::new();
        if self.is_empty() {
            return found;
        }
        let most = self.0.iter().map(Vec::len).max().unwrap_or(0);
        let mut last: Vec<Range<usize>> = Vec::with_capacity(most);
        for word in words(text) {
            if last.len() == most {
                last.remove(0);
            }
            last.push(word);
            for (nth, parts) in self.0.iter().enumerate() {
                let Some(from) = last.len().checked_sub(parts.len()) else { continue };
                let run = &last[from..];
                let fits = parts.iter().zip(run).enumerate().map(|(i, (part, at))| {
                    let fit = fit(&text[at.clone()], part)?;
                    (i + 1 == parts.len() || fit == Fit::Same).then_some(fit)
                });
                if let Some(Some(fit)) = fits.collect::<Option<Vec<Fit>>>().map(|f| f.last().copied()) {
                    found.push((nth, fit, run[0].start..run[run.len() - 1].end));
                }
            }
        }
        found
    }

    /// The stretches of `text` that answer the search, in order and apart: what to mark in it.
    pub fn marks(&self, text: &str) -> Vec<Range<usize>> {
        let mut at: Vec<Range<usize>> = self.found(text).into_iter().map(|(.., at)| at).collect();
        at.sort_by_key(|r| (r.start, r.end));
        let mut marks: Vec<Range<usize>> = Vec::new();
        for next in at {
            match marks.last_mut() {
                Some(last) if next.start <= last.end => last.end = last.end.max(next.end),
                _ => marks.push(next),
            }
        }
        marks
    }

    /// How many of the search's words are in `texts` together, and how many of them as whole
    /// words.
    pub fn held<'a>(&self, texts: impl IntoIterator<Item = &'a str>) -> (usize, usize) {
        let mut best: Vec<Option<Fit>> = vec![None; self.0.len()];
        for text in texts {
            for (nth, fit, _) in self.found(text) {
                best[nth] = best[nth].max(Some(fit));
            }
        }
        let whole = best.iter().filter(|b| **b == Some(Fit::Same)).count();
        (best.iter().flatten().count(), whole)
    }

    /// Whether a turn of `log` holds every word of the search as a whole word: none said before it
    /// is a better answer.
    pub fn all_in(&self, log: &[TurnRecord]) -> bool {
        self.best_of(log).is_some_and(|(held, _)| held == self.all())
    }

    fn all(&self) -> (usize, usize) {
        (self.0.len(), self.0.len())
    }

    /// The turn of `log` that holds most of the search, the newest of those that hold as much, and
    /// how much that is.
    fn best_of(&self, log: &[TurnRecord]) -> Option<((usize, usize), usize)> {
        let mut best: Option<((usize, usize), usize)> = None;
        for (at, turn) in log.iter().enumerate().rev().filter(|(_, turn)| !turn.is_note()) {
            let held = self.held(texts(turn));
            if best.is_none_or(|(most, _)| held > most) {
                best = Some((held, at));
            }
            if held == self.all() {
                break;
            }
        }
        best
    }

    /// Where in `log` the search was said: the words may be in different turns, so it is the one
    /// that holds most of them, the newest of those that hold as many.
    pub fn said_in(&self, log: &[TurnRecord]) -> Option<Said> {
        let ((held, _), at) = self.best_of(log)?;
        if held == 0 {
            return None;
        }
        let turn = &log[at];
        let rank = |(nth, text): &(usize, &str)| (self.held([*text]), *nth < 2, std::cmp::Reverse(*nth));
        let (_, text) = texts(turn).enumerate().max_by_key(rank)?;
        let (text, marks) = self.quoted(text);
        Some(Said { text, marks, asked_ms: turn.shown.asked_ms, from_end: log.len() - at })
    }

    /// A line of `text` from a word or two before the stretch where most of the words are, and
    /// what to mark in it.
    fn quoted(&self, text: &str) -> (String, Vec<Range<usize>>) {
        let found = self.found(text);
        let near = |from: usize| {
            let here = found[from..].iter().take_while(|(.., at)| at.start < found[from].2.start + QUOTED / 2);
            let mut words: Vec<(usize, Fit)> = here.map(|(nth, fit, _)| (*nth, *fit)).collect();
            words.sort_unstable_by_key(|(nth, fit)| (*nth, std::cmp::Reverse(*fit)));
            words.dedup_by_key(|(nth, _)| *nth);
            (words.len(), words.iter().filter(|(_, fit)| *fit == Fit::Same).count(), std::cmp::Reverse(from))
        };
        let Some(first) = (0..found.len()).max_by_key(|from| near(*from)) else {
            return (String::new(), Vec::new());
        };
        let at = found[first].2.start;
        let line = text[..at].rfind('\n').map_or(0, |end| end + 1);
        let over: Vec<usize> = text[line..at].split_whitespace().rev().take(BEFORE).map(|w| w.as_ptr() as usize - text.as_ptr() as usize).collect();
        let from = over.last().copied().unwrap_or(at);
        let mut line = String::with_capacity(QUOTED * 2);
        if from > 0 {
            line.push('\u{2026}');
        }
        let starts = text[..from].chars().rev().find(|c| !matches!(c, ' ' | '\t')).is_none_or(|c| c == '\n');
        let words = text[from..].lines().enumerate().flat_map(|(n, line)| shown_words(line, n > 0 || starts));
        for (i, word) in words.enumerate() {
            if line.chars().count() >= QUOTED {
                line.push('\u{2026}');
                break;
            }
            if i > 0 {
                line.push(' ');
            }
            line.extend(word.chars().take(QUOTED));
        }
        let marks = self.marks(&line);
        (line, marks)
    }
}

/// The words of a markdown `line` as they read once it is drawn: without the marks of headings,
/// lists, quotes and tables, and of bold and code. `whole`: it is there from its start.
fn shown_words(line: &str, whole: bool) -> impl Iterator<Item = String> + '_ {
    let mut leads = whole;
    line.split_whitespace().filter_map(move |word| {
        let table = word.contains('|') && word.chars().all(|c| "|-:".contains(c));
        let lead = leads && word.chars().all(|c| "#>-*+=".contains(c));
        leads = lead;
        let word = if table || lead { String::new() } else { unmarked(word) };
        (!word.is_empty()).then_some(word)
    })
}

/// `word` without its stars and backticks, but for one within it.
fn unmarked(word: &str) -> String {
    let within = |i: usize| {
        let mark = |c: &char| matches!(c, '*' | '`');
        let before = word[..i].chars().rev().find(|c| !mark(c));
        let after = word[i..].chars().find(|c| !mark(c));
        before.is_some_and(char::is_alphanumeric) && after.is_some_and(char::is_alphanumeric)
    };
    let bold = |i: usize| word[i..].starts_with("**") || word[..i].ends_with('*');
    let marks = |(i, c): (usize, char)| (c == '`' || (c == '*' && bold(i))) && !within(i);
    word.char_indices().filter(|&at| !marks(at)).map(|(_, c)| c).collect()
}

/// The texts of a turn that are searched: what was asked, what was answered, the tools.
fn texts(turn: &TurnRecord) -> impl Iterator<Item = &str> {
    [turn.prompt.as_str(), turn.written().unwrap_or(&turn.reply)].into_iter().chain(turn.tools.iter().map(String::as_str))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::turn_record::{TurnShown, UNDO_NOTE};
    use kael_shared::ProviderId;

    fn turn(asked_ms: u64, prompt: &str, reply: &str, tools: &[&str]) -> TurnRecord {
        TurnRecord {
            prompt: prompt.into(),
            provider: ProviderId::Claude,
            model: "m".into(),
            reply: reply.into(),
            tools: tools.iter().map(|t| (*t).to_string()).collect(),
            ok: true,
            shown: TurnShown { asked_ms, ..TurnShown::default() },
        }
    }

    fn marked(query: &str, text: &str) -> String {
        let mut out = text.to_string();
        for m in Sought::of(query).marks(text).into_iter().rev() {
            out.insert(m.end, ']');
            out.insert(m.start, '[');
        }
        out
    }

    #[test]
    fn a_word_is_found_at_the_start_of_one_small_and_without_accents() {
        assert_eq!(marked("pars", "The Parser parses; unparsed."), "The [Parser] [parses]; unparsed.");
        assert_eq!(marked("cafe", "un CAFÉ, des cafés, cafe\u{301}"), "un [CAFÉ], des [cafés], [cafe\u{301}]");
        assert_eq!(marked("Ünï", "unique"), "[unique]");
        assert_eq!(marked("解析", "解析器的空行"), "[解析器的空行]");
        assert_eq!(marked("  ", "nothing"), "nothing");
    }

    #[test]
    fn a_word_typed_with_a_mark_in_it_is_its_parts_in_a_row() {
        assert_eq!(marked("don't", "I don\u{2019}t; done that; don tea"), "I [don\u{2019}t]; done that; [don tea]");
        assert_eq!(marked("src/main.rs", "in src/main.rs, not src/lib.rs"), "in [src/main.rs], not src/lib.rs");
        assert_eq!(marked("C++ !!", "C++ and css"), "[C]++ and [css]", "marks alone look for nothing");
        assert!(Sought::of("!! ++").is_empty());
    }

    #[test]
    fn the_note_for_the_models_is_nothing_that_was_said() {
        let reply = format!("Half of it\n{}", crate::domain::turn_record::INTERRUPTED_NOTE);
        let log = [TurnRecord { ok: false, ..turn(1, "go", &reply, &[]) }];
        assert!(Sought::of("half").said_in(&log).is_some());
        assert!(Sought::of("interrupted").said_in(&log).is_none());
    }

    #[test]
    fn the_turn_that_holds_most_of_the_words_is_the_one() {
        let log = [
            turn(10, "Question number 1", "The lexer is slow", &[]),
            turn(20, "Question number 12", "The parser is slow", &["Bash cargo test"]),
            turn(30, "Question number 123", "Nothing", &[]),
            turn(40, "another thing", "slow again", &[]),
            turn(50, "undone", UNDO_NOTE, &[]),
        ];
        let at = |query: &str| Sought::of(query).said_in(&log).map(|s| (s.asked_ms, s.from_end));
        assert_eq!(at("slow parser"), Some((20, 4)));
        assert_eq!(at("slow"), Some((40, 2)), "the newest of equals");
        assert_eq!(at("number 12"), Some((20, 4)), "a whole word before the start of one");
        assert_eq!(at("cargo another"), Some((40, 2)), "words in two turns: the newest of the two");
        assert_eq!(at("undone zebra"), None, "a note isn't shown, so it isn't opened");
    }

    #[test]
    fn what_is_quoted_starts_a_word_or_two_before_and_is_one_line() {
        let text = "First of all, hello.\nThen the question number 1234: what about\n\n  the parser? ";
        let log = [turn(7, text, "no", &["Read parser.rs"])];
        let said = Sought::of("1234").said_in(&log).unwrap();
        assert_eq!(said.text, "\u{2026}question number 1234: what about the parser?");
        assert_eq!(said.marks.iter().map(|m| &said.text[m.clone()]).collect::<Vec<_>>(), ["1234"]);
        let said = Sought::of("then").said_in(&log).unwrap();
        assert!(said.text.starts_with("\u{2026}Then the question"), "no word of the line before: {}", said.text);
        let said = Sought::of("first").said_in(&log).unwrap();
        assert!(said.text.starts_with("First of all"), "{}", said.text);
        let long = format!("parser {} the parser at 1234", "word ".repeat(80));
        let said = Sought::of("1234 parser").said_in(&[turn(7, &long, "", &[])]).unwrap();
        assert_eq!(said.text, "\u{2026}word the parser at 1234");
        assert_eq!(said.marks.len(), 2);
        let said = Sought::of("word").said_in(&[turn(7, &long, "", &[])]).unwrap();
        assert!(said.text.chars().count() < QUOTED + 10 && said.text.ends_with('\u{2026}'));
    }

    #[test]
    fn a_tool_is_quoted_only_when_nothing_written_answers() {
        let log = [turn(1, "read it", "the file is read", &["Read lexer.rs", "Read parser.rs"])];
        assert_eq!(Sought::of("read").said_in(&log).unwrap().text, "read it");
        assert_eq!(Sought::of("lexer").said_in(&log).unwrap().text, "Read lexer.rs");
    }

    #[test]
    fn the_words_around_read_as_the_answer_does_without_its_markup() {
        let quote = |words: &str, reply: &str| Sought::of(words).said_in(&[turn(1, "q", reply, &[])]).map(|s| s.text).unwrap();
        assert_eq!(quote("splitter", "## Answer 4\n\nBecause **blank lines** reach the splitter. `split_line` fails.\n\n- first\n- 2 * 3"), "\u{2026}reach the splitter. split_line fails. first 2 * 3");
        assert_eq!(quote("answer", "## Answer 4\n> so it is"), "Answer 4 so it is");
        assert_eq!(quote("parser", "| File | Before |\n|---|:--|\n| parser.rs | `fails` |"), "\u{2026}parser.rs fails");
        assert_eq!(unmarked("**a**b"), "a**b");
        assert_eq!(unmarked("f(`x*y`),"), "f(x*y),");
    }
}
