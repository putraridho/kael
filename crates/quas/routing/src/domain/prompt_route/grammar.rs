//! Where in a message an instruction about routing is: the prose the person wrote, its
//! sentences, and the phrases in them that ask for or rule out a target.

use super::target::{target, Named};
use super::vocabulary::*;
use super::Avoided;
use crate::domain::decide::Pin;

/// One sentence: its lowercase words, a comma, colon or dash as a word of its own (`,`),
/// and whether it ended with a question mark.
pub(super) struct Sentence {
    pub(super) words: Vec<String>,
    pub(super) asked: bool,
}

/// What one instruction asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Ask {
    Want(Pin),
    /// This target and nothing else.
    Only(Pin),
    Avoid(Avoided),
}

impl Ask {
    pub(super) fn wanted(&self) -> Option<&Pin> {
        match self {
            Self::Want(pin) | Self::Only(pin) => Some(pin),
            Self::Avoid(_) => None,
        }
    }
}

/// One instruction, and whether it holds for the rest of the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Directive {
    pub(super) ask: Ask,
    pub(super) lasting: bool,
    /// Which sentence of the message said it.
    pub(super) sentence: usize,
}

impl Directive {
    /// Whether this later instruction replaces `earlier`: it is about the same target, or it
    /// asks for another one in a later sentence ("use codex. no, use claude").
    pub(super) fn overrides(&self, earlier: &Directive) -> bool {
        match (&self.ask, &earlier.ask) {
            (Ask::Avoid(a), Ask::Avoid(b)) => a == b,
            (Ask::Avoid(a), Ask::Want(p) | Ask::Only(p)) | (Ask::Want(p) | Ask::Only(p), Ask::Avoid(a)) => a.covers_pin(p),
            (Ask::Want(p) | Ask::Only(p), Ask::Want(q) | Ask::Only(q)) => {
                p == q || (self.sentence > earlier.sentence && self.lasting == earlier.lasting)
            }
        }
    }
}

/// What one sentence says.
#[derive(Debug, Default)]
pub(super) struct Reading {
    pub(super) directives: Vec<Directive>,
    pub(super) clears: bool,
}

/// The message without what the person did not say as an instruction: fenced and inline
/// code, quoted text, pasted blocks and quoted lines. Each leaves a placeholder word, so
/// the words around it do not join into a phrase.
pub(super) fn prose(message: &str) -> String {
    let mut text = message.replace('’', "'").replace(['“', '”'], "\"");
    while let Some(start) = text.find("<pasted_content") {
        let end = text[start..]
            .find("</pasted_content")
            .and_then(|close| text[start + close..].find('>').map(|gt| start + close + gt + 1))
            .unwrap_or(text.len());
        text.replace_range(start..end, "\n_\n");
    }
    for (mark, placeholder) in [("```", "\n_\n"), ("~~~", "\n_\n"), ("`", " _ "), ("\"", " _ ")] {
        let mut parts = text.split(mark);
        let mut out = parts.next().unwrap_or_default().to_string();
        while let Some(inside) = parts.next() {
            match parts.next() {
                Some(after) => {
                    out.push_str(placeholder);
                    out.push_str(after);
                }
                None if ["```", "~~~"].contains(&mark) => out.push_str(placeholder),
                None => {
                    out.push(' ');
                    out.push_str(inside);
                }
            }
        }
        text = out;
    }
    text.lines().filter(|l| !l.trim_start().starts_with('>')).collect::<Vec<_>>().join("\n")
}

