//! One party task's events: numbered, kept, and sent to every terminal (NEXT.md, R3, R4).
//! One lock covers numbering, keeping and joining, so a joiner gets each event exactly once.
//! Watchers (e.g. a web viewer) are a second, bounded audience that never counts as a terminal.

use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::mpsc::{channel, unbounded_channel, Receiver, UnboundedReceiver, UnboundedSender};

use crate::domain::party_event::{Numbered, PartyEvent};

/// Ms since 1970.
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// The bounded capacity of a watcher's channel; a watcher that falls further behind than this
/// is dropped rather than slowing [`TaskFeed::push`].
pub const WATCHER_CAP: usize = 1024;

/// The event numbers a watcher can ask to catch up from: the first and last kept numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WatchRange {
    pub first: u64,
    pub last: u64,
}

/// Called after an event is pushed to [`TaskFeed`], outside its lock.
pub type EventHook = Arc<dyn Fn(&PartyEvent) + Send + Sync>;

struct Inner {
    last: u64,
    last_at_ms: u64,
    kept: Vec<Numbered>,
    subs: Vec<UnboundedSender<Numbered>>,
    watchers: Vec<tokio::sync::mpsc::Sender<Numbered>>,
    hook: Option<EventHook>,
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
        Self {
            task,
            clock,
            inner: Mutex::new(Inner { last: 0, last_at_ms: 0, kept: Vec::new(), subs: Vec::new(), watchers: Vec::new(), hook: None }),
        }
    }

    pub fn watch(&self, hook: EventHook) {
        self.inner().hook = Some(hook);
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
        let (n, hook, event_copy) = {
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
            let hook = inner.hook.clone();
            let event_copy = hook.as_ref().map(|_| event.clone());
            let numbered = Numbered { task: self.task.clone(), n, at_ms, event };
            inner.subs.retain(|sub| sub.send(numbered.clone()).is_ok());
            inner.watchers.retain(|watcher| watcher.try_send(numbered.clone()).is_ok());
            inner.kept.push(numbered);
            inner.last = n;
            inner.last_at_ms = at_ms;
            (n, hook, event_copy)
        };
        if let (Some(hook), Some(event)) = (hook, event_copy) {
            hook(&event);
        }
        n
    }

    pub fn last(&self) -> u64 {
        self.inner().last
    }

    /// Snapshot of all kept events without registering a terminal or watcher.
    pub fn snapshot(&self) -> Vec<Numbered> {
        self.inner().kept.clone()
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

    /// The event numbers a watcher can catch up from right now.
    pub fn watch_range(&self) -> WatchRange {
        let inner = self.inner();
        WatchRange { first: inner.kept.first().map_or(0, |k| k.n), last: inner.last }
    }

    /// Attach a watcher that has already seen everything up to `seen_last`: when the feed has
    /// nothing newer, its bounded channel joins the live audience. Otherwise the missed events
    /// (at most `cap` of them, so a long catch-up is replayed in rounds outside the lock) come
    /// back and the caller sends them itself before asking again.
    pub fn try_attach_watcher(&self, seen_last: u64, cap: usize) -> Result<Receiver<Numbered>, Vec<Numbered>> {
        let mut inner = self.inner();
        let start = inner.kept.partition_point(|k| k.n <= seen_last);
        if start == inner.kept.len() {
            inner.watchers.retain(|w| !w.is_closed());
            let (tx, rx) = channel(cap);
            inner.watchers.push(tx);
            Ok(rx)
        } else {
            let end = (start + cap).min(inner.kept.len());
            Err(inner.kept[start..end].to_vec())
        }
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

    #[test]
    fn a_watcher_is_never_counted_as_a_terminal() {
        let feed = feed();
        let rx = feed.try_attach_watcher(0, WATCHER_CAP).expect("nothing kept yet");
        assert_eq!(feed.watch_range(), WatchRange { first: 0, last: 0 });
        feed.push(piece(1, "a"));
        assert_eq!(feed.terminals(), 0);
        let mut live = feed.join(0);
        assert_eq!(feed.terminals(), 1);
        feed.push(piece(1, "b"));
        let all = live.missed.iter().chain(drain(&mut live.live).iter()).map(|e| e.n).collect::<Vec<_>>();
        assert_eq!(all, [1, 2]);
        drop(rx);
    }

    #[tokio::test]
    async fn a_watcher_sees_the_live_events_and_a_slow_one_is_dropped_without_blocking() {
        let feed = feed();
        let mut rx = feed.try_attach_watcher(0, WATCHER_CAP).expect("nothing kept yet");
        feed.push(piece(1, "a"));
        assert_eq!(rx.recv().await.map(|e| e.n), Some(1));
        feed.push(piece(1, "b"));
        assert_eq!(rx.recv().await.map(|e| (e.n, e.event.clone())), Some((2, piece(1, "b"))));

        let mut slow = feed.try_attach_watcher(2, 2).expect("caught up to 2");
        for i in 3..=7 {
            feed.push(piece(1, &format!("e{i}")));
        }
        let mut live = feed.join(2);
        assert_eq!(live.missed.iter().map(|e| e.n).collect::<Vec<_>>(), [3, 4, 5, 6, 7], "push never blocked on the slow watcher");
        let got: Vec<u64> = std::iter::from_fn(|| slow.try_recv().ok()).map(|e| e.n).collect();
        assert_eq!(got, [3, 4], "the slow watcher kept only what fit its cap of 2");
        feed.push(piece(1, "next"));
        assert_eq!(drain(&mut live.live).iter().map(|e| e.n).collect::<Vec<_>>(), [8], "a full watcher is gone and stays out of the way");
    }

    #[tokio::test]
    async fn catch_up_replays_every_event_in_order_across_rounds_with_new_ones_arriving() {
        let feed = Arc::new(feed());
        for i in 1..=2500 {
            feed.push(piece(1, &format!("e{i}")));
        }
        let (tx, mut replayed) = tokio::sync::mpsc::unbounded_channel::<u64>();
        let catching_up = {
            let feed = feed.clone();
            tokio::spawn(async move {
                let mut seen = 0u64;
                loop {
                    match feed.try_attach_watcher(seen, WATCHER_CAP) {
                        Ok(rx) => break rx,
                        Err(missed) => {
                            for e in missed {
                                seen = seen.max(e.n);
                                tx.send(e.n).expect("the collector is alive");
                            }
                        }
                    }
                }
            })
        };
        for i in 2501..=2510 {
            feed.push(piece(1, &format!("late{i}")));
        }
        let mut rx = catching_up.await.expect("the catch-up finished");
        let mut got: Vec<u64> = Vec::new();
        got.extend(std::iter::from_fn(|| replayed.try_recv().ok()));
        got.extend(std::iter::from_fn(|| rx.try_recv().ok()).map(|e| e.n));
        feed.push(piece(1, "after attach"));
        got.push(rx.recv().await.expect("the watcher is attached").n);
        assert_eq!(got, (1u64..=2511).collect::<Vec<u64>>(), "every event once, in order, none dropped");
    }
}
