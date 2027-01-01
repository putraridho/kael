//! Grilling: before an editing worker's work merges, another worker tries to find what is wrong
//! with it and sends that back; the builder fixes it or says why it is right, and they repeat
//! until the reviewer accepts, at most [`MAX_ROUNDS`] times.
//!
//! The words here are the pure part: what both workers are told, how a review is read, and what
//! the person and the planner hear of it. [`crate::application::delegator`] runs it.

use crate::domain::worker_pilot::recap_prompt;
use crate::domain::worker_step::WorkerStep;

/// How often the reviewer may look before the person is asked what to do.
pub const MAX_ROUNDS: u32 = 3;
/// Default M-to-N reviewer pool cap across all concurrently grilling workers.
pub const DEFAULT_GRILL_POOL: usize = 6;
/// Hard ceiling on parallel reviewers for one piece of work.
pub const MAX_GRILL_REVIEWERS: usize = 12;

/// One reviewer's slice of a multi-reviewer grilling round.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewerSlice {
    /// Distinct review angle (empty for a single-reviewer pass).
    pub focus: String,
    /// Primary files assigned to this reviewer.
    pub files: Vec<String>,
}

const REVIEW_LENSES: [&str; 7] = [
    "slop, bloat, unrequested extras, duplicate helpers & single-use wrappers",
    "correctness, missing requirements & edge cases",
    "security, permissions & invariants",
    "tests, regressions & weakened assertions",
    "error handling, races & concurrency",
    "API contracts, callers & documentation",
    "state, persistence & resource cleanup",
];

/// Chooses an adaptive reviewer panel (1 for small diffs, scaling up to `max_pool` for larger or
/// security-sensitive diffs, or honoring `override_count`). Never exceeds `max_pool` or
/// [`MAX_GRILL_REVIEWERS`].
#[must_use]
pub fn plan_review_panel(
    files: &[String],
    diff_lines: usize,
    security: bool,
    override_count: Option<usize>,
    max_pool: usize,
) -> Vec<ReviewerSlice> {
    let cap = max_pool.clamp(1, MAX_GRILL_REVIEWERS);
    let desired = match override_count {
        Some(n) => n.clamp(1, cap),
        None => {
            if files.len() <= 3 && diff_lines <= 120 && !security {
                1
            } else if files.len() <= 8 && diff_lines <= 400 {
                if security { 3 } else { 2 }.min(cap)
            } else {
                files.len().div_ceil(3).max(diff_lines.div_ceil(200)).max(3).min(cap)
            }
        }
    };
    if desired <= 1 {
        return vec![ReviewerSlice { focus: String::new(), files: files.to_vec() }];
    }
    let mut slices: Vec<ReviewerSlice> = (0..desired)
        .map(|i| ReviewerSlice {
            focus: REVIEW_LENSES[i % REVIEW_LENSES.len()].to_string(),
            files: if files.len() >= desired { Vec::new() } else { files.to_vec() },
        })
        .collect();
    if files.len() >= desired {
        for (idx, file) in files.iter().enumerate() {
            slices[idx % desired].files.push(file.clone());
        }
    }
    slices
}

/// Combines parallel reviews from one grilling round into a single deduplicated verdict:
/// accepted only when every reviewer accepted and no problems stand.
#[must_use]
pub fn merge_reviews(reviews: &[Review]) -> Review {
    let mut merged = Review { accepted: !reviews.is_empty(), ..Review::default() };
    for r in reviews {
        if !r.accepted {
            merged.accepted = false;
        }
        for p in &r.problems {
            if !merged.problems.contains(p) {
                merged.problems.push(p.clone());
            }
        }
        for p in &r.still_wrong {
            if !merged.still_wrong.contains(p) {
                merged.still_wrong.push(p.clone());
            }
        }
        for p in &r.withdrawn {
            if !merged.withdrawn.contains(p) {
                merged.withdrawn.push(p.clone());
            }
        }
    }
    if !merged.wrong().is_empty() {
        merged.accepted = false;
    }
    merged
}

/// Whether a turn's editing workers are grilled before their work merges.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum GrillMode {
    #[default]
    Off,
    On,
    /// The person is being asked: the work is built and tested meanwhile, and only its merge
    /// waits for the answer kept under this key ([`crate::application::ports::GrillDesk`]).
    Ask(String),
}

impl GrillMode {
    /// As the delegate server's command line carries it.
    pub fn as_arg(&self) -> String {
        match self {
            Self::Off => "off".into(),
            Self::On => "on".into(),
            Self::Ask(key) => format!("ask:{key}"),
        }
    }

