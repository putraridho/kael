//! One turn as the hand-off remembers it, and the notes that stand in for turns without an answer.

use super::catch_up::truncate_chars;
use kael_shared::domain::redact::redact;
use kael_shared::{Measurement, ProviderId, Usage};

use super::files_seen::FilesSeen;

/// One finished (or failed) turn, as the hand-off needs to remember it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnRecord {
    pub prompt: String,
    pub provider: ProviderId,
    pub model: String,
    pub reply: String,
    /// `Event::Tool` summaries seen during the turn, in order.
    pub tools: Vec<String>,
    pub ok: bool,
    /// When it was asked, how long it took and how it was routed, to show it again as it was.
    pub shown: TurnShown,
}

/// How the message opens that Kael sends by itself to have its workers' results collected.
pub const CALL_BACK_MARK: &str = "[workers] Every task";
/// What that turn is called where a person's turns go by their message.
pub const CALL_BACK_LABEL: &str = "workers finished";
/// What separates the notes in front of a message from the message.
pub const NOTES_END: &str = "\n\n---\n\n";

impl TurnRecord {
    /// What this attempt had answered when the person changed a setting and its request went on
    /// in the next record ([`MOVED_NOTE`]); `None` for any other record.
    pub fn moved(&self) -> Option<&str> {
        self.reply.strip_suffix(MOVED_NOTE).filter(|_| !self.ok).map(str::trim)
    }

    /// What this turn had answered when the person stopped it ([`INTERRUPTED_NOTE`]), empty when
    /// that was nothing yet; `None` for a turn that wasn't stopped.
    pub fn stopped(&self) -> Option<&str> {
        self.reply.strip_suffix(INTERRUPTED_NOTE).filter(|_| !self.ok).map(str::trim)
    }

    /// What a turn that was cut short (stopped, or moved to other settings) had answered, without
    /// the note for the models; `None` for any other.
    pub fn written(&self) -> Option<&str> {
        self.stopped().or_else(|| self.moved())
    }

    /// The reply cut to `max` characters. One that ends in the note that it was cut short keeps
    /// that note, and of its text the end: that is where a model goes on. What looks like a key or a password is masked before
    /// the cut, which could leave the end of one that nothing can tell for what it is.
    pub fn reply_within(&self, max: usize) -> String {
        let reply = self.reply.trim();
        let notes = [(self.stopped(), INTERRUPTED_NOTE), (self.moved(), MOVED_NOTE)];
        let Some((written, note)) = notes.into_iter().find_map(|(written, note)| Some((written?, note))) else {
            return truncate_chars(reply, max);
        };
        let room = max.saturating_sub(note.chars().count() + 2);
        if written.chars().count() + note.chars().count() < max || room == 0 {
            return truncate_chars(reply, max);
        }
        let written = redact(written);
        let end: String = written.chars().skip(written.chars().count().saturating_sub(room)).collect();
        format!("…{end}\n{note}")
    }

    /// Kael started this turn by itself to collect its workers' results: nobody typed its prompt.
    pub fn is_call_back(&self) -> bool {
        self.prompt.rsplit(NOTES_END).next().is_some_and(|message| message.starts_with(CALL_BACK_MARK))
    }

    /// The turn as one that Kael did not run, whatever its text looks like: a message in another
    /// app that is written like Kael's own request stays the person's.
    pub fn of_another_app(mut self) -> Self {
        if self.is_call_back() {
            let at = self.prompt.rfind(CALL_BACK_MARK).unwrap_or(0);
            self.prompt.insert(at, ' ');
        }
        self
    }

    /// The prompt as another model reads it later: Kael's own request as what it was, for only
    /// the planner it was sent to has the tool it names. The notes in front of it stay.
    pub fn asked_of_another(&self) -> String {
        const COLLECTED: &str = "(nobody typed this: Kael had a planner collect what its workers finished. What this turn did not merge is kept: do not do it again, the user can send \
\"swarm, collect the finished work\" to merge it)";
        match self.prompt.rsplit_once(NOTES_END) {
            _ if !self.is_call_back() => self.prompt.clone(),
            Some((notes, _)) => format!("{notes}{NOTES_END}{COLLECTED}"),
            None => COLLECTED.into(),
        }
    }

    /// What was asked, as a person reads it back: Kael's own request by its label.
    pub fn asked(&self) -> &str {
        if self.is_call_back() { CALL_BACK_LABEL } else { self.prompt.trim() }
    }
}

/// What a reopened session shows about a turn besides its words. Zero and empty where the
/// turn was saved before these were kept, or was never timed (an imported session).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TurnShown {
    /// When the prompt was sent, in ms since 1970.
    pub asked_ms: u64,
    /// How long the turn ran, in ms.
    pub took_ms: u64,
    /// The route line, e.g. `task: explain (0.91) → claude sonnet-5-5; first turn`.
    pub route: String,
    /// What the model thought aloud, cut to [`SHOWN_THINKING_CHARS`].
    pub thinking: String,
    /// What came of each tool call in [`TurnRecord::tools`], in the same order: whether it
    /// worked, a line of what it returned, and the change an edit made.
    pub steps: Vec<ShownStep>,
    /// The tokens its provider reported for it, when it reported them.
    pub tokens: Option<ShownTokens>,
    /// The files that the tools of a turn in another app had to do with, without those of the turns
    /// before it: the privacy rules go by them, and nothing shows them.
    pub files: FilesSeen,
}

