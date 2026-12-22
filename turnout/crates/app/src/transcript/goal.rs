//! Going to where a search found its words: the turn they were said in comes on screen with
//! them a third of the way down, and they are marked there for a moment.

use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{point, px, size, AvailableSpace, Context, Entity, Pixels, Window};
use turnout_core::application::BackTo;
use turnout_core::domain::live::ChatId;
use turnout_core::domain::palette::find::Said;
use turnout_core::infrastructure::history::Sought;

use super::Key;
use crate::theme::Type;
use crate::window::{Centre, Workspace};

/// How far down the view the words stand.
const DOWN: f64 = 1.0 / 3.0;

/// How long the words stay marked, and how long the mark then takes to go.
const MARKED: Duration = Duration::from_millis(2600);
const GOES: Duration = Duration::from_millis(700);

/// Where parts are laid out only to see where their words are: far off every screen.
const AWAY: Pixels = px(-100_000.0);

/// The words to go to, and the turn they are in.
#[derive(Debug, Clone)]
pub(crate) struct Goal {
    words: Sought,
    asked_ms: u64,
    from_end: usize,
}

impl Goal {
    /// The words `query`, said in a chat as `said` has it.
    pub(crate) fn new(query: &str, said: &Said) -> Self {
        Self {
            words: Sought::of(query),
            asked_ms: said.asked_ms,
            from_end: said.from_end,
        }
    }

    /// How far back the chat has to be read for its turn.
    pub(crate) fn back_to(&self) -> BackTo {
        match self.asked_ms {
            0 => BackTo::Last(self.from_end),
            ms => BackTo::Asked(ms),
        }
    }
}

/// Where the way to the words is.
#[derive(Debug, Clone, Copy)]
enum Step {
    /// Their turn is still being read.
    Read,
    /// It is this one: the next layout goes there.
    Go(usize),
    /// They are on screen, marked, since then.
    There(usize, Instant),
}

/// A goal in a chat of this window.
pub(crate) struct Seeking {
    chat: ChatId,
    goal: Goal,
    step: Step,
}

/// How much of the mark shows `gone` after it came.
fn marked(gone: Duration, still: bool) -> f32 {
    let over = gone.saturating_sub(MARKED);
    if over >= GOES || (still && !over.is_zero()) {
        return 0.0;
    }
    let left = 1.0 - over.as_secs_f32() / GOES.as_secs_f32();
    left * left * (3.0 - 2.0 * left)
}

impl Workspace {
    /// Goes to `goal` in the chat on screen, now or once its turn has been read.
    pub(crate) fn seek(&mut self, goal: Goal, cx: &mut Context<Self>) {
        self.centre = Centre::Conversation;
        self.seeking = Some(Seeking {
            chat: self.chat_here(),
            goal,
            step: Step::Read,
        });
        self.seek_on(cx);
    }

    /// Lets go of the goal: the person went elsewhere.
    pub(crate) fn stop_seeking(&mut self) {
        self.seeking = None;
    }

    /// More turns of the chat in the window's fields were read: the one sought may be in now.
    pub(crate) fn seek_on(&mut self, cx: &mut Context<Self>) {
        let here = self.chat_here();
        let Some(seeking) = self.seeking.as_ref() else {
            return;
        };
        if seeking.chat != here || !matches!(seeking.step, Step::Read) {
            return;
        }
        let turn = self.turn_of(&seeking.goal);
        if turn.is_none() && !self.session.turns.whole() {
            return;
        }
        if let Some(seeking) = &mut self.seeking {
            match turn {
                Some(turn) => seeking.step = Step::Go(turn),
                None => self.seeking = None,
            }
        }
        if turn.is_some() {
            self.wants_start = false;
            self.new_from = None;
            self.follow.stay();
        }
        cx.notify();
    }

    /// The number of the turn `goal` is in, by when it was asked, or, when the store didn't know,
    /// the one that holds most of the words.
    fn turn_of(&self, goal: &Goal) -> Option<usize> {
        let mut turns = self.session.turns.numbered();
        if goal.asked_ms > 0 {
            return turns.find(|(_, t)| t.asked_ms == goal.asked_ms).map(|(n, _)| n);
        }
        if !self.session.turns.whole() && self.session.turns.iter().count() < goal.from_end {
            return None;
        }
        let held = turns.map(|(n, turn)| {
            let steps = turn.steps.iter().map(|s| s.label.as_str());
            let texts = [turn.prompt.as_str(), turn.answer.as_str()].into_iter().chain(steps);
            (goal.words.held(texts), n)
        });
        held.max().filter(|((held, _), _)| *held > 0).map(|(_, n)| n)
    }

    /// What of `text`, in turn `turn`, is marked as found, and how much of the mark shows.
    pub(crate) fn found_in(&self, turn: usize, text: &str) -> Option<(Vec<Range<usize>>, f32)> {
        let seeking = self.seeking.as_ref()?;
        let Step::There(there, since) = seeking.step else {
            return None;
        };
        if there != turn || seeking.chat != self.chat_here() {
            return None;
        }
        let shows = marked(since.elapsed(), crate::theme::still());
        let marks = in_one(seeking.goal.words.marks(text), text);
        (shows > 0.0 && !marks.is_empty()).then_some((marks, shows))
    }

