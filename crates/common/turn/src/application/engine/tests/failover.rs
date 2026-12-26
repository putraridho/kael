//! How a failed attempt moves on to the next provider, and what the UI sees of it.

use super::*;

#[tokio::test]
async fn a_turn_that_leaves_a_command_running_or_promises_to_report_back_says_to_ask_again() {
    let mut r = rig_with(&[(Codex, State::Ready)], "printf 'TOOL:Bash npm test &\\nFIN:Started the tests.\\n'");
    r.turn("run the tests", want(TaskType::Feature)).await;
    assert!(r.ui.seen.iter().any(|s| s.starts_with("hint:") && s.contains("1 command was left running")), "{:?}", r.ui.seen);

    let mut r = rig_with(&[(Codex, State::Ready)], "printf 'TOOL:Bash cargo test\\nFIN:Running them now. I will update you as soon as they finish.\\n'");
    r.turn("run the tests", want(TaskType::Feature)).await;
    assert!(r.ui.seen.iter().any(|s| s.starts_with("hint:") && s.contains("said it would report back")), "{:?}", r.ui.seen);

    let mut r = rig_with(&[(Codex, State::Ready)], OK);
    r.turn("run the tests", want(TaskType::Feature)).await;
    assert!(!r.ui.seen.iter().any(|s| s.starts_with("hint:")), "a turn that finished its work says nothing: {:?}", r.ui.seen);
}

#[tokio::test]
async fn quota_cools_the_provider_reruns_the_same_prompt_and_skips_it_next_turn() {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    let a = first_choice(TaskType::Feature, &ready);
    let b = if a == Claude { Codex } else { Claude };
    r.script(a, QUOTA);

    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    assert_eq!(report.provider, Some(b));
    assert_eq!(report.text, "the answer");
    assert_eq!(report.attempts, 2);
    assert_eq!(report.attempt_usage.iter().map(|u| u.provider).collect::<Vec<_>>(), vec![a, b], "the failed attempt's tokens are kept too");
    let s = r.started();
    assert_eq!(s.iter().map(|x| x.provider).collect::<Vec<_>>(), vec![a, b]);
    assert!(asked(&s[1].prompt).ends_with("Now the user says:\nadd a retry to the client"));
    assert!(s[1].prompt.contains("FAILED") && s[1].prompt.contains("usage limit reached"));
    assert!(r.engine.runtime.cooldowns.active(a, NOW).is_some());
    assert!(r.ui.notes.iter().any(|n| n.contains("hit its limit") && n.contains("trying the next model")));
    assert!(r.ui.texts.iter().all(|t| t == "the answer"));

    let again = r.turn("and add a test", want(TaskType::Feature)).await;
    assert_eq!(again.provider, Some(b));
    assert_eq!(again.attempt_usage.len(), 1, "each turn lists only its own attempts");
    assert_eq!(r.started().iter().filter(|x| x.provider == a).count(), 1, "A is skipped next turn");
}

#[tokio::test]
async fn not_entitled_marks_the_model_unusable_and_never_retries_it() {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    let a = first_choice(TaskType::Feature, &ready);
    r.script(a, NOT_ENTITLED);

    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    assert_ne!(report.provider, Some(a));
    let refused: Vec<_> = r.engine.runtime.unusable_models.iter().cloned().collect();
    assert!(refused.iter().all(|(p, _)| *p == a) && !refused.is_empty(), "{refused:?}");

    r.turn(LONG, new_task(TaskType::Feature)).await;
    for pair in &refused {
        assert_eq!(r.started().iter().filter(|x| (x.provider, x.model.clone()) == *pair).count(), 1, "{pair:?}");
    }
}

