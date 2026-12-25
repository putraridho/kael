//! The [`Ui`] of a turn the daemon runs for a party task: everything the turn shows becomes an
//! event on the task's [`TaskFeed`], so every terminal on the task draws it. It asks nobody
//! yet: the questions keep [`Ui`]'s defaults, which refuse at once (NEXT.md, slice 1).

use std::sync::Arc;

use kael_backend::Event;

use crate::application::party_feed::TaskFeed;
use crate::application::ports::Ui;
use crate::domain::failover::Failover;
use crate::domain::party_event::{PartyEvent, Translator};

pub struct PartyUi {
    feed: Arc<TaskFeed>,
    translator: Translator,
}

impl PartyUi {
    pub fn new(feed: Arc<TaskFeed>) -> Self {
        Self { feed, translator: Translator::default() }
    }
}

impl Ui for PartyUi {
    fn route(&mut self, line: &str) {
        self.feed.push(PartyEvent::Route { text: line.to_string() });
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
        if f.discarded {
            self.translator.close_answer();
        }
        self.feed.push(PartyEvent::Failover { text: f.text.to_string(), will_retry: f.will_retry });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::party_event::Numbered;

    #[test]
    fn what_a_turn_shows_reaches_a_joined_terminal_in_order() {
        let feed = Arc::new(TaskFeed::new("t".into(), Arc::new(|| 0)));
        let mut joined = feed.join(0);
        let mut ui = PartyUi::new(feed);
        ui.route("task: explain");
        ui.event(&Event::Call("c1".into()));
        ui.event(&Event::Tool("Read a.rs".into()));
        ui.event(&Event::TextDelta("Hi".into()));
        ui.note("[failover] next");
        let seen: Vec<PartyEvent> = std::iter::from_fn(|| joined.live.try_recv().ok()).map(|n: Numbered| n.event).collect();
        assert_eq!(
            seen,
            [
                PartyEvent::Route { text: "task: explain".into() },
                PartyEvent::Tool { call: Some("c1".into()), text: "Read a.rs".into() },
                PartyEvent::TextDelta { answer: 1, text: "Hi".into() },
                PartyEvent::Note { text: "[failover] next".into() },
            ]
        );
    }
}