/// The tokens a turn's provider reported, kept so a reopened session counts what it spent and
/// how full the context was.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShownTokens {
    /// Everything sent, fresh and cached.
    pub input: u64,
    pub output: u64,
    /// The size of the last request, when the provider said.
    pub context: Option<u64>,
    /// The model's context window, when the provider said.
    pub window: Option<u64>,
}

/// One tool call as a reopened session shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShownStep {
    /// Whether it worked, when the provider said (a denied call did not).
    pub ok: Option<bool>,
    /// The start of what it returned, at most [`SHOWN_PREVIEW_CHARS`].
    pub preview: String,
    /// The change an edit made.
    pub edit: Option<ShownEdit>,
}

/// The change an edit made: the file and its lines out and in, each side cut to
/// [`SHOWN_EDIT_LINES`] (the counts say how many there were).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShownEdit {
    pub path: String,
    pub removed: Vec<String>,
    pub added: Vec<String>,
    /// How many lines it took out and put in, before any were cut.
    pub counts: (u32, u32),
}

/// Most characters of a turn's thinking kept to show again.
pub const SHOWN_THINKING_CHARS: usize = 20_000;
/// Most characters of a tool's result kept to show again.
pub const SHOWN_PREVIEW_CHARS: usize = 240;
/// Most lines on each side of an edit kept to show again.
pub const SHOWN_EDIT_LINES: usize = 400;

impl ShownTokens {
    /// What `usage` says the turn spent; `None` when its provider reported nothing.
    pub fn reported(usage: &Usage) -> Option<Self> {
        (usage.measurement == Measurement::Reported).then(|| Self {
            input: usage.input_tokens,
            output: usage.output_tokens,
            context: usage.context_tokens,
            window: usage.window_tokens.map(u64::from),
        })
    }
}

impl TurnShown {
    /// Takes what an attempt showed, as its events came: thinking, tool calls, their results
    /// and the edits they made.
    pub fn think(&mut self, chunk: &str) {
        if self.thinking.chars().count() < SHOWN_THINKING_CHARS {
            let room = SHOWN_THINKING_CHARS - self.thinking.chars().count();
            self.thinking.extend(chunk.chars().take(room));
        }
    }

    /// A tool call started.
    pub fn call(&mut self) {
        self.steps.push(ShownStep::default());
    }

    /// The tool call at `of` returned, or the oldest one still waiting when its provider names none.
    pub fn result(&mut self, of: Option<usize>, ok: bool, text: &str) {
        if let Some(step) = self.at(of) {
            step.ok = Some(ok);
            step.preview = text.chars().take(SHOWN_PREVIEW_CHARS).collect();
        }
    }

    fn at(&mut self, of: Option<usize>) -> Option<&mut ShownStep> {
        match of {
            Some(at) => self.steps.get_mut(at),
            None => self.steps.iter_mut().find(|s| s.ok.is_none()),
        }
    }

    /// The edit of a tool call, which is `of` as for [`TurnShown::result`].
    pub fn edit(&mut self, of: Option<usize>, path: &str, removed: &[String], added: &[String]) {
        if let Some(step) = self.at(of) {
            let count = |lines: &[String]| u32::try_from(lines.len()).unwrap_or(u32::MAX);
            let cut = |lines: &[String]| lines.iter().take(SHOWN_EDIT_LINES).cloned().collect();
            step.edit = Some(ShownEdit { path: path.to_owned(), removed: cut(removed), added: cut(added), counts: (count(removed), count(added)) });
        }
    }
}

/// What files put back from outside (an editor checkpoint) say in the next catch-up.
pub const ROLLBACK_NOTE: &str = "(these files were rolled back outside this conversation; earlier edits to them are gone, so read them again)";

/// What the next catch-up says about an undone turn.
pub const UNDO_NOTE: &str = "(the user undid the changes of the previous turn)";

/// What a turn that the user cancelled says in the next catch-up.
pub const INTERRUPTED_NOTE: &str = "(interrupted by the user before it finished; files may be partly changed)";

/// What an attempt says that was stopped because the person moved its request to another model
/// or changed how it runs; the next record is the same request going on.
pub const MOVED_NOTE: &str = "(stopped halfway: the user changed a setting and the request went on in the next turn; files may be partly changed)";