/// The sentences of `text`. "OpenCode Go" is one word, as the provider is called.
pub(super) fn sentences(text: &str) -> Vec<Sentence> {
    let mut all = Vec::new();
    let mut current: Vec<String> = Vec::new();
    let mut end = |words: &mut Vec<String>, asked: bool| {
        if !words.is_empty() {
            all.push(Sentence { words: std::mem::take(words), asked });
        }
    };
    for line in text.lines() {
        for raw in line.split_whitespace() {
            let word = raw.trim_start_matches(['(', '[', '*', '_']).to_lowercase();
            let core = word.trim_end_matches([')', ']', '*', '.', ',', ':', ';', '!', '?']);
            let tail = &word[core.len()..];
            if ["-", "–", "—"].contains(&core) {
                current.push(",".into());
            } else if let Some(name) = current.last_mut().filter(|w| *w == "opencode" && (core == "go" || core.starts_with("go:"))) {
                *name = format!("opencode-{core}");
            } else if !core.is_empty() {
                current.push(core.to_string());
            } else if raw.starts_with('_') {
                current.push("_".into());
            }
            if tail.contains(['.', '!', '?', ';']) {
                end(&mut current, tail.contains('?'));
            } else if tail.contains([',', ':']) {
                current.push(",".into());
            }
        }
        end(&mut current, false);
    }
    all
}

/// The words after `prefix`, when `words` start with it.
/// Walks the phrase in place rather than splitting it: this runs for every phrase of every
/// list at many places in each sentence, so it is the hottest code of [`super::PromptRoute::read`].
pub(super) fn after<'a, 'w>(words: &'a [&'w str], prefix: &str) -> Option<&'a [&'w str]> {
    let mut rest = words;
    let mut phrase = prefix;
    loop {
        let (word, more) = rest.split_first()?;
        if word.as_bytes().first() != phrase.as_bytes().first() {
            return None;
        }
        let tail = phrase.strip_prefix(word)?;
        rest = more;
        if tail.is_empty() {
            return Some(rest);
        }
        phrase = tail.strip_prefix(' ')?;
    }
}

fn after_any<'a, 'w>(words: &'a [&'w str], prefixes: &[&str]) -> Option<&'a [&'w str]> {
    prefixes.iter().find_map(|p| after(words, p))
}

fn contains(words: &[&str], phrase: &str) -> bool {
    (0..words.len()).any(|at| after(&words[at..], phrase).is_some())
}

/// What came before an instruction in its clause.
#[derive(Debug, Default, Clone, Copy)]
struct Opening {
    /// How many words it took.
    skipped: usize,
    lasting: bool,
    /// It points at this turn ("this time"), so a sentence that says "from now on" elsewhere
    /// does not make it last.
    once: bool,
    only: bool,
    /// A word that asks politely ("can you", "tolong"): a question with it is a request.
    polite: bool,
    /// A word only an instruction starts with ("just", "please").
    signal: bool,
}

fn opening(words: &[&str]) -> Opening {
    let mut lead = Opening::default();
    loop {
        let rest = &words[lead.skipped..];
        let Some(word) = rest.first() else { break };
        if let Some((phrase, kind)) = LEADS.iter().find(|(phrase, _)| after(rest, phrase).is_some()) {
            lead.skipped += phrase.split(' ').count();
            lead.lasting |= *kind == Lead::Lasting;
            lead.only |= *kind == Lead::Only;
            lead.once |= *kind == Lead::Once;
            lead.signal = true;
            continue;
        }
        if !(FILLERS.contains(word) || POLITE.contains(word)) {
            break;
        }
        lead.polite |= POLITE.contains(word);
        lead.signal |= ["just", "please", "pls", "plz", "tolong", "aja", "saja"].contains(word);
        lead.skipped += 1;
    }
    lead
}

/// The closing phrases at the start of `rest`, what they say together, and what follows
/// them. A comma between two closing phrases is stepped over.
fn closings<'a, 'w>(mut rest: &'a [&'w str]) -> (Closing, &'a [&'w str]) {
    let mut said = Closing::default();
    loop {
        let (probe, comma) = match rest.split_first() {
            Some((&",", more)) => (more, true),
            _ => (rest, false),
        };
        let found = CLOSINGS.iter().find_map(|(phrase, closing, last_only)| {
            let more = after(probe, phrase)?;
            let at_end = more.is_empty() || more.first() == Some(&",");
            (!last_only || at_end).then_some((closing, more))
        });
        let Some((closing, more)) = found else { break };
        if comma && probe.is_empty() {
            break;
        }
        said.lasting |= closing.lasting;
        said.lasting_if_avoided |= closing.lasting_if_avoided;
        said.only |= closing.only;
        said.pointed |= closing.pointed;
        said.signal |= closing.signal;
        rest = more;
    }
    (said, rest)
}

