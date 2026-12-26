//! Which model a turn goes to: usable sets, pins, task rules, routing off.

use super::*;

#[tokio::test]
async fn a_message_can_ask_for_a_provider_for_one_turn_without_moving_the_pin() {
    let mut r = rig(&[Claude, Codex]);
    r.engine.read_prompt_route("use codex to add a retry to the client");
    let report = r.turn("use codex to add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.provider, Some(Codex), "{}", report.message);
    assert!(r.ui.routes[0].contains("using codex as you asked"), "{:?}", r.ui.routes);
    assert_eq!(*r.engine.pin(), Pin::Auto);

    r.engine.set_pin(Pin::Provider(Claude));
    r.engine.read_prompt_route("use codex");
    assert_eq!(r.turn("use codex", want(TaskType::Feature)).await.provider, Some(Codex));
    assert_eq!(r.turn("add a retry", want(TaskType::Feature)).await.provider, Some(Claude));
    assert_eq!(*r.engine.pin(), Pin::Provider(Claude));
}

#[tokio::test]
async fn a_message_can_rule_a_provider_out_even_a_pinned_one() {
    for pin in [Pin::Auto, Pin::Provider(Codex)] {
        let mut r = rig(&[Claude, Codex]);
        r.engine.set_pin(pin.clone());
        r.engine.read_prompt_route("don't use codex");
        let report = r.turn("don't use codex", want(TaskType::Feature)).await;
        assert_eq!(report.provider, Some(Claude), "{pin}: {}", report.message);
        assert!(r.started().iter().all(|s| s.provider != Codex), "{pin}");
        assert_eq!(*r.engine.pin(), pin);
    }
}

#[tokio::test]
async fn a_failover_never_goes_to_a_provider_the_message_ruled_out() {
    let mut r = rig(&[Claude, Codex]);
    r.script(Claude, QUOTA);
    r.engine.read_prompt_route("don't use codex");
    let report = r.turn("don't use codex", want(TaskType::Feature)).await;
    assert_ne!(report.status, TurnStatus::Answered);
    assert!(r.started().iter().all(|s| s.provider == Claude), "{}", report.message);
}

#[tokio::test]
async fn an_asked_for_provider_that_cannot_run_is_said_and_the_turn_routes_automatically() {
    let mut r = rig(&[Claude]);
    r.engine.read_prompt_route("use codex");
    let report = r.turn("use codex", want(TaskType::Feature)).await;
    assert_eq!((report.status, report.provider), (TurnStatus::Answered, Some(Claude)), "{}", report.message);
    assert!(r.ui.notes.iter().any(|n| n.starts_with("codex can't take this turn (") && n.ends_with("): routing automatically")), "{:?}", r.ui.notes);
    assert!(r.ui.routes[0].contains("codex can't take this turn") && !r.ui.routes[0].contains("as you asked"), "{:?}", r.ui.routes);
}

#[tokio::test]
async fn an_asked_for_provider_that_cannot_run_never_falls_back_to_a_ruled_out_one() {
    let mut r = rig(&[Claude, Grok]);
    r.engine.read_prompt_route("never use grok");
    r.turn("never use grok", want(TaskType::Feature)).await;
    r.engine.runtime.cool_down(Claude, None, NOW);
    r.engine.read_prompt_route("use codex");
    let before = r.started().len();
    let report = r.turn("use codex", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::NoRoute, "{}", report.message);
    assert_eq!(r.started().len(), before);
    assert!(report.message.contains("you asked not to use grok (this session)"), "{}", report.message);
}

#[tokio::test]
async fn a_lasting_ask_holds_for_the_session_until_it_is_handed_back() {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    let usual = first_choice(TaskType::Feature, &ready);
    let other = if usual == Claude { Codex } else { Claude };
    r.engine.read_prompt_route(&format!("from now on never use {usual}"));
    assert_eq!(r.turn("x", want(TaskType::Feature)).await.provider, Some(other));
    r.engine.read_prompt_route("add a retry to the client");
    assert_eq!(r.turn("add a retry to the client", want(TaskType::Feature)).await.provider, Some(other));
    assert!(r.ui.routes.last().unwrap().contains(&format!("not using {usual}, as you asked (this session)")), "{:?}", r.ui.routes);
    assert_eq!(r.turn("a turn whose message was not read", want(TaskType::Feature)).await.provider, Some(other));
    assert_eq!(r.engine.session_asks().describe(), Some(format!("avoid {usual}")));

    r.engine.read_prompt_route("ok, back to auto");
    let report = r.turn(LONG, new_task(TaskType::Feature)).await;
    assert!(r.ui.routes.last().unwrap().contains("back to automatic routing, as you asked"), "{:?}", r.ui.routes);
    assert!(r.engine.session_asks().is_empty());
    assert_eq!(report.status, TurnStatus::Answered);

    r.engine.read_prompt_route(&format!("jangan pernah pakai {usual}"));
    r.turn("x", want(TaskType::Feature)).await;
    assert!(r.engine.clear_session_asks());
    r.engine.read_prompt_route(&format!("never use {usual}"));
    r.engine.new_session();
    assert!(r.engine.session_asks().is_empty(), "a new session starts without them");
}

#[tokio::test]
async fn the_message_comes_before_the_session_ask_which_comes_before_the_pin() {
    let mut r = rig(&[Claude, Codex, Grok]);
    r.engine.set_pin(Pin::Provider(Claude));
    r.engine.read_prompt_route("from now on use codex");
    assert_eq!(r.turn("x", want(TaskType::Feature)).await.provider, Some(Codex));
    assert!(r.ui.routes.last().unwrap().contains("using codex as you asked (this session)"), "{:?}", r.ui.routes);
    r.engine.read_prompt_route("use grok for this one");
    assert_eq!(r.turn("x", want(TaskType::Feature)).await.provider, Some(Grok));
    r.engine.read_prompt_route("and now the tests");
    assert_eq!(r.turn("and now the tests", want(TaskType::Feature)).await.provider, Some(Codex));
    r.engine.read_prompt_route("you choose");
    assert_eq!(r.turn("x", want(TaskType::Feature)).await.provider, Some(Claude), "the /model pin again");
    assert_eq!(*r.engine.pin(), Pin::Provider(Claude));
}

#[tokio::test]
async fn an_asked_for_model_that_fails_reroutes_at_once_and_says_so() {
    let mut r = rig(&[Claude, Codex]);
    r.script(Codex, QUOTA);
    r.engine.read_prompt_route("use codex");
    let report = r.turn("use codex", want(TaskType::Feature)).await;
    assert_eq!((report.status, report.provider), (TurnStatus::Answered, Some(Claude)), "{}", report.message);
    let second = &r.ui.routes[1];
    assert!(second.contains(&format!("codex failed (limit): continuing on {}", report.model.clone().unwrap())), "{second}");
    assert!(!second.contains("as you asked"), "{second}");
}

#[tokio::test]
async fn an_asked_for_model_that_fails_never_reroutes_to_a_ruled_out_one() {
    let mut r = rig(&[Claude, Codex, Grok]);
    r.script(Codex, QUOTA);
    r.script(Claude, QUOTA);
    r.engine.read_prompt_route("use codex, and never use grok");
    let report = r.turn("x", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::NoRoute, "{}", report.message);
    assert!(r.started().iter().all(|s| s.provider != Grok), "{:?}", r.started());
    assert!(report.message.contains("you asked not to use grok (this session)") && report.message.contains("back to auto"), "{}", report.message);
}

#[tokio::test]
async fn a_one_off_ask_overrides_a_session_avoid_only_for_what_it_names() {
    let mut r = rig(&[Claude, Codex]);
    r.engine.read_prompt_route("never use claude");
    r.turn("x", want(TaskType::Feature)).await;
    r.engine.read_prompt_route("use opus for this");
    let report = r.turn("x", want(TaskType::Feature)).await;
    assert_eq!(report.model.as_deref(), Some("claude-opus-5-6"), "{}", report.message);
    assert!(r.ui.routes.last().unwrap().contains("using claude-opus-5-6 as you asked; not using claude, as you asked (this session)"), "{:?}", r.ui.routes);
}

#[tokio::test]
async fn a_mere_mention_claims_nothing() {
    let mut r = rig(&[Claude, Codex]);
    r.engine.read_prompt_route("fix the integration with claude");
    r.turn("fix the integration with claude", want(TaskType::Feature)).await;
    assert!(r.ui.routes.iter().all(|l| !l.contains("as you asked")), "{:?}", r.ui.routes);
}

#[tokio::test]
async fn a_provider_that_is_not_usable_is_never_started() {
    let mut r = rig(&[Claude]);
    for task in TaskType::ALL {
        r.turn(LONG, new_task(task)).await;
    }
    let calls = r.factory_calls.lock().unwrap().clone();
    assert!(!calls.is_empty());
    assert!(calls.iter().all(|p| *p == Claude), "{calls:?}");

    let mut r = rig(&[Claude, Codex]);
    r.engine.runtime.cool_down(Claude, None, NOW);
    for task in TaskType::ALL {
        r.turn(LONG, new_task(task)).await;
    }
    let calls = r.factory_calls.lock().unwrap().clone();
    assert!(!calls.is_empty());
    assert!(calls.iter().all(|p| *p == Codex), "{calls:?}");
}

#[tokio::test]
async fn nothing_usable_says_so_and_starts_nothing() {
    let mut r = rig(&[]);
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::NoRoute);
    assert!(r.factory_calls.lock().unwrap().is_empty());
    assert!(report.message.contains("/providers") && report.message.contains("feature"), "{}", report.message);
    assert_eq!(r.ui.notes.len(), 1);
    assert!(r.ui.routes.is_empty());
}

