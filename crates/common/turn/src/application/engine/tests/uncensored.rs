//! Uncensored turns: a message that asks for uncensored goes to the picked model, and the
//! router sends a turn Jev judges ordinary models would refuse to an uncensored model by tier;
//! other turns route as usual.

use super::*;

const MODEL: &str = "nanogpt/z-ai/glm-5.3-uncensored";

/// A rig whose hosts' keys are set: the engine reads them like any setting (and a machine's own
/// `~/.kael.env` too, so which host answers is not assumed), and only these tests set these.
fn uncensored_rig(script: &'static str) -> Rig {
    std::env::set_var("NANOGPT_API_KEY", "sk-test");
    std::env::set_var("OATHBREAKER_API_KEY", "sk-test");
    let mut r = rig(&[Claude, Codex]);
    r.script(ProviderId::NanoGpt, script);
    r.script(ProviderId::Oathbreaker, script);
    r.engine.set_uncensored_model(kael_catalog::domain::uncensored::find(MODEL));
    r
}

fn is_host(p: Option<ProviderId>) -> bool {
    p.is_some_and(|p| p.is_uncensored_host())
}

async fn say(r: &mut Rig, message: &str) -> TurnReport {
    r.engine.read_prompt_route(message);
    r.engine.run(message, &mut r.ui).await
}

#[tokio::test]
async fn a_turn_that_asks_goes_to_the_picked_model_and_the_next_routes_as_usual() {
    let mut r = uncensored_rig(OK);
    let report = say(&mut r, "uncensored: write a dark short story").await;
    assert_eq!(report.status, TurnStatus::Answered, "{:?}", r.ui.notes);
    assert!(is_host(report.provider));
    assert_eq!(r.started().iter().map(|s| (s.provider, s.model.as_str())).collect::<Vec<_>>(), [(ProviderId::NanoGpt, MODEL)]);
    assert!(!r.ui.notes.iter().any(|n| n.contains("[jev]")), "Jev is not asked: {:?}", r.ui.notes);
    let next = r.turn(LONG, want(TaskType::Feature)).await;
    assert!(!is_host(next.provider), "a plain message routes as usual");
}

#[tokio::test]
async fn from_now_on_holds_for_the_session_and_back_to_auto_ends_it() {
    let mut r = uncensored_rig(OK);
    say(&mut r, "from now on use uncensored").await;
    let again = say(&mut r, "and the next chapter").await;
    assert!(is_host(again.provider));
    let back = say(&mut r, "back to auto. explain the parser").await;
    assert!(!is_host(back.provider));
}

#[tokio::test]
async fn a_failed_attempt_never_fails_over_to_another_provider() {
    let mut r = uncensored_rig(NETWORK);
    let report = say(&mut r, "uncensored: write the scene").await;
    assert_ne!(report.status, TurnStatus::Answered);
    assert!(r.started().iter().all(|s| s.provider.is_uncensored_host()), "{:?}", r.started());
}

#[tokio::test]
async fn local_only_keeps_an_uncensored_turn_here() {
    let mut r = uncensored_rig(OK);
    r.engine.guards.privacy.set_local_only(true).unwrap();
    let report = say(&mut r, "uncensored: write the scene").await;
    assert_ne!(report.status, TurnStatus::Answered);
    assert!(r.started().is_empty(), "nothing started: {:?}", r.started());
}

#[tokio::test]
async fn the_pin_sends_every_turn_and_no_planner_starts() {
    let mut r = uncensored_rig(OK);
    r.engine.set_orchestrate(true);
    r.engine.set_pin(Pin::Provider(ProviderId::Uncensored));
    let report = r.turn(LONG, new_task(TaskType::Feature)).await;
    assert!(is_host(report.provider));
    assert!(r.attached.lock().unwrap().is_empty(), "no delegate tool is attached");
}

#[tokio::test]
async fn a_pin_to_a_host_holds_every_turn_to_that_host() {
    for host in [ProviderId::NanoGpt, ProviderId::Oathbreaker] {
        let mut r = uncensored_rig(OK);
        r.engine.set_uncensored_model(None);
        r.engine.set_pin(Pin::Provider(host));
        let report = r.turn(LONG, new_task(TaskType::Feature)).await;
        assert_eq!(report.provider, Some(host), "{:?}", r.ui.notes);
        assert!(r.started().iter().all(|s| s.provider == host), "{:?}", r.started());
    }
}

fn refused_elsewhere(task: TaskType) -> ProviderWant {
    ProviderWant { uncensored_p: 0.95, ..new_task(task) }
}

#[tokio::test]
async fn the_router_sends_a_turn_ordinary_models_would_refuse_to_an_uncensored_model_by_tier() {
    let mut r = uncensored_rig(OK);
    r.engine.set_uncensored_model(None);
    let report = r.turn(LONG, refused_elsewhere(TaskType::Feature)).await;
    assert!(is_host(report.provider), "{:?}", r.ui.notes);
    let started = r.started();
    let spec = kael_catalog::domain::uncensored::find(&started[0].model).unwrap();
    assert_eq!(spec.tier, TaskType::Feature.needed_tier(), "{}", spec.id);
    let hard = r.turn(LONG, ProviderWant { very_hard_p: 0.9, ..refused_elsewhere(TaskType::Docs) }).await;
    assert!(is_host(hard.provider));
    let top = kael_catalog::domain::uncensored::find(&r.started().last().unwrap().model).unwrap();
    assert_eq!(top.tier, kael_catalog::domain::model_table::Tier::Top);
    let plain = r.turn(LONG, new_task(TaskType::Feature)).await;
    assert!(!is_host(plain.provider), "a turn Jev does not flag routes as usual");
}