    /// The stricter of two: grilled, then asked about, then not.
    #[must_use]
    pub fn stricter(self, other: Self) -> Self {
        let rank = |mode: &Self| match mode {
            Self::Off => 0,
            Self::Ask(_) => 1,
            Self::On => 2,
        };
        if rank(&other) > rank(&self) { other } else { self }
    }

    /// The command line's word; anything unknown is off.
    pub fn from_arg(arg: &str) -> Self {
        match arg.trim() {
            "on" => Self::On,
            other => other.strip_prefix("ask:").filter(|key| !key.is_empty()).map_or(Self::Off, |key| Self::Ask(key.into())),
        }
    }
}

/// A reviewer's answer, read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Review {
    pub accepted: bool,
    /// What it found wrong this round.
    pub problems: Vec<String>,
    /// What it found wrong earlier and still is.
    pub still_wrong: Vec<String>,
    /// What it took back after the builder's answer.
    pub withdrawn: Vec<String>,
}

impl Review {
    /// What the reviewer says is wrong now.
    pub fn wrong(&self) -> Vec<String> {
        self.still_wrong.iter().chain(&self.problems).cloned().collect()
    }
}

/// The text after `label` when `line` starts with it, without the marks a model puts around it:
/// `**PROBLEM 2:** …`, `1. problem: …`, `[PROBLEM (high)] - …`, `Problems found:`.
fn labelled<'a>(line: &'a str, label: &str) -> Option<&'a str> {
    let marks = |c: char| c.is_whitespace() || matches!(c, '*' | '#' | '>' | '`' | '-' | '_' | '•' | '[');
    let line = line.trim_start_matches(marks);
    let line = line.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start_matches(['.', ')']).trim_start_matches(marks);
    let rest = line.get(..label.len()).filter(|head| head.eq_ignore_ascii_case(label)).map(|_| &line[label.len()..])?;
    let rest = rest.strip_prefix(['s', 'S']).unwrap_or(rest);
    let marks = |c: char| c.is_whitespace() || c.is_ascii_digit() || matches!(c, '#' | '*' | '_' | '`' | ']');
    let rest = rest.trim_start_matches(marks);
    let rest = rest.strip_prefix('(').and_then(|aside| aside.split_once(')')).map_or(rest, |(_, after)| after).trim_start_matches(marks);
    let rest = rest.strip_prefix("found").map_or(rest, |after| after.trim_start_matches(marks));
    let rest = rest.strip_prefix([':', '-', '–', '—'])?;
    Some(rest.trim_matches(|c: char| c.is_whitespace() || matches!(c, '*' | '`')))
}

const LABELS: [&str; 4] = ["problem", "still wrong", "withdrawn", "verdict"];

/// What a review lists under `label`, one line each. A label with nothing behind it holds the
/// lines under it, up to the next label.
fn listed(text: &str, label: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        match labelled(line, label) {
            Some("") => {
                while let Some(under) = lines.next_if(|l| !LABELS.iter().any(|other| labelled(l, other).is_some())) {
                    out.push(under.trim_matches(|c: char| c.is_whitespace() || matches!(c, '*' | '`' | '-' | '•')).to_string());
                }
            }
            Some(said) => out.push(said.to_string()),
            None => {}
        }
    }
    out.retain(|said| !says_none(said));
    out
}

/// Whether a line of the form was filled in with "none".
fn says_none(said: &str) -> bool {
    let words: Vec<String> = said.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_ascii_lowercase).collect();
    matches!(words.iter().map(String::as_str).collect::<Vec<_>>().as_slice(), [] | ["none" | "nothing"] | ["none" | "nothing", "found" | "left" | "wrong"] | ["n", "a"] | ["no", "problem" | "problems"] | ["no", "problems", "found"])
}

/// Reads a reviewer's answer. `None` when it gave no clear verdict, or refused the work without
/// saying anything: neither may count as accepted. Only a verdict that is "accept" and nothing
/// more accepts; an answer that lists something wrong refuses, whatever its verdict, and so does
/// one that plainly rejects: its words are then what is wrong.
pub fn read_review(text: &str) -> Option<Review> {
    let verdict = text.lines().filter_map(|l| labelled(l, "verdict")).rfind(|v| !v.is_empty())?;
    let lower = verdict.to_ascii_lowercase().replace('’', "'");
    let words: Vec<&str> = lower.split(|c: char| !(c.is_alphanumeric() || c == '\'')).filter(|w| !w.is_empty()).collect();
    let said = |word: &str, past: &str| words.iter().position(|w| *w == word || *w == past);
    let (accepts, rejects) = (said("accept", "accepted"), said("reject", "rejected"));
    if accepts.is_some() && rejects.is_some() {
        return None;
    }
    let mut review = Review { accepted: false, problems: listed(text, "problem"), still_wrong: listed(text, "still wrong"), withdrawn: listed(text, "withdrawn") };
    if !review.wrong().is_empty() {
        return Some(review);
    }
    if rejects.is_some_and(|at| !negated(&words[..at])) || accepts.is_some_and(|at| negated(&words[..at])) {
        let outside_its_form = text.lines().filter(|l| !LABELS.iter().any(|label| labelled(l, label).is_some()));
        let reason = end_of(outside_its_form).or_else(|| words.iter().any(|w| !BARE_REFUSAL.contains(w)).then(|| verdict.to_string()))?;
        review.problems.push(reason);
        return Some(review);
    }
    matches!(words.as_slice(), ["accept" | "accepted"]).then_some(Review { accepted: true, ..review })
}