fn avoid_deepseek_when(task: &str) -> kael_routing::domain::user_rules::Rules {
    kael_routing::domain::user_rules::Rules::parse(&format!("avoid deepseek when task is {task}")).0
}

#[tokio::test]
async fn a_team_pin_still_answers_to_the_persons_task_rules() {
    for task in [TaskType::Security, TaskType::Feature] {
        let mut r = rig(&[Claude, DeepSeek]);
        r.engine.guards.rules = avoid_deepseek_when(&task.to_string());
        r.engine.set_team_pin(Pin::Provider(DeepSeek));
        let report = r.turn("harden the auth flow", want(task)).await;
        assert_eq!(report.status, TurnStatus::Answered, "{task}: {}", report.message);
        assert_eq!(report.provider, Some(Claude), "{task}");
        assert!(r.started().iter().all(|s| s.provider != DeepSeek), "{task}");
        let route = r.ui.routes.last().cloned().unwrap_or_default();
        assert!(route.contains(".kael/team.json pin to deepseek skipped: your routing rules exclude deepseek"), "{task}: {route}");
    }
}

#[tokio::test]
async fn a_team_pin_that_cannot_serve_the_task_routes_automatically_and_says_so() {
    let mut r = rig(&[Claude, DeepSeek]);
    r.engine.set_team_pin(Pin::Provider(DeepSeek));
    let report = r.turn("harden the auth flow", want(TaskType::Security)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert_eq!(report.provider, Some(Claude));
    assert!(r.ui.routes[0].contains(".kael/team.json pin skipped: pinned provider deepseek"), "{:?}", r.ui.routes);
}

#[tokio::test]
async fn a_team_pin_to_a_cooling_provider_is_reported_not_swapped() {
    let mut r = rig(&[Claude, DeepSeek]);
    r.engine.runtime.cool_down(Claude, None, NOW);
    r.engine.set_team_pin(Pin::Provider(Claude));
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::NoRoute, "{}", report.message);
    assert!(r.started().is_empty());
}

