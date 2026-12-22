//! What moves in the conversation, drawn: rows and blocks that open and close, and a line whose
//! words roll over. The timings and curves are the core's (`turnout_core::domain::motion`); this
//! keeps where each piece is between frames and lays it out.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use gpui::{div, prelude::*, px, Div, Pixels};
use turnout_core::domain::motion::{Appearing, Glide, Ink, Pace, Roll};

/// A piece of a turn that can open and close or change its words, by the turn's place in the
/// session and, for a step or a note, its place in the turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Piece {
    Switch(usize),
    SwitchDetails(usize),
    Note(usize, usize),
    Reasoning(usize),
    Thoughts(usize),
    Steps(usize),
    StepsLine(usize),
    FoldedSteps(usize),
    Step(usize, usize),
    Output(usize, usize),
    PlanDone(usize),
    Files(usize),
    Sent(usize),
    /// The line above the message box, whichever turn it speaks of.
    Status,
    /// Each of the marks before it, by which one it is.
    Mark(usize),
    /// The list of messages waiting for the turn to end, and each of them.
    Queue,
    Queued(usize),
}

impl Piece {
    /// The turn it is of, if it is of one.
    fn turn(self) -> Option<usize> {
        Some(match self {
            Piece::Switch(turn)
            | Piece::SwitchDetails(turn)
            | Piece::Note(turn, _)
            | Piece::Reasoning(turn)
            | Piece::Thoughts(turn)
            | Piece::Steps(turn)
            | Piece::StepsLine(turn)
            | Piece::FoldedSteps(turn)
            | Piece::Step(turn, _)
            | Piece::Output(turn, _)
            | Piece::PlanDone(turn)
            | Piece::Files(turn)
            | Piece::Sent(turn) => turn,
            Piece::Status | Piece::Mark(_) | Piece::Queue | Piece::Queued(_) => return None,
        })
    }
}

/// How a piece shows the first time it is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum First {
    /// As it is: it was there before, as in a session opened again.
    AtOnce,
    /// Growing in from nothing: it just arrived.
    Grow,
}

/// The words of a line that rolls: the main ones, and the quieter ones after them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Words {
    pub(crate) main: String,
    pub(crate) rest: String,
}

/// How long a line keeps words that said more than the ones asked for now: the pause between two
/// steps of a turn.
const LINGER_MS: u64 = 1000;

/// Where each part of a line is as it rolls: how far below its place, and how much of it shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Rolling {
    pub(crate) main: (Pixels, f32),
    pub(crate) rest: (Pixels, f32),
}

impl Default for Rolling {
    fn default() -> Self {
        Self {
            main: (px(0.0), 1.0),
            rest: (px(0.0), 1.0),
        }
    }
}

/// `el` where its line's roll has it.
pub(crate) fn rolled(el: Div, (below, shows): (Pixels, f32)) -> Div {
    el.relative().top(below).opacity(shows)
}

