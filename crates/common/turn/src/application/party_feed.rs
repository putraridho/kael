//! The events of one party task: numbered once, kept, and sent to every terminal on the task
//! in the same order (NEXT.md, R3 and R4). Everything happens under one lock, so a terminal
//! that joins gets each event exactly once: either among the kept ones or live.

use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

use crate::domain::party_event::{Numbered, PartyEvent};

/// Ms since 1970.
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

struct Inner {
    last: u64,
    kept: Vec<Numbered>,
    subs: Vec<UnboundedSender<Numbered>>,
}

/// What a terminal gets when it joins.
pub struct Joined {
    /// The kept events it has not seen, in order.
    pub missed: Vec<Numbered>,
    /// Every later event, in order.
    pub live: UnboundedReceiver<Numbered>,
    /// The numbers of the oldest and newest kept events; `(0, 0)` when none is kept.
    pub first: u64,
    pub last: u64,
}

pub struct TaskFeed {
    task: String,
    clock: Clock,
    inner: Mutex<Inner>,
}

impl TaskFeed {
    pub fn new(task: String, clock: Clock) -> Self {
        Self { task, clock, inner: Mutex::new(Inner { last: 0, kept: Vec::new(), subs: Vec::new() }) }
    }

    pub fn task(&self) -> &str {
        &self.task
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Numbers `event`, keeps it and sends it to every terminal. Its number.
    /// A whole answer text takes the place of its kept pieces: a terminal that joins later
    /// gets the text once.
    pub fn push(&self, event: PartyEvent) -> u64 {
        let mut inner = self.inner();
        inner.last += 1;
        if let PartyEvent::Text { answer, .. } = &event {
            inner.kept.retain(|k| !matches!(&k.event, PartyEvent::TextDelta { answer: a, .. } if a == answer));
        }
        let numbered = Numbered { task: self.task.clone(), n: inner.last, at_ms: (self.clock)(), event };
        inner.subs.retain(|sub| sub.send(numbered.clone()).is_ok());
        inner.kept.push(numbered);
        inner.last
    }

    /// The number of the newest event; 0 before the first.
    pub fn last(&self) -> u64 {
        self.inner().last
    }

    /// The kept events numbered above `after`, and a receiver of every later one.
    pub fn join(&self, after: u64) -> Joined {
        let mut inner = self.inner();
        let (tx, live) = unbounded_channel();
        inner.subs.push(tx);
        let missed = inner.kept.iter().filter(|k| k.n > after).cloned().collect();
        Joined { missed, live, first: inner.kept.first().map_or(0, |k| k.n), last: inner.last }
    }

    /// How many terminals are joined now.
    pub fn terminals(&self) -> usize {
        let mut inner = self.inner();
        inner.subs.retain(|sub| !sub.is_closed());
        inner.subs.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed() -> TaskFeed {
        TaskFeed::new("t".into(), Arc::new(|| 7))
    }

    fn piece(answer: u64, text: &str) -> PartyEvent {
        PartyEvent::TextDelta { answer, text: text.into() }
    }

    fn drain(live: &mut UnboundedReceiver<Numbered>) -> Vec<Numbered> {
        std::iter::from_fn(|| live.try_recv().ok()).collect()
    }

    #[test]
    fn two_terminals_get_the_same_events_with_the_same_numbers() {
        let feed = feed();
        let (mut a, mut b) = (feed.join(0), feed.join(0));
        for text in ["Hel", "lo", " world"] {
            feed.push(piece(1, text));
        }
        let (a, b) = (drain(&mut a.live), drain(&mut b.live));
        assert_eq!(a, b);
        assert_eq!(a.iter().map(|e| e.n).collect::<Vec<_>>(), [1, 2, 3]);
        assert!(a.iter().all(|e| e.task == "t" && e.at_ms == 7));
    }

    #[test]
    fn a_terminal_that_joins_halfway_gets_every_event_once_in_order() {
        let feed = feed();
        feed.push(piece(1, "a"));
        feed.push(piece(1, "b"));
        let mut late = feed.join(1);
        feed.push(piece(1, "c"));
        let mut all = late.missed.clone();
        all.extend(drain(&mut late.live));
        assert_eq!(all.iter().map(|e| e.n).collect::<Vec<_>>(), [2, 3]);
        assert_eq!((late.first, late.last), (1, 2));
    }

    #[test]
    fn the_whole_text_takes_the_place_of_its_kept_pieces() {
        let feed = feed();
        feed.push(piece(1, "Hel"));
        feed.push(piece(1, "lo"));
        feed.push(piece(2, "next"));
        feed.push(PartyEvent::Text { answer: 1, text: "Hello".into() });
        let events: Vec<PartyEvent> = feed.join(0).missed.into_iter().map(|e| e.event).collect();
        assert_eq!(events, [piece(2, "next"), PartyEvent::Text { answer: 1, text: "Hello".into() }]);
    }

    #[test]
    fn a_terminal_that_left_is_not_counted_and_does_not_stop_the_others() {
        let feed = feed();
        let (gone, mut stays) = (feed.join(0), feed.join(0));
        drop(gone);
        feed.push(piece(1, "a"));
        assert_eq!(feed.terminals(), 1);
        assert_eq!(drain(&mut stays.live).len(), 1);
    }
}
