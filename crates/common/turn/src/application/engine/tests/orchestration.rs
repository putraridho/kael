//! A planner with the delegate tool for a multi-part top route.

use super::*;


/// A multi-part request: Jev's `multi_part` is above the cutoff.
fn multi(task: TaskType) -> ProviderWant {
    ProviderWant { orchestration: kael_judgment::domain::orchestration::Orchestration::new(0.9, 0.1), continues_p: 0.1, ..want(task) }
}

pub(super) fn orchestrating(mut r: Rig) -> Rig {
    let setup = Setup { bin: Some(PathBuf::from("/bin/delegate_mcp")), config_dir: std::env::temp_dir(), gate: Default::default(), call_back: false, grill: Default::default(), asked: Vec::new() };
    r.engine = r.engine.with_orchestrate(true).with_orch_setup(Some(setup));
    r
}

#[tokio::test]
async fn orchestration_is_off_by_default_even_for_a_multi_part_top_route() {
    let mut r = rig(&[Claude, Codex]);
    assert!(!r.engine.orchestrate());
    let report = r.turn("rebuild the whole importer", multi(TaskType::Review)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    assert!(r.attached.lock().unwrap().is_empty());
    assert!(r.ui.routes.iter().all(|l| !l.contains("orchestrat")), "{:?}", r.ui.routes);
    assert!(!r.started()[0].prompt.contains("orchestration"));
}

#[tokio::test]
async fn a_multi_part_top_route_runs_on_a_planner_with_the_delegate_tool() {
    let mut r = orchestrating(rig(&[Claude, Codex]));
    let report = r.turn("rebuild the whole importer", multi(TaskType::Review)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    let started = r.started();
    let top = started[0].provider;
    assert!(matches!(top, Claude | Codex));
    assert!(find(top, &started[0].model).is_some_and(|m| m.tier == catalog::Tier::Top), "{}", started[0].model);
    let attached = r.attached.lock().unwrap().clone();
    assert_eq!(attached.len(), 1);
    assert_eq!(attached[0].0, top);
    assert_eq!(attached[0].1.name, "kael");
    assert!(started[0].prompt.contains("rebuild the whole importer"));
    assert!(r.ui.routes[0].contains("orchestrating") && r.ui.routes[0].contains("Jev picks the workers"), "{:?}", r.ui.routes);
}

#[tokio::test]
async fn with_require_top_off_a_multi_part_everyday_route_is_planned_by_a_top_model() {
    let mut r = orchestrating(rig(&[Claude, Codex]));
    let loose = Setup { bin: Some(PathBuf::from("/bin/delegate_mcp")), config_dir: std::env::temp_dir(), gate: GateSettings { cutoff: 0.7, require_top: false }, call_back: false, grill: Default::default(), asked: Vec::new() };
    r.engine = r.engine.with_orch_setup(Some(loose));
    r.turn("add the endpoint, the page and the docs", multi(TaskType::Feature)).await;
    let started = r.started();
    assert!(find(started[0].provider, &started[0].model).is_some_and(|m| m.tier == catalog::Tier::Top), "{}", started[0].model);
    assert_eq!(r.attached.lock().unwrap().len(), 1);
    assert!(r.ui.routes[0].contains("orchestrating"), "{:?}", r.ui.routes);
}

#[tokio::test]
async fn by_default_orchestration_needs_both_multi_part_and_a_top_route() {
    let mut r = orchestrating(rig(&[Claude, Codex]));
    r.turn("add the endpoint, the page and the docs", multi(TaskType::Feature)).await;
    r.turn("why does this deadlock", ProviderWant { continues_p: 0.1, ..want(TaskType::Review) }).await;
    assert!(r.attached.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_planner_is_never_a_provider_without_mcp_support() {
    let avail = vec![
        Availability { models: Some(vec!["gemini-4-argon".into()]), ..availability(Gemini, State::Ready) },
        availability(Claude, State::Ready),
    ];
    let mut r = orchestrating(rig_serving(std::env::temp_dir(), avail, OK));
    let report = r.turn("rebuild the whole importer", multi(TaskType::Review)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    assert_eq!(r.started()[0].provider, Claude, "the planner is the best Top model that can take the tool");
    assert_eq!(r.attached.lock().unwrap()[0].0, Claude);
    assert!(r.ui.routes[0].contains("antigravity cannot take the delegate tool"), "{:?}", r.ui.routes);
}

#[tokio::test]
async fn with_no_planner_available_the_turn_runs_normally_and_says_why() {
    let mut r = orchestrating(rig(&[Gemini]));
    let report = r.turn("rebuild the whole importer", multi(TaskType::Review)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    assert_eq!(r.started()[0].provider, Gemini);
    assert!(r.attached.lock().unwrap().is_empty());
    assert!(r.ui.routes[0].contains("orchestration skipped") && r.ui.routes[0].contains("cannot take the delegate tool"), "{:?}", r.ui.routes);
}

#[tokio::test]
async fn a_missing_delegate_binary_skips_orchestration_with_a_reason() {
    let mut r = rig(&[Claude, Codex]);
    r.engine = r.engine.with_orchestrate(true).with_orch_setup(None);
    r.turn("rebuild the whole importer", multi(TaskType::Review)).await;
    assert!(r.attached.lock().unwrap().is_empty());
    assert!(r.ui.routes[0].contains("orchestration skipped") && r.ui.routes[0].contains("delegate_mcp"), "{:?}", r.ui.routes);
}

#[tokio::test]
async fn a_pinned_provider_without_mcp_support_is_not_overridden_by_orchestration() {
    let mut r = orchestrating(rig(&[Gemini, Claude]));
    r.engine.set_pin(Pin::Provider(Gemini));
    r.turn("rebuild the whole importer", multi(TaskType::Review)).await;
    assert_eq!(r.started()[0].provider, Gemini, "a pin is never swapped");
    assert!(r.attached.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_mcp_config_file_for_claude_code_is_written_before_the_planner_starts() {
    let dir = std::env::temp_dir().join(format!("jev-turn-mcp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut r = rig(&[Claude]);
    let setup = Setup { bin: Some(PathBuf::from("/bin/delegate_mcp")), config_dir: dir.clone(), gate: Default::default(), call_back: false, grill: Default::default(), asked: Vec::new() };
    r.engine = r.engine.with_orchestrate(true).with_orch_setup(Some(setup));
    r.turn("rebuild the whole importer", multi(TaskType::Review)).await;
    let path = r.attached.lock().unwrap()[0].1.config_path.clone();
    assert!(path.starts_with(&dir));
    let json: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(json["mcpServers"]["kael"]["command"], "/bin/delegate_mcp");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test]
async fn workers_are_told_what_the_person_ruled_out() {
    let mut r = orchestrating(rig(&[Claude, Codex]));
    r.engine.read_prompt_route("from now on never use claude");
    let report = r.turn("rebuild the whole importer", multi(TaskType::Review)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert!(r.started().iter().all(|s| s.provider != Claude));
    let attached = r.attached.lock().unwrap().clone();
    assert_eq!(attached.len(), 1, "a turn that rules something out is still orchestrated");
    let args = &attached[0].1.args;
    let avoid = args.iter().position(|a| a == "--avoid").map(|at| args[at + 1].clone()).unwrap_or_default();
    assert!(avoid.split(',').any(|m| m == "claude:claude-sonnet-5-5") && avoid.split(',').any(|m| m == "antigravity:claude-opus-5-5-high"), "{avoid}");
    assert!(avoid.split(',').any(|m| m == "codex:claude-sonnet-5-5"), "{avoid}");
    assert!(!avoid.contains("codex:gpt-"), "{avoid}");
}

#[tokio::test]
async fn a_swarm_prompt_orchestrates_wide_with_delegate_mcp_even_when_orchestrate_is_off() {
    let mut r = rig(&[Claude, Codex]);
    let setup = Setup { bin: Some(PathBuf::from("/bin/delegate_mcp")), config_dir: std::env::temp_dir(), gate: Default::default(), call_back: false, grill: Default::default(), asked: Vec::new() };
    r.engine = r.engine.with_orchestrate(false).with_orch_setup(Some(setup));
    let report = r.turn("swarm: rename this field everywhere", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    let started = r.started();
    let top = started[0].provider;
    assert!(matches!(top, Claude | Codex));
    assert!(find(top, &started[0].model).is_some_and(|m| m.tier == catalog::Tier::Top), "{}", started[0].model);
    let attached = r.attached.lock().unwrap().clone();
    assert_eq!(attached.len(), 1);
    assert_eq!(attached[0].0, top);
    assert_eq!(attached[0].1.name, "kael");
    assert!(started[0].prompt.contains("[swarm]") && started[0].prompt.contains("messaging: true"), "{}", started[0].prompt);
    assert!(r.ui.routes[0].contains("swarming") && r.ui.routes[0].contains("Jev picks the workers"), "{:?}", r.ui.routes);
}

#[tokio::test]
async fn asking_for_two_agents_gets_the_delegate_tool_past_the_gate_but_not_past_orchestrate_off() {
    let prompt = "do the loop work of 2 agents, check and fix. break the loop when quality agent accept the final result.";
    let setup = || Setup { bin: Some(PathBuf::from("/bin/delegate_mcp")), config_dir: std::env::temp_dir(), gate: Default::default(), grill: Default::default(), call_back: false, asked: Vec::new() };
    let mut r = rig(&[Claude, Codex]);
    r.engine = r.engine.with_orchestrate(true).with_orch_setup(Some(setup()));
    let report = r.turn(prompt, want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    let started = r.started();
    assert!(find(started[0].provider, &started[0].model).is_some_and(|m| m.tier == catalog::Tier::Top), "{}", started[0].model);
    assert_eq!(r.attached.lock().unwrap().len(), 1, "no gate judgment, yet the tool is attached");
    assert!(started[0].prompt.starts_with("[team]") && started[0].prompt.contains(prompt), "{}", started[0].prompt);
    assert!(!started[0].prompt.contains("[swarm]"));
    assert!(r.ui.routes[0].contains("a team, as asked"), "{:?}", r.ui.routes);

    let mut off = rig(&[Claude, Codex]);
    off.engine = off.engine.with_orchestrate(false).with_orch_setup(Some(setup()));
    off.turn(prompt, want(TaskType::Feature)).await;
    assert!(off.attached.lock().unwrap().is_empty(), "/orchestrate off is kept for a team");
}

#[tokio::test]
async fn a_swarm_prompt_works_on_codex_without_claude() {
    let mut r = rig(&[Codex]);
    let setup = Setup { bin: Some(PathBuf::from("/bin/delegate_mcp")), config_dir: std::env::temp_dir(), gate: Default::default(), call_back: false, grill: Default::default(), asked: Vec::new() };
    r.engine = r.engine.with_orchestrate(false).with_orch_setup(Some(setup));
    let report = r.turn("swarm this refactor", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    let started = r.started();
    assert_eq!(started[0].provider, Codex);
    assert!(find(Codex, &started[0].model).is_some_and(|m| m.tier == catalog::Tier::Top), "{}", started[0].model);
    assert_eq!(r.attached.lock().unwrap()[0].0, Codex);
    assert!(started[0].prompt.contains("[swarm]") && started[0].prompt.contains("messaging: true"));
}

#[tokio::test]
async fn swarm_stays_off_in_plan_mode_and_docker_swarm_is_ignored() {
    let mut r = rig(&[Claude, Codex]);
    let setup = Setup { bin: Some(PathBuf::from("/bin/delegate_mcp")), config_dir: std::env::temp_dir(), gate: Default::default(), call_back: false, grill: Default::default(), asked: Vec::new() };
    r.engine = r.engine.with_orchestrate(false).with_orch_setup(Some(setup));
    r.engine.set_mode(kael_approval::domain::mode::Mode::Plan);
    r.turn("swarm this refactor", want(TaskType::Feature)).await;
    assert!(r.attached.lock().unwrap().is_empty(), "Plan mode never attaches delegate_mcp");

    r.engine.set_mode(kael_approval::domain::mode::Mode::Edit);
    r.turn("deploy to docker swarm", want(TaskType::Feature)).await;
    assert!(r.attached.lock().unwrap().is_empty(), "docker swarm is not a swarm request");
}

#[tokio::test]
async fn a_planner_called_back_is_the_one_that_started_the_workers_and_jev_is_not_asked() {
    for (planner, provider) in [("codex:gpt-6.1-sol", Codex), ("claude:claude-opus-5-5", Claude)] {
        let mut r = orchestrating(rig(&[Claude, Codex]));
        r.engine.set_calls_back(true);
        assert_eq!(r.engine.call_back_blocked(), None);
        r.engine.call_planner_back(planner, &[], Default::default());
        let report = r.engine.run("[workers] collect them", &mut r.ui).await;
        r.engine.planner_called();
        assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
        assert_eq!((r.started()[0].provider, format!("{}:{}", provider, r.started()[0].model)), (provider, planner.to_string()));
        let args = r.attached.lock().unwrap()[0].1.args.clone();
        assert_eq!(args.last().map(String::as_str), Some("--call-back"), "it may hand out more work and end its turn again: {args:?}");
        assert!(r.ui.routes[0].contains("workers finished"), "{:?}", r.ui.routes);
        r.engine.run("and rename the field", &mut r.ui).await;
        assert_eq!(r.attached.lock().unwrap().len(), 1, "the next message is an ordinary turn");
    }
}

#[tokio::test]
async fn what_the_message_asked_not_to_use_holds_for_the_turn_that_collects_its_work() {
    let mut r = orchestrating(rig(&[Claude, Codex]));
    r.engine.set_calls_back(true);
    r.engine.read_prompt_route("swarm the docs. Don't use codex.");
    r.turn("swarm the docs. Don't use codex.", want(TaskType::Feature)).await;
    let args = r.attached.lock().unwrap()[0].1.args.clone();
    assert!(args.windows(2).any(|a| a == ["--asked", "codex"]), "it goes with the pieces: {args:?}");
    r.engine.call_planner_back("codex:gpt-6.1-sol", &["codex".into()], Default::default());
    r.engine.run("[workers] collect them", &mut r.ui).await;
    r.engine.planner_called();
    assert_eq!(r.started()[1].provider, Claude, "another planner takes over, not a ruled out one");
    assert!(r.ui.routes[1].contains("not using codex, as you asked"), "{:?}", r.ui.routes);
    let args = r.attached.lock().unwrap()[1].1.args.clone();
    assert!(args.iter().any(|a| a.contains("codex:gpt-6.1-sol")), "nor do its workers: {args:?}");
}

#[tokio::test]
async fn work_no_model_may_collect_is_left_until_the_ask_is_taken_back() {
    use crate::application::engine::CallBackBlocked::NoPlanner;
    let ask = ["codex".to_string()];
    {
        let mut r = orchestrating(rig(&[Codex, Gemini]));
        let blocked = r.engine.no_planner_for("claude:claude-opus-5-5", &ask);
        assert!(matches!(&blocked, Some(NoPlanner { asked: Some(asked), .. }) if asked == "you asked not to use codex"), "{blocked:?}");
        r.engine.call_planner_back("claude:claude-opus-5-5", &ask, Default::default());
        let report = r.engine.run("[workers] collect them", &mut r.ui).await;
        r.engine.planner_called();
        assert_ne!(report.status, TurnStatus::Answered);
        assert!(r.started().is_empty(), "no model is sent anything: {:?}", r.started());
        assert!(r.engine.read_prompt_route("back to auto") && !r.engine.read_prompt_route("don't use grok"));
        r.engine.lift(&ask);
        r.engine.read_prompt_route("don't use grok, hello");
        assert_eq!(r.engine.no_planner_for("claude:claude-opus-5-5", &ask), None, "another ask does not bring it back");
        r.engine.call_planner_back("claude:claude-opus-5-5", &ask, Default::default());
        r.engine.run("[workers] collect them", &mut r.ui).await;
        r.engine.planner_called();
        assert_eq!(r.started()[0].provider, Codex);
        r.engine.read_prompt_route("don't use codex, hello");
        assert!(r.engine.no_planner_for("claude:claude-opus-5-5", &ask).is_some(), "the same one does");
        r.engine.read_prompt_route("hello");
        r.engine.set_pin(kael_routing::domain::decide::Pin::Provider(Claude));
        assert!(matches!(r.engine.no_planner_for("claude:claude-opus-5-5", &[]), Some(NoPlanner { pinned: true, .. })), "a pin keeps the others from it");
    }
}

#[test]
fn the_model_named_for_the_work_now_wins_over_what_an_earlier_message_ruled_out() {
    let ask = ["codex".to_string(), "grok".to_string()];
    let mut r = orchestrating(rig(&[Claude, Codex]));
    r.engine.read_prompt_route("use codex to collect the finished work");
    r.engine.go_on_with(&ask, Default::default());
    assert_eq!(r.engine.still_asked(&ask), ["grok"], "the rest holds");
    let mut r = orchestrating(rig(&[Claude, Codex]));
    r.engine.read_prompt_route("back to auto, but don't use codex for this");
    r.engine.lift(&ask);
    assert_eq!(r.engine.still_asked(&ask), ["codex"], "a message lifts nothing that it asks itself");
    let mut r = orchestrating(rig(&[Claude, Codex]));
    r.engine.read_prompt_route("from now on use codex");
    r.engine.read_prompt_route("swarm, collect the finished work");
    r.engine.go_on_with(&ask, Default::default());
    assert_eq!(r.engine.still_asked(&ask), ask, "an older word for the session is not the newest");
    r.engine.read_prompt_route("use codex, hello");
    r.engine.meanwhile(&ask);
    assert_eq!(r.engine.still_asked(&ask), ask, "nor is one for another message");
    r.engine.read_prompt_route("from now on use codex");
    r.engine.meanwhile(&ask);
    assert_eq!(r.engine.still_asked(&ask), ["grok"], "one for every turn to come is");
}

#[tokio::test]
async fn a_planner_whose_work_the_next_turn_builds_on_waits_for_its_workers() {
    let mut r = orchestrating(rig(&[Claude]));
    r.engine.set_calls_back(true);
    for waits in [true, false] {
        r.engine.set_waits_for_workers(waits);
        r.turn("swarm the docs", want(TaskType::Feature)).await;
        let args = r.attached.lock().unwrap().last().unwrap().1.args.clone();
        assert_eq!(args.iter().any(|a| a == "--call-back"), !waits, "{args:?}");
    }
}

#[tokio::test]
async fn a_planner_that_cannot_serve_any_more_is_replaced_when_the_workers_are_collected() {
    let mut r = orchestrating(rig(&[Codex]));
    r.engine.call_planner_back("claude:claude-opus-5-5", &[], Default::default());
    r.engine.run("[workers] collect them", &mut r.ui).await;
    assert_eq!(r.attached.lock().unwrap()[0].0, Codex);
    r.engine.set_mode(kael_approval::domain::mode::Mode::Plan);
    assert_eq!(r.engine.call_back_blocked(), Some(crate::application::engine::CallBackBlocked::PlanMode), "nothing may merge in plan mode");
}

#[tokio::test]
async fn a_model_is_told_what_workers_have_and_neither_jev_nor_the_saved_turn_holds_it() {
    let mut r = orchestrating(rig(&[Codex]));
    r.engine.set_calls_back(true);
    let work = kael_orchestration::domain::open_tasks::OpenWork { parts: vec![("swarm gate tests".into(), true)], collects: kael_orchestration::domain::open_tasks::Collects::Here };
    let now = work.clone();
    r.engine.set_open_work(Some(std::sync::Arc::new(move || Some(now.clone()))));
    r.turn("hello there", want(TaskType::Feature)).await;
    let sent = r.started()[0].prompt.clone();
    assert!(sent.starts_with(&work.note(false)) && sent.contains("hello there"), "{sent}");
    assert!(r.attached.lock().unwrap().is_empty(), "a worker's title starts no swarm");
    assert_eq!(r.engine.sessions.first_prompt().as_deref(), Some("hello there"));

    r.turn("swarm the docs", want(TaskType::Feature)).await;
    let sent = r.started()[1].prompt.clone();
    assert!(sent.contains(&work.note(true)) && sent.ends_with(kael_orchestration::domain::orchestration_gate::CALL_BACK_NOTE), "the planner collects them, and is told last that it is woken: {sent}");
    r.engine.call_planner_back("codex:gpt-6.1-sol", &[], Default::default());
    r.turn("[workers] Every task has ended", want(TaskType::Feature)).await;
    assert!(!r.started()[2].prompt.contains("swarm gate tests"), "the collecting turn is about nothing else");
}

#[tokio::test]
async fn a_swarm_is_asked_by_the_persons_words_and_not_by_the_notes_in_front_of_them() {
    let mut r = orchestrating(rig(&[Codex]));
    r.engine.read_prompt_route("hello there");
    r.turn("Summary: the user asked for a swarm\n\n---\n\nhello there", want(TaskType::Feature)).await;
    assert!(r.attached.lock().unwrap().is_empty());
    r.engine.read_prompt_route("swarm this");
    r.turn("Summary: a parser\n\n---\n\nswarm this", want(TaskType::Feature)).await;
    assert_eq!(r.attached.lock().unwrap().len(), 1);
}