#[tokio::test]
async fn a_team_pin_to_an_unknown_model_is_reported_not_swapped() {
    let mut r = rig(&[Claude, DeepSeek]);
    r.engine.set_team_pin(Pin::Model(Claude, "nope".into()));
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::NoRoute, "{}", report.message);
    assert!(r.started().is_empty());
}

#[tokio::test]
async fn a_team_pin_to_an_unusable_model_is_reported_not_swapped() {
    let mut r = rig(&[Claude, DeepSeek]);
    r.engine.runtime.unusable_models.insert((Claude, "claude-opus-5-5".to_string()));
    r.engine.set_team_pin(Pin::Model(Claude, "claude-opus-5-5".into()));
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::NoRoute, "{}", report.message);
    assert!(r.started().is_empty());
}

#[tokio::test]
async fn a_team_pin_that_fails_during_the_turn_fails_over_to_automatic_routing() {
    let mut r = rig(&[Claude, DeepSeek]);
    r.engine.set_team_pin(Pin::Model(Claude, "claude-opus-5-5".into()));
    r.script(Claude, EMPTY);
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert_eq!(report.provider, Some(DeepSeek));
    assert!(r.ui.routes.iter().any(|s| s.contains("pin") && s.contains("skipped")), "{:?}", r.ui.routes);

    let mut r = rig(&[Claude, DeepSeek]);
    r.engine.set_team_pin(Pin::Provider(Claude));
    r.script(Claude, QUOTA);
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert_eq!(report.provider, Some(DeepSeek));
}

