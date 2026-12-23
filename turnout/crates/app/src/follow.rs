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
    To(f64),
    /// The view shows the end as last laid out; look again once this frame is laid out, since
    /// it may push the end further down.
    Recheck,
}

/// Whether the person follows the end of the conversation, where the view was last left, and
/// where a move down that is under way stops.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Follow {
    stuck: bool,
    put: Option<f64>,
    goal: Option<f64>,
    /// The person just sent something: the view goes to the end in one move, whatever `hold`
    /// says, and is there before it holds again.
    landing: Landing,
    /// How far the view could scroll when the person opened something in it.
    opened: Option<f64>,
}

impl Default for Follow {
    fn default() -> Self {
        Self {
            stuck: true,
            put: None,
            goal: None,
            landing: Landing::No,
            opened: None,
        }
    }
}

/// Where the move that a message just sent starts is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Landing {
    /// None under way.
    No,
    /// Sent, but not laid out yet: looks at this many more frames for the end to move.
    Waiting(u8),
    /// On its way to the end.
    Moving,
}

/// How close to the end (in pixels) still counts as being at it.
const AT_END: f64 = 2.0;

/// The share of the way left that a move down covers in a 60th of a second.
const FOLLOW_SHARE: f64 = 0.4;

/// The same for the move that brings a message just sent to the bottom.
const LAND_SHARE: f64 = 0.45;

/// The share of the way left covered in `frames` 60ths of a second, so a move takes as long on a
/// fast screen as on a slow one.
fn covered(share: f64, frames: f64) -> f64 {
    1.0 - (1.0 - share).powf(frames)
}

/// The room to keep under the conversation's text: `hold` while an answer comes in. After that,
/// what is left of it (`now`) stays, so the end of an answer moves nothing, and goes as the end
/// of the conversation gets `below` the view: under more text, or as the person scrolls up. In a
/// `view` that got much lower since, as in a smaller window, it takes half at the most, or it
/// would be all there is to see.
pub(crate) fn room(now: f64, hold: f64, below: f64, view: f64) -> f64 {
    if hold > 0.0 {
        hold
    } else {
        (now - below.max(0.0)).clamp(0.0, view.max(0.0) / 2.0)
    }
}

impl Follow {
    /// One frame: `offset` is the view's scroll offset (0 at the top, negative further down),
    /// `most` how far it can scroll, both from the last layout. `ease` is the time since the last
    /// frame, in 60ths of a second, to ease down by; `None` jumps (motion reduced).
    ///
    /// `hold` is how far (in pixels) the end may run below the view before it moves. While an
    /// answer streams the view holds still until a few lines are out of sight, then goes down to
    /// where the end was when the move started, in one move, instead of nudging the whole text
    /// up for every new line many times a second, which reads as flicker. Text that comes in
    /// during the move waits for the next one. 0 follows the end at once and all the way (a
    /// card docked, the turn ended).
    pub(crate) fn step(&mut self, offset: f64, most: f64, ease: Option<f64>, hold: f64) -> Move {
        let hold = if self.landing == Landing::No { hold } else { 0.0 };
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
            self.landing = Landing::No;
        }
        self.put = Some(offset);
        if !self.stuck {
            return Move::Stay;
        }
        let gap = end - offset;
        if gap.abs() <= 1.0 {
            self.goal = None;
            self.landing = match self.landing {
                Landing::Waiting(frames) if frames > 1 => Landing::Waiting(frames - 1),
                _ => Landing::No,
            };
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
        let share = if self.landing == Landing::No {
            FOLLOW_SHARE
        } else {
            self.landing = Landing::Moving;
            LAND_SHARE
        };
        let y = match ease {
            Some(frames) if left.abs() >= 2.0 => offset + left * covered(share, frames),
            _ => target,
        };
        self.put = Some(y);
        Move::To(y)
    }

    /// The view was put somewhere above the end: stay there, unless that is the end after all.
    pub(crate) fn stay(&mut self) {
        *self = Self {
            stuck: false,
            ..Self::default()
        };
    }

    /// The person sent a message: go to the end from wherever the view is, and follow it.
    pub(crate) fn land(&mut self) {
        self.stuck = true;
        self.put = None;
        self.goal = None;
        self.opened = None;
        self.landing = Landing::Waiting(3);
    }

    /// Notes that the person opened something in the conversation, which could scroll `most`
    /// then: once it grows, the view stays on what they opened instead of going to the new end.
    pub(crate) fn opened(&mut self, most: f64) {
        self.opened = Some(most);
    }

    /// The offsets counted from the top of the conversation changed by `by` with nothing on
    /// screen moving: text over the view turned out taller or shorter than was thought.
    pub(crate) fn corrected(&mut self, by: f64) {
        let moved = |at: &mut f64| *at += by;
        self.put.as_mut().map(moved);
        self.goal.as_mut().map(moved);
        if let Some(most) = &mut self.opened {
            *most -= by;
        }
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
        assert_eq!(f.step(0.0, 0.0, Some(1.0), 0.0), Move::Recheck);
        assert!(f.following());
    }

