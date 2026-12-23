//! Whether a request found in a message really is one. "I don't think we should use a swarm", "do
//! it yourself instead of using a swarm", "we can grill it later" and "we could grill this, but
//! let's not" all hold the words of a request: the clause around them, on both sides, says what
//! they come to.

use super::team::{names_a_way, JOB_VERBS, LEADS, VERBS, VERBS_OR_NAMES};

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
const ASKS: [&str; 14] = ["why", "how", "what", "where", "which", "is", "are", "does", "did", "was", "isn't", "doesn't", "aren't", "has"];
/// A thought about it, which asks for nothing.
const PONDERS: [&str; 13] = ["about", "whether", "wonder", "wondering", "unsure", "thought", "considered", "considering", "tried", "tempted", "debating", "doubt", "might"];
/// Another time than now.
const LATER: [&str; 7] = ["later", "tomorrow", "eventually", "someday", "sometime", "nanti", "besok"];
/// What makes a request a suggestion, which a "but" takes back.
const SUGGESTS: [&str; 6] = ["can", "could", "should", "would", "may", "think"];

/// What becomes of the request whose word stands at `at`.
pub(super) fn weigh(words: &[&str], at: usize) -> Said {
    let opinion = |clause: &[&str]| clause.contains(&"think") || matches!(clause, [.., "don't" | "dont" | "not", "go" | "try", _] | [.., "don't" | "dont" | "not", "go" | "try"]) || clause.windows(2).any(|two| matches!(two, ["not", "sure" | "worth"] | ["no", "point"]));
    let mut from = words[..at].iter().rposition(|w| [",", "but", "then", "so"].contains(w)).map_or(0, |cut| cut + 1);
    if let Some(and) = words[from..at].iter().rposition(|w| *w == "and").filter(|and| !opinion(&words[from..from + and])) {
        from += and + 1;
    }
    let to = words[at..].iter().position(|w| [",", "but"].contains(w)).map_or(words.len(), |cut| at + cut);
    let before = &words[from..at];
    let job = words[..at].iter().rposition(|w| *w == ",").map_or(0, |cut| cut + 1);
    let job = words[job..at].iter().find(|w| !LEADS.contains(w)).is_some_and(|verb| VERBS.contains(verb) || JOB_VERBS.contains(verb));
    match refusal(before, job) {
        _ if wants_more(&words[at + 1..to]) => Said::Open,
        Said::Meant | Said::Open if too_much(&words[at + 1..to]) => Said::Refused,
        Said::Meant if instead_of_another(&words[at + 1..to]) || put_off(words, before, at, to) || depends_on_the_job(words, from, at, to) || taken_back(words, before, to) || only_told(before) => Said::Open,
        said => said,
    }
}

/// What the words before the request, in its clause, say no to. "Fix the login that doesn't load,
/// with grilling" has a "no" that is about the job.
fn refusal(before: &[&str], of_a_job: bool) -> Said {
    let first = before.iter().take_while(|w| LEADS.contains(w)).count();
    if before.get(first).is_some_and(|w| ASKS.contains(w)) || matches!(before[first..], [_, "what" | "which", ..] | ["do", "you" | "we" | "i" | "they", ..] | ["when", "do" | "does" | "did" | "is" | "will" | "would" | "should", ..]) {
        return Said::Open;
    }
    let has = |a: &str, b: &str| before.windows(2).any(|two| two == [a, b]);
    if before.windows(3).any(|three| matches!(three, ["if", "you", "could" | "can" | "would"])) {
        return Said::Meant;
    }
    if before.iter().any(|w| PONDERS.contains(w)) && !has("might", "as") || has("not", "sure") {
        return Said::Open;
    }
    if has("instead", "of") || has("rather", "than") || has("no", "point") || (has("no", "reason") && !has("reason", "not")) || has("no", "need") || has("not", "worth") || has("isn't", "worth") || has("never", "mind") || before.iter().any(|w| ["without", "against", "refrain", "nevermind"].contains(w)) {
        return Said::Refused;
    }
    let Some(no) = before.iter().rposition(|w| NO.contains(w)) else { return Said::Meant };
    if before[no + 1..].iter().take(3).any(|w| STILL_ASKS.contains(w)) || (before[no] != "no" && before.get(no + 1).is_some_and(|w| ["just", "only"].contains(w))) || (before[no] == "not" && no > 0 && before[no - 1] == "reason") {
        return Said::Meant;
    }
    if before[no] == "never" && no > 0 && ["i", "we", "you"].contains(&before[no - 1]) {
        return Said::Open;
    }
    if ["didn't", "doesn't", "isn't"].contains(&before[no]) || before.iter().any(|w| ["says", "said"].contains(w)) {
        return if of_a_job { Said::Meant } else { Said::Open };
    }
    if no <= first || SPEAKERS.contains(&before[no - 1]) {
        return Said::Refused;
    }
    if of_a_job { Said::Meant } else { Said::Open }
}