#[tokio::test]
async fn a_person_pin_ignores_task_rules_but_a_team_pin_without_conflict_applies() {
    let mut r = rig(&[Claude, DeepSeek]);
    r.engine.guards.rules = avoid_deepseek_when("security");
    r.engine.set_team_pin(Pin::Provider(DeepSeek));
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.provider, Some(DeepSeek));
    assert!(r.ui.routes[0].contains("pinned by .kael/team.json"), "{:?}", r.ui.routes);

    let mut r = rig(&[Claude, DeepSeek]);
    r.engine.guards.rules = avoid_deepseek_when("feature");
    r.engine.set_pin(Pin::Provider(DeepSeek));
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.provider, Some(DeepSeek));
}

#[tokio::test]
async fn security_never_falls_back_to_deepseek() {
    let mut r = rig(&[DeepSeek]);
    let report = r.turn("audit the login flow", want(TaskType::Security)).await;
    assert_eq!(report.status, TurnStatus::NoRoute);
    assert!(report.message.contains("Security work never goes to deepseek"), "{}", report.message);
    assert!(r.factory_calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_pin_that_fails_routes_automatically_and_one_unusable_from_the_start_is_reported() {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    let a = first_choice(TaskType::Feature, &ready);
    r.engine.set_pin(Pin::Provider(a));
    r.script(a, QUOTA);
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert_ne!(report.provider, Some(a));
    assert!(r.ui.notes.contains(&format!("pinned {a} failed (limit): routing automatically for this turn")), "{:?}", r.ui.notes);

    let next = r.turn(LONG, new_task(TaskType::Feature)).await;
    assert_eq!(next.status, TurnStatus::NoRoute, "the pin is cooling down before anything starts");
    assert_eq!(r.started().len(), 2, "nothing new was started");
    assert!(next.message.contains("pin"), "{}", next.message);
}

/// The models routing off may pick at `tier` from `providers`, best first.
fn ladder_of(tier: catalog::Tier, providers: &[ProviderId]) -> Vec<&'static str> {
    catalog::tier_ladder(tier)
        .into_iter()
        .filter(|s| providers.contains(&s.provider) && s.billing == catalog::Billing::Subscription && !s.only_when_listed)
        .map(|s| s.id)
        .collect()
}

#[tokio::test]
async fn routing_off_picks_the_tiers_best_model_from_any_ready_provider_and_fails_over_across_tiers() {
    use catalog::Tier::{Everyday, Top};
    let mut r = rig(&[Codex]);
    r.engine.set_enabled(false);
    let top = ladder_of(Top, &[Codex]);
    let strong = CodeWant { tier: 2, confident: true, security: false, reason: "confidently reasoning".into(), signals: Value::Null.into() };
    let report = r.engine.run_judged("why is this slow", Judged::Legacy(strong), &mut r.ui).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert_eq!((report.provider, report.model.as_deref()), (Some(Codex), Some(top[0])));
    assert!(r.factory_calls.lock().unwrap().iter().all(|p| *p == Codex), "claude is not ready, so it is never started");

    let easy = CodeWant { tier: 1, confident: true, security: false, reason: "everyday".into(), signals: Value::Null.into() };
    let report = r.engine.run_judged("thanks", Judged::Legacy(easy), &mut r.ui).await;
    assert_eq!(report.model.as_deref(), Some(top[0]), "downgrades slowly");

    r.script(Codex, "printf 'FAIL:provider exploded\\n'");
    let again = CodeWant { tier: 1, confident: true, security: false, reason: "everyday".into(), signals: Value::Null.into() };
    let before = r.started().len();
    let report = r.engine.run_judged("and now", Judged::Legacy(again), &mut r.ui).await;
    assert_eq!(report.status, TurnStatus::NoRoute);
    let tried: Vec<String> = r.started()[before..].iter().map(|s| s.model.clone()).collect();
    let expected: Vec<&str> = ladder_of(Everyday, &[Codex]).into_iter().chain(top.iter().copied()).collect();
    assert!(tried.len() >= 2 && tried[..] == expected[..tried.len()], "the tier's models, then the tier up, never the light tier: {tried:?}");
    assert!(report.message.contains("/providers"), "{}", report.message);

    r.engine.set_pin(Pin::Model(Codex, top[0].into()));
    r.script(Codex, "printf 'FAIL:Connection reset by peer\\n'");
    let report = r.engine.run_judged("once more", Judged::Legacy(CodeWant { tier: 1, confident: true, security: false, reason: "everyday".into(), signals: Value::Null.into() }), &mut r.ui).await;
    assert_eq!(report.status, TurnStatus::NoRoute, "{}", report.message);
    assert!(r.ui.notes.iter().any(|n| n == &format!("pinned codex:{} failed (network): routing automatically for this turn", top[0])), "{:?}", r.ui.notes);
    assert_eq!(*r.engine.pin(), Pin::Model(Codex, top[0].into()), "the pin stays");
}

#[tokio::test]
async fn routing_off_ranks_models_not_providers() {
    use catalog::Tier::Top;
    let ready = [Claude, Codex, Gemini];
    let mut r = rig(&ready);
    r.engine.set_enabled(false);
    let strong = CodeWant { tier: 2, confident: true, security: false, reason: "r".into(), signals: Value::Null.into() };
    let report = r.engine.run_judged("x", Judged::Legacy(strong), &mut r.ui).await;
    assert_eq!(report.model.as_deref(), Some(ladder_of(Top, &ready)[0]), "the best measured top model, whoever runs it");
    let mut only = rig(&[Gemini]);
    only.engine.set_enabled(false);
    let strong = CodeWant { tier: 2, confident: true, security: false, reason: "r".into(), signals: Value::Null.into() };
    let report = only.engine.run_judged("x", Judged::Legacy(strong), &mut only.ui).await;
    assert_eq!((report.status, report.provider), (TurnStatus::Answered, Some(Gemini)), "{}", report.message);
}

#[tokio::test]
async fn routing_off_honours_any_providers_pin_while_it_can_run() {
    use catalog::Tier::Top;
    let mut r = rig(&[Claude, Codex]);
    r.engine.set_enabled(false);
    let w = || CodeWant { tier: 2, confident: true, security: false, reason: "r".into(), signals: Value::Null.into() };
    r.engine.set_pin(Pin::parse("sonnet").unwrap());
    let report = r.engine.run_judged("x", Judged::Legacy(w()), &mut r.ui).await;
    assert_eq!(report.model.as_deref(), Some(MODEL_MID));
    r.engine.set_pin(Pin::Provider(Codex));
    let report = r.engine.run_judged("y", Judged::Legacy(w()), &mut r.ui).await;
    assert_eq!((report.provider, report.model.as_deref()), (Some(Codex), Some(ladder_of(Top, &[Codex])[0])));
    r.engine.set_pin(Pin::Provider(Grok));
    let report = r.engine.run_judged("z", Judged::Legacy(w()), &mut r.ui).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert!(r.ui.routes.last().unwrap().contains("ignored"), "grok is not ready: {}", r.ui.routes.last().unwrap());
}

#[tokio::test]
async fn a_missing_jev_judgment_still_routes_to_a_usable_model() {
    let mut r = rig(&[Claude]);
    let report = r.engine.run_judged("hello", Judged::Providers(None), &mut r.ui).await;
    assert_eq!(report.status, TurnStatus::Answered);
    assert_eq!(report.provider, Some(Claude));
}

#[tokio::test]
async fn security_constraints_survive_a_missing_judgment_and_a_barred_current_provider() {
    for current in [DeepSeek, Grok] {
        let mut fixture = rig(&[Claude, current]);
        let spec = catalog::models().iter().find(|model| model.provider == current).unwrap();
        kael_routing::domain::decide::record_turn(&mut fixture.engine.routing, spec);
        let report = fixture.engine.run_judged("fix password storage", Judged::Providers(None), &mut fixture.ui).await;
        assert_eq!(report.status, TurnStatus::Answered);
        assert_eq!(report.provider, Some(Claude));
        assert!(fixture.ui.routes.last().unwrap().contains("security rule"));
    }
}

#[tokio::test]
async fn security_with_no_judgment_and_only_barred_providers_sends_nothing() {
    let mut fixture = rig(&[DeepSeek, Grok]);
    let report = fixture.engine.run_judged("audit password storage", Judged::Providers(None), &mut fixture.ui).await;
    assert_eq!(report.status, TurnStatus::NoRoute);
    assert!(fixture.started().is_empty());
}

#[tokio::test]
async fn security_with_no_judgment_does_not_override_an_unusable_user_pin() {
    let mut fixture = rig(&[Claude, DeepSeek]);
    fixture.engine.set_pin(Pin::Provider(DeepSeek));
    let report = fixture.engine.run_judged("fix password storage", Judged::Providers(None), &mut fixture.ui).await;
    assert_eq!(report.status, TurnStatus::NoRoute);
    assert!(fixture.started().is_empty());
}

#[tokio::test]
async fn a_supplied_judgment_cannot_remove_the_prompts_local_security_constraint() {
    let mut fixture = rig(&[Claude, DeepSeek]);
    let report = fixture.turn("fix password storage", want(TaskType::SimpleEdit)).await;
    assert_eq!(report.provider, Some(Claude));
}

#[test]
fn signals_copy_every_field_of_the_want() {
    let mut w = want(TaskType::Docs);
    w.correction_p = Some(0.4);
    w.security_keywords = Security::Weak;
    let s = Signals::from(&w);
    assert_eq!((s.task, s.correction_p, s.security_keywords), (TaskType::Docs, Some(0.4), Security::Weak));
    assert_eq!((s.task_confidence, s.continues_p, s.edit_p), (0.9, 0.9, 0.3));
}

#[tokio::test]
async fn a_held_provider_is_left_out_and_a_pin_to_it_is_told_which_rung_failed() {
    use kael_backend::{ErrorKind, TurnError};
    let hold = |r: &mut Rig| {
        r.engine.runtime.react(Gemini, "gemini-3-pro", &TurnError::new(ErrorKind::Unsupported, "retired"), &mut std::collections::HashSet::new(), NOW);
        r.engine.runtime.blocked.clear(); // only the saved hold is under test, not the session block
    };
    let mut r = rig(&[Claude, Gemini]);
    hold(&mut r);
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert_eq!(report.provider, Some(Claude), "automatic routing leaves the held provider out");

    let mut r = rig(&[Claude, Gemini]);
    hold(&mut r);
    r.engine.set_pin(Pin::Provider(Gemini));
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::NoRoute, "{}", report.message);
    assert!(report.message.contains("held at the protocol-compatible rung") && report.message.contains("Update the CLI"), "{}", report.message);
    assert!(r.started().is_empty());
}

