//! Drawing only the turns near the screen. A long conversation used to build and lay out every
//! turn on every frame, so each new turn made streaming the next one slower. A finished turn that
//! was well out of view on the last frame is now drawn as an empty box of the height it had, which
//! keeps the scroll position and the scroll bar exactly where they were; it is drawn in full again
//! as soon as it comes near the screen.

use gpui::{px, Bounds, Pixels};

use crate::theme::Type;

/// What tells one turn's drawing from another's: when it was asked and how much it holds. A turn
/// whose numbers change (a new session, more steps or text) is drawn in full before it may be
/// stood in for again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnId {
    pub asked_ms: u64,
    pub prompt: usize,
    pub answer: usize,
    pub steps: usize,
    /// Only a finished turn may be stood in for: one still running changes every frame.
    pub finished: bool,
}

/// Where the turns were on the last frame.
#[derive(Debug, Default)]
pub struct Seen {
    /// Each turn and its box, in window coordinates with the scroll applied.
    turns: Vec<(TurnId, Bounds<Pixels>)>,
    /// The scroll offset those boxes were laid out at.
    offset: Pixels,
    /// The scrolling area's box.
    viewport: Bounds<Pixels>,
    /// The text sizes they were laid out with.
    t: Option<Type>,
    /// Draw every turn in full on the next frame: something that changes heights (a file read in,
    /// a picture loaded, the width) happened since.
    full_next: bool,
}

impl Seen {
    /// Draws every turn in full on the next frame, to measure them again.
    pub fn redraw_all(&mut self) {
        self.full_next = true;
    }

    /// The turn at the top of the view as last laid out, with how far its top is over the view's
    /// top edge.
    pub fn at_top(&self) -> Option<(usize, Pixels)> {
        let top = self.viewport.top();
        let i = self.turns.iter().position(|(_, b)| b.bottom() > top)?;
        Some((i, top - self.turns[i].1.top()))
    }

    /// The scroll offset that puts turn `turn`'s top `above` over the view's top edge, once it
    /// has been laid out.
    pub fn offset_for(&self, turn: usize, above: Pixels) -> Option<Pixels> {
        let (_, b) = self.turns.get(turn)?;
        Some(self.viewport.top() - above - (b.top() - self.offset))
    }

    /// The scroll offset that puts the last laid-out turn's bottom at the view's bottom edge.
    pub fn end_offset(&self) -> Option<Pixels> {
        let (_, b) = self.turns.last()?;
        Some((self.viewport.bottom() - (b.bottom() - self.offset)).min(px(0.0)))
    }

    /// For each turn, the height of the empty box that stands in for it this frame, or `None`
    /// to draw it in full. The last turn, and any not finished, are always drawn.
    pub fn plan(&self, ids: &[TurnId], offset: Pixels, t: Type) -> Vec<Option<Pixels>> {
        let mut out = vec![None; ids.len()];
        if self.full_next || self.t != Some(t) {
            return out;
        }
        let shift = offset - self.offset;
        // A screen's height of turns above and below stays drawn, so a scroll never shows a gap.
        let margin = self.viewport.size.height.max(px(400.0));
        let (top, bottom) = (
            self.viewport.top() - margin,
            self.viewport.bottom() + margin,
        );
        let last = ids.len().saturating_sub(1);
        for (i, (id, slot)) in ids.iter().zip(out.iter_mut()).enumerate() {
            if i == last || !id.finished {
                continue;
            }
            let Some((seen_id, b)) = self.turns.get(i) else {
                continue;
            };
            if seen_id == id && (b.bottom() + shift < top || b.top() + shift > bottom) {
                *slot = Some(b.size.height);
            }
        }
        out
    }

    /// Notes where the turns were laid out this frame. `drew_all` says whether every turn was
    /// drawn in full. Returns whether the scrolling area's width changed, in which case the
    /// turns stood in for may have other heights now: the next frame draws them all.
    pub fn record(
        &mut self,
        ids: Vec<TurnId>,
        bounds: &[Bounds<Pixels>],
        offset: Pixels,
        viewport: Bounds<Pixels>,
        t: Type,
        drew_all: bool,
    ) -> bool {
        let resized = self.t.is_some() && self.viewport.size.width != viewport.size.width;
        self.turns = ids.into_iter().zip(bounds.iter().copied()).collect();
        self.offset = offset;
        self.viewport = viewport;
        self.t = Some(t);
        if drew_all {
            self.full_next = false;
        }
        if resized {
            self.full_next = true;
        }
        resized
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, size};