    #[test]
    fn a_docked_card_that_grows_the_end_is_followed() {
        let mut f = Follow::default();
        assert_eq!(f.step(-500.0, 500.0, None, 0.0), Move::Recheck);
        // The card docked: the end is 230 further down, the view hasn't moved.
        assert_eq!(f.step(-500.0, 730.0, None, 0.0), Move::To(-730.0));
        assert_eq!(f.step(-730.0, 730.0, None, 0.0), Move::Recheck);
    }

    #[test]
    fn eases_down_over_frames() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, Some(1.0), 0.0);
        let Move::To(y) = f.step(-500.0, 600.0, Some(1.0), 0.0) else {
            panic!("should move");
        };
        assert!(y < -500.0 && y > -600.0);
        // Next frame the view is where it was put: still following.
        assert!(matches!(f.step(y, 600.0, Some(1.0), 0.0), Move::To(_)));
    }

    #[test]
    fn a_view_put_further_up_stays_there() {
        let mut f = Follow::default();
        f.stay();
        assert_eq!(f.step(-200.0, 900.0, Some(1.0), 0.0), Move::Stay);
        assert_eq!(f.step(-200.0, 1200.0, Some(1.0), 0.0), Move::Stay);
        assert!(!f.following());
        // The whole of it fits below that place: it is the end.
        f.stay();
        assert_eq!(f.step(-900.0, 900.0, Some(1.0), 0.0), Move::Recheck);
        assert!(f.following());
    }

    #[test]
    fn room_left_after_an_answer_goes_out_of_sight() {
        assert_eq!(room(0.0, 190.0, 0.0, 630.0), 190.0, "an answer starts");
        assert_eq!(room(190.0, 0.0, 0.0, 600.0), 190.0, "it ended: nothing moves");
        assert_eq!(room(190.0, 0.0, 28.0, 600.0), 162.0, "a line came under it");
        assert_eq!(room(162.0, 0.0, 400.0, 600.0), 0.0, "scrolled up past it");
        assert_eq!(room(0.0, 0.0, 0.0, 600.0), 0.0, "and back down: it stays gone");
        assert_eq!(room(190.0, 0.0, 0.0, 400.0), 190.0, "a card docks");
        assert_eq!(room(190.0, 0.0, 0.0, 180.0), 90.0, "the window is much smaller now");
    }

    #[test]
    fn text_fills_the_room_and_then_the_view_moves_once() {
        // A 600 px view whose text ends 190 px above its lower edge.
        let (mut f, hold) = (Follow::default(), 190.0);
        let (mut text, mut offset, mut moves) = (1000.0, 0.0, 0);
        for _ in 0..2000 {
            text += 1.0;
            let most: f64 = text + hold - 600.0;
            offset = f64::max(offset, -most);
            if let Move::To(y) = f.step(offset, most, Some(1.0), hold) {
                moves += 1;
                offset = y;
            }
        }
        assert!(moves < 200, "{moves} frames of 2000 moved");
        assert!(text + offset <= 600.0 + 30.0, "the newest text is in view");
    }

    #[test]
    fn a_height_over_the_view_that_was_wrong_is_no_scroll_by_the_person() {
        let mut f = Follow::default();
        f.step(-5000.0, 5000.0, Some(1.0), 200.0);
        let Move::To(y) = f.step(-5000.0, 5400.0, Some(1.0), 200.0) else {
            panic!("should move");
        };
        // What is over the view is 800 less than was thought.
        f.corrected(800.0);
        let Move::To(next) = f.step(y + 800.0, 4600.0, Some(1.0), 200.0) else {
            panic!("the move goes on");
        };
        assert!(f.following() && next < y + 800.0 && next > -4600.0);
        f.stay();
        f.corrected(800.0);
        assert!(!f.following());
    }

    #[test]
    fn scrolling_up_stops_following_and_back_down_resumes() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, Some(1.0), 0.0);
        assert_eq!(f.step(-300.0, 500.0, Some(1.0), 0.0), Move::Stay);
        assert!(!f.following());
        // New content while scrolled up: leave the view alone.
        assert_eq!(f.step(-300.0, 900.0, Some(1.0), 0.0), Move::Stay);
        // Back at the end: follow again.
        assert_eq!(f.step(-900.0, 900.0, Some(1.0), 0.0), Move::Recheck);
        assert!(f.following());
    }

    #[test]
    fn content_shrinking_keeps_following() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, Some(1.0), 0.0);
        // A fold above closed: the offset was clamped up to the new, nearer end.
        assert_eq!(f.step(-300.0, 300.0, Some(1.0), 0.0), Move::Recheck);
        assert!(f.following());
    }

    #[test]
    fn a_streaming_answer_moves_the_view_in_one_go_not_line_by_line() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, None, 200.0);
        // New lines below the view, but fewer than `hold`: the text stays still.
        assert_eq!(f.step(-500.0, 520.0, None, 200.0), Move::Stay);
        assert_eq!(f.step(-500.0, 690.0, None, 200.0), Move::Stay);
        assert!(f.following());
        // Past `hold`: one move down to the end.
        assert_eq!(f.step(-500.0, 720.0, None, 200.0), Move::To(-720.0));
        assert_eq!(f.step(-720.0, 720.0, None, 200.0), Move::Recheck);
        // Once there, it holds again.
        assert_eq!(f.step(-720.0, 760.0, None, 200.0), Move::Stay);
    }

    #[test]
    fn a_move_under_way_goes_all_the_way_to_the_end() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, Some(1.0), 200.0);
        let Move::To(y) = f.step(-500.0, 800.0, Some(1.0), 200.0) else {
            panic!("should move");
        };
        // Partway down the gap is under `hold`, but the move goes on.
        assert!(matches!(f.step(y, 800.0, Some(1.0), 200.0), Move::To(_)));
    }

    #[test]
    fn text_that_comes_in_during_a_move_waits_for_the_next_one() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, None, 200.0);
        assert_eq!(f.step(-500.0, 750.0, None, 200.0), Move::To(-750.0));
        // Two more lines came in while it moved: the view stops where the move was going.
        assert_eq!(f.step(-750.0, 790.0, None, 200.0), Move::Stay);
        assert_eq!(f.step(-750.0, 800.0, None, 200.0), Move::Stay);
        assert!(f.following());
    }

    #[test]
    fn a_fast_stream_moves_the_view_a_few_times_not_every_frame() {
        let mut f = Follow::default();
        let (mut offset, mut most, mut starts) = (-500.0_f64, 500.0_f64, 0);
        // Six lines of 29 px a second, for ten seconds at 60 frames a second, easing on.
        for _ in 0..600 {
            most += 6.0 * 29.0 / 60.0;
            let was = f.goal.is_some();
            if let Move::To(y) = f.step(offset, most, Some(1.0), 200.0) {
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
        f.step(-500.0, 500.0, None, 200.0);
        assert_eq!(f.step(-500.0, 600.0, None, 200.0), Move::Stay);
        assert_eq!(f.step(-500.0, 600.0, None, 0.0), Move::To(-600.0));
    }

    #[test]
    fn a_message_just_sent_brings_the_view_down_in_one_move_whatever_holds() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, Some(1.0), 0.0);
        f.step(-200.0, 500.0, Some(1.0), 0.0);
        assert!(!f.following(), "reading further up");
        f.land();
        let (mut offset, mut frames) = (-200.0, 0);
        while let Move::To(y) = f.step(offset, 800.0, Some(1.0), 200.0) {
            assert!(y < offset, "never back up");
            offset = y;
            frames += 1;
        }
        assert_eq!(offset, -800.0);
        assert!((8..=18).contains(&frames), "{frames} frames for 600 px");
        assert_eq!(f.step(-800.0, 900.0, Some(1.0), 200.0), Move::Stay, "it holds again");
    }

    #[test]
    fn a_message_sent_from_the_end_lands_once_it_is_laid_out() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, Some(1.0), 200.0);
        f.land();
        // The frame it is sent on still has the old layout.
        assert_eq!(f.step(-500.0, 500.0, Some(1.0), 200.0), Move::Recheck);
        assert!(matches!(f.step(-500.0, 650.0, Some(1.0), 200.0), Move::To(_)));
    }

    #[test]
    fn a_move_takes_as_long_at_120_frames_a_second() {
        let time = |frames: f64| {
            let mut f = Follow::default();
            f.land();
            let (mut offset, mut took) = (0.0, 0.0);
            while let Move::To(y) = f.step(offset, 600.0, Some(frames), 0.0) {
                offset = y;
                took += frames;
            }
            took
        };
        assert!((time(1.0) - time(0.5)).abs() <= 1.0);
    }

    #[test]
    fn opening_something_keeps_the_view_on_it() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, Some(1.0), 0.0);
        f.opened(500.0);
        assert_eq!(f.step(-500.0, 500.0, Some(1.0), 0.0), Move::Recheck);
        assert_eq!(f.step(-500.0, 560.0, Some(1.0), 0.0), Move::Stay);
        assert_eq!(f.step(-500.0, 700.0, Some(1.0), 0.0), Move::Stay);
        assert!(!f.following());
        f.step(-700.0, 700.0, Some(1.0), 0.0);
        assert!(f.following(), "back at the end, it follows again");
    }

    #[test]
    fn scrolling_down_part_way_does_not_unstick() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, Some(1.0), 0.0);
        f.step(-200.0, 500.0, Some(1.0), 0.0);
        assert!(!f.following());
        assert_eq!(f.step(-400.0, 500.0, Some(1.0), 0.0), Move::Stay);
        assert!(!f.following());
    }
}
