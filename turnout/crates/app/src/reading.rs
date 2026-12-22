//! Where the person was reading in each session, so coming back to one shows the same place, with
//! a "New" line above what came in since. Kept while the window is open, for saved sessions only.

use std::collections::HashMap;

/// A place in a conversation: turn `turn`, scrolled so that its top is `above` pixels over the
/// view's top edge (negative when it is below it).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Spot {
    pub turn: usize,
    pub above: f32,
}

/// How a session was left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Left {
    /// `None` at the conversation's end.
    pub spot: Option<Spot>,
    pub at_ms: u64,
}

/// How a session opens.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Opens {
    /// The place to show; `None` is the end.
    pub spot: Option<Spot>,
    /// The first turn that came in since the person left.
    pub new_from: Option<usize>,
}

impl Left {
    /// How the session opens again, given when each of its turns was sent (0 when unknown). One
    /// left at its end opens at the first new turn, and at the end with none.
    pub(crate) fn opens(&self, asked_ms: impl IntoIterator<Item = u64>) -> Opens {
        let new_from = asked_ms.into_iter().position(|at| at > self.at_ms);
        let first_new = new_from.map(|turn| Spot { turn, above: -NEW_ROOM });
        Opens {
            spot: self.spot.or(first_new),
            new_from,
        }
    }
}

/// How the sessions this window doesn't hold any more were left, by key.
#[derive(Debug, Default)]
pub(crate) struct Reading {
    left: HashMap<String, Left>,
}

impl Reading {
    pub(crate) fn keep(&mut self, key: String, left: Left) {
        self.left.insert(key, left);
    }

    pub(crate) fn take(&mut self, key: &str) -> Option<Left> {
        self.left.remove(key)
    }
}

/// The pixels kept over a first new turn that the view opens on.
const NEW_ROOM: f32 = 16.0;

#[cfg(test)]
mod tests {
    use super::*;

    const UP: Spot = Spot {
        turn: 1,
        above: 40.0,
    };

    fn left(spot: Option<Spot>) -> Left {
        Left { spot, at_ms: 100 }
    }

    #[test]
    fn one_left_part_way_up_opens_there() {
        let opens = left(Some(UP)).opens([10, 20, 30]);
        assert_eq!((opens.spot, opens.new_from), (Some(UP), None));
        let opens = left(Some(UP)).opens([10, 20, 30, 150, 160]);
        assert_eq!((opens.spot, opens.new_from), (Some(UP), Some(3)));
    }

    #[test]
    fn one_left_at_its_end_opens_on_what_is_new() {
        assert_eq!(left(None).opens([10, 20]), Opens::default(), "nothing new");
        let opens = left(None).opens([10, 20, 150]);
        assert_eq!(opens.new_from, Some(2));
        assert_eq!(opens.spot.map(|s| s.turn), Some(2));
    }

    #[test]
    fn a_turn_with_no_known_time_is_not_new() {
        assert_eq!(left(None).opens([0, 0]).new_from, None);
    }

    #[test]
    fn a_session_let_go_is_known_by_its_key_once() {
        let mut r = Reading::default();
        r.keep("a".into(), left(Some(UP)));
        assert_eq!(r.take("b"), None);
        assert_eq!(r.take("a"), Some(left(Some(UP))));
        assert_eq!(r.take("a"), None);
    }
}
