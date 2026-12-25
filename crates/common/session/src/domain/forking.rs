//! Going on in a copy of a conversation (a fork): up to which of the person's messages it may
//! be copied, and what the copy is called.

use super::session::Sessions;
use super::session_name::MAX_GENERATED_CHARS;
use super::turn_record::{TurnRecord, NOTES_END};

/// One message the person sent, for a list of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskedMessage {
    /// What they typed, without the notes that went in front of it.
    pub text: String,
    /// How many logged turns the conversation has up to its answer, everything that came of it
    /// before the next message included.
    pub end: usize,
}

/// How the notes open that Kael and Turnout put in front of a message.
const NOTE_STARTS: [&str; 6] = [
    "Summary of our conversation so far",
    "Notes the user keeps for this project",
    "I ran `",
    "I tried to run `",
    "The person ran `",
    "Map of this repository",
];

/// What the person typed of a saved `prompt`: the notes in front of it are not theirs. A message
/// with a ruled line of its own is left whole.
pub fn typed(prompt: &str) -> &str {
    let noted = NOTE_STARTS.iter().any(|start| prompt.starts_with(start));
    prompt.rsplit_once(NOTES_END).filter(|_| noted).map_or(prompt, |(_, text)| text).trim()
}

/// Whether `next`, logged right after `record`, is the same message on another model or under
/// another setting. One saved before times were kept goes by its words.
fn goes_on(record: &TurnRecord, next: &TurnRecord) -> bool {
    let timed = record.shown.asked_ms > 0 && next.shown.asked_ms > 0;
    let same = if timed { record.shown.asked_ms == next.shown.asked_ms } else { record.shown.asked_ms == next.shown.asked_ms && record.prompt == next.prompt };
    same && !record.ok && !record.is_note()
}

impl Sessions {
    /// The person's messages, oldest first: not Kael's own turns, the notes kept for the models,
    /// or a message's later attempts.
    pub fn asked_messages(&self) -> Vec<AskedMessage> {
        let log = self.log();
        self.message_spans().into_iter().map(|(at, end)| AskedMessage { text: typed(&log[at].prompt).to_string(), end }).collect()
    }

    /// Where each of [`Sessions::asked_messages`] stands in the log, and the turn after the last
    /// one that came of it.
    pub(super) fn message_spans(&self) -> Vec<(usize, usize)> {
        let log = self.log();
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for (at, record) in log.iter().enumerate() {
            let again = at > 0 && goes_on(&log[at - 1], record);
            if !again && !record.is_note() && !record.is_call_back() {
                spans.push((at, at));
            }
            if let Some((_, end)) = spans.last_mut() {
                *end = at + 1;
            }
        }
        spans
    }
}

/// What a copy of the conversation called `title` is called: "title (fork)", or "(fork 2)" and on
/// while one of `taken` has that name. A copy of a copy counts on from the same title.
pub fn fork_name(title: &str, taken: &[String]) -> String {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let base = unforked(&title);
    let base = if base.chars().count() > MAX_GENERATED_CHARS {
        format!("{}…", base.chars().take(MAX_GENERATED_CHARS).collect::<String>().trim_end())
    } else {
        base.to_string()
    };
    let name = |n: usize| match (base.is_empty(), n) {
        (true, _) => format!("fork {n}"),
        (false, 1) => format!("{base} (fork)"),
        (false, _) => format!("{base} (fork {n})"),
    };
    (1..=taken.len()).map(name).find(|name| !taken.contains(name)).unwrap_or_else(|| name(taken.len() + 1))
}

/// `title` without the "(fork)" or "(fork 3)" a copy has at its end.
fn unforked(title: &str) -> &str {
    let count = |mark: &str| mark.is_empty() || mark.strip_prefix(' ').is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    match title.strip_suffix(')').and_then(|rest| rest.rsplit_once(" (fork")) {
        Some((base, mark)) if count(mark) && !base.is_empty() => base,
        _ => title,
    }
}

#[cfg(test)]
#[path = "forking_tests.rs"]
mod tests;
