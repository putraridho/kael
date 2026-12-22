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
struct Left {
    /// `None` at the conversation's end.
    spot: Option<Spot>,
    at_ms: u64,
}

/// How a session opens.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Opens {
    /// The place to show; `None` is the end.
    pub spot: Option<Spot>,
    /// The first turn that came in since the person left.
    pub new_from: Option<usize>,
}

/// The sessions left in this window.
#[derive(Debug, Default)]
pub(crate) struct Reading {
    left: HashMap<String, Left>,
}

impl Reading {
    /// The person leaves session `key` at `spot` (`None` at its end).
    pub(crate) fn leave(&mut self, key: &str, spot: Option<Spot>, now_ms: u64) {
        let at_ms = now_ms;
        self.left.insert(key.to_owned(), Left { spot, at_ms });
    }

    /// How session `key` opens, given when each of its turns was sent (0 when unknown). One left
    /// at its end opens at the first new turn, and at the end with none.
    pub(crate) fn opens(&self, key: &str, asked_ms: impl IntoIterator<Item = u64>) -> Opens {
        let Some(left) = self.left.get(key) else {
            return Opens::default();
        };
        let new_from = asked_ms.into_iter().position(|at| at > left.at_ms);
        let first_new = new_from.map(|turn| Spot { turn, above: -NEW_ROOM });
        Opens {
            spot: left.spot.or(first_new),
            new_from,
        }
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

    #[test]
    fn a_session_never_left_opens_at_its_end() {
        assert_eq!(Reading::default().opens("a", [10, 20]), Opens::default());
    }

    #[test]
    fn one_left_part_way_up_opens_there() {
        let mut r = Reading::default();
        r.leave("a", Some(UP), 100);
        let opens = r.opens("a", [10, 20, 30]);
        assert_eq!((opens.spot, opens.new_from), (Some(UP), None));
        let opens = r.opens("a", [10, 20, 30, 150, 160]);
        assert_eq!((opens.spot, opens.new_from), (Some(UP), Some(3)));
    }

    #[test]
    fn one_left_at_its_end_opens_on_what_is_new() {
        let mut r = Reading::default();
        r.leave("a", None, 100);
        assert_eq!(r.opens("a", [10, 20]), Opens::default(), "nothing new");
        let opens = r.opens("a", [10, 20, 150]);
        assert_eq!(opens.new_from, Some(2));
        assert_eq!(opens.spot.map(|s| s.turn), Some(2));
        assert_eq!(r.opens("b", [150]), Opens::default(), "another session");
    }

    #[test]
    fn a_turn_with_no_known_time_is_not_new() {
        let mut r = Reading::default();
        r.leave("a", None, 100);
        assert_eq!(r.opens("a", [0, 0]).new_from, None);
    }
}
