//! Undo and redo for a text field. Each edit notes the text as it was before; a run of typed
//! letters (or of deletions) with the caret not moved in between is one step, as in other
//! editors, so one undo takes back a word or a sentence, not a letter. Pure: the view says what
//! kind of edit it made and when the caret moved.

use std::ops::Range;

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

/// The steps that can be undone and redone.
#[derive(Clone, Debug, Default)]
pub struct Undo {
    done: Vec<Snapshot>,
    undone: Vec<Snapshot>,
    /// The kind of the last edit, while its run goes on.
    run: Option<EditKind>,
}

impl Undo {
    /// Notes `was`, the text just before an edit of `kind`. An edit of the same kind as the
    /// one before, with nothing in between, joins its step. Any edit drops what was undone.
    pub fn before(&mut self, was: Snapshot, kind: EditKind) {
        self.undone.clear();
        let joins = kind != EditKind::Other && self.run == Some(kind);
        self.run = (kind != EditKind::Other).then_some(kind);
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

    #[test]
    fn clear_forgets_everything() {
        let (mut lines, mut undo) = (Lines::default(), Undo::default());
        type_in(&mut lines, &mut undo, "sent");
        undo.clear();
        assert!(!back(&mut lines, &mut undo));
    }
}
