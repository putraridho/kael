//! The turns of a chat, each under a number that stays the same while the chat is held. A long
//! chat opens with only its newest turns; the ones before come in behind them, and nothing that
//! is known by a turn's number (what is open in it, where it is on screen) has to change then.

use std::collections::HashMap;
use std::ops::Index;

use super::transcript::{goes_on, Edit, Turn, TurnEnd};

/// A chat's turns, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Turns {
    /// The number of the first turn held.
    first: usize,
    held: Vec<Turn>,
    /// Turns before the first one held are still to come.
    more: bool,
    edited: Edited,
}

/// The files that finished turns edited, each once, added up as the turns end.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Edited {
    files: Vec<Edit>,
    at: HashMap<String, usize>,
    /// How many of the held turns are counted, from the first one.
    turns: usize,
    /// Of each turn let go that changed more files than it lists: those it lists, and how many more.
    more: Vec<(Vec<String>, usize)>,
}

impl Edited {
    fn add(&mut self, edit: Edit) {
        match self.at.get(&edit.path) {
            Some(&at) => {
                let file = &mut self.files[at];
                file.added = file.added.saturating_add(edit.added);
                file.removed = file.removed.saturating_add(edit.removed);
            }
            None => {
                self.at.insert(edit.path.clone(), self.files.len());
                self.files.push(edit);
            }
        }
    }

    /// Counts the turns of `held` that ended since the last count, up to one that runs.
    fn count(&mut self, held: &[Turn]) {
        for turn in held.iter().skip(self.turns).take_while(|t| !t.running()) {
            for edit in turn.files() {
                self.add(edit);
            }
            self.turns += 1;
        }
    }
}

/// The turns before the ones a chat opened with, read and added up away from the window.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Older {
    turns: Vec<Turn>,
    edited: Edited,
}

impl Older {
    pub fn new(turns: Vec<Turn>) -> Self {
        let mut edited = Edited::default();
        edited.count(&turns);
        Self { turns, edited }
    }

    /// The turns, oldest first.
    pub fn turns(&self) -> &[Turn] {
        &self.turns
    }
}

impl From<Vec<Turn>> for Turns {
    fn from(held: Vec<Turn>) -> Self {
        Self {
            held,
            ..Self::default()
        }
    }
}

impl Turns {
    /// The newest turns of a chat that has at most `before` ones ahead of them, still to come.
    pub fn newest(before: usize, held: Vec<Turn>) -> Self {
        Self {
            first: before,
            held,
            more: true,
            edited: Edited::default(),
        }
    }

    /// Whether every turn of the chat is here.
    pub fn whole(&self) -> bool {
        !self.more
    }

    /// Puts in the turns that were still to come. False when none were: the chat went on as
    /// another one meanwhile.
    pub fn fill(&mut self, older: Older) -> bool {
        if !self.more {
            return false;
        }
        self.more = false;
        let Older { mut turns, edited } = older;
        // The first turn held can be another try at the last one before it.
        let tried = match (turns.last(), self.held.first()) {
            (Some(last), Some(next)) => goes_on(last, next),
            _ => false,
        };
        let failed = if tried { turns.pop() } else { None };
        if let (Some(last), Some(next)) = (failed, self.held.first_mut()) {
            next.goes_on_from(last);
        }
        self.first = self.first.saturating_sub(turns.len());
        self.edited = edited;
        self.edited.turns = turns.len();
        turns.append(&mut self.held);
        self.held = turns;
        true
    }

    /// The newest answer that wasn't stopped halfway.
    pub fn last_answer(&self) -> Option<&str> {
        let whole = |t: &&Turn| t.end != Some(TurnEnd::Stopped) && !t.answer.trim().is_empty();
        self.held.iter().rev().find(whole).map(|t| t.answer.as_str())
    }

