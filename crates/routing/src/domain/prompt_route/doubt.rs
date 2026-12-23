//! Whether a request found in a message really is one. "I don't think we should use a swarm", "do
//! it yourself instead of using a swarm", "we can grill it later" and "we could grill this, but
//! let's not" all hold the words of a request: the clause around them says what they come to.

use super::team::{JOB_VERBS, LEADS, VERBS};

/// What the clause around a request makes of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Said {
    /// It is asked for.
    Meant,
    /// The clause says not to.
    Refused,
    /// It is asked about, put off, told of, or taken back: nothing is asked.
    Open,
}

/// These say no by themselves to what the speaker or the reader would do.
const NO: [&str; 19] = ["no", "quit", "stop", "avoid", "skip", "don't", "dont", "never", "not", "shouldn't", "needn't", "can't", "cannot", "won't", "wouldn't", "didn't", "doesn't", "isn't", "nothing"];
/// After a "don't", these ask for what follows: "don't forget to grill it".
const STILL_ASKS: [&str; 5] = ["forget", "hesitate", "mind", "afraid", "matter"];
/// Who says or takes the instruction, right before the "no" of a refusal.
const SPEAKERS: [&str; 14] = ["i", "we", "you", "i'd", "we'd", "do", "to", "should", "can", "rather", "better", "let's", "lets", "really"];
/// A clause that starts with one of these asks about it: "is it worth using a swarm?".
const ASKS: [&str; 9] = ["is", "are", "does", "did", "was", "isn't", "doesn't", "aren't", "has"];
/// A thought about it, which asks for nothing.
const PONDERS: [&str; 12] = ["whether", "wonder", "wondering", "unsure", "thought", "considered", "considering", "tried", "tempted", "debating", "doubt", "might"];
/// Another time than now.
const LATER: [&str; 9] = ["later", "tomorrow", "afterwards", "afterward", "eventually", "someday", "sometime", "nanti", "besok"];
/// What makes a request a suggestion, which a "but" takes back.
const SUGGESTS: [&str; 6] = ["can", "could", "should", "would", "may", "think"];

/// What becomes of the request whose word stands at `at`.
pub(super) fn weigh(words: &[&str], at: usize) -> Said {
    let opinion = |clause: &[&str]| clause.contains(&"think") || clause.windows(2).any(|two| matches!(two, ["not", "sure" | "worth"] | ["no", "point"]));
    let mut from = words[..at].iter().rposition(|w| [",", "but", "then", "so"].contains(w)).map_or(0, |cut| cut + 1);
    if let Some(and) = words[from..at].iter().rposition(|w| *w == "and").filter(|and| !opinion(&words[from..from + and])) {
        from += and + 1;
    }
    let to = words[at..].iter().position(|w| [",", "but"].contains(w)).map_or(words.len(), |cut| at + cut);
    let before = &words[from..at];
    let job = words[..at].iter().rposition(|w| *w == ",").map_or(0, |cut| cut + 1);
    let job = words[job..at].iter().find(|w| !LEADS.contains(w)).is_some_and(|verb| VERBS.contains(verb) || JOB_VERBS.contains(verb));
    match refusal(before, job) {
        Said::Meant if put_off(words, before, at, to) || depends_on_the_job(words, from, at, to) || taken_back(words, before, to) || only_told(before) => Said::Open,
        said => said,
    }
}

/// What the words before the request, in its clause, say no to. "Fix the login that doesn't load,
/// with grilling" has a "no" that is about the job.
fn refusal(before: &[&str], of_a_job: bool) -> Said {
    let first = before.iter().take_while(|w| LEADS.contains(w)).count();
    if before.get(first).is_some_and(|w| ASKS.contains(w)) || matches!(before[first..], ["do", "you" | "we" | "i" | "they", ..]) {
        return Said::Open;
    }
    let has = |a: &str, b: &str| before.windows(2).any(|two| two == [a, b]);
    if before.iter().any(|w| PONDERS.contains(w)) && !has("might", "as") || has("not", "sure") {
        return Said::Open;
    }
    if has("instead", "of") || has("rather", "than") || has("no", "point") || has("no", "reason") || has("no", "need") || has("not", "worth") || has("isn't", "worth") || before.contains(&"without") {
        return Said::Refused;
    }
    let Some(no) = before.iter().rposition(|w| NO.contains(w)) else { return Said::Meant };
    if before[no + 1..].iter().take(3).any(|w| STILL_ASKS.contains(w)) {
        return Said::Meant;
    }
    if no <= first || SPEAKERS.contains(&before[no - 1]) {
        return Said::Refused;
    }
    if of_a_job { Said::Meant } else { Said::Open }
}

