//! Keeping the newest part of the conversation in view while the person follows it.
//!
//! The conversation's end moves for many reasons besides new answer text: a question or
//! approval card docks under it, the workers panel opens, a quick turn ends in one update, a
//! note is added. Each of those changes the layout *after* the frame that caused it was asked
//! for, so the view can't just jump to the end it knew last frame. Instead it remembers whether
//! the person is following the end, and checks again once each frame is laid out.

/// What the conversation view does this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Move {
    /// Leave the view where the person put it.
    Stay,
    /// Put the view's offset here and ask for another frame.
    To(f32),
    /// The view shows the end as last laid out; look again once this frame is laid out, since
    /// it may push the end further down.
    Recheck,
}

/// Whether the person follows the end of the conversation, where the view was last left, and
/// where a move down that is under way stops.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Follow {
    stuck: bool,
    put: Option<f32>,
    goal: Option<f32>,
    /// How far the view could scroll when the person opened something in it.
    opened: Option<f32>,
}

impl Default for Follow {
    fn default() -> Self {
        Self {
            stuck: true,
            put: None,
            goal: None,
            opened: None,
        }
    }
}

/// How close to the end (in pixels) still counts as being at it.
const AT_END: f32 = 2.0;

impl Follow {
    /// One frame: `offset` is the view's scroll offset (0 at the top, negative further down),
    /// `most` how far it can scroll, both from the last layout. `ease` eases down over a few
    /// frames instead of jumping (off with motion reduced).
    ///
    /// `hold` is how far (in pixels) the end may run below the view before it moves. While an
    /// answer streams the view holds still until a few lines are out of sight, then goes down to
    /// where the end was when the move started, in one move, instead of nudging the whole text
    /// up for every new line many times a second, which reads as flicker. Text that comes in
    /// during the move waits for the next one. 0 follows the end at once and all the way (a
    /// card docked, the turn ended).
    pub(crate) fn step(&mut self, offset: f32, most: f32, ease: bool, hold: f32) -> Move {
        let end = -most.max(0.0);
        if self.opened.is_some_and(|was| most > was + 1.0) {
            self.opened = None;
            self.stuck = false;
            self.goal = None;
        } else if offset <= end + AT_END {
            self.stuck = true;
        } else if self.put.is_some_and(|put| offset > put + 1.0) {
            // The view moved up since it was last left there: the person scrolled up.
            self.stuck = false;
            self.goal = None;
        }
        self.put = Some(offset);
        if !self.stuck {
            return Move::Stay;
        }
        let gap = end - offset;
        if gap.abs() <= 1.0 {
            self.goal = None;
            return Move::Recheck;
        }
        let target = match self.goal {
            Some(goal) if hold > 0.0 => goal,
            _ if gap < 0.0 && -gap <= hold => return Move::Stay,
            _ => {
                self.goal = (hold > 0.0).then_some(end);
                end
            }
        };
        let left = target - offset;
        if left.abs() <= 1.0 {
            // This move is done; the next starts once `hold` more has come in.
            self.goal = None;
            return Move::Stay;
        }
        let y = if !ease || left.abs() < 2.0 {
            target
        } else {
            offset + left * 0.4
        };
        self.put = Some(y);
        Move::To(y)
    }

    /// Notes that the person opened something in the conversation, which could scroll `most`
    /// then: once it grows, the view stays on what they opened instead of going to the new end.
    pub(crate) fn opened(&mut self, most: f32) {
        self.opened = Some(most);
    }