    fn id(n: u64, finished: bool) -> TurnId {
        TurnId {
            asked_ms: n,
            prompt: 5,
            answer: 100,
            steps: 2,
            finished,
        }
    }

    /// Ten turns 500 px tall, one under the other, in a 600 px window scrolled to `offset`.
    fn seen(offset: f32) -> (Seen, Vec<TurnId>) {
        let ids: Vec<_> = (0..10).map(|n| id(n, true)).collect();
        let bounds: Vec<_> = (0..10)
            .map(|n| {
                Bounds::new(
                    point(px(0.0), px(n as f32 * 500.0 + offset)),
                    size(px(600.0), px(500.0)),
                )
            })
            .collect();
        let viewport = Bounds::new(point(px(0.0), px(0.0)), size(px(600.0), px(600.0)));
        let mut s = Seen::default();
        s.record(ids.clone(), &bounds, px(offset), viewport, Type::default(), true);
        (s, ids)
    }

    #[test]
    fn a_place_noted_at_the_top_of_the_view_can_be_shown_again() {
        let (s, _) = seen(-1700.0);
        assert_eq!(s.at_top(), Some((3, px(200.0))));
        let (s, _) = seen(0.0);
        assert_eq!(s.offset_for(3, px(200.0)), Some(px(-1700.0)));
        assert_eq!(s.offset_for(10, px(0.0)), None);
        assert_eq!(s.end_offset(), Some(px(-4400.0)));
    }

    #[test]
    fn turns_far_from_the_screen_stand_in_with_their_height() {
        // Scrolled to the bottom: the screen shows 4400..5000 of the content.
        let (s, ids) = seen(-4400.0);
        let plan = s.plan(&ids, px(-4400.0), Type::default());
        // Turns 0..=6 end before 3800 (a screen above): stood in for. 7..=9 drawn.
        assert_eq!(plan[..7], [Some(px(500.0)); 7]);
        assert_eq!(plan[7..], [None; 3]);
    }

    #[test]
    fn a_scroll_since_the_last_frame_moves_the_window_of_drawn_turns() {
        let (s, ids) = seen(-4400.0);
        // Scrolled back to the top since.
        let plan = s.plan(&ids, px(0.0), Type::default());
        assert_eq!(plan[..3], [None; 3]);
        // The last turn is always drawn.
        assert_eq!(plan[9], None);
        assert_eq!(plan[4], Some(px(500.0)));
    }

    #[test]
    fn a_changed_or_running_turn_is_drawn_in_full() {
        let (s, mut ids) = seen(-4400.0);
        ids[0].answer += 1;
        ids[1].finished = false;
        let plan = s.plan(&ids, px(-4400.0), Type::default());
        assert_eq!(plan[0], None);
        assert_eq!(plan[1], None);
        assert_eq!(plan[2], Some(px(500.0)));
    }

    #[test]
    fn a_new_width_or_text_size_draws_everything_once() {
        let (mut s, ids) = seen(-4400.0);
        let bounds: Vec<_> = s.turns.iter().map(|(_, b)| *b).collect();
        let wider = Bounds::new(point(px(0.0), px(0.0)), size(px(900.0), px(600.0)));
        assert!(s.record(ids.clone(), &bounds, px(-4400.0), wider, Type::default(), false));
        assert!(s.plan(&ids, px(-4400.0), Type::default()).iter().all(Option::is_none));
        assert!(!s.record(ids.clone(), &bounds, px(-4400.0), wider, Type::default(), true));
        assert!(s.plan(&ids, px(-4400.0), Type::default())[0].is_some());
        let bigger = Type {
            size: crate::theme::TextSize::Large,
            ..Type::default()
        };
        assert!(s.plan(&ids, px(-4400.0), bigger).iter().all(Option::is_none));
    }

    #[test]
    fn asking_to_redraw_draws_everything_until_a_full_frame_is_laid_out() {
        let (mut s, ids) = seen(-4400.0);
        s.redraw_all();
        assert!(s.plan(&ids, px(-4400.0), Type::default()).iter().all(Option::is_none));
        let bounds: Vec<_> = s.turns.iter().map(|(_, b)| *b).collect();
        let viewport = s.viewport;
        s.record(ids.clone(), &bounds, px(-4400.0), viewport, Type::default(), true);
        assert!(s.plan(&ids, px(-4400.0), Type::default())[0].is_some());
    }
}