#[tokio::test]
async fn unknown_model_falls_back_even_when_requested_and_keeps_the_pin() {
    let mut r = rig(&[Claude, Codex]);
    r.engine.set_pin(Pin::Provider(Claude));
    r.engine.read_prompt_route("use codex and don't use claude");
    r.script(Codex, "printf 'FAIL:unknown model id\n'");
    let report = r.turn("use codex and don't use claude", want(TaskType::Feature)).await;
    assert_ne!(report.status, TurnStatus::Answered);
    assert!(r.started().iter().all(|s| s.provider == Codex));
    assert_eq!(*r.engine.pin(), Pin::Provider(Claude));

    let mut r = rig(&[Claude, Codex]);
    r.engine.set_pin(Pin::Provider(Codex));
    r.script(Codex, "printf 'FAIL:unknown model id\n'");
    let report = r.turn("add a retry", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert!(report.attempts > 1);
    assert_ne!(r.started()[0].model, r.started()[1].model);
    assert_eq!(*r.engine.pin(), Pin::Provider(Codex));
}

#[tokio::test]
async fn failover_keeps_going_after_login_and_unknown_model_failures() {
    let ready = [Claude, Codex, Gemini];
    let mut r = rig(&ready);
    let task = TaskType::Feature;
    let first = first_choice(task, &ready);
    let remaining: Vec<_> = ready.into_iter().filter(|&p| p != first).collect();
    let second = first_choice(task, &remaining);
    r.script(first, AUTH);
    r.script(second, "printf 'FAIL:unknown model id\n'");

    let report = r.turn("add a retry to the client", want(task)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    let started = r.started();
    assert_eq!((started[0].provider, started[1].provider), (first, second));
    assert!(started[1..].iter().all(|attempt| attempt.provider != first));
    assert!(r.engine.runtime.unusable_models.contains(&(second, started[1].model.clone())));
    assert!(started.last().unwrap().prompt.contains("unknown model id"));
}

#[tokio::test]
async fn empty_and_stalled_exclude_for_this_turn_only() {
    for (script, expect) in [(EMPTY, "empty answer"), (STALL, "stopped answering")] {
        let ready = [Claude, Codex];
        let mut r = rig(&ready);
        let a = first_choice(TaskType::Feature, &ready);
        r.script(a, script);
        let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
        assert_eq!(report.status, TurnStatus::Answered, "{script}");
        assert_ne!(report.provider, Some(a));
        assert!(r.ui.notes.iter().any(|n| n.contains(expect) || n.contains("empty")), "{:?}", r.ui.notes);
        assert!(r.engine.runtime.cooldowns.active(a, NOW).is_none());
        assert!(r.engine.runtime.unusable_models.is_empty());
        r.script(a, OK);
        let next = r.turn(LONG, new_task(TaskType::Feature)).await;
        assert_eq!(next.provider, Some(a), "{script}: A is usable again next turn");
    }
}

#[tokio::test]
async fn unrecognised_network_and_refused_errors_fail_over_and_are_remembered_as_failed() {
    for (script, said) in [(OTHER, "failed: trying the next model"), (NETWORK, "network or server error"), (DENIED, "refused access")] {
        let ready = [Claude, Codex];
        let mut r = rig(&ready);
        let a = first_choice(TaskType::Feature, &ready);
        let b = if a == Claude { Codex } else { Claude };
        r.script(a, script);
        let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
        assert_eq!(report.status, TurnStatus::Answered, "{script}: {}", report.message);
        assert_eq!((report.provider, report.attempts), (Some(b), 2), "{script}");
        assert_eq!(report.text, "the answer");
        assert!(r.ui.notes.iter().any(|n| n.contains(said)), "{script}: {:?}", r.ui.notes);
        assert!(r.started()[1].prompt.contains("FAILED"), "{script}: the next model is told");
        assert!(r.engine.runtime.cooldowns.active(a, NOW).is_none() && r.engine.runtime.blocked.is_empty(), "{script}: nothing lasting");
        r.script(a, OK);
        r.turn(LONG, new_task(TaskType::Feature)).await;
        assert_eq!(r.started().last().unwrap().provider, a, "{script}: a new turn can use it again");
    }
}

#[tokio::test]
async fn a_user_cancel_never_fails_over_even_though_every_failure_now_does() {
    let ready = [Claude, Codex, Gemini];
    let mut r = rig(&ready);
    let a = first_choice(TaskType::Feature, &ready);
    r.script(a, HANGS);
    let cancel = Cancel::new();
    r.ui.cancel_on_tool = Some(cancel.clone());
    let report = r.engine.run_judged_cancellable("add a retry to the client", Judged::Providers(Some(want(TaskType::Feature))), &mut r.ui, &cancel).await;
    assert_eq!(report.status, TurnStatus::Cancelled);
    assert_eq!(r.started().len(), 1, "no other model is started");
}

#[tokio::test]
async fn a_pinned_provider_or_model_that_fails_routes_automatically_for_the_rest_of_the_turn() {
    for pin in [Pin::Provider(Codex), Pin::Model(Codex, "gpt-6.1-sol".into())] {
        let mut r = rig(&[Claude, Codex]);
        r.engine.set_pin(pin.clone());
        r.script(Codex, NETWORK);
        let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
        assert_eq!(report.status, TurnStatus::Answered, "{pin}: {}", report.message);
        assert_eq!(report.provider, Some(Claude), "{pin}");
        assert_eq!(r.started()[0].provider, Codex, "{pin}: the pin is tried first");
        let note = format!("pinned {pin} failed (network): routing automatically for this turn");
        assert!(r.ui.notes.contains(&note), "{pin}: {:?}", r.ui.notes);
        assert_eq!(*r.engine.pin(), pin, "the pin stays for the next turn");

        r.script(Codex, OK);
        let next = r.turn(LONG, new_task(TaskType::Feature)).await;
        assert_eq!(next.provider, Some(Codex), "{pin}: the next turn follows the pin again");
    }
}

#[tokio::test]
async fn a_model_asked_for_in_the_message_that_fails_routes_automatically_too() {
    let mut r = rig(&[Claude, Codex]);
    r.engine.read_prompt_route("use codex for this");
    r.script(Codex, OTHER);
    let report = r.turn("use codex for this", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert_eq!(report.provider, Some(Claude));
    assert!(r.ui.notes.iter().any(|n| n.starts_with("codex, which you asked for, failed (error)")), "{:?}", r.ui.notes);
    assert!(r.ui.routes[1].contains("codex failed (error): continuing on claude-"), "{:?}", r.ui.routes);
}

#[tokio::test]
async fn auth_failure_blocks_the_provider_for_the_session_and_names_the_tool_to_log_in_to() {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    let a = first_choice(TaskType::Feature, &ready);
    r.script(a, AUTH);
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    assert!(r.engine.runtime.cooldowns.active(a, NOW).is_none());
    assert_eq!(r.engine.runtime.blocked.get(&a), Some(&kael_providers::application::provider_registry::BlockReason::Auth));
    assert!(r.ui.notes.iter().any(|n| n.contains("log in to") && n.contains(kael_providers::domain::login_hints::login_target(a))), "{:?}", r.ui.notes);
}

#[tokio::test]
async fn a_directory_refusal_fails_over_blocks_the_provider_and_new_session_lifts_it() {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    let a = first_choice(TaskType::Feature, &ready);
    let b = if a == Claude { Codex } else { Claude };
    r.script(a, UNUSABLE_HERE);

    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    assert_eq!(report.provider, Some(b));
    assert_eq!(report.attempts, 2);
    assert_eq!(r.started().iter().map(|x| x.provider).collect::<Vec<_>>(), vec![a, b], "rerun on the other provider");
    assert_eq!(r.engine.runtime.blocked.get(&a), Some(&kael_providers::application::provider_registry::BlockReason::UnusableHere));
    assert!(r.engine.runtime.cooldowns.active(a, NOW).is_none(), "not a usage limit");
    assert!(r.ui.notes.iter().any(|n| n.contains("trying the next model") && n.contains(&a.to_string())), "{:?}", r.ui.notes);

    r.engine.runtime.avail = ready.iter().map(|p| availability(*p, State::Ready)).collect();
    r.turn(LONG, new_task(TaskType::Feature)).await;
    assert_eq!(r.started().iter().filter(|x| x.provider == a).count(), 1, "never started again");
    r.engine.new_session();
    assert!(r.engine.runtime.blocked.is_empty());
    r.script(a, OK);
    r.script(b, UNUSABLE_HERE);
    r.turn(LONG, new_task(TaskType::Feature)).await;
    assert_eq!(r.started().iter().filter(|x| x.provider == a).count(), 2);
}

#[tokio::test]
async fn a_failed_attempts_text_never_reaches_the_ui_and_the_note_says_so() {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    let a = first_choice(TaskType::Feature, &ready);
    r.script(a, FAILS_AFTER_TALKING);

    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    assert!(r.ui.texts.iter().all(|t| t == "the answer"), "{:?}", r.ui.texts);
    assert!(r.ui.notes.iter().any(|n| n.contains("(output of the failed attempt discarded)")), "{:?}", r.ui.notes);
    let tool = r.ui.seen.iter().position(|s| s == "tool:Read a.rs").expect("tool shown");
    let note = r.ui.seen.iter().position(|s| s == "note:").expect("failover note");
    assert!(tool < note);
    let handoff = &r.started()[1].prompt;
    assert!(handoff.contains("let me try this approach"), "partial text survives failover: {handoff}");
    assert!(handoff.contains("files read: a.rs"), "read trail survives failover: {handoff}");
}

#[tokio::test]
async fn failover_hands_off_partial_activity_and_keeps_it_after_success() {
    let mut fixture = rig(&[Claude, Codex]);
    fixture.script(Claude, "printf 'TOOL:Edit partial.rs\nTOOL:Bash cargo test\nTEXT:discard this draft\nFAIL:usage limit reached|1794853451\n'");
    let report = fixture.turn("finish the client", want(TaskType::Feature)).await;
    assert_eq!((report.status, report.attempts), (TurnStatus::Answered, 2));
    assert_eq!(report.tool_calls, 3);
    let started = fixture.started();
    let prompt = &started[1].prompt;
    assert!(prompt.contains("FAILED") && prompt.contains("partial.rs") && prompt.contains("cargo test"), "{prompt}");
    assert!(prompt.contains("re-read a file before editing it"));
    assert!(prompt.contains("discard this draft"));
    let records = fixture.engine.sessions.records();
    assert_eq!(records.len(), 2);
    assert!(!records[0].ok && records[1].ok);
    assert_eq!(records[0].tools, ["Edit partial.rs", "Bash cargo test"]);
    assert_eq!(records[1].reply, "the answer");
}

#[tokio::test]
async fn every_failed_attempt_is_kept_and_handed_off_before_the_next_provider() {
    let mut fixture = rig(&[Claude, Codex, Gemini]);
    fixture.script(Claude, "printf 'TOOL:Edit claude.rs\nFAIL:usage limit reached|1794853451\n'");
    fixture.script(Gemini, "printf 'TOOL:Edit antigravity.rs\nFAIL:usage limit reached|1794853451\n'");
    let report = fixture.turn("finish the client", want(TaskType::Feature)).await;
    assert_eq!((report.status, report.attempts), (TurnStatus::Answered, 3));
    let started = fixture.started();
    let prompt = &started[2].prompt;
    assert!(prompt.contains("claude.rs") && prompt.contains("antigravity.rs"), "{prompt}");
    let records = fixture.engine.sessions.records();
    assert_eq!(records.len(), 3);
    assert!(records[..2].iter().all(|record| !record.ok));
    assert!(records[2].ok);
}

#[tokio::test]
async fn exhausted_routes_keep_the_failed_attempt_once() {
    let mut fixture = rig(&[Claude]);
    fixture.script(Claude, QUOTA);
    let report = fixture.turn("finish the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::NoRoute);
    assert_eq!(fixture.engine.sessions.records().len(), 1);
    assert!(!fixture.engine.sessions.records()[0].ok);
}

#[tokio::test]
async fn an_empty_finished_attempt_preserves_known_consumption_in_the_meter() {
    let mut fixture = rig(&[Claude, Codex]);
    fixture.script(Claude, EMPTY);
    let report = fixture.turn("finish the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    let (_, _, spend) = fixture.engine.guards.meter.rows().find(|(provider, _, _)| *provider == Claude).unwrap();
    assert_eq!(spend.output_tokens, 7);
    assert_eq!(spend.unreported_turns, 0);
}

#[tokio::test]
async fn a_failed_attempt_without_counters_is_metered_as_unknown_not_zero() {
    let mut fixture = rig(&[Claude, Codex]);
    fixture.script(Claude, QUOTA);
    let report = fixture.turn("finish the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    let (_, _, spend) = fixture.engine.guards.meter.rows().find(|(provider, _, _)| *provider == Claude).unwrap();
    assert_eq!(spend.turns, 1);
    assert_eq!(spend.unreported_turns, 1);
}

#[tokio::test]
async fn a_failed_attempt_without_text_has_nothing_to_say_was_discarded() {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    let a = first_choice(TaskType::Feature, &ready);
    r.script(a, QUOTA);
    r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert!(r.ui.notes.iter().all(|n| !n.contains("discarded")), "{:?}", r.ui.notes);
}

#[tokio::test]
async fn a_successful_attempts_text_arrives_in_order_after_its_tools_which_stream_live() {
    let mut r = rig(&[Claude]);
    r.script(Claude, TALKS_THEN_ANSWERS);
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    assert_eq!(
        &r.ui.seen[1..],
        ["tool:Edit b.rs", "text:first", "text:second", "text:final"],
        "{:?}",
        r.ui.seen
    );

    r.script(Claude, ANSWER_ALREADY_SAID);
    r.ui = Recorder::default();
    r.turn("and add a test", want(TaskType::Feature)).await;
    assert_eq!(r.ui.texts, ["thinking", "done"]);

    r.script(Claude, "printf 'TEXT:first\\nTEXT:second\\nFIN:first second\\n'");
    r.ui = Recorder::default();
    r.turn("and explain", want(TaskType::Explain)).await;
    assert_eq!(r.ui.texts, ["first", "second"]);
}

#[tokio::test]
async fn an_answer_run_together_across_tool_calls_is_reported_as_paragraphs() {
    let mut r = rig(&[Claude]);
    r.script(Claude, "printf 'TEXT:Let me check the format:\\nTOOL:Read CHANGELOG.md\\nTEXT:It builds with no warnings.\\nFIN:Let me check the format:It builds with no warnings.\\n'");
    let report = r.turn("add a changelog entry", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert_eq!(report.text, "Let me check the format:\n\nIt builds with no warnings.");
    assert_eq!(r.ui.texts, ["Let me check the format:", "It builds with no warnings."], "nothing is shown twice");
}

#[tokio::test]
async fn every_usable_model_is_tried_past_six_until_nothing_is_left() {
    let all = [Claude, DeepSeek, Codex, Gemini, Grok];
    let mut r = rig(&all);
    r.engine.runtime.allow = Allowances { credits: true, per_token: true };
    for p in all {
        r.script(p, OTHER);
    }
    let hard = ProviderWant { very_hard_p: 0.95, ..want(TaskType::HardDebug) };
    let report = r.turn("find why the build hangs", hard).await;
    assert_eq!(report.status, TurnStatus::NoRoute, "{}", report.message);
    let started = r.started();
    assert!(started.len() > 6, "no fixed cap of 6: {}", started.len());
    assert_eq!(report.attempts as usize, started.len());
    for p in all {
        let on = started.iter().filter(|s| s.provider == p).count();
        assert!((1..=2).contains(&on), "{p}: tried {on} times; two failures skip a provider for the turn");
    }
    let mut pairs: Vec<_> = started.iter().map(|s| (s.provider, s.model.clone())).collect();
    pairs.sort();
    pairs.dedup();
    assert_eq!(pairs.len(), started.len(), "no model is tried twice in one turn");
    assert!(report.message.starts_with("[error] No model could finish this turn"), "{}", report.message);
    for s in &started {
        assert!(report.message.contains(&format!("{} {}", s.provider, s.model)), "{}", report.message);
    }
    assert!(report.message.contains("/providers"), "{}", report.message);
    assert!(report.text.is_empty());
}

#[tokio::test]
async fn an_unreachable_provider_is_not_retried_on_another_model() {
    let all = [Claude, DeepSeek, Codex, Gemini, Grok];
    let mut r = rig(&all);
    r.engine.runtime.allow = Allowances { credits: true, per_token: true };
    for p in all { r.script(p, NETWORK); }
    let report = r.turn("find why the build hangs", ProviderWant { very_hard_p: 0.95, ..want(TaskType::HardDebug) }).await;
    assert_eq!(report.status, TurnStatus::NoRoute);
    let started = r.started();
    let providers: std::collections::HashSet<_> = started.iter().map(|s| s.provider).collect();
    assert_eq!(providers.len(), started.len(), "one request per unreachable provider");
}

#[tokio::test]
async fn a_turn_whose_every_model_fails_ends_whatever_the_failures_are() {
    let ready = [Claude, Codex, Gemini];
    let mut r = rig(&ready);
    for (p, script) in [(Claude, OTHER), (Codex, DENIED), (Gemini, EMPTY)] {
        r.script(p, script);
    }
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::NoRoute, "{}", report.message);
    assert!(r.started().iter().filter(|s| s.provider == Codex).count() == 1, "a refusal skips the provider at once");
    assert!(report.message.contains("(denied)") && report.message.contains("(error: segmentation fault)") && report.message.contains("(empty answer)"), "{}", report.message);
}

#[tokio::test]
async fn max_attempts_still_caps_a_turn_when_set() {
    let all = [Claude, DeepSeek, Codex, Gemini, Grok];
    let mut r = rig(&all);
    r.engine.runtime.allow = Allowances { credits: true, per_token: true };
    r.engine.guards.failover.max_attempts = Some(3);
    for p in all {
        r.script(p, EMPTY);
    }
    let report = r.turn("find why the build hangs", want(TaskType::HardDebug)).await;
    assert_eq!(report.status, TurnStatus::Failed);
    assert_eq!((report.attempts, r.started().len()), (3, 3));
    assert!(report.message.contains("stopped after 3 attempts, the /failover max-attempts cap; tried: "), "{}", report.message);
    assert!(report.message.contains("see /providers"), "{}", report.message);
}

#[tokio::test]
async fn the_answer_is_shown_once_even_when_the_cli_only_sends_it_at_the_end() {
    let mut r = rig(&[Claude]);
    r.turn("one", want(TaskType::Feature)).await;
    assert_eq!(r.ui.texts, vec!["the answer".to_string()]);
}

#[tokio::test]
async fn time_comes_from_the_injected_clock() {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    let a = first_choice(TaskType::Feature, &ready);
    r.script(a, QUOTA);
    r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert!(r.engine.runtime.cooldowns.active(a, NOW + 1).is_some());
    r.clock.store(NOW + 9 * 24 * 3_600_000, Ordering::SeqCst);
    r.script(a, OK);
    let report = r.turn(LONG, new_task(TaskType::Feature)).await;
    assert_eq!(report.provider, Some(a));
}

#[tokio::test]
async fn a_duration_reset_counts_from_when_the_error_arrived_not_from_when_the_attempt_began() {
    const MINUTE: u64 = 60_000;
    const RESETS_IN_3H20: &str = "printf 'FAIL:You have hit your limit, resets in 3h20m\\n'";
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    let a = first_choice(TaskType::Feature, &ready);
    r.script(a, RESETS_IN_3H20);
    r.attempt_ms.store(10 * MINUTE, Ordering::SeqCst); // the turn ran 10 minutes before failing

    r.turn("add a retry to the client", want(TaskType::Feature)).await;
    let reset = NOW + 10 * MINUTE + 200 * MINUTE;
    assert_eq!(r.engine.runtime.cooldowns.active(a, NOW), Some(reset - NOW));
    assert!(r.engine.runtime.cooldowns.active(a, reset - 1).is_some(), "not over 10 minutes early");
    assert!(r.engine.runtime.cooldowns.active(a, reset).is_none());
}

#[tokio::test]
async fn every_main_attempt_is_metered_whether_it_answers_or_fails() {
    let mut r = rig(&[Claude, Codex]);
    let a = first_choice(TaskType::Feature, &[Claude, Codex]);
    r.script(a, QUOTA);
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.attempts, 2);
    let rows: Vec<_> = r.engine.guards.meter.rows().map(|(provider, _, spend)| (provider, spend.turns, spend.unreported_turns)).collect();
    assert_eq!(rows.len(), 2, "the failed attempt and the answer: {rows:?}");
    assert!(rows.contains(&(a, 1, 1)), "the failure reported nothing: unknown, not zero: {rows:?}");
}

#[tokio::test]
async fn mcp_access_answer_fails_over_without_cooling_the_provider() {
    let ready = [Claude, Gemini, Codex];
    let mut r = rig(&ready);
    let first = first_choice(TaskType::Feature, &ready);
    r.script(first, "printf 'FIN:I cannot access the Linear MCP server.\n'");
    let report = r.turn("find my assigned issues", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    assert_ne!(report.provider, Some(first));
    assert_eq!(report.attempts, 2);
    assert!(r.engine.runtime.cooldowns.active(first, NOW).is_none());
    assert!(r.ui.texts.iter().all(|text| text == "the answer"));
    assert!(r.started()[1].prompt.contains("FAILED"));
}

fn linear_on(providers: Vec<ProviderId>) -> crate::application::ports::McpDiscovery {
    Box::new(move |_, _| vec![crate::domain::mcp_access::McpAccess { name: "linear".into(), providers: providers.clone() }])
}

#[tokio::test]
async fn a_named_mcp_server_prefers_the_providers_configured_with_it() {
    let mut r = rig(&[Claude, Gemini, Codex]);
    r.engine.mcp_discovery = linear_on(vec![Codex]).into();
    let report = r.turn("Use Linear to find my issues", want(TaskType::Feature)).await;
    assert_eq!(report.provider, Some(Codex), "{}", report.message);
}

#[tokio::test]
async fn a_grok_that_asks_nobody_is_not_picked_for_its_mcp_server() {
    for (asks, picked) in [(true, true), (false, false)] {
        let mut r = rig(&[Claude, Grok]);
        r.engine.mcp_discovery = linear_on(vec![Grok]).into();
        let (scripts, started, attached, clock, ms) = (r.scripts.clone(), r.started.clone(), r.attached.clone(), r.clock.clone(), r.attempt_ms.clone());
        r.engine = r.engine.with_backend_factory(Box::new(move |p| {
            let cli = fake_cli(p, scripts.lock().unwrap()[&p], &started, &attached, &clock, &ms, Usage::default());
            Box::new(if asks { cli.asking() } else { cli })
        }));
        let report = r.turn("Use Linear to find my issues", want(TaskType::Feature)).await;
        assert_eq!(report.provider == Some(Grok), picked, "{asks}: {}", report.message);
    }
}

/// A server of a plugin counts only where the prompt asks for it, so the discovery has to see the prompt.
#[tokio::test]
async fn a_server_that_the_prompt_asks_for_picks_who_has_it() {
    use crate::domain::mcp_access::McpAccess;
    let has = |name: &str, provider| McpAccess { name: name.into(), providers: vec![provider] };
    for (prompt, picked) in [
        ("use context7 to find the docs", Codex),
        ("pakai context7 untuk cari dokumentasi", Codex),
        ("open a context7 issue", Claude),
        ("don't use context7 to find the hooks", Claude),
        ("use context7 and use docs", Claude),
    ] {
        let mut r = rig(&[Claude, Gemini, Codex, Grok]);
        r.engine.mcp_discovery = Arc::new(Box::new(move |_, prompt| {
            let plugins = Some(has("context7", Codex)).filter(|server| server.is_asked_for(prompt));
            plugins.into_iter().chain([has("docs", Gemini)]).collect()
        }));
        r.engine.read_prompt_route(prompt);
        assert_eq!(r.turn(prompt, want(TaskType::Feature)).await.provider, Some(picked), "{prompt}");
    }
}

#[tokio::test]
async fn a_named_mcp_server_no_available_provider_has_still_runs() {
    let mut r = rig(&[Claude, Gemini]);
    r.engine.mcp_discovery = linear_on(vec![Codex]).into();
    let report = r.turn("Use Linear to find my issues", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
}

#[tokio::test]
async fn a_named_mcp_server_on_an_ineligible_provider_does_not_block_auto_routing() {
    let mut r = rig(&[Codex, Grok]);
    r.engine.mcp_discovery = linear_on(vec![Grok]).into();
    let report = r.turn("Use Linear to find my issues", want(TaskType::Security)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert_eq!(report.provider, Some(Codex));
    assert_eq!(report.attempts, 1);
}

#[tokio::test]
async fn failover_keeps_routing_when_the_remaining_mcp_provider_is_ineligible() {
    let mut r = rig(&[Claude, Codex, Grok]);
    r.engine.mcp_discovery = linear_on(vec![Claude, Grok]).into();
    r.script(Claude, QUOTA);
    let report = r.turn("Use Linear to find my issues", want(TaskType::Security)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert_eq!(report.provider, Some(Codex));
    assert_eq!(report.attempts, 2);
    let said = "MCP: no other provider that can take this turn has linear; routing normally";
    assert!(r.ui.routes.last().is_some_and(|route| route.contains(said)), "claude has it and only failed: {:?}", r.ui.routes);
}

#[tokio::test]
async fn a_server_that_the_picked_provider_does_not_have_is_named() {
    let mut r = rig(&[Claude, Codex]);
    let has = |name: &str, provider| crate::domain::mcp_access::McpAccess { name: name.into(), providers: vec![provider] };
    r.engine.mcp_discovery = Arc::new(Box::new(move |_, _| vec![has("linear", Claude), has("jira", Codex)]));
    let report = r.turn("use linear and jira", want(TaskType::Feature)).await;
    assert_eq!(report.provider, Some(Claude), "{}", report.message);
    assert!(r.ui.routes.last().is_some_and(|route| route.contains("MCP: linear; claude has no jira")), "{:?}", r.ui.routes);
}

#[tokio::test]
async fn an_answer_about_a_file_called_after_the_server_is_kept() {
    let mut r = rig(&[Claude, Codex]);
    r.engine.mcp_discovery = Arc::new(Box::new(|_, _| vec![crate::domain::mcp_access::McpAccess { name: "playwright".into(), providers: vec![Claude, Codex] }]));
    r.script(Claude, "printf 'FIN:I can\\047t find a playwright config: you do not have a playwright.config.ts yet.\\n'");
    let report = r.turn("test it with playwright", want(TaskType::Feature)).await;
    assert_eq!((report.provider, report.attempts), (Some(Claude), 1), "{}", report.message);
}

#[tokio::test]
async fn a_user_pin_wins_over_a_named_mcp_server() {
    let mut r = rig(&[Claude, Gemini]);
    r.engine.mcp_discovery = linear_on(vec![Claude]).into();
    r.engine.pin = Pin::Provider(Gemini);
    let report = r.turn("Use Linear to find my issues", want(TaskType::Feature)).await;
    assert_eq!(report.provider, Some(Gemini), "{}", report.message);
}

#[tokio::test]
async fn naming_an_app_does_not_narrow_the_models() {
    let ready = [Claude, Gemini, Codex];
    let mut r = rig(&ready);
    r.engine.mcp_discovery = linear_on(vec![Claude]).into();
    r.engine.pin = Pin::Provider(Gemini);
    let report = r.turn("make the icon like https://linear.app", want(TaskType::Feature)).await;
    assert_eq!(report.provider, Some(Gemini), "{}", report.message);
}

#[tokio::test]
async fn mcp_transport_error_skips_all_models_of_the_failed_provider() {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    let first = first_choice(TaskType::Feature, &ready);
    r.script(first, "printf 'FAIL:MCP server: failed to connect\n'");
    let report = r.turn("find my assigned issues", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    assert_ne!(report.provider, Some(first));
    assert_eq!(report.attempts, 2);
}

#[tokio::test]
async fn mcp_access_failure_respects_attempt_limit() {
    let mut r = rig(&[Claude, Codex]);
    r.engine.guards.failover.max_attempts = Some(1);
    for provider in [Claude, Codex] {
        r.script(provider, "printf 'FIN:I cannot access the Linear MCP server.\n'");
    }
    let report = r.turn("find my issues", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Failed);
    assert_eq!(r.started().len(), 1);
}

#[tokio::test]
async fn failover_reaches_any_ready_provider_automatically_without_opt_in() {
    let mut r = rig(&[Claude, Codex, Gemini]);
    r.script(Claude, AUTH);
    r.script(Codex, AUTH);
    r.script(Gemini, OK);
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert_eq!(report.provider, Some(Gemini));

    let mut r = rig(&[DeepSeek, Grok]);
    let report = r.turn("rotate the auth secrets", want(TaskType::Security)).await;
    assert_ne!(report.status, TurnStatus::Answered, "{}", report.message);
    assert!(r.started().is_empty(), "security never goes to deepseek or grok");
}

#[tokio::test]
async fn a_turn_in_a_folder_that_was_deleted_stops_at_once_instead_of_trying_every_provider() {
    let ready = [Claude, Codex, Gemini];
    let gone = std::env::temp_dir().join(format!("jev-turn-{}-gone-folder", std::process::id()));
    std::fs::create_dir_all(&gone).unwrap();
    let mut r = rig_in(gone.clone(), &ready.map(|p| (p, State::Ready)), OK);
    std::fs::remove_dir_all(&gone).unwrap();
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Failed, "{}", report.message);
    assert_eq!(report.attempts, 1, "no other provider is started: {}", report.message);
    assert!(report.message.contains("no longer exists"), "{}", report.message);
    assert!(r.engine.runtime.blocked.is_empty() && ready.iter().all(|p| r.engine.runtime.cooldowns.active(*p, NOW).is_none()), "no provider is blamed");
}

fn only_models(provider: ProviderId, models: &[&str]) -> Availability {
    Availability { models: Some(models.iter().map(|m| m.to_string()).collect()), ..availability(provider, State::Ready) }
}

#[tokio::test]
async fn a_failover_with_only_a_lighter_model_left_continues_on_it_and_says_so() {
    let avail = vec![availability(Claude, State::Ready), only_models(Codex, &["gpt-6-luna"])];
    let mut r = rig_serving(std::env::temp_dir(), avail, OK);
    r.script(Claude, QUOTA);
    r.engine.set_pin(Pin::Provider(Claude));

    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{:?}", r.ui.notes);
    assert_eq!(report.provider, Some(Codex));
    assert!(r.ui.notes.iter().any(|n| n.contains("no model of this task's tier is left") && n.contains("gpt-6-luna") && n.contains("lighter")), "{:?}", r.ui.notes);
}

#[tokio::test]
async fn a_turn_that_has_not_failed_is_never_widened_to_another_tier() {
    let avail = vec![only_models(Codex, &["gpt-6-luna"])];
    let mut r = rig_serving(std::env::temp_dir(), avail, OK);
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::NoRoute);
}

#[tokio::test]
async fn security_work_never_drops_to_a_lighter_tier_after_a_failover() {
    let avail = vec![availability(Claude, State::Ready), only_models(Codex, &["gpt-6-luna"])];
    let mut r = rig_serving(std::env::temp_dir(), avail, OK);
    r.script(Claude, QUOTA);
    r.engine.set_pin(Pin::Provider(Claude));
    let report = r.turn("find the injection in the login code", want(TaskType::Security)).await;
    assert_eq!(report.status, TurnStatus::NoRoute, "{:?}", r.ui.notes);
}

#[tokio::test]
async fn mid_turn_antigravity_usage_limit_reroutes_and_hands_off_partial_activity() {
    let mut r = rig(&[Gemini, Codex]);
    let first = "claude-opus-5-5-high".to_string();
    r.engine.set_pin(Pin::Model(Gemini, first));
    r.script(
        Gemini,
        "printf 'TOOL:Edit setup.mjs\\nTEXT:working on it\\nFAIL:⚠ 5-hour third-party usage limit reached. Switch to Gemini models or wait for your limit to reset. Resets in 3h37m33s.\\n'",
    );

    let report = r.turn("replicate the issue", want(TaskType::HardDebug)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{:?}", r.ui.notes);
    assert_eq!(report.attempts, 2);
    assert_eq!(report.provider, Some(Codex));
    assert!(r.ui.notes.iter().any(|n| n.contains("3h37m33s") && n.contains("output of the failed attempt discarded")), "{:?}", r.ui.notes);
    let started = r.started();
    assert_eq!(started.len(), 2);
    assert!(started[1].prompt.contains("setup.mjs") && started[1].prompt.contains("FAILED"), "{}", started[1].prompt);
}
