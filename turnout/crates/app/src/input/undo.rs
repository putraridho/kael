//! Undo and redo for a text field. Each edit notes the text as it was before; a run of typed
//! letters (or of deletions) with the caret not moved in between is one step, as in other
//! editors, so one undo takes back a word, not a letter. A run also ends at a pause and where a
//! new word starts after a space, so one undo never takes back a whole paragraph. Pure: the
//! view says what kind of edit it made, what it typed, when, and when the caret moved.

use std::ops::Range;
use std::time::{Duration, Instant};

/// The text and its selection at one moment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Snapshot {
    /// The text.
    pub text: String,
    /// The selection (empty: the caret).
    pub selected: Range<usize>,
    /// The selection runs from its end back to its start.
    pub reversed: bool,
}

/// What kind of edit was made, so runs of the same kind join into one step.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EditKind {
    /// Letters typed, or composed by an input method.
    Typing,
    /// Backspace or Delete, a grapheme at a time.
    Deleting,
    /// Anything else (paste, cut, a word deleted, the text replaced): a step of its own.
    Other,
}

/// The most steps kept; the oldest go first.
const MOST: usize = 200;

/// A pause this long between two edits ends the run: what comes after is a step of its own.
pub const PAUSE: Duration = Duration::from_millis(1000);

/// The steps that can be undone and redone.
#[derive(Clone, Debug, Default)]
pub struct Undo {
    done: Vec<Snapshot>,
    undone: Vec<Snapshot>,
    /// The kind of the last edit, while its run goes on.
    run: Option<EditKind>,
    /// When the last edit was made.
    last: Option<Instant>,
    /// The last thing typed ended in a space, so the next letter starts a word.
    after_space: bool,
}

impl Undo {
    /// Notes `was`, the text just before an edit of `kind` made now.
    pub fn before(&mut self, was: Snapshot, kind: EditKind) {
        self.before_at(was, kind, "", Instant::now());
    }

    /// Notes `was`, the text just before an edit of `kind` that typed `typed` (empty for one
    /// that typed nothing) at `at`. An edit of the same kind as the one before, with nothing in
    /// between, joins its step, unless it came after a pause or starts a word after a space.
    /// Any edit drops what was undone.
    pub fn before_at(&mut self, was: Snapshot, kind: EditKind, typed: &str, at: Instant) {
        self.undone.clear();
        let paused = self
            .last
            .is_some_and(|last| at.saturating_duration_since(last) >= PAUSE);
        let new_word = kind == EditKind::Typing
            && self.after_space
            && typed.chars().next().is_some_and(|c| !c.is_whitespace());
        let joins = kind != EditKind::Other && self.run == Some(kind) && !paused && !new_word;
        self.run = (kind != EditKind::Other).then_some(kind);
        self.last = Some(at);
        self.after_space =
            kind == EditKind::Typing && typed.chars().last().is_some_and(char::is_whitespace);
        if joins {
            return;
        }
        self.done.push(was);
        if self.done.len() > MOST {
            self.done.remove(0);
        }
    }

    /// Ends the run: the next edit starts a step of its own (the caret moved, or a click).
    pub fn break_run(&mut self) {
        self.run = None;
    }