/// "You don't grill this enough" asks for more of it.
pub(super) fn wants_more(rest: &[&str]) -> bool {
    rest.iter().take_while(|w| **w != ",").last() == Some(&"enough") && !rest.iter().any(|w| ["is", "are"].contains(w))
}

/// The verdict said of it: "using a swarm for this is overkill", "a swarm would be a waste". In
/// "use a swarm to remove unnecessary imports" and "grill this and say what isn't needed" the
/// words are about the job.
fn too_much(rest: &[&str]) -> bool {
    let said = rest.split(|w| ["to", "and", "so", "even", "that", "which", "because", "if", "unless", "until"].contains(w)).next().unwrap_or_default();
    let Some(is) = said.iter().position(|w| ["is", "are", "would", "seems", "feels", "sounds", "isn't", "aren't", "wouldn't"].contains(w)) else { return false };
    let verdict = &said[is..];
    verdict.iter().any(|w| ["overkill", "waste", "wasteful", "unnecessary", "pointless", "excessive", "needless"].contains(w))
        || verdict.windows(2).any(|two| matches!(two, ["too", "much"] | ["bad", "idea"] | ["isn't" | "aren't" | "not" | "be", "worth" | "needed" | "necessary"] if two != ["be", "needed"]))
}

/// "Use orchestration instead of choreography" names what is built. "… instead of doing it
/// yourself" and "… instead of one agent" say how to work.
fn instead_of_another(rest: &[&str]) -> bool {
    let another_way = |rest: &[&str]| rest.iter().take(3).any(|w| names_a_way(w));
    matches!(rest, ["instead", "of", other, ..] if !other.ends_with("ing") && !["one", "a", "an", "just", "the", "you"].contains(other) && !another_way(&rest[2..]))
}

/// Whether what follows an "and" is a clause of its own: "skip the docs and do it with a swarm",
/// "… and a swarm is overkill". "Don't go and start a swarm" is one, and so is what somebody
/// doesn't think or want.
fn starts_anew(before: &[&str], after: &[&str]) -> bool {
    let one = matches!(before, [.., "go" | "try"]) || before.iter().any(|w| ["think", "want", "need"].contains(w));
    let anew = match after {
        ["a" | "the", way] | [way] => names_a_way(way),
        [verb, ..] => ["do", "run", "have", "get", "turn", "start", "try"].contains(verb) || VERBS.contains(verb) || JOB_VERBS.contains(verb) || VERBS_OR_NAMES.contains(verb),
        [] => false,
    };
    anew && !one
}