/// The words of a verdict that refuses and gives no reason: "I do not accept this".
const BARE_REFUSAL: [&str; 20] =
    ["i", "we", "do", "not", "don't", "can't", "cannot", "won't", "never", "be", "is", "accept", "accepted", "reject", "rejected", "this", "it", "the", "work", "piece"];

/// Whether the word that follows `before` is negated: "do not accept", "cannot be accepted".
fn negated(before: &[&str]) -> bool {
    let before = before.strip_suffix(&["be"]).unwrap_or(before);
    before.last().is_some_and(|w| ["not", "never", "cannot", "can't", "don't", "won't"].contains(w))
}

/// How much of what a reviewer wrote without the form is kept.
const OWN_WORDS_CHARS: usize = 1500;

/// The end of `lines` as one line; `None` when they say nothing.
fn end_of<'a>(lines: impl Iterator<Item = &'a str>) -> Option<String> {
    let said = lines.flat_map(str::split_whitespace).collect::<Vec<_>>().join(" ");
    let from = said.char_indices().rev().nth(OWN_WORDS_CHARS - 1).map_or(0, |(at, _)| at);
    (!said.is_empty()).then(|| if from > 0 { format!("…{}", &said[from..]) } else { said })
}

/// What a review without a clear verdict is passed on as: `codex gpt: <the end of it>`.
#[must_use]
pub fn unread(who: &str, text: &str) -> Option<String> {
    end_of(text.lines()).map(|said| format!("{who}: {said}"))
}

/// What the reviewer is told about the work it grills.
#[derive(Debug, Clone, Copy)]
pub struct Work<'a> {
    pub brief: &'a str,
    pub files: &'a [String],
    /// What the builder said about its work.
    pub report: &'a str,
    /// The command whose tests passed, when the project has one.
    pub tests: Option<&'a str>,
    /// What reviewers before this one said without a clear verdict.
    pub unread: &'a [String],
}

const REVIEW_RULES: &str = "You are grilling another worker's finished work before it merges. Find what is really wrong with it: \
do not be polite, and do not nitpick. Tests the builder ran and passed prove nothing here.\n\n\
You are in your own throwaway copy of the project with the worker's changes in it, not committed: `git diff HEAD` shows \
them. Work only inside the current directory; do not use the network; do not commit. Try the code for real: run it, and \
write small scratch tests or scripts for the cases the project's tests miss. Everything you change here is thrown away, so \
do not fix anything: say what is wrong.\n\n\
Look for, in this order: anything the task asked for that is missing or different; wrong results on empty, odd, large or \
repeated input; lost or overwritten data; security holes; races; callers and docs the change breaks; tests that were \
weakened or that prove nothing. Report a problem only when you can say where it is, in which situation it happens and what \
goes wrong. Reject unrequested extras, duplicate helpers, and single-use wrappers; ignore cosmetic style.";

const REVIEW_ANSWER: &str = "End your reply with these lines, each problem on one line of its own:\n\
PROBLEM: <file and line> - <what goes wrong, and when>\n\
STILL WRONG: <an earlier problem that is not fixed>\n\
WITHDRAWN: <an earlier problem the builder showed is not one>\n\
VERDICT: ACCEPT or VERDICT: REJECT\n\
Leave out the kinds you have none of. The verdict is REJECT when there is any PROBLEM or STILL WRONG line, else ACCEPT.";