    /// Whether there is a step to undo.
    pub fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }

    /// The text to go back to, given the text `now`; `None` with nothing to undo.
    pub fn undo(&mut self, now: Snapshot) -> Option<Snapshot> {
        let back = self.done.pop()?;
        self.undone.push(now);
        self.run = None;
        Some(back)
    }

    /// The text to go forward to again, given the text `now`; `None` with nothing undone.
    pub fn redo(&mut self, now: Snapshot) -> Option<Snapshot> {
        let ahead = self.undone.pop()?;
        self.done.push(now);
        self.run = None;
        Some(ahead)
    }

    /// Forgets every step (the text was sent).
    pub fn clear(&mut self) {
        self.done.clear();
        self.undone.clear();
        self.run = None;
        self.after_space = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::lines::Lines;

    /// Types `text` a letter at a time, as the platform sends it.
    fn type_in(lines: &mut Lines, undo: &mut Undo, text: &str) {
        for c in text.chars() {
            undo.before(lines.snapshot(), EditKind::Typing);
            lines.replace(None, &c.to_string());
        }
    }

    fn back(lines: &mut Lines, undo: &mut Undo) -> bool {
        match undo.undo(lines.snapshot()) {
            Some(s) => {
                lines.restore(s);
                true
            }
            None => false,
        }
    }

    fn ahead(lines: &mut Lines, undo: &mut Undo) -> bool {
        match undo.redo(lines.snapshot()) {
            Some(s) => {
                lines.restore(s);
                true
            }
            None => false,
        }
    }

    #[test]
    fn a_run_of_typing_is_one_step() {
        let (mut lines, mut undo) = (Lines::default(), Undo::default());
        type_in(&mut lines, &mut undo, "hello");
        assert!(back(&mut lines, &mut undo));
        assert_eq!(lines.text(), "");
        assert!(!back(&mut lines, &mut undo));
        assert!(ahead(&mut lines, &mut undo));
        assert_eq!(lines.text(), "hello");
        assert_eq!(lines.caret(), 5);
        assert!(!ahead(&mut lines, &mut undo));
    }

    #[test]
    fn moving_the_caret_or_another_kind_starts_a_step() {
        let (mut lines, mut undo) = (Lines::default(), Undo::default());
        type_in(&mut lines, &mut undo, "ab");
        undo.break_run();
        type_in(&mut lines, &mut undo, "cd");
        undo.before(lines.snapshot(), EditKind::Deleting);
        lines.backspace();
        assert_eq!(lines.text(), "abc");
        assert!(back(&mut lines, &mut undo));
        assert_eq!(lines.text(), "abcd");
        assert!(back(&mut lines, &mut undo));
        assert_eq!(lines.text(), "ab");
        assert!(back(&mut lines, &mut undo));
        assert_eq!(lines.text(), "");
    }

    #[test]
    fn a_cut_comes_back_with_its_selection() {
        let (mut lines, mut undo) = (Lines::default(), Undo::default());
        lines.set("keep this draft");
        lines.select_all();
        undo.before(lines.snapshot(), EditKind::Other);
        lines.replace(None, "");
        assert!(back(&mut lines, &mut undo));
        assert_eq!(lines.text(), "keep this draft");
        assert_eq!(lines.selected(), 0..15);
    }

    #[test]
    fn a_new_edit_drops_the_redo() {
        let (mut lines, mut undo) = (Lines::default(), Undo::default());
        type_in(&mut lines, &mut undo, "one");
        assert!(back(&mut lines, &mut undo));
        type_in(&mut lines, &mut undo, "two");
        assert!(!ahead(&mut lines, &mut undo));
        assert_eq!(lines.text(), "two");
    }

    #[test]
    fn pastes_are_steps_of_their_own() {
        let (mut lines, mut undo) = (Lines::default(), Undo::default());
        for paste in ["a", "b", "c"] {
            undo.before(lines.snapshot(), EditKind::Other);
            lines.replace(None, paste);
        }
        assert!(back(&mut lines, &mut undo));
        assert_eq!(lines.text(), "ab");
    }

    #[test]
    fn keeps_at_most_the_newest_steps() {
        let mut undo = Undo::default();
        let mut lines = Lines::default();
        for i in 0..(MOST + 10) {
            undo.before(lines.snapshot(), EditKind::Other);
            lines.set(&i.to_string());
        }
        let mut steps = 0;
        while back(&mut lines, &mut undo) {
            steps += 1;
        }
        assert_eq!(steps, MOST);
        assert_eq!(lines.text(), "9");
    }

    /// Types `text` a letter at a time, starting at `at` and `gap` apart; returns when the
    /// last letter went in.
    fn type_timed(
        lines: &mut Lines,
        undo: &mut Undo,
        text: &str,
        at: Instant,
        gap: Duration,
    ) -> Instant {
        let mut now = at;
        for c in text.chars() {
            let typed = c.to_string();
            undo.before_at(lines.snapshot(), EditKind::Typing, &typed, now);
            lines.replace(None, &typed);
            now += gap;
        }
        now - gap
    }

    #[test]
    fn a_new_word_after_a_space_is_a_new_step() {
        let (mut lines, mut undo) = (Lines::default(), Undo::default());
        let gap = Duration::from_millis(50);
        type_timed(&mut lines, &mut undo, "fix the  bug", Instant::now(), gap);
        assert!(back(&mut lines, &mut undo));
        assert_eq!(lines.text(), "fix the  ");
        assert!(back(&mut lines, &mut undo));
        assert_eq!(lines.text(), "fix ");
        assert!(back(&mut lines, &mut undo));
        assert_eq!(lines.text(), "");
    }

    #[test]
    fn a_pause_starts_a_step() {
        let (mut lines, mut undo) = (Lines::default(), Undo::default());
        let gap = Duration::from_millis(80);
        let start = Instant::now();
        let end = type_timed(&mut lines, &mut undo, "abc", start, gap);
        // Typing on after a pause, in the middle of a word.
        type_timed(&mut lines, &mut undo, "def", end + PAUSE, gap);
        assert!(back(&mut lines, &mut undo));
        assert_eq!(lines.text(), "abc");
        // Deleting after a pause is a step too.
        let later = end + PAUSE * 3;
        undo.before_at(lines.snapshot(), EditKind::Deleting, "", later);
        lines.backspace();
        undo.before_at(lines.snapshot(), EditKind::Deleting, "", later + PAUSE);
        lines.backspace();
        assert_eq!(lines.text(), "a");
        assert!(back(&mut lines, &mut undo));
        assert_eq!(lines.text(), "ab");
    }

    #[test]
    fn clear_forgets_everything() {
        let (mut lines, mut undo) = (Lines::default(), Undo::default());
        type_in(&mut lines, &mut undo, "sent");
        undo.clear();
        assert!(!back(&mut lines, &mut undo));
    }
}
