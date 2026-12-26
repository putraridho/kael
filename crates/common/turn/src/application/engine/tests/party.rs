use super::*;
use crate::application::party_feed::TaskFeed;
use crate::application::party_ui::PartyUi;
use crate::domain::party_event::{Numbered, PartyEvent};
use kael_catalog::domain::model_table::TaskType;

fn events(live: &mut tokio::sync::mpsc::UnboundedReceiver<Numbered>) -> Vec<PartyEvent> {
    std::iter::from_fn(|| live.try_recv().ok()).map(|n| n.event).collect()
}

#[tokio::test]
async fn an_engine_turn_reaches_two_terminals_of_a_party_task_alike() {
    let mut r = rig(&[Claude, Codex]);
    r.script(Claude, TALKS_THEN_ANSWERS);
    r.script(Codex, TALKS_THEN_ANSWERS);
    let feed = Arc::new(TaskFeed::new("t".into(), Arc::new(|| 0)));
    let (mut a, mut b) = (feed.join(0), feed.join(0));
    let mut ui = PartyUi::new(feed.clone(), Arc::new(AtomicU64::new(0)), Arc::default());
    let report = r.engine.run_judged(LONG, Judged::Providers(Some(want(TaskType::Feature))), &mut ui).await;
    assert_eq!(report.status, TurnStatus::Answered);
    let (a, b) = (events(&mut a.live), events(&mut b.live));
    assert_eq!(a, b, "both terminals got the same events");
    assert!(matches!(&a[0], PartyEvent::Route { provider: Some(_), model: Some(_), .. }), "the route comes first, naming who was picked: {a:?}");
    assert!(a.iter().any(|e| matches!(e, PartyEvent::Tool { text, .. } if text.contains("b.rs"))), "the tool call: {a:?}");
    let texts: Vec<&str> = a.iter().filter_map(|e| match e { PartyEvent::Text { text, .. } => Some(text.as_str()), _ => None }).collect();
    assert!(texts.contains(&"first") && texts.contains(&"second"), "each piece of the answer: {a:?}");
    let numbers: Vec<u64> = a.iter().filter_map(|e| match e { PartyEvent::Text { answer, .. } => Some(*answer), _ => None }).collect();
    assert!(numbers.windows(2).all(|w| w[0] < w[1]), "each piece is its own answer, numbered up: {numbers:?}");
}

/// What live terminals saw, and what a later joiner gets.
async fn failover_turn(streaming: bool) -> (Vec<PartyEvent>, Vec<PartyEvent>) {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    if streaming {
        r.engine = r.engine.with_streaming();
    }
    let first = first_choice(TaskType::Feature, &ready);
    let second = if first == Claude { Codex } else { Claude };
    r.script(first, FAILS_AFTER_TALKING);
    r.script(second, OK);
    let feed = Arc::new(TaskFeed::new("t".into(), Arc::new(|| 0)));
    let mut live = feed.join(0);
    let mut ui = PartyUi::new(feed.clone(), Arc::new(AtomicU64::new(0)), Arc::default());
    let report = r.engine.run_judged(LONG, Judged::Providers(Some(want(TaskType::Feature))), &mut ui).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    let seen = events(&mut live.live);
    let kept = feed.join(0).missed.into_iter().map(|e| e.event).collect();
    (seen, kept)
}

fn says(events: &[PartyEvent], words: &str) -> bool {
    events.iter().any(|e| matches!(e, PartyEvent::Text { text, .. } | PartyEvent::TextDelta { text, .. } if text.contains(words)))
}

#[tokio::test]
async fn dropped_text_of_a_failed_attempt_never_reaches_a_terminal_that_joins_later() {
    for streaming in [false, true] {
        let (seen, kept) = failover_turn(streaming).await;
        assert!(seen.iter().any(|e| matches!(e, PartyEvent::Failover { will_retry: true, discarded: true, .. })), "streaming={streaming}: {seen:?}");
        assert!(!says(&kept, "let me try"), "streaming={streaming}: the dropped text is not kept: {kept:?}");
        assert!(says(&kept, "the answer"), "streaming={streaming}: the answer that stood is kept: {kept:?}");
        assert_eq!(says(&seen, "let me try"), streaming, "streaming={streaming}: shown live only when streaming: {seen:?}");
        if says(&seen, "let me try") {
            let dropped = seen.iter().find_map(|e| match e { PartyEvent::Failover { answer, .. } => *answer, _ => None });
            assert!(dropped.is_some(), "streaming={streaming}: text was shown, so the failover names the answer it takes back: {seen:?}");
        }
    }
}