/// Whether the word at `at`, one of these ways to work, is turned down by its clause, whatever the
/// words of a request would be: "there's no need to grill this", "I don't think this needs a
/// swarm", "this shouldn't be grilled", "never mind the swarm", "a swarm is overkill here".
pub(super) fn declined(words: &[&str], at: usize, on_the_job: bool) -> bool {
    let from = words[..at].iter().rposition(|w| [",", "but", "then", "so"].contains(w)).map_or(0, |cut| cut + 1);
    let from = words[from..at].iter().rposition(|w| *w == "and").filter(|and| starts_anew(&words[from..from + and], &words[from + and + 1..=at])).map_or(from, |and| from + and + 1);
    let to = words[at..].iter().position(|w| [",", "but"].contains(w)).map_or(words.len(), |cut| at + cut);
    if words[from..at].windows(2).any(|two| matches!(two, ["reason", "not"] | ["harm", "in"])) {
        return false;
    }
    let soft = |w: &&str| LEADS.contains(w) || ["probably", "really", "definitely", "honestly", "i", "think", "believe", "guess", "a", "an", "using", "swarming"].contains(w);
    let clause = &words[from..at];
    if clause.iter().all(soft) && matches!(&words[at + 1..to], ["is" | "would" | "seems" | "feels" | "sounds" | "for" | "here" | "isn't" | "this" | "it" | "everything", ..]) {
        return too_much(&words[at + 1..to]);
    }
    let on_the_job = on_the_job || matches!(&words[at + 1..to], ["is" | "would" | "are", ..] if words[at + 1..to].iter().any(|w| ["needed", "necessary", "required", "worth", "useful", "help"].contains(w)));
    if !on_the_job || clause.iter().any(|w| ["until", "till", "before", "without", "unless", "forget"].contains(w) && clause.first() != Some(w)) {
        return false;
    }
    let bare: Vec<&str> = clause.iter().copied().filter(|w| !["a", "an", "any", "the"].contains(w)).collect();
    if matches!(bare[..], [.., "instead", "of"] | [.., "rather", "than"]) || matches!(bare[..], [.., "this" | "it" | "that" | "it's", "is", "too", _, "to"] | ["it's", "too", _, "to"] | ["too", _, "to"]) {
        return true;
    }
    let used = clause.iter().rfind(|w| !["a", "an", "any", "another", "the"].contains(w)).is_some_and(|w| ["using", "with", "in", "as", "via"].contains(w));
    if used && refusal(clause, false) == Said::Refused {
        return true;
    }
    let clause: Vec<&str> = clause.iter().copied().filter(|w| !["probably", "really", "definitely", "honestly", "actually", "just", "even", "ever"].contains(w)).collect();
    let clause = &clause[clause.iter().take_while(|w| LEADS.contains(w)).count()..];
    let no = |w: &str| ["don't", "dont", "not", "shouldn't", "needn't", "won't", "doesn't"].contains(&w);
    match clause {
        ["there's" | "theres" | "see", "no", "need" | "point" | "reason" | "use" | "time", ..] | ["there", "is", "no", "need" | "point" | "reason" | "use" | "time", ..] | ["no", "need" | "point" | "reason" | "time", ..] => true,
        ["i" | "we", "see", "no", "need" | "point" | "reason", ..] => true,
        ["this" | "it" | "that", "is" | "isn't", ..] => matches!(clause, [.., "too", _, "for"] | [.., "too", _, "for", "a"] | [.., "overkill", "for"] | [.., "overkill", "for", "a"] | [_, "isn't", "worth", ..] | [_, "is", "not", "worth", ..]),
        ["hold", "off", ..] | ["i'd", "rather", "you", "didn't" | "don't", ..] => true,
        ["stop" | "quit"] => words[at] != "workers",
        ["try", "not", "to", ..] => true,
        ["don't" | "dont", "waste", ..] | ["i", "told" | "asked", "you", "not", ..] => true,
        ["never", "mind", ..] | ["nevermind", ..] | ["forget" | "scrap" | "cancel" | "drop", ..] => clause.len() < 4,
        ["i" | "we" | "you", refused, what, ..] if no(refused) && ["think", "need", "want", "use", "have", "believe"].contains(what) => true,
        ["i" | "we" | "you", "shouldn't" | "needn't", ..] | ["not", "worth", ..] | ["it's" | "its", "not", "worth", ..] => true,
        ["i" | "we", "do", "not", "think" | "need" | "want" | "believe", ..] => true,
        ["i" | "we", "would", "rather", "you", "didn't" | "don't", ..] => true,
        ["i'd" | "we'd", "prefer" | "rather", "not", ..] | ["i'd", "prefer", "no", ..] | ["i" | "we", "would", "prefer" | "rather", "not", ..] => true,
        ["this", "one", "shouldn't" | "doesn't", "be" | "need" | "require" | "have", ..] => true,
        ["this" | "it" | "that", "shouldn't" | "doesn't", "be" | "need" | "require" | "have", ..] | ["this" | "it" | "that", "should", "not", "be", ..] => true,
        _ => false,
    }
}