/// The prompt of one round of review. `mail` is what the builder wrote back since the last
/// round, already framed as another agent's words; `earlier` is what was found before.
#[must_use]
pub fn review_prompt(work: Work<'_>, round: u32, earlier: &[String], mail: &str) -> String {
    let tests = work.tests.map_or("The project has no test command Kael knows, so nothing was tested.".to_string(), |t| format!("`{t}` passed on this work."));
    let mut out = format!(
        "{REVIEW_RULES}\n\nThe task the worker was given:\n{}\n\nFiles it changed: {}\n{tests}\n\nThe worker's own report (its words, check them):\n{}",
        work.brief.trim(),
        work.files.join(", "),
        work.report.trim()
    );
    if round > 1 {
        out.push_str(&format!("\n\nThis is round {round}. Earlier you, or the reviewer before you, reported:\n{}", bullets(earlier)));
        if !mail.trim().is_empty() {
            out.push_str(&format!("\n\nThe builder answered:\n{}", mail.trim()));
        }
        out.push_str("\n\nCheck each of these in the code first. Then look only for new problems the fixes brought in, or serious ones missed before.");
    }
    if !work.unread.is_empty() {
        out.push_str(&format!("\n\nAnother reviewer looked before you and gave no clear verdict. Its words, which may be right or wrong, so check them in the code:\n{}", bullets(work.unread)));
    }
    out.push_str("\n\n");
    out.push_str(REVIEW_ANSWER);
    out
}

/// Like [`review_prompt`], adding a reviewer's assigned slice/focus and peer list for a
/// multi-reviewer round (using Kael's `send_message`, `read_messages`, and `peers` tools).
#[must_use]
pub fn review_prompt_with_slice(
    work: Work<'_>,
    round: u32,
    earlier: &[String],
    mail: &str,
    slice: Option<&ReviewerSlice>,
    peers: &[String],
) -> String {
    let base = review_prompt(work, round, earlier, mail);
    let Some(slice) = slice.filter(|s| !s.focus.is_empty()) else {
        return base;
    };
    let mut extra = format!("\n\nYour review focus in this parallel round: {}.", slice.focus);
    if !slice.files.is_empty() {
        extra.push_str(&format!("\nPrimary files to examine deeply: {}.", slice.files.join(", ")));
    }
    if !peers.is_empty() {
        extra.push_str(&format!(
            "\nPeer reviewers on this same work: {}. Coordinate with `send_message`, `read_messages`, and `peers` to share findings and avoid duplicate reports.",
            peers.join(", ")
        ));
    }
    if let Some((head, tail)) = base.rsplit_once("\n\nEnd your reply with these lines") {
        format!("{head}{extra}\n\nEnd your reply with these lines{tail}")
    } else {
        format!("{base}{extra}")
    }
}

/// The prompt that sends a builder back to its work: its task, what it did, and the messages it
/// got; `said` is what the person sent it meanwhile.
#[must_use]
pub fn fix_prompt(brief_prompt: &str, steps: &[WorkerStep], reviewer: &str, mail: &str, said: Option<&str>) -> String {
    let mut out = recap_prompt(brief_prompt, steps, "finished a pass at it", "in that pass");
    out.push_str(&format!(
        "\n\nWorker {reviewer} grilled your work before it merges and sent it back. Your messages:\n{}\n\n\
         Check each problem yourself. When it is right, fix its cause in the code that is wrong rather than adding a guard or special case around it, and cover it with a test; prefer deleting or simplifying over adding code. When it is not, leave the code as it is and \
         say why, with what you ran to find out. Change nothing else, and run the project's tests again. Then reply with what you did about each problem: \
         {reviewer} reads your reply next.",
        mail.trim()
    ));
    if let Some(said) = said {
        out.push_str(&format!("\n\nThe person sent you this meanwhile. It comes before what {reviewer} wants:\n{}", said.trim()));
    }
    out
}

/// The prompt that sends a builder back with only the person's words, sent while its work was
/// being grilled.
#[must_use]
pub fn person_prompt(brief_prompt: &str, steps: &[WorkerStep], said: &str) -> String {
    let mut out = recap_prompt(brief_prompt, steps, "finished a pass at it", "in that pass");
    out.push_str(&format!("\n\nThe person sent you this while your work was being checked. Follow it, run the project's tests again, then finish:\n{}", said.trim()));
    out
}

fn bullets(lines: &[String]) -> String {
    lines.iter().map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n")
}

/// The message a reviewer sends the builder: every problem that stands.
#[must_use]
pub fn sent_back(review: &Review) -> String {
    let still = review.still_wrong.iter().map(|p| format!("- still wrong: {p}"));
    still.chain(review.problems.iter().map(|p| format!("- {p}"))).collect::<Vec<_>>().join("\n")
}

/// How a reason starts when no reviewer could do it.
pub const NOBODY: &str = "nobody could grill it: ";

/// Why the planner reviews work that the person was asked about and gave no answer on.
pub const UNANSWERED: &str = "the person was asked whether to have it grilled and gave no answer, so it did not merge on its own";

/// The same in auto mode, where the person is not asked.
pub const UNASKED: &str = "it looks risky, and in auto mode the person is not asked whether to have it grilled, so it did not merge on its own";

