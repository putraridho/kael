//! Where the person was reading in each session, so coming back to one shows the same place, with
//! a "New" line above what came in since. Kept while the window is open, for saved sessions only.

use std::collections::HashMap;

use crate::transcript::Key;

/// A place in a conversation: a part of a turn, scrolled so that its top is `above` pixels over
/// the view's top edge (negative when it is below it).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Spot {
    pub key: Key,
    /// When the turn was asked, 0 when unknown: its number is another one once the session is
    /// read again.
    pub asked_ms: u64,
    pub above: f64,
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
    /// How the session opens again, given the number of each of its turns and when it was sent
    /// (0 when unknown). One left at its end opens at the first new turn, and at the end with
    /// none.
    pub(crate) fn opens(&self, turns: impl Iterator<Item = (usize, u64)> + Clone) -> Opens {
        let new_from = turns.clone().find(|(_, at)| *at > self.at_ms).map(|t| t.0);
        let first_new = new_from.map(|turn| Spot {
            key: Key { turn, part: 0 },
            asked_ms: 0,
            above: 0.0,
        });
        let spot = self.spot.map(|spot| {
            let mut turns = turns;
            let again = |(_, at): &(usize, u64)| spot.asked_ms > 0 && *at == spot.asked_ms;
            let turn = turns.find(again).map_or(spot.key.turn, |t| t.0);
            Spot {
                key: Key { turn, ..spot.key },
                ..spot
            }
        });
        Opens {
            spot: spot.or(first_new),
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

    /// When the turn the person was reading in the session under `key` was asked: it has to be
    /// read back to there.
    pub(crate) fn back_to(&self, key: &str) -> Option<u64> {
        self.left.get(key)?.spot.map(|s| s.asked_ms)
    }

    pub(crate) fn take(&mut self, key: &str) -> Option<Left> {
        self.left.remove(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UP: Spot = Spot {
        key: Key { turn: 1, part: 2 },
        asked_ms: 20,
        above: 40.0,
    };

    fn left(spot: Option<Spot>) -> Left {
        Left { spot, at_ms: 100 }
    }

    fn opens(left: Left, asked: &[u64]) -> Opens {
        left.opens(asked.iter().copied().enumerate())
    }

    #[test]
    fn one_left_part_way_up_opens_there() {
        let there = opens(left(Some(UP)), &[10, 20, 30]);
        assert_eq!((there.spot, there.new_from), (Some(UP), None));
        let there = opens(left(Some(UP)), &[10, 20, 30, 150, 160]);
        assert_eq!((there.spot, there.new_from), (Some(UP), Some(3)));
    }

    #[test]
    fn the_place_is_found_by_when_its_turn_was_asked() {
        let turns = [(7, 10), (8, 20), (9, 30)];
        let there = left(Some(UP)).opens(turns.iter().copied());
        assert_eq!(there.spot.map(|s| s.key), Some(Key { turn: 8, part: 2 }));
        let untimed = Spot { asked_ms: 0, ..UP };
        let there = opens(left(Some(untimed)), &[0, 0, 0]);
        assert_eq!(there.spot.map(|s| s.key.turn), Some(1));
    }

    #[test]
    fn one_left_at_its_end_opens_on_what_is_new() {
        assert_eq!(opens(left(None), &[10, 20]), Opens::default(), "nothing new");
        let there = opens(left(None), &[10, 20, 150]);
        assert_eq!(there.new_from, Some(2));
        assert_eq!(there.spot.map(|s| s.key), Some(Key { turn: 2, part: 0 }));
    }

    #[test]
    fn a_turn_with_no_known_time_is_not_new() {
        assert_eq!(opens(left(None), &[0, 0]).new_from, None);
    }

    #[test]
    fn a_session_let_go_is_known_by_its_key_once() {
        let mut r = Reading::default();
        r.keep("a".into(), left(Some(UP)));
        assert_eq!((r.back_to("a"), r.back_to("b")), (Some(20), None));
        assert_eq!(r.take("b"), None);
        assert_eq!(r.take("a"), Some(left(Some(UP))));
        assert_eq!(r.take("a"), None);
    }
}
