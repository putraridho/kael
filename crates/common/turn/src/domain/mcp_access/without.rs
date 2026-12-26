//! Whether a prompt names a server only to go without it: "don't use linear", "tanpa linear".
use super::{BEFORE, BETWEEN};

/// What joins the parts of a list.
const AND: [&str; 5] = ["or", "nor", "and", "atau", "dan"];
/// What asks for the reason that something isn't used, and so wants it: "why don't you use linear".
const WHY: [&str; 4] = ["why", "kenapa", "mengapa", "knp"];
/// How many words before a name can be about it.
const REACH: usize = 24;

/// Whether the server at `at` in `words` is one to go without. What stands before the end of a sentence
/// is of something else, and so is what stands before a comma that isn't one of a list.
pub(super) fn is_ruled_out(words: &[String], at: usize) -> bool {
    let near = &words[at.saturating_sub(REACH)..at];
    let start = near.iter().rposition(String::is_empty).map_or(0, |end| end + 1);
    let after: Vec<&str> = words[at + 1..].iter().map(String::as_str).take(REACH).take_while(|word| !word.is_empty()).collect();
    let (before, is_far) = before_the_list(near[start..].iter().map(String::as_str).collect(), &after);
    let start = before.iter().rposition(|word| *word == ",").map_or(0, |comma| comma + 1);
    is_said_to_go(&before[start..], is_far, stands_alone(&after))
}

/// `before` without the other parts of the list that the server stands in, and whether that went over a
/// comma. A comma is one of a list only where that has an "or" or an "and".
fn before_the_list<'a>(mut before: Vec<&'a str>, after: &[&str]) -> (Vec<&'a str>, bool) {
    let mut is_list = goes_on(after);
    let mut is_far = false;
    loop {
        while before.last().is_some_and(|word| BETWEEN.contains(word)) {
            before.pop();
        }
        match before[..] {
            [.., ",", and] if AND.contains(&and) => before.truncate(before.len() - 1),
            [.., _, and] if AND.contains(&and) => before.truncate(before.len() - 2),
            [.., _, ","] if is_list => {
                is_far = true;
                before.truncate(before.len() - 2);
            }
            _ => return (before, is_far),
        }
        is_list = true;
    }
}

/// Whether `after`, the words that follow a name, bring a list to its end: "…, jira or github".
fn goes_on(mut after: &[&str]) -> bool {
    while let [",", next, rest @ ..] = after {
        if AND.contains(next) {
            return true;
        }
        after = rest;
    }
    after.first().is_some_and(|word| AND.contains(word))
}

/// Whether the server itself is meant, and not a thing that is called after it: "no linear, please",
/// but not "no linear regression".
fn stands_alone(after: &[&str]) -> bool {
    const ALONE: [&str; 16] = [",", "mcp", "server", "plugin", "tool", "tools", "please", "here", "now", "at", "for", "this", "ya", "dulu", "alone", "out"];
    after.first().is_none_or(|next| ALONE.contains(next) || AND.contains(next))
}

fn is_said_to_go(before: &[&str], is_far: bool, is_alone: bool) -> bool {
    const LOOKING: [&str; 7] = ["open", "touch", "check", "query", "buka", "cek", "sentuh"];
    const LESS: [&str; 14] = ["ever", "even", "want", "need", "you", "to", "for", "me", "go", "bother", "rely", "on", "sampai", "dulu"];
    const USING: [&str; 7] = ["using", "with", "pakai", "pake", "memakai", "gunakan", "menggunakan"];
    const NO: [&str; 11] = ["tidak", "tak", "gak", "ga", "nggak", "enggak", "ngga", "engga", "gk", "tdk", "ndak"];
    const MAY_I: [&str; 5] = ["bisa", "boleh", "mau", "perlu", "kalau"];
    let is_verb = |word: &&str| BETWEEN.contains(word) || BEFORE.contains(word) || (is_alone && LOOKING.contains(word));
    let used = before.iter().rposition(|word| !is_verb(word)).map_or(0, |last| last + 1);
    let end = before[..used].iter().rposition(|word| !LESS.contains(word)).map_or(0, |last| last + 1);
    let (said, less, verb) = (&before[..end], &before[end..used], before.get(used).copied().unwrap_or_default());
    let is_direct = less.is_empty();
    let needs = less.first() == Some(&"need");
    let is_using = is_direct && USING.contains(&verb);
    let asks_why = |not: usize| said[..end - not].iter().rev().take(2).any(|word| WHY.contains(word));
    let is_order = |not: usize| !asks_why(not) && !(is_far && is_direct && verb.is_empty());
    let is_wanted = |not: usize| said[..end - not].iter().any(|word| WHY.contains(word) || ["t", "not", "never", "dont", "cannot", "jangan", "nothing"].contains(word));
    match *said {
        [.., "don", "t"] => is_order(2),
        [.., "shouldn" | "mustn", "t"] | [.., "should" | "must" | "rather" | "better", "not"] | [.., "let", "s", "not"] => is_direct && is_order(2),
        [.., "you", "can", "t"] | [.., "you", "can" | "may", "not"] => is_direct && is_order(3),
        [.., "won", "t"] => needs,
        [.., "do", "not"] => is_order(2),
        [.., "not"] => is_direct && (is_using || verb.is_empty()) && is_order(1),
        [.., "you", "cannot"] => is_direct && is_order(1),
        [.., "never" | "dont" | "jangan" | "jgn" | "bukan" | "gausah"] => is_order(1),
        [.., "instead", "of"] | [.., "rather" | "other", "than"] | [.., "anything" | "everything", "but"] => !is_wanted(2),
        [.., "without" | "avoid" | "skip" | "except" | "neither" | "tanpa" | "hindari" | "kecuali" | "daripada" | "ketimbang"] => !is_wanted(1),
        [.., "stop" | "quit" | "berhenti"] => is_using && !is_wanted(1),
        [.., "ignore" | "disable" | "leave" | "abaikan" | "matikan"] => is_direct && is_alone && !is_wanted(1),
        [.., "no"] => needs || (is_direct && verb.is_empty() && is_alone),
        [.., no, "usah" | "perlu"] => NO.contains(&no) && !asks_why(2),
        [.., asks, no] if NO.contains(&no) => is_using && !MAY_I.contains(&asks) && !asks_why(1),
        [no] => is_using && NO.contains(&no),
        _ => false,
    }
}
