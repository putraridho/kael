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

/// Whether the person follows the end of the conversation, and where the view was last left.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Follow {
    stuck: bool,
    put: Option<f32>,
}

impl Default for Follow {
    fn default() -> Self {
        Self {
            stuck: true,
            put: None,
        }
    }
}

/// How close to the end (in pixels) still counts as being at it.
const AT_END: f32 = 2.0;

impl Follow {
    /// One frame: `offset` is the view's scroll offset (0 at the top, negative further down),
    /// `most` how far it can scroll, both from the last layout. `ease` eases down over a few
    /// frames instead of jumping (off with motion reduced).
    pub(crate) fn step(&mut self, offset: f32, most: f32, ease: bool) -> Move {
        let end = -most.max(0.0);
        if offset <= end + AT_END {
            self.stuck = true;
        } else if self.put.is_some_and(|put| offset > put + 1.0) {
            // The view moved up since it was last left there: the person scrolled up.
            self.stuck = false;
        }
        self.put = Some(offset);
        if !self.stuck {
            return Move::Stay;
        }
        let gap = end - offset;
        if gap.abs() <= 1.0 {
            return Move::Recheck;
        }
        let y = if !ease || gap.abs() < 2.0 {
            end
        } else {
            offset + gap * 0.3
        };
        self.put = Some(y);
        Move::To(y)
    }

    /// Whether the person follows the end.
    #[cfg(test)]
    fn following(&self) -> bool {
        self.stuck
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_from_the_start() {
        let mut f = Follow::default();
        assert_eq!(f.step(0.0, 0.0, true), Move::Recheck);
        assert!(f.following());
    }

    #[test]
    fn a_docked_card_that_grows_the_end_is_followed() {
        let mut f = Follow::default();
        assert_eq!(f.step(-500.0, 500.0, false), Move::Recheck);
        // The card docked: the end is 230 further down, the view hasn't moved.
        assert_eq!(f.step(-500.0, 730.0, false), Move::To(-730.0));
        assert_eq!(f.step(-730.0, 730.0, false), Move::Recheck);
    }

    #[test]
    fn eases_down_over_frames() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, true);
        let Move::To(y) = f.step(-500.0, 600.0, true) else {
            panic!("should move");
        };
        assert!(y < -500.0 && y > -600.0);
        // Next frame the view is where it was put: still following.
        assert!(matches!(f.step(y, 600.0, true), Move::To(_)));
    }

    #[test]
    fn scrolling_up_stops_following_and_back_down_resumes() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, true);
        assert_eq!(f.step(-300.0, 500.0, true), Move::Stay);
        assert!(!f.following());
        // New content while scrolled up: leave the view alone.
        assert_eq!(f.step(-300.0, 900.0, true), Move::Stay);
        // Back at the end: follow again.
        assert_eq!(f.step(-900.0, 900.0, true), Move::Recheck);
        assert!(f.following());
    }

    #[test]
    fn content_shrinking_keeps_following() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, true);
        // A fold above closed: the offset was clamped up to the new, nearer end.
        assert_eq!(f.step(-300.0, 300.0, true), Move::Recheck);
        assert!(f.following());
    }

    #[test]
    fn scrolling_down_part_way_does_not_unstick() {
        let mut f = Follow::default();
        f.step(-500.0, 500.0, true);
        f.step(-200.0, 500.0, true);
        assert!(!f.following());
        assert_eq!(f.step(-400.0, 500.0, true), Move::Stay);
        assert!(!f.following());
    }
}
