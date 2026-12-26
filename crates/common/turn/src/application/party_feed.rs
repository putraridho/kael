//! One party task's events: numbered, kept, and sent to every terminal (NEXT.md, R3, R4).
//! One lock covers numbering, keeping and joining, so a joiner gets each event exactly once.

use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

use crate::domain::party_event::{Numbered, PartyEvent};

/// Ms since 1970.
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

struct Inner {
    last: u64,
    last_at_ms: u64,
    kept: Vec<Numbered>,
    subs: Vec<UnboundedSender<Numbered>>,
}

pub struct Joined {
    pub missed: Vec<Numbered>,
    pub live: UnboundedReceiver<Numbered>,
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
        Self { task, clock, inner: Mutex::new(Inner { last: 0, last_at_ms: 0, kept: Vec::new(), subs: Vec::new() }) }
    }

    pub fn task(&self) -> &str {
        &self.task
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A whole text replaces its kept pieces, and dropped answers leave the kept ones, so a
    /// late joiner sees what the live terminals ended up with.
    pub fn push(&self, event: PartyEvent) -> u64 {
        let at_ms = (self.clock)();
        let mut inner = self.inner();
        let n = inner.last + 1;
        let at_ms = at_ms.max(inner.last_at_ms);
        match &event {
            PartyEvent::Text { answer, .. } => inner.kept.retain(|k| !matches!(&k.event, PartyEvent::TextDelta { answer: x, .. } if x == answer)),
            PartyEvent::Failover { discarded: true, answer: Some(a), .. } | PartyEvent::Moved { dropped: Some(a), .. } => {
                inner.kept.retain(|k| !matches!(&k.event, PartyEvent::TextDelta { answer: x, .. } | PartyEvent::Text { answer: x, .. } if *x >= *a));
            }
            _ => {}
        }
        let numbered = Numbered { task: self.task.clone(), n, at_ms, event };
        inner.subs.retain(|sub| sub.send(numbered.clone()).is_ok());
        inner.kept.push(numbered);
        inner.last = n;
        inner.last_at_ms = at_ms;
        n
    }

    pub fn last(&self) -> u64 {
        self.inner().last
    }

    pub fn join(&self, after: u64) -> Joined {
        let mut inner = self.inner();
        let (tx, live) = unbounded_channel();
        inner.subs.push(tx);
        let missed = inner.kept.iter().filter(|k| k.n > after).cloned().collect();
        Joined { missed, live, first: inner.kept.first().map_or(0, |k| k.n), last: inner.last }
    }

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

    fn failover(answer: u64) -> PartyEvent {
        PartyEvent::Failover {
            text: "claude is out".into(),
            will_retry: true,
            discarded: true,
            answer: Some(answer),
            provider: Some("claude".into()),
            model: Some("claude sonnet-5-5".into()),
        }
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
    fn a_terminal_that_joins_halfway_gets_the_kept_ones_and_nothing_twice() {
        let feed = feed();
        feed.push(piece(1, "a"));
        feed.push(piece(1, "b"));
        let mut late = feed.join(1);
        feed.push(piece(1, "c"));
        assert_eq!(late.missed.iter().map(|e| e.event.clone()).collect::<Vec<_>>(), [piece(1, "b")]);
        let mut all = late.missed.clone();
        all.extend(drain(&mut late.live));
        assert_eq!(all.iter().map(|e| e.n).collect::<Vec<_>>(), [2, 3]);
        assert_eq!(all.last().map(|e| e.event.clone()), Some(piece(1, "c")));
        assert_eq!((late.first, late.last), (1, 2), "first and last as they were when it joined");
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
    fn a_dropped_answer_leaves_the_kept_ones_before_a_late_terminal_joins() {
        let feed = feed();
        feed.push(piece(1, "gone"));
        feed.push(failover(1));
        feed.push(piece(2, "kept"));
        let events: Vec<PartyEvent> = feed.join(0).missed.into_iter().map(|e| e.event).collect();
        assert_eq!(events, [failover(1), piece(2, "kept")], "the dropped piece is not kept");
        let mut live = feed.join(3);
        feed.push(PartyEvent::Moved { text: "mode changed".into(), dropped: Some(2) });
        let seen: Vec<PartyEvent> = drain(&mut live.live).into_iter().map(|e| e.event).collect();
        assert_eq!(seen, [PartyEvent::Moved { text: "mode changed".into(), dropped: Some(2) }]);
        let kept: Vec<PartyEvent> = feed.join(0).missed.into_iter().map(|e| e.event).collect();
        assert_eq!(kept, [failover(1), PartyEvent::Moved { text: "mode changed".into(), dropped: Some(2) }], "the dropped answer is taken out, the event that dropped it stays");
    }

    #[test]
    fn a_dropped_attempt_takes_back_every_answer_it_wrote_not_only_its_last() {
        let feed = feed();
        feed.push(PartyEvent::Text { answer: 1, text: "earlier turn".into() });
        feed.push(PartyEvent::Text { answer: 2, text: "attempt, first answer".into() });
        feed.push(piece(3, "attempt, second answer"));
        feed.push(failover(2));
        let kept: Vec<PartyEvent> = feed.join(0).missed.into_iter().map(|e| e.event).collect();
        assert_eq!(kept, [PartyEvent::Text { answer: 1, text: "earlier turn".into() }, failover(2)]);
    }

    #[test]
    fn the_timestamp_never_goes_backwards_even_when_the_clock_does() {
        let now = Arc::new(std::sync::atomic::AtomicU64::new(9));
        let clock = now.clone();
        let feed = TaskFeed::new("t".into(), Arc::new(move || clock.fetch_sub(4, std::sync::atomic::Ordering::SeqCst)));
        feed.push(piece(1, "a"));
        feed.push(piece(1, "b"));
        let stamps: Vec<u64> = feed.join(0).missed.into_iter().map(|e| e.at_ms).collect();
        assert_eq!(stamps, [9, 9], "the clock reads 9 then 5; the second is clamped to 9");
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