/// Whether the words after a target leave the phrase an instruction about routing, and
/// what its closing phrases say.
fn ends_instruction(rest: &[&str]) -> Option<Closing> {
    let (said, rest) = closings(rest);
    match rest.first() {
        None => Some(said),
        Some(next) if GO_ON.contains(next) => Some(said),
        _ => None,
    }
}

/// The same, when nothing but closing phrases may follow the target.
fn ends_sentence(rest: &[&str]) -> Option<Closing> {
    let (said, rest) = closings(rest);
    rest.is_empty().then_some(said)
}

/// Targets in a row: "codex", "codex or grok", "claude atau codex".
fn targets<'a, 'w>(words: &'a [&'w str]) -> Option<(Vec<Named>, &'a [&'w str])> {
    let (first, mut rest) = target(words)?;
    let mut all = vec![first];
    while let Some((next, more)) = rest.split_first().filter(|(w, _)| LIST.contains(w)).and_then(|(_, more)| target(more)) {
        all.push(next);
        rest = more;
    }
    Some((all, rest))
}

fn avoided(named: Named) -> Option<Avoided> {
    match named.family {
        Some(family) => Some(Avoided::Family(family)),
        None => Avoided::of(&named.pin),
    }
}

/// What one sentence asks.
pub(super) fn read_sentence(sentence: &Sentence) -> Reading {
    let words: Vec<&str> = sentence.words.iter().map(String::as_str).collect();
    let marked = LASTING_MARKS.iter().any(|m| contains(&words, m));
    let mut found: Vec<(Ask, bool)> = Vec::new();
    let mut clears = false;
    let mut polite_sentence = false;
    let mut claimed = Vec::new();
    for start in 0..words.len() {
        if start != 0 && !JOINERS.contains(&words[start - 1]) {
            continue;
        }
        let lead = opening(&words[start..]);
        polite_sentence |= start == 0 && lead.polite;
        if sentence.asked && !lead.polite {
            continue;
        }
        let clause = &words[start + lead.skipped..];
        if hands_back(&words[start..]) || hands_back(clause) {
            clears = true;
            continue;
        }
        if let Some((ruled_out, said)) = negation(clause) {
            claimed.push(start);
            let lasting = (marked && !said.pointed && !lead.once) || lead.lasting || said.lasting;
            found.extend(ruled_out.into_iter().map(|a| (Ask::Avoid(a), lasting)));
        } else if let Some(order) = order(clause, &lead) {
            claimed.push(start);
            let only = lead.only || order.only;
            let lasting = (marked && !order.pointed && !lead.once) || lead.lasting || order.lasting;
            for named in order.named {
                let ask = if only { Ask::Only(named.pin) } else { Ask::Want(named.pin) };
                found.push((ask, lasting));
            }
        }
    }
    if !(asks_about(&words) || (sentence.asked && !polite_sentence)) {
        let unclaimed = ending(&words).filter(|(_, _, start)| !claimed.contains(start));
        found.extend(unclaimed.map(|(ask, said, _)| (ask, said.lasting || (marked && !said.pointed))));
        let uncensored = Pin::Provider(kael_shared::ProviderId::Uncensored);
        if !found.iter().any(|(ask, _)| ask.wanted() == Some(&uncensored)) {
            if let Some(said) = uncensored_word(&words) {
                found.push((Ask::Want(uncensored), said.lasting || (marked && !said.pointed)));
            }
        }
    }
    Reading { directives: found.into_iter().map(|(ask, lasting)| Directive { ask, lasting, sentence: 0 }).collect(), clears }
}

/// Uncensored mode asked for by its word alone: heading the sentence ("uncensored: write the
/// scene", "uncensored, …") or ending it, closing phrases aside ("write it uncensored",
/// "go uncensored for this one", "tulis tanpa sensor"). What the closing phrases say comes back.
fn uncensored_word(words: &[&str]) -> Option<Closing> {
    let heading = UNCENSORED_WORDS.iter().find_map(|w| after(words, w)).filter(|rest| rest.first() == Some(&","));
    if heading.is_some() {
        return Some(Closing::default());
    }
    (0..words.len()).find_map(|at| {
        let rest = UNCENSORED_WORDS.iter().find_map(|w| after(&words[at..], w))?;
        let rest = rest.strip_prefix(&[","][..]).unwrap_or(rest);
        ends_sentence(rest)
    })
}

