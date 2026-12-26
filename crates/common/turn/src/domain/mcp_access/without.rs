//! Whether a prompt names a server only to go without it: "don't use linear", "tanpa linear".
use super::{BEFORE, BETWEEN};

/// What joins the parts of a list.
const AND: [&str; 5] = ["or", "nor", "and", "atau", "dan"];
/// What asks for the reason that something isn't used, and so wants it: "why don't you use linear".
const WHY: [&str; 8] = ["why", "reason", "come", "kenapa", "mengapa", "knp", "kok", "apakah"];
/// How many words before a name can be about it.
const REACH: usize = 24;

/// Whether the server at `at` in `words` is one to go without. What stands before the end of a sentence
/// is of something else, and so is what stands before a comma that isn't one of a list.
pub(super) fn is_ruled_out(words: &[String], at: usize) -> bool {
    let near = &words[at.saturating_sub(REACH)..at];
    let start = near.iter().rposition(String::is_empty).map_or(0, |end| end + 1);
    let after: Vec<&str> = words[at + 1..].iter().map(String::as_str).take(REACH).take_while(|word| !word.is_empty()).collect();
    let (before, is_far) = before_the_list(near[start..].iter().map(String::as_str).collect(), &after);
    if is_ruled_out_after(&after) && !before.iter().any(|word| WHY.contains(word) || ["if", "when", "whether", "who", "does"].contains(word)) {
        return true;
    }
    let start = before.iter().rposition(|word| *word == ",").map_or(0, |comma| comma + 1);
    !has_a_condition(&after) && is_said_to_go(&before[start..], is_far, &after)
}

/// Whether `after`, the words that follow a name, rule it out: "linear should not be used".
fn is_ruled_out_after(after: &[&str]) -> bool {
    let after = &after[after.iter().take_while(|word| ["mcp", "server", "plugin"].contains(word)).count()..];
    // What limits it follows: "linear should not be used by guests".
    let is_all = |rest: &[&str]| matches!(rest, [] | [",", ..] | ["here" | "now" | "at" | "anymore" | "any" | "for", "this" | "all" | "more", ..] | ["here" | "now" | "anymore"]);
    matches!(after, ["should" | "must", "not", "be", "used", rest @ ..] | ["shouldn" | "mustn", "t", "be", "used", rest @ ..] | ["is", "off", "limits", rest @ ..] if is_all(rest))
}

/// Whether `after`, the words that follow a name, say that it is to be used, only not always: "never use linear without asking".
fn has_a_condition(after: &[&str]) -> bool {
    match after {
        ["until", "further", "notice", ..] | ["only", "because", ..] => false,
        [",", "but", "now", ..] => true,
        ["only" | "without" | "unless" | "until" | "before" | "except", ..] | [",", "unless" | "except", ..] | ["more", "than", ..] | ["much" | "often" | "enough", ..] => true,
        _ => false,
    }
}