impl TurnRecord {
    /// A note the conversation keeps for the models (an undo, a rollback from outside), not
    /// something the person asked.
    pub fn is_note(&self) -> bool {
        self.reply == UNDO_NOTE || self.reply.starts_with(ROLLBACK_NOTE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cut_short(written: &str, note: &str) -> TurnRecord {
        let reply = format!("{written}\n{note}").trim_start().to_string();
        TurnRecord { prompt: "go".into(), provider: ProviderId::Claude, model: "m".into(), reply, tools: vec![], ok: false, shown: TurnShown::default() }
    }

    #[test]
    fn a_stopped_turn_knows_what_it_had_answered() {
        assert_eq!(cut_short("First,\n\nand sec", INTERRUPTED_NOTE).stopped(), Some("First,\n\nand sec"));
        assert_eq!(cut_short("", INTERRUPTED_NOTE).stopped(), Some(""), "as every one was saved before");
        assert_eq!(cut_short("half", MOVED_NOTE).stopped(), None);
        assert_eq!([INTERRUPTED_NOTE, MOVED_NOTE, "(no answer: limit)"].map(|note| cut_short("half", note).written().map(str::to_owned)), [Some("half".into()), Some("half".into()), None]);
        assert_eq!(cut_short("half", "(no answer: limit)").stopped(), None);
        assert_eq!(TurnRecord { ok: true, ..cut_short("It says", INTERRUPTED_NOTE) }.stopped(), None, "an answer about the note");
    }

    #[test]
    fn a_reply_that_was_cut_short_says_so_however_little_fits() {
        let long = format!("{}the end", "é".repeat(5_000));
        for note in [INTERRUPTED_NOTE, MOVED_NOTE] {
            let turn = cut_short(&long, note);
            for max in [note.chars().count() + 12, 300, 1_500] {
                let cut = turn.reply_within(max);
                assert!(cut.starts_with('…') && cut.ends_with(&format!("the end\n{note}")), "{max}: {cut}");
                assert_eq!(cut.chars().count(), max);
            }
            assert_eq!(turn.reply_within(6_000), turn.reply, "whole when it fits");
            assert!(turn.reply_within(10).chars().count() <= 11 && turn.reply_within(0) == "…");
        }
        let answered = TurnRecord { ok: true, reply: long, ..cut_short("", INTERRUPTED_NOTE) };
        assert_eq!(answered.reply_within(5), "ééééé…", "an answer keeps its start");
    }

    /// A private key, put together here so that no scanner takes it for a real one.
    fn key() -> String {
        let rows = (0..26).map(|row| format!("{row:02}{}\n", "Kq7x".repeat(15))).collect::<String>();
        format!("-----BEGIN {0} PRIVATE KEY-----\n{rows}-----END {0} PRIVATE KEY-----", "RSA")
    }

    #[test]
    fn a_cut_through_a_secret_leaves_no_part_of_it() {
        let long = format!("{}SOME_API_{}={} and on", "a ".repeat(400), "KEY", "Zx9".repeat(200));
        for note in [INTERRUPTED_NOTE, MOVED_NOTE] {
            let halfway = key().split("-----END").next().unwrap_or_default().to_string();
            for (written, part) in [(format!("{}\nNext I will ex", key()), "Kq7x"), (halfway, "Kq7x"), (long.clone(), "Zx9")] {
                let turn = cut_short(&written, note);
                for max in [120, 300, 600] {
                    let cut = turn.reply_within(max);
                    assert!(!cut.contains(part) && cut.ends_with(note), "{cut}");
                }
                assert_eq!(turn.reply_within(20_000), turn.reply, "whole, it is masked where it goes out");
            }
        }
    }

    #[test]
    fn a_turn_keeps_its_thinking_results_and_edits_to_show_again() {
        let mut shown = TurnShown::default();
        shown.think("Looking at ");
        shown.think("the tests.");
        shown.result(None, true, "ignored: no call yet");
        shown.call();
        shown.edit(None, "src/a.js", &["old".into()], &["new".into(), "more".into()]);
        shown.result(None, false, "The user denied this edit.");
        assert_eq!(shown.thinking, "Looking at the tests.");
        let step = &shown.steps[0];
        assert_eq!((step.ok, step.preview.as_str()), (Some(false), "The user denied this edit."));
        let edit = step.edit.as_ref().unwrap();
        assert_eq!((edit.path.as_str(), edit.counts), ("src/a.js", (1, 2)));
    }

    #[test]
    fn long_thinking_and_big_edits_are_cut_but_counted() {
        let mut shown = TurnShown::default();
        shown.think(&"x".repeat(SHOWN_THINKING_CHARS + 50));
        shown.think("more");
        assert_eq!(shown.thinking.chars().count(), SHOWN_THINKING_CHARS);
        shown.call();
        let many: Vec<String> = (0..SHOWN_EDIT_LINES + 10).map(|i| i.to_string()).collect();
        shown.edit(None, "big", &[], &many);
        let edit = shown.steps[0].edit.as_ref().unwrap();
        assert_eq!((edit.added.len(), edit.counts.1 as usize), (SHOWN_EDIT_LINES, SHOWN_EDIT_LINES + 10));
    }

    #[test]
    fn only_reported_tokens_are_kept() {
        let usage = Usage { input_tokens: 1_200, output_tokens: 80, context_tokens: Some(30_000), window_tokens: Some(200_000), ..Usage::default() };
        assert_eq!(ShownTokens::reported(&usage), Some(ShownTokens { input: 1_200, output: 80, context: Some(30_000), window: Some(200_000) }));
        let unknown = Usage { measurement: Measurement::Unavailable, ..usage };
        assert_eq!(ShownTokens::reported(&unknown), None);
    }
}