    /// How many turns the chat has, as far as is known.
    pub fn count(&self) -> usize {
        self.held.len() + if self.more { self.first } else { 0 }
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    /// The number of the first turn held.
    pub fn first_number(&self) -> usize {
        self.first
    }

    /// The number the next turn gets: one past the last turn's.
    pub fn next_number(&self) -> usize {
        self.first + self.held.len()
    }

    /// The number of the last turn.
    pub fn last_number(&self) -> Option<usize> {
        self.next_number().checked_sub(1).filter(|_| !self.held.is_empty())
    }

    /// Turn `number`, when it is held.
    pub fn get(&self, number: usize) -> Option<&Turn> {
        self.held.get(number.checked_sub(self.first)?)
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Turn> {
        self.held.iter()
    }

    /// The turns held, each with its number.
    pub fn numbered(&self) -> impl DoubleEndedIterator<Item = (usize, &Turn)> + Clone {
        self.held.iter().enumerate().map(|(i, t)| (self.first + i, t))
    }

    pub fn last(&self) -> Option<&Turn> {
        self.held.last()
    }

    pub fn last_mut(&mut self) -> Option<&mut Turn> {
        self.held.last_mut()
    }

    pub fn push(&mut self, turn: Turn) {
        self.held.push(turn);
    }

    /// Puts `came` at the end, ahead of a turn that runs here.
    pub fn put_in(&mut self, came: impl IntoIterator<Item = Turn>) {
        let runs = self.held.last().is_some_and(Turn::running);
        let at = self.held.len() - usize::from(runs);
        self.held.splice(at..at, came);
    }

    /// Lets go of every turn but the last, which keeps its number; none is still to come. The
    /// files that the others edited stay known: they are as changed as before.
    pub fn keep_last(&mut self) {
        let last = self.last_number().unwrap_or(0);
        self.count_edits();
        let mut edited = std::mem::take(&mut self.edited);
        let let_go = self.held.len().saturating_sub(1);
        edited.more.extend(self.held.iter().take(let_go).filter_map(unlisted));
        edited.turns = usize::from(self.held.last().is_some_and(|t| !t.running()));
        let held: Vec<Turn> = self.held.pop().into_iter().collect();
        *self = Self { first: last, held, more: false, edited };
    }

    /// How many files at least the turns changed that are in no list, for there were too many. Two
    /// turns may have changed the same ones. Once most of those that a turn does list are as they
    /// were (`still` says which are not), so are the others, as after a commit.
    pub fn more_changed(&self, still: impl Fn(&str) -> bool) -> usize {
        let all = self.edited.more.iter().cloned().chain(self.held.iter().filter_map(unlisted));
        let unsettled = all.filter(|(listed, _)| listed.iter().filter(|p| still(p)).count() * 2 > listed.len());
        unsettled.map(|(_, more)| more).max().unwrap_or(0)
    }

    /// The files the turns edited, each once, in the order they were first edited, with every
    /// edit's lines added up.
    pub fn edited(&self) -> Vec<Edit> {
        let mut all = self.edited.clone();
        all.count(&self.held);
        for edit in self.held.iter().skip(all.turns).flat_map(Turn::files) {
            all.add(edit);
        }
        all.files
    }

    /// Notes what turns that ended edited, so [`Self::edited`] goes over them once only.
    pub fn count_edits(&mut self) {
        self.edited.count(&self.held);
    }
}

/// The files `turn` lists of those that commands changed, and how many more there are, if any.
fn unlisted(turn: &Turn) -> Option<(Vec<String>, usize)> {
    let listed = || turn.changed.iter().map(|e| e.path.clone()).collect();
    (turn.changed_more > 0).then(|| (listed(), turn.changed_more))
}

impl Index<usize> for Turns {
    type Output = Turn;

    fn index(&self, number: usize) -> &Turn {
        &self.held[number - self.first]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::transcript::{Step, StepState};

    fn turn(prompt: &str, files: &[&str]) -> Turn {
        let steps = files.iter().map(|path| Step {
            label: format!("Edit {path}"),
            state: StepState::Done,
            output: String::new(),
            edit: Some(Edit {
                path: (*path).to_owned(),
                added: 2,
                removed: 1,
            }),
        });
        Turn {
            end: Some(TurnEnd::Done),
            steps: steps.collect(),
            ..Turn::new(prompt, vec![], 1)
        }
    }

    fn prompts(turns: &Turns) -> Vec<&str> {
        turns.iter().map(|t| t.prompt.as_str()).collect()
    }

    #[test]
    fn files_too_many_to_list_count_until_the_listed_ones_are_as_they_were() {
        let edit = |path: &str| Edit { path: path.into(), added: 1, removed: 0 };
        let many = Turn { changed: ["a", "b", "c"].map(edit).to_vec(), changed_more: 60, ..turn("format", &[]) };
        let mut turns = Turns::newest(0, vec![many, turn("more", &[]), turn("compact", &[])]);
        for _ in 0..2 {
            assert_eq!(turns.more_changed(|_| true), 60);
            assert_eq!(turns.more_changed(|p| p != "a"), 60, "one was put back");
            assert_eq!(turns.more_changed(|p| p == "a"), 0, "committed, and one changed since");
            turns.keep_last();
        }
    }

    #[test]
    fn the_last_answer_is_a_whole_one() {
        let said = |answer: &str, end| Turn { answer: answer.into(), end: Some(end), ..turn("q", &[]) };
        let turns = Turns::newest(0, vec![said("old", TurnEnd::Done), said("whole", TurnEnd::Done), said("hal", TurnEnd::Stopped), said(" ", TurnEnd::Done)]);
        assert_eq!(turns.last_answer(), Some("whole"));
        assert_eq!(Turns::newest(0, vec![said("hal", TurnEnd::Stopped)]).last_answer(), None);
    }

    #[test]
    fn a_turn_keeps_its_number_when_older_ones_come_in() {
        // Six were logged before these, one of them a note that shows as no turn.
        let mut turns = Turns::newest(6, vec![turn("f", &[]), turn("g", &[])]);
        assert_eq!((turns.count(), turns.whole()), (8, false));
        assert_eq!((turns.last_number(), turns[7].prompt.as_str()), (Some(7), "g"));
        assert!(turns.get(5).is_none());
        turns.push(turn("h", &[]));
        assert!(turns.fill(Older::new(["a", "b", "c", "d", "e"].map(|p| turn(p, &[])).into())));
        assert_eq!((turns.count(), turns.whole(), turns.first_number()), (8, true, 1));
        assert_eq!((turns[7].prompt.as_str(), turns[1].prompt.as_str()), ("g", "a"));
        assert_eq!(turns.numbered().next_back().map(|(n, t)| (n, t.prompt.as_str())), Some((8, "h")));
        assert!(!turns.fill(Older::new(vec![turn("late", &[])])), "only once");
    }

    #[test]
    fn a_try_that_failed_before_the_cut_is_part_of_the_one_after_it() {
        let failed = Turn {
            end: Some(TurnEnd::Failed("no credit".into())),
            ..turn("again", &["a.rs"])
        };
        let mut turns = Turns::newest(3, vec![turn("again", &["b.rs"]), turn("next", &[])]);
        turns.fill(Older::new(vec![turn("first", &[]), failed]));
        assert_eq!(prompts(&turns), ["first", "again", "next"]);
        assert_eq!((turns[3].prompt.as_str(), turns[3].steps.len()), ("again", 2));
    }

    #[test]
    fn what_the_turns_edited_adds_up_whatever_came_in_when() {
        let all = || vec![turn("1", &["a", "b"]), turn("2", &["b"]), turn("3", &["c", "a"])];
        let sums = |t: &Turns| -> Vec<(String, u32)> {
            t.edited().into_iter().map(|e| (e.path, e.added)).collect()
        };
        let want: Vec<(String, u32)> = [("a", 4), ("b", 4), ("c", 2)].map(|(p, n)| (p.to_owned(), n)).into();
        let mut whole = Turns::from(all());
        assert_eq!(sums(&whole), want);
        whole.count_edits();
        assert_eq!(sums(&whole), want, "counted once");

        let mut held = all();
        let newest = held.split_off(1);
        let mut turns = Turns::newest(1, newest);
        turns.count_edits();
        turns.fill(Older::new(held));
        turns.count_edits();
        assert_eq!(sums(&turns), want);
        // One that runs counts as it is now, and again once it ended.
        let mut running = turn("4", &["d"]);
        running.end = None;
        turns.push(running);
        turns.count_edits();
        assert_eq!(turns.edited().len(), 4);
        if let Some(last) = turns.last_mut() {
            last.steps.append(&mut turn("", &["e"]).steps);
            last.end = Some(TurnEnd::Done);
        }
        turns.count_edits();
        assert_eq!(turns.edited().len(), 5);
    }

    #[test]
    fn turns_from_elsewhere_go_ahead_of_one_that_runs() {
        let mut turns = Turns::from(vec![turn("a", &[]), Turn::new("mine", vec![], 2)]);
        turns.put_in([turn("theirs", &[])]);
        assert_eq!(prompts(&turns), ["a", "theirs", "mine"]);
    }

    #[test]
    fn the_last_turn_keeps_its_number_when_the_rest_go() {
        let mut turns = Turns::newest(9, vec![turn("a", &["x"]), turn("summary", &[])]);
        turns.count_edits();
        turns.keep_last();
        assert_eq!((turns.last_number(), turns.count(), turns.whole()), (Some(10), 1, true));
        assert_eq!(turns.edited().len(), 1, "what the others edited is still changed");
        turns.count_edits();
        assert_eq!(turns.edited()[0].added, 2, "and counted once");
        let mut runs = Turns::from(vec![turn("a", &["x"]), Turn::new("summary", vec![], 2)]);
        runs.keep_last();
        assert_eq!(runs.edited().len(), 1);
        if let Some(last) = runs.last_mut() {
            last.end = Some(TurnEnd::Done);
        }
        runs.push(turn("b", &["y"]));
        assert_eq!(runs.edited().len(), 2, "the turns after it count too");
        let mut none = Turns::default();
        none.keep_last();
        assert_eq!((none.last_number(), none.next_number()), (None, 0));
    }
}