/// Whether what `before` a "not" says makes it a case and no order: "if you don't use linear".
fn is_a_case(before: &[&str]) -> bool {
    matches!(before, [.., "if" | "when"] | [.., "if" | "when", "i" | "you" | "we" | "they" | "it"])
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

/// Whether the words `before` a server say to go without it. In doubt they don't: a server that is named for
/// nothing is only looked for, and one that is wanted would be missing.
fn is_said_to_go(before: &[&str], is_far: bool, after: &[&str]) -> bool {
    let (is_alone, is_over) = (stands_alone(after), matches!(after, ["anymore", ..] | ["any", "more", ..]));
    const LOOKING: [&str; 15] = ["open", "touch", "check", "query", "access", "search", "read", "browse", "look", "at", "in", "into", "buka", "cek", "sentuh"];
    /// Who says such a word of themselves, and can want what is in the server: "I don't want to open linear, list my tickets".
    const THEMSELVES: [&str; 8] = ["i", "we", "can", "saya", "aku", "gue", "kami", "kita"];
    const LESS: [&str; 16] = ["ever", "even", "want", "need", "you", "to", "for", "me", "go", "bother", "rely", "on", "sampai", "dulu", "pernah", "sekali-kali"];
    const USING: [&str; 9] = ["using", "calling", "asking", "with", "pakai", "pake", "memakai", "gunakan", "menggunakan"];
    const NO: [&str; 11] = ["tidak", "tak", "gak", "ga", "nggak", "enggak", "ngga", "engga", "gk", "tdk", "ndak"];
    const MAY_I: [&str; 6] = ["bisa", "boleh", "mau", "perlu", "kalau", "kamu"];
    let is_verb = |word: &&str| BETWEEN.contains(word) || BEFORE.contains(word) || USING.contains(word) || (is_alone && LOOKING.contains(word));
    let used = before.iter().rposition(|word| !is_verb(word)).map_or(0, |last| last + 1);
    let end = before[..used].iter().rposition(|word| !LESS.contains(word)).map_or(0, |last| last + 1);
    let (said, less, verb) = (&before[..end], &before[end..used], before.get(used).copied().unwrap_or_default());
    let is_direct = less.is_empty();
    let needs = less.first() == Some(&"need");
    let is_using = is_direct && USING.contains(&verb);
    let asks_why = |not: usize| said[..end - not].iter().rev().take(3).any(|word| WHY.contains(word)) || is_a_case(&said[..end - not]);
    let is_order = |not: usize| !(asks_why(not) || is_far && is_direct && verb.is_empty());
    let is_wanted = |not: usize| said[..end - not].iter().any(|word| WHY.contains(word) || ["t", "not", "never", "dont", "cannot", "jangan", "nothing"].contains(word));
    let looks = LOOKING.contains(&verb) || less.contains(&"go");
    if less.first() == Some(&"you") || (looks && !less.contains(&"you") && (needs || said.iter().any(|word| THEMSELVES.contains(word)))) {
        return false;
    }
    if ["in", "at", "into"].contains(&verb) {
        return false;
    }
    // "we stopped using linear, use jira", but not "…, export all that is left".
    let is_over_and_done = matches!(after, [] | [",", "use" | "so" | "it", ..] | ["so", ..]);
    let is_me = |who: &[&str]| matches!(who, [.., "i"] | [.., "i", "already" | "just" | "ve"] | [.., "i", "ve" | "have", "already" | "just"]);
    match *said {
        [.., "don", "t"] => is_order(2),
        [.., "shouldn" | "mustn", "t"] | [.., "should" | "must" | "rather" | "better", "not"] | [.., "let", "s", "not"] => is_direct && is_order(2),
        [.., "you", "can", "t"] | [.., "you", "can" | "may", "not"] => is_direct && is_order(3),
        [.., "don", "t", "have"] | [.., "do", "not", "have"] => *less == ["to"] && is_order(3),
        [.., "won", "t"] => needs,
        [.., "do", "not"] => is_order(2),
        [ref who @ .., "told" | "asked", "you", "not"] if is_me(who) => *less == ["to"] && !verb.is_empty() && is_order(4),
        [.., "rather" | "prefer", "you", "not"] => is_direct && !verb.is_empty() && is_order(3),
        [.., "m", "not"] | [.., "we", "re" | "are", "not"] if is_over => is_direct && is_using && !asks_why(1),
        [.., "you" | "re" | "s" | "m", "not"] | [.., "you" | "they" | "we", "are", "not"] | [.., "or", "not"] | [.., "you" | "i", "never"] => false,
        [.., "not"] => (is_direct && (is_using || verb.is_empty()) || *less == ["to"] && !verb.is_empty()) && is_order(1),
        [.., "no", "longer"] => is_direct && !verb.is_empty() && !asks_why(2),
        [.., "you", "cannot"] => is_direct && is_order(1),
        [.., "never" | "dont" | "jangan" | "jgn" | "bukan" | "gausah"] => is_order(1),
        [.., "instead", "of"] | [.., "rather" | "other", "than"] | [.., "anything" | "everything", "but"] => !is_wanted(2),
        [.., "without" | "avoid" | "skip" | "except" | "neither" | "tanpa" | "hindari" | "kecuali" | "daripada" | "ketimbang"] => !is_wanted(1),
        [.., "stop" | "quit" | "berhenti"] => is_using && !is_wanted(1),
        [.., "we", "stopped"] => is_over_and_done && is_using && !is_wanted(1) && !is_a_case(&said[..end - 1]),
        [.., "we", "ve" | "have", "stopped"] => is_over_and_done && is_using && !is_wanted(1),
        [.., "under", "no", "circumstances"] => is_direct && is_alone && is_order(3),
        [.., "saja" | "apapun", "selain"] => !is_wanted(1),
        [.., "stay", "away", "from"] => is_direct && !is_wanted(3),
        ["forget"] | [.., "please", "forget"] => is_direct && is_alone,
        [.., "ignore" | "disable" | "leave" | "abaikan" | "matikan"] => is_direct && is_alone && !is_wanted(1),
        [.., "turn" | "switch", "off"] => is_direct && is_alone && !is_wanted(2),
        [.., "turn" | "switch"] => is_direct && matches!(after, ["off", ..] | ["mcp" | "server" | "plugin", "off", ..]) && !is_wanted(1),
        [.., "no"] => needs || (is_direct && verb.is_empty() && is_alone && !asks_why(1) && !said.iter().any(|word| ["there", "have", "see"].contains(word))),
        [.., no, "usah" | "perlu" | "butuh"] => NO.contains(&no) && !asks_why(2),
        [.., asks, no] if NO.contains(&no) => is_using && !MAY_I.contains(&asks) && !asks_why(1),
        [no] => is_using && NO.contains(&no),
        _ => false,
    }
}