/// "Grill it later", "we should grill this, not now", "merge it first, we can grill it after".
fn put_off(words: &[&str], before: &[&str], at: usize, to: usize) -> bool {
    let clause = words[at + 1..to].split(|w| ["and", "so", "before", "because", "for", "to", "that"].contains(w)).next().unwrap_or_default();
    let afterwards = clause.iter().any(|w| ["afterwards", "afterward"].contains(w)) && (!words[at].starts_with("grill") || before.iter().any(|w| SUGGESTS.contains(w)));
    let then = words.get(to + 1..).unwrap_or_default();
    let another_time = |said: &[&str]| said.windows(2).any(|two| matches!(two, ["another" | "next" | "other", "time"] | ["not", "now" | "yet" | "today"]));
    let asks_too = words[at..].windows(3).any(|three| matches!(three, ["or", "do" | "should", "i" | "we" | "you"]));
    asks_too || afterwards || before.iter().chain(clause).any(|w| LATER.contains(w)) || another_time(before) || another_time(clause) || (clause.last() == Some(&"after") && before.iter().any(|w| SUGGESTS.contains(w))) || matches!(then, ["not", "now" | "yet" | "today", ..])
}

/// "Use a swarm if it's more than 20 files", "if this gets big, use 2 agents": how to work is then
/// for Jev to judge. What to grill may hang on how the work went ("grill it if it's risky").
fn depends_on_the_job(words: &[&str], from: usize, at: usize, to: usize) -> bool {
    let of_the_job = |rest: &[&str]| !rest.first().is_some_and(|w| ["possible", "needed", "necessary", "you", "you're"].contains(w));
    let before = words[..from].strip_suffix(&[","]).unwrap_or_default();
    let before = &before[before.iter().rposition(|w| *w == ",").map_or(0, |cut| cut + 1)..];
    let clause = words[at..to].split(|w| ["and", "even"].contains(w)).next().unwrap_or_default();
    let after = clause.iter().position(|w| *w == "if").map(|cut| &words[at + cut + 1..to]);
    !words[at].starts_with("grill") && after.is_some_and(of_the_job)
        || at - from < 4 && matches!(before, ["when" | "whenever" | "if", "the" | "a" | "an", "user" | "player" | "customer" | "visitor" | "admin", ..] | ["when" | "whenever" | "if", "users" | "someone" | "somebody" | "players", ..])
        || !words[at].starts_with("grill") && matches!(before, ["if", "this" | "it" | "it's" | "that" | "there" | "there's", ..])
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
    if before.windows(3).any(|three| matches!(three, ["if", "you", "could" | "can" | "would"])) {
        return false;
    }
    let asks = ["want", "need", "like", "can", "could", "should", "would", "will", "must", "have", "do", "prefer", "love", "think", "also", "just", "really", "only", "still"];
    matches!(clause, ["i" | "we" | "you" | "they" | "he" | "she" | "i've" | "we've", next, ..] if !asks.contains(next))
}

/// What turns down the way to work that its clause names, however the rest is worded.
const DISMISSES: [&str; 43] = [
    "not needed", "not necessary", "not worth", "be needed", "be necessary", "is needed", "overkill", "unnecessary", "a waste", "makes no sense", "no sense", "highly doubt", "i doubt", "see why", "see the point", "doesn't warrant", "doesn't deserve", "doesn't call", "big enough", "too small for", "not a fan",
    "i'm against", "pass on", "enough with", "nobody asked", "remember not", "no circumstances", "feel like", "rather you not", "prefer you don't", "shouldn't need", "left for", "with skipping", "fine to skip", "ok to skip", "free to skip", "allowed to skip", "mind skipping", "about grilling", "about using", "nothing here needs", "doesn't need", "don't need",
];