/// How a grilling ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GrillEnd {
    /// The reviewer accepted the work.
    Accepted,
    /// The last round still found these wrong, and nobody was there to say what to do.
    StillWrong(Vec<String>),
    /// These were still wrong and the person said to merge anyway.
    MergedAnyway(Vec<String>),
    /// These were still wrong and the person dropped the work.
    Dropped(Vec<String>),
    /// Nobody answered whether to grill it.
    Unanswered,
    /// In auto mode the person is not asked whether to.
    Unasked,
    /// The builder took all of its changes back.
    TakenBack,
    /// It could not be finished, and why.
    NotFinished(String),
}

/// What a grilling came to, for the planner's result and the person's line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrillReport {
    /// The short name of the last reviewer (`w2`) and its model.
    pub reviewer: String,
    pub model: String,
    /// How often it was looked at.
    pub rounds: u32,
    /// Everything found, in the reviewers' words.
    pub found: Vec<String>,
    /// How many of them were taken back.
    pub withdrawn: usize,
    /// What reviewers said that were replaced as they gave no clear verdict.
    pub unread: Vec<String>,
    pub end: GrillEnd,
}

fn count(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

impl GrillReport {
    /// What it caught, in a few words: `found 2 problems, both fixed`.
    pub fn caught(&self) -> String {
        self.caught_for("you")
    }

    /// [`GrillReport::caught`], with `person` for whoever decided about the work.
    fn caught_for(&self, person: &str) -> String {
        let found = self.found.len();
        let withdrawn = self.withdrawn.min(found);
        let left = |wrong: &[String]| if wrong.len() >= found { format!("found {}, not fixed after {}", count(found, "problem"), count(self.rounds as usize, "round")) } else { format!("found {}, {} still wrong after {}", count(found, "problem"), wrong.len(), count(self.rounds as usize, "round")) };
        match &self.end {
            GrillEnd::Accepted if found == 0 => "found nothing wrong".into(),
            GrillEnd::Accepted if withdrawn == 0 => {
                let fixed = match found {
                    1 => "fixed",
                    2 => "both fixed",
                    _ => "all fixed",
                };
                format!("found {}, {fixed}", count(found, "problem"))
            }
            GrillEnd::Accepted if withdrawn == found => format!("found {}, taken back after the builder's answer", count(found, "problem")),
            GrillEnd::Accepted => format!("found {}: {} fixed, {withdrawn} taken back after the builder's answer", count(found, "problem"), found - withdrawn),
            GrillEnd::StillWrong(wrong) => left(wrong),
            GrillEnd::MergedAnyway(wrong) => format!("{}; {person} said to merge it anyway", left(wrong)),
            GrillEnd::Dropped(wrong) => format!("{}; {person} dropped it", left(wrong)),
            GrillEnd::Unanswered => "did not start: nobody answered whether to".into(),
            GrillEnd::Unasked => "did not start: auto mode does not ask whether to".into(),
            GrillEnd::TakenBack => format!("found {}, and the builder took its changes back", count(found, "problem")),
            GrillEnd::NotFinished(why) => format!("did not finish: {why}"),
        }
    }

    /// The person's line: `w2 grilled w1 (login check): found 2 problems, both fixed`, and what
    /// happens to work that does not merge now.
    pub fn news(&self, builder: &str, part: &str) -> String {
        const NEXT: &str = "Kael looks at it itself before it merges.";
        let part = if part.is_empty() { String::new() } else { format!(" ({part})") };
        if self.end == GrillEnd::Unanswered {
            return format!("{builder}{part} is done, but you were not here to say whether to grill it. {NEXT}");
        }
        if self.end == GrillEnd::Unasked {
            return format!("{builder}{part} is done. It looks risky, and auto mode doesn't ask you whether to grill it. {NEXT}");
        }
        if self.reviewer.is_empty() {
            let why = if let GrillEnd::NotFinished(why) = &self.end { why.trim_start_matches(NOBODY) } else { "nobody could" };
            return format!("{builder}{part} was not grilled: {why}. {NEXT}");
        }
        let next = if matches!(self.end, GrillEnd::NotFinished(_) | GrillEnd::StillWrong(_)) { format!(". {NEXT}") } else { String::new() };
        format!("{} grilled {builder}{part}: {}{next}", self.reviewer, self.caught())
    }

    fn unread_lines(&self) -> impl Iterator<Item = String> + '_ {
        self.unread.iter().map(|said| format!("  another reviewer gave no clear verdict, so check this yourself: {said}"))
    }

    /// What the planner reads of it.
    pub fn render(&self) -> String {
        if self.reviewer.is_empty() {
            let why = match &self.end {
                GrillEnd::NotFinished(why) => format!("grilling: not done: {why}"),
                GrillEnd::Unanswered => format!("grilling: not done: {UNANSWERED}"),
                GrillEnd::Unasked => format!("grilling: not done: {UNASKED}"),
                _ => "grilling: not done".into(),
            };
            return std::iter::once(why).chain(self.unread_lines()).collect::<Vec<_>>().join("\n");
        }
        let caught = self.caught_for("the user");
        let rounds = count(self.rounds as usize, "round");
        let looked = if caught.contains(&rounds) { String::new() } else { format!(" ({rounds})") };
        let mut out = vec![format!("grilling: worker {} ({}) {caught}{looked}", self.reviewer, self.model)];
        out.extend(self.found.iter().map(|p| format!("  found: {p}")));
        if let GrillEnd::StillWrong(wrong) | GrillEnd::MergedAnyway(wrong) = &self.end {
            out.extend(wrong.iter().map(|p| format!("  still wrong: {p}")));
        }
        out.extend(self.unread_lines());
        out.join("\n")
    }
}