/// "Grill it later", "we should grill this, not now", "merge it first, we can grill it after".
fn put_off(words: &[&str], before: &[&str], at: usize, to: usize) -> bool {
    let clause = words[at + 1..to].split(|w| *w == "and").next().unwrap_or_default();
    let then = words.get(to + 1..).unwrap_or_default();
    let another_time = |said: &[&str]| said.windows(2).any(|two| matches!(two, ["another" | "next" | "other", "time"] | ["not", "now" | "yet" | "today"]));
    before.iter().chain(clause).any(|w| LATER.contains(w)) || another_time(before) || another_time(clause) || (clause.last() == Some(&"after") && before.iter().any(|w| SUGGESTS.contains(w))) || matches!(then, ["not", "now" | "yet" | "today", ..])
}

/// "Use a swarm if it's more than 20 files", "if this gets big, use 2 agents": how to work is then
/// for Jev to judge. What to grill may hang on how the work went ("grill it if it's risky").
fn depends_on_the_job(words: &[&str], from: usize, at: usize, to: usize) -> bool {
    let of_the_job = |rest: &[&str]| !rest.first().is_some_and(|w| ["possible", "needed", "necessary", "you", "you're"].contains(w));
    let before = words[..from].strip_suffix(&[","]).unwrap_or_default();
    let before = &before[before.iter().rposition(|w| *w == ",").map_or(0, |cut| cut + 1)..];
    let after = words[at..to].iter().position(|w| *w == "if").map(|cut| &words[at + cut + 1..to]);
    !words[at].starts_with("grill") && (after.is_some_and(of_the_job) || matches!(before, ["if", "this" | "it" | "it's" | "that" | "there" | "there's", ..]))
}

/// "We could grill this, but let's not", "we should swarm this but it's small". What to do beside
/// it takes nothing back ("we should grill this but keep it short").
fn taken_back(words: &[&str], before: &[&str], to: usize) -> bool {
    let suggested = before.iter().any(|w| SUGGESTS.contains(w)) && !before.windows(2).any(|two| matches!(two, ["can" | "could" | "would" | "will", "you"]));
    let but = words[to..].iter().position(|w| *w == "but").map(|cut| &words[to + cut + 1..]);
    suggested && but.is_some_and(|rest| !rest.first().is_some_and(|w| ["keep", "leave", "make", "first", "please", "also"].contains(w)))
}

/// "We ran it with a swarm", "I switched to using a swarm": what somebody did or does.
fn only_told(before: &[&str]) -> bool {
    let clause = &before[before.iter().take_while(|w| LEADS.contains(w)).count()..];
    let asks = ["want", "need", "like", "can", "could", "should", "would", "will", "must", "have", "do", "prefer", "love", "think", "also", "just", "really", "only", "still"];
    matches!(clause, ["i" | "we" | "you" | "they" | "he" | "she" | "i've" | "we've", next, ..] if !asks.contains(next))
}

/// A sentence that takes back what was just suggested: "Grill this? No.", "But let's not."
pub(super) fn takes_it_back(words: &[&str]) -> bool {
    let said = &words[words.iter().take_while(|w| ["but", "actually", "hmm", "well", "ok", "wait", "or", ","].contains(w)).count()..];
    matches!(said, ["no" | "nah" | "nope"] | ["no" | "nah" | "nope", ",", ..] | ["let's" | "lets", "not"] | ["never", "mind"] | ["nevermind"] | ["not", "now" | "yet" | "really"])
}