    /// Whether the person follows the end.
    pub(crate) fn following(&self) -> bool {
        self.stuck
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_from_the_start() {
        let mut f = Follow::default();
        assert_eq!(f.step(0.0, 0.0, true, 0.0), Move::Recheck);
        assert!(f.following());
    }

    #[test]
    fn a_docked_card_that_grows_the_end_is_followed() {
        let mut f = Follow::default();
        assert_eq!(f.step(-500.0, 500.0, false, 0.0), Move::Recheck);
        // The card docked: the end is 230 further down, the view hasn't moved.
        assert_eq!(f.step(-500.0, 730.0, false, 0.0), Move::To(-730.0));
        assert_eq!(f.step(-730.0, 730.0, false, 0.0), Move::Recheck);
    }

    #[test]
    fn eases_down_over_frames() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, true, 0.0);
        let Move::To(y) = f.step(-500.0, 600.0, true, 0.0) else {
            panic!("should move");
        };
        assert!(y < -500.0 && y > -600.0);
        // Next frame the view is where it was put: still following.
        assert!(matches!(f.step(y, 600.0, true, 0.0), Move::To(_)));
    }

    #[test]
    fn scrolling_up_stops_following_and_back_down_resumes() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, true, 0.0);
        assert_eq!(f.step(-300.0, 500.0, true, 0.0), Move::Stay);
        assert!(!f.following());
        // New content while scrolled up: leave the view alone.
        assert_eq!(f.step(-300.0, 900.0, true, 0.0), Move::Stay);
        // Back at the end: follow again.
        assert_eq!(f.step(-900.0, 900.0, true, 0.0), Move::Recheck);
        assert!(f.following());
    }

    #[test]
    fn content_shrinking_keeps_following() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, true, 0.0);
        // A fold above closed: the offset was clamped up to the new, nearer end.
        assert_eq!(f.step(-300.0, 300.0, true, 0.0), Move::Recheck);
        assert!(f.following());
    }

    #[test]
    fn a_streaming_answer_moves_the_view_in_one_go_not_line_by_line() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, false, 200.0);
        // New lines below the view, but fewer than `hold`: the text stays still.
        assert_eq!(f.step(-500.0, 520.0, false, 200.0), Move::Stay);
        assert_eq!(f.step(-500.0, 690.0, false, 200.0), Move::Stay);
        assert!(f.following());
        // Past `hold`: one move down to the end.
        assert_eq!(f.step(-500.0, 720.0, false, 200.0), Move::To(-720.0));
        assert_eq!(f.step(-720.0, 720.0, false, 200.0), Move::Recheck);
        // Once there, it holds again.
        assert_eq!(f.step(-720.0, 760.0, false, 200.0), Move::Stay);
    }

    #[test]
    fn a_move_under_way_goes_all_the_way_to_the_end() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, true, 200.0);
        let Move::To(y) = f.step(-500.0, 800.0, true, 200.0) else {
            panic!("should move");
        };
        // Partway down the gap is under `hold`, but the move goes on.
        assert!(matches!(f.step(y, 800.0, true, 200.0), Move::To(_)));
    }

    #[test]
    fn text_that_comes_in_during_a_move_waits_for_the_next_one() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, false, 200.0);
        assert_eq!(f.step(-500.0, 750.0, false, 200.0), Move::To(-750.0));
        // Two more lines came in while it moved: the view stops where the move was going.
        assert_eq!(f.step(-750.0, 790.0, false, 200.0), Move::Stay);
        assert_eq!(f.step(-750.0, 800.0, false, 200.0), Move::Stay);
        assert!(f.following());
    }

    #[test]
    fn a_fast_stream_moves_the_view_a_few_times_not_every_frame() {
        let mut f = Follow::default();
        let (mut offset, mut most, mut starts) = (-500.0_f32, 500.0_f32, 0);
        // Six lines of 29 px a second, for ten seconds at 60 frames a second, easing on.
        for _ in 0..600 {
            most += 6.0 * 29.0 / 60.0;
            let was = f.goal.is_some();
            if let Move::To(y) = f.step(offset, most, true, 200.0) {
                offset = y;
            }
            if !was && f.goal.is_some() {
                starts += 1;
            }
        }
        // 1740 px in ten seconds, a move for each 200 px or so: never one a frame or a line.
        assert!((5..=10).contains(&starts), "{starts} moves in ten seconds");
    }

    #[test]
    fn the_end_of_a_turn_follows_what_was_held_back() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, false, 200.0);
        assert_eq!(f.step(-500.0, 600.0, false, 200.0), Move::Stay);
        assert_eq!(f.step(-500.0, 600.0, false, 0.0), Move::To(-600.0));
    }

    #[test]
    fn opening_something_keeps_the_view_on_it() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, true, 0.0);
        f.opened(500.0);
        assert_eq!(f.step(-500.0, 500.0, true, 0.0), Move::Recheck);
        assert_eq!(f.step(-500.0, 560.0, true, 0.0), Move::Stay);
        assert_eq!(f.step(-500.0, 700.0, true, 0.0), Move::Stay);
        assert!(!f.following());
        f.step(-700.0, 700.0, true, 0.0);
        assert!(f.following(), "back at the end, it follows again");
    }

    #[test]
    fn scrolling_down_part_way_does_not_unstick() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, true, 0.0);
        f.step(-200.0, 500.0, true, 0.0);
        assert!(!f.following());
        assert_eq!(f.step(-400.0, 500.0, true, 0.0), Move::Stay);
        assert!(!f.following());
    }
}