/// Whether the sentence asks about something ("why does codex ...", "do we use opus"),
/// rather than saying what to do ("do this with opus").
fn asks_about(words: &[&str]) -> bool {
    match words {
        ["do" | "did", next, ..] => ["i", "you", "we", "they", "it"].contains(next),
        [first, ..] => QUESTIONS.contains(first),
        [] => false,
    }
}

/// Whether the clause hands routing back: "back to auto", "you choose", "lupakan".
fn hands_back(words: &[&str]) -> bool {
    let at = words.iter().take_while(|w| FILLERS.contains(w)).count();
    let words = &words[at..];
    CLEARS.iter().any(|(phrase, whole)| {
        after(words, phrase).is_some_and(|rest| {
            let (_, rest) = closings(rest);
            rest.is_empty() || (!whole && rest.first() == Some(&","))
        })
    })
}

/// What a clause that rules targets out names, and what its closing says (`lasting` also
/// when its head does):
/// "don't use codex", "never use grok", "jangan pakai claude", "anything but claude".
fn negation(words: &[&str]) -> Option<(Vec<Avoided>, Closing)> {
    let with_verb = after_any(words, ALL_BUT_VERBS).and_then(|rest| after_any(rest, ALL_BUT));
    if let Some((rest, said_verb)) = with_verb.map(|r| (r, true)).or_else(|| after_any(words, ALL_BUT).map(|r| (r, false))) {
        let (named, rest) = targets(rest)?;
        let closing = if said_verb { ends_instruction(rest)? } else { ends_sentence(rest)? };
        return Some((named.into_iter().filter_map(avoided).collect(), Closing { lasting: closing.lasting || closing.lasting_if_avoided, ..closing }));
    }
    for deny in DENY_HEADS {
        let Some(rest) = after(words, deny.phrase) else { continue };
        let rest = match after_any(rest, DENY_VERBS) {
            Some(rest) => rest,
            None if deny.needs_verb => return None,
            None => rest,
        };
        let (named, rest) = targets(rest)?;
        let closing = if deny.whole { ends_sentence(rest)? } else { ends_instruction(rest)? };
        let lasting = deny.lasting || closing.lasting || closing.lasting_if_avoided;
        return Some((named.into_iter().filter_map(avoided).collect(), Closing { lasting, ..closing }));
    }
    None
}

/// An instruction at the start of a clause that asks for targets.
struct Order {
    named: Vec<Named>,
    lasting: bool,
    only: bool,
    pointed: bool,
}

/// "use opus", "ask codex to ...", "let gemini handle this", "with grok, ...", "codex
/// please", "pakai gemini aja".
fn order(words: &[&str], lead: &Opening) -> Option<Order> {
    if let Some((rest, verb_lasting)) = WANT_VERBS.iter().find_map(|(verb, lasting)| after(words, verb).map(|r| (r, *lasting))) {
        let (only_word, rest) = match after_any(rest, &["only", "hanya", "cuma"]) {
            Some(rest) => (true, rest),
            None => (false, rest),
        };
        let (named, rest) = targets(rest)?;
        let asking = ["ask", "tanya"].contains(&words[0]) && rest.first().is_some_and(|w| ASKING.contains(w));
        let closing = if asking { Closing::default() } else { ends_instruction(rest)? };
        return Some(Order { named, lasting: verb_lasting || closing.lasting, only: only_word || closing.only, pointed: closing.pointed });
    }
    if let Some(rest) = after_any(words, LET_VERBS) {
        let (named, rest) = target(rest)?;
        let closing = match rest.first() {
            Some(does) if DOES.contains(does) => Closing::default(),
            _ => ends_sentence(rest).filter(|c| c.signal)?,
        };
        return Some(Order { named: vec![named], lasting: closing.lasting, only: closing.only, pointed: closing.pointed });
    }
    if let Some(rest) = after_any(words, &["with", "via", "on", "dengan", "lewat"]) {
        let (named, rest) = target(rest)?;
        return (rest.first() == Some(&",")).then(|| Order { named: vec![named], lasting: false, only: false, pointed: false });
    }
    let (named, rest) = targets(words)?;
    let (closing, after_closing) = closings(rest);
    let ends = after_closing.is_empty() || after_closing.first() == Some(&",");
    (ends && (closing.signal || lead.signal)).then_some(Order { named, lasting: closing.lasting, only: closing.only, pointed: closing.pointed })
}