    /// Before a frame: the mark goes once its time is over.
    pub(crate) fn mark_goes(&mut self, window: &Window) {
        let Some(Seeking {
            step: Step::There(_, since),
            ..
        }) = self.seeking
        else {
            return;
        };
        let gone = since.elapsed();
        if marked(gone, crate::theme::still()) <= 0.0 {
            self.seeking = None;
        } else if gone > MARKED {
            window.request_animation_frame();
        }
    }

    /// The turn the next layout goes to.
    fn goes_to(&self) -> Option<usize> {
        let seeking = self.seeking.as_ref().filter(|s| s.chat == self.chat_here())?;
        match seeking.step {
            Step::Go(turn) => Some(turn),
            _ => None,
        }
    }

    /// The part of turn `turn` that holds most of the words, with its texts not laid out yet.
    fn part_sought(&mut self, turn: usize, t: Type, cx: &mut Context<Self>) -> Option<Key> {
        let words = self.seeking.as_ref()?.goal.words.clone();
        let mut best = None;
        for part in 0..self.part_count(turn) {
            let key = Key { turn, part };
            self.selection.borrow_mut().begin_part(key);
            drop(self.part_view(key, t, cx));
            let texts = self.selection.borrow_mut().take_part();
            let held = words.held(texts.iter().map(|(_, text)| text.as_str()));
            if held.0 > 0 && best.is_none_or(|(most, _)| held > most) {
                best = Some((held, key));
            }
        }
        best.map(|(_, key)| key)
    }

    /// The words are on screen with this frame: the mark stays a while, then goes.
    fn found_there(&mut self, turn: usize, cx: &mut Context<Self>) {
        if let Some(seeking) = &mut self.seeking {
            seeking.step = Step::There(turn, Instant::now());
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(MARKED + Duration::from_millis(10))
                .await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }
}

/// `marks` in `text` with the ones that only a space parts made one: words found side by side
/// read as one mark.
fn in_one(marks: Vec<Range<usize>>, text: &str) -> Vec<Range<usize>> {
    let mut joined: Vec<Range<usize>> = Vec::with_capacity(marks.len());
    for mark in marks {
        match joined.last_mut() {
            Some(last) if text[last.end..mark.start].chars().all(|c| c == ' ') => {
                last.end = mark.end;
            }
            _ => joined.push(mark),
        }
    }
    joined
}

/// Points `chat`'s view at the words it goes to, if it goes to any, before it is laid out in
/// `width` by `height`. Only the part they are in is laid out for it, out of sight.
pub(super) fn aim(
    chat: &Entity<Workspace>,
    (width, height): (Pixels, f64),
    t: Type,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let Some(turn) = chat.read(cx).goes_to() else {
        return;
    };
    let mut key = chat.update(cx, |chat, cx| chat.part_sought(turn, t, cx));
    if key.is_none() {
        // Only what a tool was called with answers: the steps open to show it.
        key = chat.update(cx, |chat, cx| {
            chat.open_steps.insert(turn);
            chat.part_sought(turn, t, cx)
        });
    }
    let down = key.and_then(|key| {
        let mut el = chat.update(cx, |chat, cx| {
            chat.selection.borrow_mut().begin_part(key);
            chat.part_view(key, t, cx)
        });
        let room = size(AvailableSpace::Definite(width), AvailableSpace::MinContent);
        el.layout_as_root(room, window, cx);
        el.prepaint_at(point(AWAY, AWAY), window, cx);
        chat.update(cx, |chat, _| {
            let words = &chat.seeking.as_ref()?.goal.words;
            let at = chat.selection.borrow().first_of(words);
            chat.selection.borrow_mut().take_part();
            at.map(|at| f64::from(f32::from(at - AWAY)))
        })
    });
    chat.update(cx, |chat, cx| {
        let key = key.unwrap_or(Key { turn, part: 0 });
        chat.scroll.to_part(key, down.unwrap_or(0.0) - height * DOWN);
        chat.follow.stay();
        chat.found_there(turn, cx);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mark_stays_then_goes_without_a_step_back() {
        let at = |ms| marked(Duration::from_millis(ms), false);
        assert_eq!((at(0), at(2600)), (1.0, 1.0));
        let going: Vec<f32> = (0..=70).map(|i| at(2600 + i * 10)).collect();
        assert!(going.windows(2).all(|w| w[1] <= w[0] && w[0] - w[1] < 0.05), "{going:?}");
        assert_eq!(at(3300), 0.0);
    }

    #[test]
    fn words_side_by_side_are_one_mark() {
        let text = "number 1234, and number";
        assert_eq!(in_one(vec![0..6, 7..11, 17..23], text), [0..11, 17..23]);
        assert!(in_one(Vec::new(), text).is_empty());
    }

    #[test]
    fn with_motion_reduced_it_stays_as_long_and_goes_at_once() {
        let at = |ms| marked(Duration::from_millis(ms), true);
        assert_eq!((at(0), at(2600), at(2601)), (1.0, 1.0, 0.0));
    }
}