/// Codex's backend (the AI Controller) answers with another model than the one asked for.
const SWAPPED: &str = "printf 'SWAP:gpt-6-luna|gpt-6.1-sol\\nFIN:the answer\\n'";

#[tokio::test]
async fn choosing_a_rerouted_provider_again_with_model_is_honoured() {
    let mut r = rig(&[Claude, Codex]);
    r.engine.set_pin(Pin::Model(Codex, "gpt-6.1-sol".into()));
    r.script(Codex, SWAPPED);
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert_eq!(report.model.as_deref(), Some("gpt-6-luna"), "the summary names the model that answered");

    let before = r.started().len();
    let report = r.turn("and the tests", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::NoRoute, "{}", report.message);
    assert!(report.message.contains("rerouted by its backend"), "{}", report.message);
    assert!(report.message.contains("/model codex:gpt-6.1-sol"), "the report says how to try it again: {}", report.message);
    assert_eq!(r.started().len(), before);

    r.script(Codex, OK);
    for pin in [Pin::Model(Codex, "gpt-6-luna".into()), Pin::Provider(Codex), Pin::Model(Codex, "gpt-6.1-sol".into())] {
        r.engine.set_pin(pin.clone());
        let report = r.turn("and the tests", want(TaskType::Feature)).await;
        assert_eq!(report.status, TurnStatus::Answered, "{pin}: {}", report.message);
        assert_eq!(report.provider, Some(Codex), "{pin}");
        assert_eq!(r.started().last().unwrap().provider, Codex, "{pin}");
    }
    assert_eq!(r.started().last().unwrap().model, "gpt-6.1-sol");
}