/// How a word before a closing target ties it to the sentence.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tie {
    /// "using codex", "pakai codex": an instruction unless it describes.
    Using,
    /// "with codex", "dengan codex": also ends descriptions, so a bare provider needs more.
    With,
    /// "without codex", "tanpa codex": rules it out.
    Without,
}

fn tie(word: &str) -> Option<Tie> {
    match word {
        "using" | "via" | "pakai" | "pake" | "menggunakan" | "memakai" | "lewat" => Some(Tie::Using),
        "with" | "on" | "dengan" => Some(Tie::With),
        "without" | "tanpa" => Some(Tie::Without),
        _ => None,
    }
}

/// An instruction that ends a sentence: "... using codex", "... with opus", "... on the
/// codex model", "... pakai codex". `with` and `on` also end plain descriptions, so for a
/// bare provider they need "model" or "for this" to count. The last value is where its
/// clause starts.
fn ending(words: &[&str]) -> Option<(Ask, Closing, usize)> {
    for at in (1..words.len()).rev() {
        let Some(tie) = tie(words[at]) else { continue };
        let Some((named, rest)) = target(&words[at + 1..]) else { continue };
        let said = ends_sentence(rest)?;
        let before = words[at - 1];
        let start = words[..at].iter().rposition(|w| JOINERS.contains(w)).map_or(0, |joiner| joiner + 1);
        let clause = &words[start..at];
        let opening = clause.iter().find(|w| !FILLERS.contains(w) && !POLITE.contains(w));
        if clause.iter().any(|w| NOT_AN_ORDER.contains(w)) || opening.is_some_and(|w| SUBJECTS.contains(w)) {
            return None;
        }
        let describes = DESCRIBING.contains(&before) || before.ends_with("nya");
        if tie == Tie::Without || ["without", "tanpa"].contains(&before) {
            return Some((Ask::Avoid(avoided(named)?), Closing { lasting: said.lasting || said.lasting_if_avoided, ..said }, start));
        }
        if before == "not" || before == "bukan" {
            return None;
        }
        let said_model = words.last() == Some(&"model") || words[at + 1..].contains(&"model");
        let direct = match tie {
            Tie::Using => !describes,
            _ => matches!(named.pin, Pin::Model(..)) || said_model || said.pointed,
        };
        let ask = if said.only { Ask::Only(named.pin) } else { Ask::Want(named.pin) };
        return direct.then_some((ask, said, start));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::after;

    /// What [`after`] answered when it split the phrase on spaces and compared word by word.
    fn split_and_compare<'a, 'w>(words: &'a [&'w str], prefix: &str) -> Option<&'a [&'w str]> {
        let mut rest = words;
        for part in prefix.split(' ') {
            rest = rest.split_first().filter(|(w, _)| **w == part)?.1;
        }
        Some(rest)
    }

    #[test]
    fn after_answers_as_a_word_by_word_comparison_does() {
        let sentences: [&[&str]; 6] = [&[], &["use"], &["use", "codex", "from", "now", "on"], &["from", "now", "on", "use", "codex"], &["us", "e"], &["back", "to", "auto", ","]];
        let phrases = ["", "use", "use codex", "use co", "from now on", "from now", "from now on use codex now", "us", "u", "back to", "back  to", "back to auto ,", " use", "use "];
        for words in sentences {
            for at in 0..=words.len() {
                for phrase in phrases {
                    assert_eq!(after(&words[at..], phrase), split_and_compare(&words[at..], phrase), "{phrase:?} in {:?}", &words[at..]);
                }
            }
        }
    }
}