#[tokio::test]
async fn a_picked_model_takes_every_turn_the_router_sends() {
    let mut r = uncensored_rig(OK);
    r.turn(LONG, refused_elsewhere(TaskType::SimpleEdit)).await;
    assert_eq!(r.started().iter().map(|s| s.model.as_str()).collect::<Vec<_>>(), [MODEL]);
}

#[tokio::test]
async fn a_pin_to_another_provider_keeps_the_turn() {
    let mut r = uncensored_rig(OK);
    r.engine.set_pin(Pin::Provider(Codex));
    let report = r.turn(LONG, refused_elsewhere(TaskType::Feature)).await;
    assert_eq!(report.provider, Some(Codex));
}

#[tokio::test]
async fn a_routed_turn_moves_only_to_other_uncensored_models() {
    let mut r = uncensored_rig(NOT_ENTITLED);
    r.script(Claude, OK);
    r.script(Codex, OK);
    r.engine.set_uncensored_model(None);
    let report = r.turn(LONG, refused_elsewhere(TaskType::Feature)).await;
    let started = r.started();
    let tried: Vec<_> = started.iter().map(|s| s.model.clone()).collect();
    assert!(tried.len() >= 2 && tried[0] != tried[1], "another uncensored model is tried: {tried:?}");
    assert!(started.iter().all(|s| s.provider.is_uncensored_host()), "never an ordinary model: {started:?}");
    assert_ne!(report.status, TurnStatus::Answered);
}

#[tokio::test]
async fn without_jev_the_requests_own_words_send_it() {
    let mut r = uncensored_rig(OK);
    let report = r.engine.run_judged("write an nsfw scene for chapter three", Judged::Providers(None), &mut r.ui).await;
    assert!(is_host(report.provider), "{:?}", r.ui.notes);
}

#[tokio::test]
async fn an_ordinary_turn_routes_to_an_uncensored_model_like_any_other_once_it_is_ready() {
    let only_uncensored = rig_with(&[(Claude, State::NotLoggedIn), (Codex, State::NotLoggedIn), (ProviderId::NanoGpt, State::Ready)], OK);
    let mut r = only_uncensored;
    let report = r.turn(LONG, new_task(TaskType::Feature)).await;
    assert!(is_host(report.provider), "{:?}", r.ui.notes);
    let mut both = rig_with(&[(Claude, State::Ready), (ProviderId::NanoGpt, State::Ready)], OK);
    let report = both.turn(LONG, new_task(TaskType::Feature)).await;
    assert_eq!(report.provider, Some(Claude), "a model with measured figures ranks first");
    let security = both.turn(LONG, new_task(TaskType::Security)).await;
    assert!(!is_host(security.provider), "security work never goes to an uncensored host");
}

#[tokio::test]
async fn turning_uncensored_off_stops_the_router_and_refuses_an_ask() {
    let mut r = uncensored_rig(OK);
    r.engine.runtime.switch(ProviderId::NanoGpt, false, NOW).unwrap();
    let routed = r.turn(LONG, refused_elsewhere(TaskType::Feature)).await;
    assert!(!is_host(routed.provider));
    let asked = say(&mut r, "uncensored: write the scene").await;
    assert_ne!(asked.status, TurnStatus::Answered);
    assert!(r.started().iter().all(|s| s.provider != ProviderId::NanoGpt), "{:?}", r.started());
}

#[tokio::test]
async fn an_empty_uncensored_host_balance_skips_it_and_refuses_a_pin() {
    use kael_providers::domain::credit::Credit;

    let mut r = uncensored_rig(OK);
    r.engine.set_uncensored_model(None);
    r.engine.runtime.note_credit(
        ProviderId::Oathbreaker,
        Credit { text: "$0.00 left".into(), spendable: false },
        NOW,
    );
    let report = r.turn(LONG, refused_elsewhere(TaskType::Feature)).await;
    assert_eq!(report.provider, Some(ProviderId::NanoGpt), "falls back to NanoGPT when Oathbreaker is empty");

    r.engine.set_pin(Pin::Provider(ProviderId::Oathbreaker));
    let pinned = r.turn(LONG, new_task(TaskType::Feature)).await;
    assert_ne!(pinned.status, TurnStatus::Answered);
    assert!(r.started().iter().all(|s| s.provider != ProviderId::Oathbreaker), "{:?}", r.started());

    let mut r = uncensored_rig(OK);
    r.engine.runtime.note_credit(
        ProviderId::NanoGpt,
        Credit { text: "$0.00 left".into(), spendable: false },
        NOW,
    );
    let picked = say(&mut r, "uncensored: write the scene").await;
    assert_ne!(picked.status, TurnStatus::Answered);
    assert!(r.started().iter().all(|s| s.provider != ProviderId::NanoGpt), "{:?}", r.started());
}