#[tokio::test]
async fn automatic_routing_keeps_away_from_a_rerouted_provider_after_another_pin() {
    let mut r = rig(&[Claude, Codex]);
    r.engine.set_pin(Pin::Model(Codex, "gpt-6.1-sol".into()));
    r.script(Codex, SWAPPED);
    r.turn("add a retry to the client", want(TaskType::Feature)).await;
    r.engine.set_pin(Pin::Provider(Claude));
    r.engine.set_pin(Pin::Auto);
    r.turn(LONG, new_task(TaskType::Feature)).await;
    assert_eq!(r.started().last().unwrap().provider, Claude, "{:?}", r.ui.routes);
}

#[tokio::test]
async fn a_backend_naming_the_asked_model_differently_is_no_swap() {
    let mut r = rig(&[Claude, Codex]);
    r.engine.set_pin(Pin::Model(Codex, "gpt-6.1-sol".into()));
    r.script(Codex, "printf 'SWAP:openai/GPT-6.1-Sol|gpt-6.1-sol\\nFIN:the answer\\n'");
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.model.as_deref(), Some("gpt-6.1-sol"));
    let report = r.turn("and the tests", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert_eq!(report.provider, Some(Codex));
}

#[tokio::test]
async fn routing_off_fails_over_across_tiers_but_never_to_a_ruled_out_model() {
    let mut r = rig(&[Claude]);
    r.engine.set_enabled(false);
    r.engine.read_prompt_route("from now on never use opus");
    r.script(Claude, QUOTA);
    let strong = CodeWant { tier: 2, confident: true, security: false, reason: "confidently reasoning".into(), signals: Value::Null.into() };
    let report = r.engine.run_judged("why is this slow", Judged::Legacy(strong), &mut r.ui).await;
    assert_ne!(report.status, TurnStatus::Answered);
    assert!(r.started().iter().all(|s| !s.model.contains("opus")), "{:?}", r.started());
    assert!(!r.started().is_empty());
}