/// Whether the clause of the way to work at `at` turns it down by one of these: "I doubt this needs
/// a swarm", "grilling won't be necessary", "I'm ok with skipping the grilling". A job that is told
/// of ("fix the page that says no agents are needed") starts with what to do.
pub(super) fn dismissed(words: &[&str], at: usize) -> bool {
    let from = words[..at].iter().rposition(|w| [",", "but", "and", "so"].contains(w)).map_or(0, |cut| cut + 1);
    let to = words[at..].iter().position(|w| [",", "but"].contains(w)).map_or(words.len(), |cut| at + cut);
    let clause = &words[from..to];
    let clause = &clause[clause.iter().take_while(|w| LEADS.contains(w)).count()..];
    let job = clause.first().is_some_and(|w| VERBS.contains(w) || JOB_VERBS.contains(w) || VERBS_OR_NAMES.contains(w) || ASKS.contains(w));
    if job || clause.len() > 14 || clause.iter().any(|w| ["if", "when", "that", "which", "where", "until", "says", "users", "user"].contains(w)) {
        return false;
    }
    let says = |phrase: &&str| {
        let parts: Vec<&str> = phrase.split(' ').collect();
        clause.windows(parts.len()).any(|said| said == parts)
    };
    let no = clause.iter().any(|w| NO.contains(w) || ["nothing", "doubt", "dont"].contains(w));
    DISMISSES.iter().filter(|phrase| !["be needed", "be necessary", "is needed", "see why", "see the point", "big enough", "feel like", "about grilling", "about using"].contains(phrase) || no).any(says)
}

/// Whether a sentence answers a question with a no: "Grill it? Nah, too small."
pub(super) fn says_no(words: &[String]) -> bool {
    let first = |n: usize| words.get(n).map(String::as_str).unwrap_or_default();
    ["no", "nah", "nope"].contains(&first(0)) && (words.len() < 2 || [",", "need", "thanks", "just", "too", "it's"].contains(&first(1))) || (first(0) == "not" && ["needed", "necessary", "worth", "now"].contains(&first(1))) || (first(0) == "skip" && first(1) == "it")
}

/// A sentence that takes back what was just said, or suggested as a question (`asked`): "Grill
/// this? No.", "But let's not."
pub(super) fn takes_it_back(words: &[&str], asked: bool) -> bool {
    let said = &words[words.iter().take_while(|w| ["but", "actually", "hmm", "well", "ok", "wait", "or", ","].contains(w)).count()..];
    let no = |said: &[&str]| matches!(said, ["no" | "nah" | "nope"] | ["no" | "nah" | "nope", ",", ..] | ["no", "need" | "thanks", ..] | ["not", "needed" | "necessary", ..] | ["skip", "it", ..]);
    let scrapped = matches!(said, ["please", "don't" | "dont"] | ["don't" | "dont"] | ["let's" | "lets", "not"] | ["never", "mind"] | ["nevermind" | "nvm" | "jk"] | ["not", "now" | "yet" | "really"]);
    let said_after = said.iter().position(|w| *w != "nah" && *w != "no" && *w != ",").map_or(&said[said.len()..], |from| &said[from..]);
    let forgotten = matches!(said_after, ["scratch" | "forget" | "cancel" | "scrap" | "skip", "that" | "it" | "this", ..] | ["on", "second", "thought", ",", "don't" | "no", ..] | ["on", "second", "thought", "don't" | "no", ..] | ["don't"] | ["wait"] | ["wait", ",", "never" | "nevermind" | "nvm" | "don't", ..] | ["never", "mind", ..]);
    let waited = words.first().is_some_and(|w| ["wait", "hmm", "actually"].contains(w)) && matches!(said, ["no"] | ["no", ",", ..]);
    let by_itself = words.first().is_some_and(|w| ["actually", "nah", "no", "wait"].contains(w)) && words.ends_with(&["do", "it", "yourself"]);
    by_itself || (asked && no(said)) || scrapped || forgotten || waited
}
