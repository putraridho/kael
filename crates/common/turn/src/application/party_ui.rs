//! The [`Ui`] of a party turn: what it shows goes onto the task's [`TaskFeed`]. Questions
//! keep [`Ui`]'s refusing defaults in slice 1.

use std::sync::atomic::AtomicU64;
use std::sync::Arc;

use kael_backend::Event;

use crate::application::party_feed::TaskFeed;
use crate::application::ports::Ui;
use crate::domain::failover::Failover;
use crate::domain::party_event::{PartyEvent, Translator};
use crate::domain::route_facts::RouteFacts;

pub struct PartyUi {
    feed: Arc<TaskFeed>,
    translator: Translator,
}

impl PartyUi {
    pub fn new(feed: Arc<TaskFeed>, answers: Arc<AtomicU64>) -> Self {
        Self { feed, translator: Translator::counting(answers) }
    }
}

impl Ui for PartyUi {
    fn route(&mut self, line: &str) {
        self.feed.push(PartyEvent::Route { text: line.to_string(), provider: None, model: None });
    }

    fn route_facts(&mut self, facts: &RouteFacts) {
        self.feed.push(PartyEvent::Route {
            text: facts.reason.clone(),
            provider: Some(facts.provider.clone()),
            model: Some(facts.model.clone()),
        });
    }

    fn event(&mut self, e: &Event) {
        if let Some(event) = self.translator.event(e) {
            self.feed.push(event);
        }
    }

    fn note(&mut self, line: &str) {
        self.feed.push(PartyEvent::Note { text: line.to_string() });
    }

    fn failover(&mut self, f: &Failover) {
        let answer = self.translator.attempt_first().filter(|_| f.discarded);
        self.translator.end_attempt();
        self.feed.push(PartyEvent::Failover {
            text: f.text.to_string(),
            will_retry: f.will_retry,
            discarded: f.discarded,
            answer,
            provider: Some(f.provider.to_string()),
            model: Some(f.model.to_string()),
        });
    }

    fn moved(&mut self, text: &str) {
        let dropped = self.translator.attempt_first();
        self.translator.end_attempt();
        self.feed.push(PartyEvent::Moved { text: text.to_string(), dropped });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::party_event::Numbered;

    fn setup() -> Arc<TaskFeed> {
        Arc::new(TaskFeed::new("t".into(), Arc::new(|| 0)))
    }

    fn drain_join(joined: &mut crate::application::party_feed::Joined) -> Vec<PartyEvent> {
        std::iter::from_fn(|| joined.live.try_recv().ok()).map(|n: Numbered| n.event).collect()
    }

    #[test]
    fn what_a_turn_shows_reaches_a_joined_terminal_in_order() {
        let feed = setup();
        let mut joined = feed.join(0);
        let mut ui = PartyUi::new(feed.clone(), Arc::new(AtomicU64::new(0)));
        ui.route("task: explain");
        ui.event(&Event::Call("c1".into()));
        ui.event(&Event::Tool("Read a.rs".into()));
        ui.event(&Event::TextDelta("Hi".into()));
        ui.note("[failover] next");
        let seen = drain_join(&mut joined);
        assert_eq!(
            seen,
            [
                PartyEvent::Route { text: "task: explain".into(), provider: None, model: None },
                PartyEvent::Tool { call: Some("c1".into()), text: "Read a.rs".into() },
                PartyEvent::TextDelta { answer: 1, text: "Hi".into() },
                PartyEvent::Note { text: "[failover] next".into() },
            ]
        );
    }

    #[test]
    fn a_discarded_attempt_takes_its_text_back_and_the_next_attempt_gets_its_own_answer() {
        let feed = setup();
        let mut joined = feed.join(0);
        let answers = Arc::new(AtomicU64::new(0));
        let mut ui = PartyUi::new(feed.clone(), answers);
        ui.route_facts(&RouteFacts { provider: "claude".into(), model: "claude sonnet-5-5".into(), reason: "first turn".into(), ..RouteFacts::default() });
        ui.event(&Event::TextDelta("Hel".into()));
        ui.failover(&Failover { provider: kael_backend::ProviderId::Claude, model: "claude sonnet-5-5", kind: &kael_backend::ErrorKind::Other, message: "limit", discarded: true, will_retry: true, text: "[failover] claude is out" });
        ui.event(&Event::TextDelta("Hi".into()));
        ui.event(&Event::Text("Hi".into()));
        let seen = drain_join(&mut joined);
        assert_eq!(
            seen,
            [
                PartyEvent::Route { text: "first turn".into(), provider: Some("claude".into()), model: Some("claude sonnet-5-5".into()) },
                PartyEvent::TextDelta { answer: 1, text: "Hel".into() },
                PartyEvent::Failover {
                    text: "[failover] claude is out".into(),
                    will_retry: true,
                    discarded: true,
                    answer: Some(1),
                    provider: Some("claude".into()),
                    model: Some("claude sonnet-5-5".into()),
                },
                PartyEvent::TextDelta { answer: 2, text: "Hi".into() },
                PartyEvent::Text { answer: 2, text: "Hi".into() },
            ]
        );
        let kept: Vec<PartyEvent> = feed.join(0).missed.into_iter().map(|e| e.event).collect();
        assert!(!kept.iter().any(|e| matches!(e, PartyEvent::TextDelta { answer: 1, .. })));
        assert!(kept.contains(&PartyEvent::Text { answer: 2, text: "Hi".into() }), "the kept answer, as its whole text: {kept:?}");
    }

    #[test]
    fn a_moved_turn_drops_its_open_answer_too() {
        let feed = setup();
        let mut joined = feed.join(0);
        let mut ui = PartyUi::new(feed.clone(), Arc::new(AtomicU64::new(0)));
        ui.event(&Event::TextDelta("half".into()));
        ui.moved("the person changed the mode");
        ui.event(&Event::TextDelta("fresh".into()));
        let seen = drain_join(&mut joined);
        assert_eq!(
            seen,
            [
                PartyEvent::TextDelta { answer: 1, text: "half".into() },
                PartyEvent::Moved { text: "the person changed the mode".into(), dropped: Some(1) },
                PartyEvent::TextDelta { answer: 2, text: "fresh".into() },
            ]
        );
        let kept: Vec<PartyEvent> = feed.join(0).missed.into_iter().map(|e| e.event).collect();
        assert!(!kept.iter().any(|e| matches!(e, PartyEvent::TextDelta { answer: 1, .. })));
    }
}