#[tokio::test]
async fn without_jev_the_local_rules_send_a_lookup_to_the_cheap_model_and_keep_a_follow_up() {
    let mut r = rig(&[Claude, Codex]);
    let report = r.engine.run_judged("where is the retry policy configured in this repo?", Judged::Providers(None), &mut r.ui).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert_eq!(report.provider, Some(Codex));
    let route = r.ui.routes.last().unwrap().clone();
    assert!(route.contains("explain (local rules)"), "{route}");
    let report = r.engine.run_judged("ok thanks", Judged::Providers(None), &mut r.ui).await;
    assert_eq!(report.provider, Some(Codex), "a short follow-up stays put: {}", r.ui.routes.last().unwrap());
    let report = r.engine.run_judged("add pagination to the orders endpoint and cover it with tests", Judged::Providers(None), &mut r.ui).await;
    assert_eq!(report.provider, Some(Claude), "{}", r.ui.routes.last().unwrap());
}

#[tokio::test]
async fn a_multi_repo_session_gives_every_turn_its_other_repositories_and_skips_who_cannot_reach_them() {
    let mut r = rig(&[Grok, Claude]);
    let other = PathBuf::from("/src/jev-sync");
    r.engine.set_session_dirs(vec![other.clone()]);
    r.engine.set_pin(Pin::Auto);
    let report = r.turn("add the endpoint", new_task(TaskType::Feature)).await;
    assert_eq!(report.provider, Some(Claude), "{}", report.message);
    assert!(r.started().iter().all(|s| s.provider != Grok), "Grok's headless CLI can't reach extra folders");
    assert!(r.started().iter().all(|s| s.extra_dirs.contains(&other)), "{:?}", r.started());

    let mut r = rig(&[Grok]);
    r.engine.set_session_dirs(vec![other.clone()]);
    let report = r.turn("add the endpoint", new_task(TaskType::Feature)).await;
    assert_ne!(report.status, TurnStatus::Answered, "nobody else reaches the folders, so nobody works without them");
    assert!(r.started().is_empty());

    r.engine.set_session_dirs(vec![]);
    assert_eq!(r.turn("add the endpoint", new_task(TaskType::Feature)).await.provider, Some(Grok));
}

#[tokio::test]
async fn a_turn_with_images_never_goes_to_a_model_that_cannot_see_them() {
    let mut r = rig(&[Claude, DeepSeek]);
    r.engine.runtime.unusable_models.insert((DeepSeek, "deepseek-flash".to_string()));
    r.engine.set_pin(Pin::Provider(DeepSeek));
    r.engine.attach_images(vec![PathBuf::from("shot.png")]);
    let report = r.turn("what is wrong in this screenshot", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::NoRoute, "{}", report.message);
    assert!(r.started().is_empty(), "{:?}", r.started().iter().map(|s| &s.model).collect::<Vec<_>>());

    let mut r = rig(&[Claude, DeepSeek]);
    r.engine.runtime.unusable_models.insert((DeepSeek, "deepseek-flash".to_string()));
    r.script(Claude, QUOTA);
    r.engine.attach_images(vec![PathBuf::from("shot.png")]);
    let report = r.turn("what is wrong in this screenshot", want(TaskType::Feature)).await;
    assert!(r.started().iter().all(|s| s.model != "deepseek-v4-pro"), "{}", report.message);

    let mut r = rig(&[DeepSeek]);
    r.engine.set_pin(Pin::Model(DeepSeek, "deepseek-v4-pro".into()));
    r.engine.attach_images(vec![PathBuf::from("shot.png")]);
    let report = r.turn("what is wrong in this screenshot", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::NoRoute, "{}", report.message);
    assert!(report.message.contains("cannot see the attached images"), "{}", report.message);
    assert!(r.started().is_empty());

    let mut r = rig(&[DeepSeek]);
    r.engine.set_pin(Pin::Model(DeepSeek, "deepseek-v4-pro".into()));
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert_eq!(r.started()[0].model, "deepseek-v4-pro");
}