/// Work whose grilling ran out of rounds, put to the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stuck {
    /// The builder's id, which names the card.
    pub worker_id: String,
    pub builder: String,
    pub part: String,
    pub reviewer: String,
    /// How often it was looked at so far.
    pub rounds: u32,
    pub wrong: Vec<String>,
}

/// What the person does with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StuckAnswer {
    MergeAnyway,
    /// Another [`MAX_ROUNDS`] rounds.
    KeepFixing,
    Drop,
    /// Nobody is there to say: the planner gets it to read.
    AskPlanner,
}

impl StuckAnswer {
    pub const ALL: [Self; 4] = [Self::MergeAnyway, Self::KeepFixing, Self::Drop, Self::AskPlanner];

    pub fn word(self) -> &'static str {
        match self {
            Self::MergeAnyway => "merge",
            Self::KeepFixing => "fix",
            Self::Drop => "drop",
            Self::AskPlanner => "planner",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.word() == word.trim())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(items: &[&str]) -> Vec<String> {
        items.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_review_is_read_from_its_labelled_lines() {
        let r = read_review("I ran it.\n\nPROBLEM: src/a.rs:4 - an empty list panics\n- **PROBLEM:** src/b.rs:9 - drops the last row\nVERDICT: REJECT").unwrap();
        assert!(!r.accepted);
        assert_eq!(r.problems, ["src/a.rs:4 - an empty list panics", "src/b.rs:9 - drops the last row"]);
        let r = read_review("WITHDRAWN: the overflow\nSTILL WRONG: the empty list\n**VERDICT: REJECT**").unwrap();
        assert_eq!((r.withdrawn.len(), r.wrong()), (1, strings(&["the empty list"])));
        assert!(read_review("All good.\nVerdict: accept").unwrap().accepted);
        assert!(read_review("1. PROBLEM: x\nVERDICT: REJECTED").is_some_and(|r| r.problems == ["x"]));
    }

    #[test]
    fn an_unclear_review_is_never_an_acceptance() {
        for unclear in ["", "Looks good to me!", "VERDICT: ACCEPT or VERDICT: REJECT", "VERDICT: maybe", "VERDICT: REJECT", "I reject this", "VERDICT:"] {
            assert_eq!(read_review(unclear), None, "{unclear:?}");
        }
        let both = read_review("PROBLEM: it loses rows\nVERDICT: ACCEPT").unwrap();
        assert!(!both.accepted, "something wrong is a refusal whatever the verdict says");
        assert!(!read_review("VERDICT: ACCEPT\nwait\nPROBLEM: x\nVERDICT: REJECT").unwrap().accepted, "the last verdict counts");
    }

    #[test]
    fn only_a_plain_accept_accepts() {
        for refused in ["It takes any password.\nVERDICT: NOT ACCEPTED", "It takes\n any password.\n\nVERDICT: REJECT", "It takes any password.\nVERDICT: I can't accept this", "It takes any password.\nVERDICT: rejected, see above", "It takes any password.\nVERDICT: REJECT, do not merge", "It takes any password.\nVERDICT: cannot be accepted"] {
            let review = read_review(refused).unwrap();
            assert_eq!((review.accepted, review.problems), (false, strings(&["It takes any password."])), "{refused:?}");
        }
        assert_eq!(read_review("VERDICT: REJECT, wrong total").unwrap().problems, ["REJECT, wrong total"]);
        assert!(read_review(&format!("{}\nVERDICT: REJECT", "é ".repeat(9000))).unwrap().problems[0].chars().count() <= OWN_WORDS_CHARS + 1);
        for unclear in [
            "VERDICT: NOT ACCEPTED",
            "VERDICT: REJECT",
            "It is fine.\nVERDICT: not rejected",
            "It is fine.\nVERDICT: ACCEPT, no problems",
            "It is fine.\nVERDICT: no problems, accept",
            "VERDICT: I do not accept this",
            "VERDICT: cannot accept",
            "VERDICT: ACCEPT once the fix is in",
            "VERDICT: ACCEPT or VERDICT: REJECT",
        ] {
            assert_eq!(read_review(unclear), None, "{unclear:?}");
        }
        for (text, wrong) in [
            ("PROBLEM 1: src/a.rs:4 loses data\nVERDICT: ACCEPT", vec!["src/a.rs:4 loses data"]),
            ("**Problem #2:** it hangs\nVERDICT: ACCEPT", vec!["it hangs"]),
            ("PROBLEM:\nsrc/a.rs:4 loses data\nVERDICT: ACCEPT", vec!["src/a.rs:4 loses data"]),
            ("PROBLEMS:\n- it hangs\n- it leaks\n\nVERDICT: REJECT", vec!["it hangs", "it leaks"]),
            ("PROBLEM: it hangs\nVERDICT: NOT ACCEPTED", vec!["it hangs"]),
            ("PROBLEM (high): it hangs\nVERDICT: REJECT", vec!["it hangs"]),
            ("[PROBLEM]: it hangs\nVERDICT: ACCEPT", vec!["it hangs"]),
            ("PROBLEM – it hangs\nVERDICT: ACCEPT", vec!["it hangs"]),
            ("STILL WRONG (1): it hangs\nVERDICT: ACCEPT", vec!["it hangs"]),
            ("Problems found:\n1. it hangs\nVERDICT: ACCEPT", vec!["1. it hangs"]),
        ] {
            let review = read_review(text).unwrap();
            assert!(!review.accepted, "{text:?}");
            assert_eq!(review.wrong(), wrong, "{text:?}");
        }
        for fine in ["PROBLEM: none\nSTILL WRONG: none\nVERDICT: ACCEPT", "PROBLEM: None found.\nVERDICT: ACCEPTED.", "PROBLEMS:\n- N/A\nWITHDRAWN: -\nVERDICT: **ACCEPT**", "PROBLEM:\nVERDICT: accept"] {
            assert_eq!(read_review(fine), Some(Review { accepted: true, ..Default::default() }), "{fine:?}");
        }
        assert_eq!(read_review("PROBLEM: none\nVERDICT: REJECT"), None, "refused, and nothing said to be wrong");
    }

    #[test]
    fn the_prompts_carry_the_task_the_problems_and_the_messages() {
        let files = strings(&["src/a.rs"]);
        let work = Work { brief: "Add paging.", files: &files, report: "Done.", tests: Some("cargo test"), unread: &[] };
        let first = review_prompt(work, 1, &[], "");
        assert!(first.contains("Add paging.") && first.contains("src/a.rs") && first.contains("`cargo test` passed") && first.contains("VERDICT: REJECT"));
        assert!(!first.contains("This is round"), "{first}");
        let second = review_prompt(work, 2, &strings(&["page 0 crashes"]), "[message from w1]\nfixed");
        assert!(second.contains("This is round 2") && second.contains("- page 0 crashes") && second.contains("[message from w1]"), "{second}");
        let fix = fix_prompt("Add paging.", &[WorkerStep::Tool("Edit src/a.rs".into())], "w2", "[message from w2]\n- page 0 crashes", None);
        assert!(!fix.contains("The person"));
        assert!(fix_prompt("Add paging.", &[], "w2", "x", Some("keep the old name")).ends_with("keep the old name"));
        assert!(fix.starts_with("Add paging.") && fix.contains("Edit src/a.rs") && fix.contains("page 0 crashes") && fix.contains("w2 reads your reply next"), "{fix}");
    }

    fn report(found: usize, withdrawn: usize, end: GrillEnd) -> GrillReport {
        GrillReport { reviewer: "w2".into(), model: "codex m".into(), rounds: 3, found: (0..found).map(|n| format!("p{n}")).collect(), withdrawn, unread: vec![], end }
    }

    #[test]
    fn what_it_caught_says_no_more_than_happened() {
        assert_eq!(report(0, 0, GrillEnd::Accepted).caught(), "found nothing wrong");
        assert_eq!(report(1, 0, GrillEnd::Accepted).caught(), "found 1 problem, fixed");
        assert_eq!(report(2, 0, GrillEnd::Accepted).news("w1", "login"), "w2 grilled w1 (login): found 2 problems, both fixed");
        assert_eq!(report(3, 1, GrillEnd::Accepted).caught(), "found 3 problems: 2 fixed, 1 taken back after the builder's answer");
        assert_eq!(report(1, 1, GrillEnd::Accepted).caught(), "found 1 problem, taken back after the builder's answer");
        assert_eq!(report(2, 0, GrillEnd::StillWrong(strings(&["p1"]))).caught(), "found 2 problems, 1 still wrong after 3 rounds");
        assert_eq!(report(1, 0, GrillEnd::MergedAnyway(strings(&["p0"]))).caught(), "found 1 problem, not fixed after 3 rounds; you said to merge it anyway");
        let news = |r: GrillReport| r.news("w1", "");
        assert!(news(report(2, 0, GrillEnd::StillWrong(strings(&["p1"])))).ends_with("after 3 rounds. Kael looks at it itself before it merges."));
        let nobody = GrillReport { reviewer: String::new(), ..report(0, 0, GrillEnd::NotFinished(format!("{NOBODY}codex gpt gave no clear verdict"))) };
        assert_eq!(news(nobody), "w1 was not grilled: codex gpt gave no clear verdict. Kael looks at it itself before it merges.");
        assert_eq!(news(report(1, 0, GrillEnd::TakenBack)), "w2 grilled w1: found 1 problem, and the builder took its changes back");
        assert!(report(2, 0, GrillEnd::StillWrong(strings(&["p1"]))).render().contains("still wrong: p1"));
    }

    #[test]
    fn the_mode_survives_the_command_line() {
        for mode in [GrillMode::Off, GrillMode::On, GrillMode::Ask("1765".into())] {
            assert_eq!(GrillMode::from_arg(&mode.as_arg()), mode);
        }
        for off in ["", "ask:", "maybe"] {
            assert_eq!(GrillMode::from_arg(off), GrillMode::Off, "{off:?}");
        }
        for answer in StuckAnswer::ALL {
            assert_eq!(StuckAnswer::parse(answer.word()), Some(answer));
        }
    }

    #[test]
    fn adaptive_panel_scales_by_diff_size_security_and_override() {
        let small = strings(&["a.rs", "b.rs"]);
        assert_eq!(plan_review_panel(&small, 40, false, None, DEFAULT_GRILL_POOL).len(), 1);
        assert_eq!(plan_review_panel(&small, 40, true, None, DEFAULT_GRILL_POOL).len(), 3);
        let medium = strings(&["a.rs", "b.rs", "c.rs", "d.rs", "e.rs"]);
        let med_panel = plan_review_panel(&medium, 200, false, None, DEFAULT_GRILL_POOL);
        assert_eq!(med_panel.len(), 2);
        assert_eq!(med_panel[0].files.len() + med_panel[1].files.len(), 5);
        let large: Vec<String> = (1..=15).map(|n| format!("f{n}.rs")).collect();
        let big_panel = plan_review_panel(&large, 900, false, None, 10);
        assert_eq!(big_panel.len(), 5);
        let overridden = plan_review_panel(&small, 10, false, Some(7), 12);
        assert_eq!(overridden.len(), 7);
        assert_eq!(overridden[0].files, small);
        assert_eq!(plan_review_panel(&small, 10, false, Some(99), 12).len(), MAX_GRILL_REVIEWERS);
    }

    #[test]
    fn merge_reviews_deduplicates_and_requires_unanimous_accept() {
        let r1 = Review { accepted: true, ..Review::default() };
        let r2 = Review { accepted: false, problems: strings(&["a.rs:1 - bug", "b.rs:2 - leak"]), ..Review::default() };
        let r3 = Review { accepted: false, problems: strings(&["b.rs:2 - leak", "c.rs:3 - race"]), ..Review::default() };
        let merged = merge_reviews(&[r1.clone(), r2, r3]);
        assert!(!merged.accepted);
        assert_eq!(merged.problems, strings(&["a.rs:1 - bug", "b.rs:2 - leak", "c.rs:3 - race"]));
        assert!(merge_reviews(&[r1.clone(), r1]).accepted);
        assert!(!merge_reviews(&[]).accepted);
    }

    #[test]
    fn slice_prompt_names_focus_files_and_peer_message_tools_without_inbox() {
        let files = strings(&["src/a.rs", "src/b.rs"]);
        let work = Work { brief: "Fix auth", files: &files, report: "done", tests: Some("cargo test"), unread: &[] };
        let slice = ReviewerSlice { focus: "security, permissions & invariants".into(), files: strings(&["src/a.rs"]) };
        let p = review_prompt_with_slice(work, 1, &[], "", Some(&slice), &strings(&["w3", "w4"]));
        assert!(p.contains("security, permissions & invariants"), "{p}");
        assert!(p.contains("Primary files to examine deeply: src/a.rs"), "{p}");
        assert!(p.contains("w3, w4") && p.contains("send_message") && p.contains("read_messages") && p.contains("peers"), "{p}");
        assert!(!p.to_ascii_lowercase().contains("inbox"), "{p}");
    }
}