/// A text of an answer: the kind of text it is and its place among them.
pub(crate) type TextId = (&'static str, usize);

/// Stretches of a text still fading in, each with how much of it shows.
pub(crate) type Fading = Vec<(std::ops::Range<usize>, f32)>;

/// How much of a piece shows this frame.
pub(crate) struct Shown {
    amount: f32,
    height: Rc<Cell<Pixels>>,
}

struct Fold {
    glide: Glide,
    height: Rc<Cell<Pixels>>,
}

/// Where every moving piece of the open session is.
pub(crate) struct Moving {
    began: Instant,
    folds: HashMap<Piece, Fold>,
    lines: HashMap<Piece, Roll<Words>>,
    /// The texts of the answer coming in, by the id each is drawn with, and the frame each was
    /// last drawn in.
    inks: HashMap<TextId, (Ink, u64)>,
    /// Counts the frames drawn.
    frame: u64,
    /// How many blocks the answer coming in had on the last frame. Only one that wasn't there
    /// then is new; the text of another that comes into view was there, out of sight.
    blocks: usize,
    /// The block being drawn is new or was in view, so what is new in it just came in.
    new_block: bool,
    /// Buttons that come and go, by what they act on.
    buttons: HashMap<TextId, Appearing>,
    /// Whether something drawn this frame has further to go.
    more: bool,
    /// Whether something drawn this frame loops.
    loops: bool,
    /// The conversation comes back on screen with this frame: everything stands where it is
    /// going, and only what changes after it moves.
    arriving: bool,
}

impl Default for Moving {
    fn default() -> Self {
        Self {
            began: Instant::now(),
            folds: HashMap::new(),
            lines: HashMap::new(),
            inks: HashMap::new(),
            frame: 0,
            blocks: 0,
            new_block: true,
            buttons: HashMap::new(),
            more: false,
            loops: false,
            arriving: false,
        }
    }
}

impl Moving {
    /// Milliseconds on the clock every move is timed by.
    fn now(&self) -> u64 {
        u64::try_from(self.began.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// The conversation is on screen again: its next frame moves nothing.
    pub(crate) fn arrive(&mut self) {
        self.arriving = true;
    }

    fn still(&self) -> bool {
        self.arriving || crate::theme::still()
    }

    /// How much of `piece` shows, which should be `open`; nothing when it is closed and still.
    pub(crate) fn fold(&mut self, piece: Piece, open: bool, first: First) -> Option<Shown> {
        let now = self.now();
        self.fold_at(piece, open, first, now, self.still())
    }

    fn fold_at(
        &mut self,
        piece: Piece,
        open: bool,
        first: First,
        now: u64,
        still: bool,
    ) -> Option<Shown> {
        if !open && !self.folds.contains_key(&piece) {
            return None;
        }
        let to = if open { 1.0 } else { 0.0 };
        let fold = self.folds.entry(piece).or_insert_with(|| Fold {
            glide: Glide::resting(if first == First::Grow { 0.0 } else { 1.0 }, Pace::OPEN),
            height: Rc::default(),
        });
        fold.glide.head_for(to, now);
        if still {
            fold.glide.finish();
        }
        let amount = fold.glide.at(now);
        let moving = fold.glide.moving(now);
        self.more |= moving;
        (open || moving).then(|| Shown {
            amount,
            height: fold.height.clone(),
        })
    }

    /// Forgets the waiting messages from the `count`th on: they were sent or taken back.
    pub(crate) fn queued(&mut self, count: usize) {
        self.folds.retain(|piece, _| match piece {
            Piece::Queue => count > 0,
            Piece::Queued(at) => *at < count,
            _ => true,
        });
    }

    /// Notes that `piece` is closed now, so it grows when it next opens.
    pub(crate) fn starts_closed(&mut self, piece: Piece) {
        self.folds.entry(piece).or_insert_with(|| Fold {
            glide: Glide::resting(0.0, Pace::OPEN),
            height: Rc::default(),
        });
    }

    /// `piece`'s measure on its way to `to` at `pace` (a share of a bar, a size): from nothing
    /// the first time when it just arrived, else from where it was.
    pub(crate) fn share(&mut self, piece: Piece, to: f32, first: First, pace: Pace) -> f32 {
        let (now, still) = (self.now(), self.still());
        let fold = self.folds.entry(piece).or_insert_with(|| Fold {
            glide: Glide::resting(if first == First::Grow { 0.0 } else { to }, pace),
            height: Rc::default(),
        });
        fold.glide.head_for(to, now);
        if still {
            fold.glide.finish();
        }
        self.more |= fold.glide.moving(now);
        fold.glide.at(now)
    }

    /// `piece`'s line showing `words`, drawn by `draw`; words that changed roll up and fade out
    /// while the new ones roll in from below, the main ones only when they changed too. `line`
    /// is the line's height; `at_once` words don't wait for the ones there to have stayed.
    pub(crate) fn line(
        &mut self,
        piece: Piece,
        words: &Words,
        at_once: bool,
        line: Pixels,
        draw: impl Fn(&Words, Rolling) -> Div,
    ) -> Div {
        let (now, still) = (self.now(), self.still());
        let roll = self
            .lines
            .entry(piece)
            .or_insert_with(|| Roll::new(words.clone(), now));
        let fewer = roll.view(now).0.main == words.main && words.rest.is_empty();
        self.more |= if at_once {
            roll.show_now(words, now, still)
        } else {
            roll.show(words, if fewer { LINGER_MS } else { 0 }, now, still)
        };
        let (showing, leaving, at) = roll.view(now);
        let far = line;
        let row = div().relative().min_w_0().overflow_hidden();
        let Some(leaving) = leaving else {
            return row.child(draw(showing, Rolling::default()));
        };
        let out_opacity = (1.0 - at / 0.45).clamp(0.0, 1.0);
        let in_opacity = ((at - 0.45) / 0.55).clamp(0.0, 1.0);
        let (coming, going) = ((far * (1.0 - at), in_opacity), (-far * at, out_opacity));
        let same = showing.main == leaving.main;
        let (stays, hidden) = ((px(0.0), 1.0), (px(0.0), 0.0));
        row.child(draw(
            showing,
            Rolling {
                main: if same { stays } else { coming },
                rest: coming,
            },
        ))
        .child(
            draw(
                leaving,
                Rolling {
                    main: if same { hidden } else { going },
                    rest: going,
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .w_full(),
        )
    }

    /// The stretches of `text`, drawn with `id`, that are still fading in.
    pub(crate) fn fading(&mut self, id: TextId, text: &str) -> Fading {
        if crate::theme::still() {
            self.inks.remove(&id);
            return Fading::new();
        }
        let now = self.now();
        let fresh = (Ink::default(), if self.new_block { self.frame } else { 0 });
        let (ink, drawn) = self.inks.entry(id).or_insert(fresh);
        // What came in while it was out of sight is there when it comes back into view.
        if self.arriving || *drawn + 1 < self.frame {
            ink.settle(text.len());
        }
        *drawn = self.frame;
        ink.grow(text.len(), now);
        let mut fading = ink.fading(now);
        self.more |= !fading.is_empty();
        // Closing a marker can change the letters before a stretch's edge.
        let edge = |mut at: usize| {
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            at
        };
        for (stretch, _) in &mut fading {
            *stretch = edge(stretch.start)..edge(stretch.end);
        }
        fading.retain(|(stretch, _)| !stretch.is_empty());
        fading
    }

    /// How much of block `id` of the answer coming in shows, the `nth` of it: its box, its
    /// marker or its rule fades in once, when its first words do.
    pub(crate) fn block(&mut self, id: usize, nth: usize) -> f32 {
        let drawn = |(_, drawn): &(Ink, u64)| drawn + 1 >= self.frame;
        self.new_block = nth >= self.blocks || self.inks.get(&("block", id)).is_some_and(drawn);
        self.fading(("block", id), " ")
            .first()
            .map_or(1.0, |(_, shows)| *shows)
    }

    /// How much of the buttons on `id` shows: `over` while the pointer is on it, once it has
    /// rested there `rest` milliseconds, `keyed` while the keyboard is on them.
    pub(crate) fn buttons(&mut self, id: TextId, over: bool, keyed: bool, rest: u64) -> f32 {
        if !over && !keyed && !self.buttons.contains_key(&id) {
            return 0.0;
        }
        let (now, still) = (self.now(), self.still());
        let shown = self.buttons.entry(id).or_default();
        let (shows, moving) = shown.at(over, keyed, rest, now, still);
        self.more |= moving;
        if shows == 0.0 && !moving {
            self.buttons.remove(&id);
        }
        shows
    }

    /// The clock for something that loops, drawn this frame; `None` with motion reduced, when it
    /// stands still.
    pub(crate) fn looping(&mut self) -> Option<u64> {
        let now = self.loop_clock();
        self.loops |= now.is_some();
        now
    }

    /// That clock alone, for a place that asks for its next beat itself.
    pub(crate) fn loop_clock(&self) -> Option<u64> {
        (!crate::theme::still()).then(|| self.now())
    }

    /// Whether something drawn since the last call loops: draw it again a beat later.
    pub(crate) fn take_loops(&mut self) -> bool {
        std::mem::take(&mut self.loops)
    }

    /// The conversation was drawn: whether something in it has further to go, so another frame
    /// is due.
    pub(crate) fn take_more(&mut self) -> bool {
        self.arriving = false;
        self.frame += 1;
        std::mem::take(&mut self.more)
    }

    /// Notes that the answer coming in had `blocks` blocks on the frame just drawn.
    pub(crate) fn came(&mut self, blocks: usize) {
        self.blocks = blocks;
    }

    /// Forgets the pieces of turn `turn` and the ones after it: another turn is there now.
    pub(crate) fn forget_from(&mut self, turn: usize) {
        self.keep(|of| of < turn);
        self.inks.clear();
        self.blocks = 0;
    }

    /// Forgets the pieces of the turns `kept` says no to. One that rests is drawn as it was when
    /// it comes back into view.
    pub(crate) fn keep(&mut self, kept: impl Fn(usize) -> bool) {
        let kept = |piece: &Piece| piece.turn().is_none_or(&kept);
        self.folds.retain(|piece, _| kept(piece));
        self.lines.retain(|piece, _| kept(piece));
    }
}

/// A message just sent, `at` along its entrance (0 to 1): it rises 6 px into place and fades in
/// cleanly as one solid bubble, without detaching its background from its words.
pub(crate) fn pop(at: f32, words: Div, fill: impl Fn() -> Div) -> Div {
    let at = at.clamp(0.0, 1.0);
    if at >= 1.0 {
        return div()
            .relative()
            .child(fill().absolute().inset_0())
            .child(words.relative());
    }
    div()
        .relative()
        .top(px(6.0 * (1.0 - at)))
        .opacity(at)
        .child(fill().absolute().inset_0())
        .child(words.relative())
}

/// `body` as much as `shown` says: its height grows or shrinks and it fades with it. `gap` is the
/// space its parent leaves before it, which grows with it too, so nothing jumps by the gap.
pub(crate) fn unfold(shown: Shown, gap: Pixels, body: impl IntoElement) -> Div {
    let Shown { amount, height } = shown;
    let measured = height.clone();
    let holder = div()
        .flex()
        .flex_col()
        .flex_none()
        .min_w_0()
        .on_children_prepainted(move |children, _, _| {
            if let Some(child) = children.first() {
                measured.set(child.size.height);
            }
        })
        .child(div().flex().flex_col().flex_none().min_w_0().child(body));
    if amount >= 1.0 {
        return holder;
    }
    holder
        .overflow_hidden()
        .h((height.get() * amount).max(px(0.0)))
        .mt(-gap * (1.0 - amount))
        .opacity(amount)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROW: Piece = Piece::Step(0, 0);

    fn amount(m: &mut Moving, open: bool, first: First, now: u64) -> Option<f32> {
        m.fold_at(ROW, open, first, now, false).map(|s| s.amount)
    }

    #[test]
    fn a_row_that_just_arrived_grows_and_one_that_was_there_does_not() {
        let mut m = Moving::default();
        assert_eq!(amount(&mut m, true, First::Grow, 1000), Some(0.0));
        assert!(m.take_more());
        let half = amount(&mut m, true, First::Grow, 1050);
        assert!(half.is_some_and(|a| a > 0.0 && a < 1.0));
        m.take_more();
        assert_eq!(amount(&mut m, true, First::Grow, 1200), Some(1.0));
        assert!(!m.take_more(), "at rest it asks for no more frames");

        let mut m = Moving::default();
        assert_eq!(amount(&mut m, true, First::AtOnce, 1000), Some(1.0));
        assert!(!m.take_more());
    }

    #[test]
    fn a_closed_piece_never_opened_is_not_kept() {
        let mut m = Moving::default();
        assert_eq!(amount(&mut m, false, First::Grow, 1000), None);
        assert!(m.folds.is_empty());
    }

    #[test]
    fn a_closing_piece_shows_until_it_is_shut() {
        let mut m = Moving::default();
        amount(&mut m, true, First::AtOnce, 1000);
        assert_eq!(amount(&mut m, false, First::AtOnce, 2000), Some(1.0));
        assert!(amount(&mut m, false, First::AtOnce, 2050).is_some_and(|a| a < 1.0));
        assert_eq!(amount(&mut m, false, First::AtOnce, 2200), None);
    }

    #[test]
    fn a_piece_noted_as_closed_grows_when_it_opens() {
        let mut m = Moving::default();
        m.starts_closed(ROW);
        assert_eq!(amount(&mut m, true, First::AtOnce, 1000), Some(0.0));
    }

    #[test]
    fn with_motion_reduced_a_piece_opens_and_closes_at_once() {
        let mut m = Moving::default();
        let open = m.fold_at(ROW, true, First::Grow, 1000, true);
        assert_eq!(open.map(|s| s.amount), Some(1.0));
        assert!(!m.take_more());
        assert!(m.fold_at(ROW, false, First::Grow, 1001, true).is_none());
        assert!(!m.take_more());
    }

    #[test]
    fn another_turn_in_the_same_place_starts_afresh() {
        let mut m = Moving::default();
        m.fold_at(Piece::Step(0, 0), true, First::AtOnce, 0, false);
        m.fold_at(Piece::Step(1, 0), true, First::AtOnce, 0, false);
        m.forget_from(1);
        assert!(m.folds.contains_key(&Piece::Step(0, 0)));
        assert_eq!(m.folds.len(), 1);
    }
}