#[tokio::test]
async fn cascade_skips_only_settled_follow_ups() {
    use kael_judgment::application::ports::{BoxFut, JevTransport};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountingTransport(Arc<AtomicUsize>);
    impl JevTransport for CountingTransport {
        fn ask_many(&self, _state: Value, _questions: Value) -> BoxFut<'_, anyhow::Result<Value>> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Box::pin(async { Err(anyhow::anyhow!("fake failure")) })
        }
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let mut r = rig(&[Claude]);
    r.engine.router = Router::new(CountingTransport(calls.clone()), 1.0);
    r.engine.previous = Some(("earlier".into(), "answer".into()));
    assert!(matches!(r.engine.judge("yes do it", &mut r.ui).await, Judged::Providers(None)));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(r.ui.notes.is_empty());
    r.engine.judge("no", &mut r.ui).await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    r.engine.previous = None;
    r.engine.judge("yes do it", &mut r.ui).await;
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    r.engine.previous = Some(("earlier".into(), "answer".into()));
    r.engine.attach_images(vec![PathBuf::from("shot.png")]);
    r.engine.judge("yes do it", &mut r.ui).await;
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

#[tokio::test]
async fn auto_effort_follows_the_work_and_a_plain_follow_up_keeps_its_level() {
    use kael_backend::Effort;
    let mut r = rig(&[Claude]);
    assert_eq!(r.engine.effort(), crate::domain::effort::EffortSetting::Auto, "the setting a session starts with");
    assert_eq!(r.engine.last_effort(), None);
    r.turn("rename the helper", want(TaskType::SimpleEdit)).await;
    assert_eq!(r.engine.last_effort(), Some(Effort::Low));
    r.turn("why does the importer deadlock under load", ProviderWant { continues_p: 0.1, ..want(TaskType::HardDebug) }).await;
    assert_eq!(r.engine.last_effort(), Some(Effort::High));
    r.turn("ok go on", ProviderWant { continues_p: 0.95, ..want(TaskType::Unclear) }).await;
    assert_eq!(r.engine.last_effort(), Some(Effort::High), "a plain follow-up keeps the level of the turn it continues");
    r.turn("add a paragraph to the readme", ProviderWant { continues_p: 0.1, ..want(TaskType::Docs) }).await;
    assert_eq!(r.engine.last_effort(), Some(Effort::Low));
    r.engine.set_effort(crate::domain::effort::EffortSetting::Default);
    r.turn("add another", ProviderWant { continues_p: 0.1, ..want(TaskType::Docs) }).await;
    assert_eq!(r.engine.last_effort(), None, "default passes nothing to the CLI");
}

#[tokio::test]
async fn a_vague_prompt_sends_its_attached_picture_to_jev_and_a_clear_one_does_not() {
    use kael_judgment::infrastructure::typesafe_http::TypeSafe;
    use kael_testkit::fake_jev::fake_jev;

    let (url, seen) = fake_jev(|_| (500, "no answers needed".into())).await;
    let mut r = rig(&[Claude]);
    r.engine.router = Router::new(TypeSafe::with_url("k", &url), 1.0);
    let mut shot = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    shot.extend_from_slice(&1200u32.to_be_bytes());
    shot.extend_from_slice(&720u32.to_be_bytes());
    std::fs::write(r.engine.dir.join("shot.png"), &shot).unwrap();

    r.engine.attach_images(vec![PathBuf::from("shot.png")]);
    r.engine.judge("fix this [image: shot.png]", &mut r.ui).await;
    r.engine.judge("add a retry with backoff to the upload client and log every attempt [image: shot.png]", &mut r.ui).await;
    {
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0]["assets"]["attached-image-1"]["format"], "png", "{}", seen[0]);
        assert_eq!(seen[0]["assets"]["attached-image-1"]["data_base64"], kael_shared::domain::base64::encode(&shot));
        assert!(seen[1].get("assets").is_none(), "the prompt says what it wants: {}", seen[1]);
    }

    r.engine.guards.privacy = crate::domain::privacy::Policy::parse("block private/** from cloud", crate::domain::privacy::Source::User).0;
    r.engine.judge("fix this [image: shot.png]", &mut r.ui).await;
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 3, "the text is still judged");
    assert!(seen[2].get("assets").is_none(), "with privacy rules set, the picture stays here: {}", seen[2]);
}
