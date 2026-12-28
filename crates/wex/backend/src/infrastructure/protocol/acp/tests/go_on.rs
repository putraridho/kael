//! An agent that stops at something auto mode left out is told, in its session, to go on.

use super::*;
use crate::{Decision, ElicitationAnswer};
use kael_approval::domain::auto_skip::{Refusal, Why};

fn skipped() -> Decision {
    Decision::Deny { reason: Refusal::new(Why::CannotUndo, "force-pushes").told() }
}

/// The agent begins call `id` and asks about it; Kael answers `decision`.
fn call(acp: &mut Acp, id: &str, command: &str, decision: &Decision) {
    acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":id,"name":"run_command","kind":"execute","status":"pending","rawInput":{"CommandLine":command,"Cwd":"/tmp"}})));
    let mut ev = permission();
    ev["params"]["toolCall"] = json!({"toolCallId": id});
    let events = acp.parse(&ev);
    let [Event::PermissionRequest(req)] = &events[..] else { panic!("{events:?}") };
    let reply: Value = serde_json::from_str(&acp.answer(req, decision).unwrap()).unwrap();
    assert_eq!(reply["result"]["outcome"]["optionId"], if matches!(decision, Decision::Deny { .. }) { "no" } else { "yes" });
}

fn ends(acp: &mut Acp, id: &str, status: &str) -> Vec<Event> {
    acp.parse(&update(json!({"sessionUpdate":"tool_call_update","toolCallId":id,"status":status})))
}

fn say(acp: &mut Acp, text: &str) {
    acp.parse(&update(json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}})));
}

/// The running prompt ends with `result`; the events, and the prompt Kael sent then.
fn end(acp: &mut Acp, result: Value) -> (Vec<Event>, Option<String>) {
    let events = acp.parse(&json!({"id": acp.prompt_id, "result": result}));
    let sent = acp.drain();
    assert!(sent.len() <= 1, "{sent:?}");
    let prompt = sent.first().map(|line| {
        let sent: Value = serde_json::from_str(line).unwrap();
        assert_eq!((&sent["method"], &sent["params"]["sessionId"], &sent["id"]), (&json!("session/prompt"), &json!("s"), &json!(acp.prompt_id)));
        sent["params"]["prompt"][0]["text"].as_str().unwrap().to_string()
    });
    (events, prompt)
}

fn acp(agent: Agent, mode: Mode) -> Acp {
    let mut acp = Acp::for_agent(agent);
    if agent == Agent::DeepSeek {
        acp.start(&request(mode, None));
        (acp.session, acp.active, acp.prompt_id) = (Some("s".into()), true, 5);
    } else if agent == Agent::Grok {
        acp.start(&request(mode, None));
        acp.session = Some("s".into());
        acp.parse(&json!({"id":4,"result":{}}));
        acp.drain();
    } else {
        setup(&mut acp, mode, None);
    }
    acp
}

#[test]
fn every_way_of_stopping_at_a_skipped_call_is_followed_by_a_prompt_that_says_why() {
    for agent in [Agent::Antigravity, Agent::Grok, Agent::DeepSeek] {
        for stop in ["end_turn", "cancelled", "refusal", "max_tokens"] {
            let mut acp = acp(agent, Mode::Auto);
            call(&mut acp, "c1", "git push -f", &skipped());
            let (events, prompt) = end(&mut acp, json!({"stopReason": stop}));
            assert!(!events.iter().any(|e| matches!(e, Event::Finished(_) | Event::Failed { .. })), "{agent:?} {stop}: {events:?}");
            assert!(events.iter().any(|e| matches!(e, Event::ToolResult { ok: false, text, .. } if text.contains("skipped"))), "its row is closed: {events:?}");
            let prompt = prompt.expect("a follow-up");
            assert!(prompt.contains("`git push -f`. Why: it force-pushes.") && prompt.contains("Go on"), "{prompt}");
            assert_eq!(prompt.contains("explain"), stop == "refusal", "an agent that refused forgets the task: {prompt}");
            call(&mut acp, "c2", "cargo test", &Decision::Allow);
            ends(&mut acp, "c2", "completed");
            say(&mut acp, "All done but the push.");
            let (events, prompt) = end(&mut acp, json!({"stopReason":"end_turn"}));
            assert_eq!(prompt, None);
            assert!(matches!(events.last(), Some(Event::Finished(f)) if f.text == "All done but the push." && f.session_id.as_deref() == Some("s")), "{events:?}");
        }
    }
}

#[test]
fn an_agent_that_went_on_by_itself_is_left_alone() {
    let mut acp = acp(Agent::Antigravity, Mode::Auto);
    acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"early","name":"run_command","kind":"execute","rawInput":{"CommandLine":"make"}})));
    call(&mut acp, "c1", "git push -f", &skipped());
    ends(&mut acp, "c1", "failed");
    call(&mut acp, "c2", "cargo test", &Decision::Allow);
    ends(&mut acp, "c2", "completed");
    say(&mut acp, "Tested; not pushed.");
    let (events, prompt) = end(&mut acp, json!({"stopReason":"end_turn"}));
    assert_eq!(prompt, None);
    assert!(matches!(events.last(), Some(Event::Finished(f)) if f.text == "Tested; not pushed."), "{events:?}");
}

#[test]
fn a_call_that_ran_already_when_one_was_skipped_does_not_count_as_going_on() {
    let mut acp = acp(Agent::Antigravity, Mode::Auto);
    call(&mut acp, "early", "make", &Decision::Allow);
    call(&mut acp, "c1", "git push -f", &skipped());
    ends(&mut acp, "c1", "completed");
    ends(&mut acp, "early", "completed");
    say(&mut acp, "I can't push, so I stop here.");
    let (events, prompt) = end(&mut acp, json!({"stopReason":"end_turn"}));
    assert!(prompt.is_some());
    assert!(matches!(&events[..], [Event::TextDelta(_)]), "{events:?}");
    let events = acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"c2","name":"run_command","kind":"execute","rawInput":{"CommandLine":"ls"}})));
    assert!(matches!(&events[..], [Event::Text(said), Event::Hint(_), Event::Call(_), Event::Tool(_)] if said == "I can't push, so I stop here."), "what it said is shown before the rest: {events:?}");
}

/// The skipped call was the last step: what the agent said then is the answer, also of `kael -p`,
/// which prints the last piece.
#[test]
fn an_answer_given_before_the_agent_was_told_to_go_on_stays_the_answer() {
    let mut acp = acp(Agent::Antigravity, Mode::Auto);
    call(&mut acp, "c1", "npm publish", &skipped());
    say(&mut acp, "REPORT: renamed the module. Not published.");
    assert!(end(&mut acp, json!({"stopReason":"end_turn"})).1.unwrap().contains("it stands"));
    say(&mut acp, "Nothing else is left.");
    let (events, prompt) = end(&mut acp, json!({"stopReason":"end_turn"}));
    assert_eq!(prompt, None);
    let whole = "REPORT: renamed the module. Not published.\n\nNothing else is left.";
    assert!(matches!(&events[..], [Event::Text(piece), Event::Finished(f)] if piece == whole && f.text == whole), "{events:?}");
}

#[test]
fn edits_of_one_file_are_progress_and_the_same_edit_is_none() {
    for (new_each_time, prompts) in [(true, 12), (false, 4)] {
        let mut acp = acp(Agent::Antigravity, Mode::Auto);
        let told = (0..12).take_while(|turn| {
            let text = if new_each_time { turn.to_string() } else { "same".into() };
            acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":format!("e{turn}"),"name":"edit","kind":"edit","status":"completed",
                "rawInput":{"TargetFile":"/p/src.rs","CodeContent":text,"toolSummary":format!("Edit {turn}")}})));
            call(&mut acp, &format!("b{turn}"), "git push -f", &skipped());
            end(&mut acp, json!({"stopReason":"end_turn"})).1.is_some()
        });
        assert_eq!(told.count(), prompts);
    }
}

#[test]
fn a_refusal_in_a_sub_agent_is_told_to_the_agent_that_went_on() {
    let mut acp = acp(Agent::Grok, Mode::Auto);
    acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"c1","name":"run_command","kind":"execute","rawInput":{"command":"git push -f"}})));
    let mut ev = permission();
    ev["params"]["toolCall"] = json!({"toolCallId":"c1","_meta":{"x.ai/requestingSessionId":"child"}});
    let events = acp.parse(&ev);
    let [Event::PermissionRequest(req)] = &events[..] else { panic!("{events:?}") };
    acp.answer(req, &skipped()).unwrap();
    call(&mut acp, "c2", "ls", &Decision::Allow);
    ends(&mut acp, "c2", "completed");
    say(&mut acp, "Done.");
    let (_, prompt) = end(&mut acp, json!({"stopReason":"end_turn"}));
    assert!(prompt.unwrap().contains("sub-agent of yours"));
    say(&mut acp, "Now it is.");
    assert_eq!(end(&mut acp, json!({"stopReason":"end_turn"})).1, None);
}

#[test]
fn an_id_of_a_refused_call_that_never_ended_is_a_new_call_in_the_next_prompt() {
    let mut acp = acp(Agent::Antigravity, Mode::Auto);
    call(&mut acp, "c1", "git push -f", &skipped());
    end(&mut acp, json!({"stopReason":"end_turn"}));
    let events = acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"c1","name":"run_command","kind":"execute","rawInput":{"CommandLine":"ls"}})));
    assert!(matches!(&events[..], [Event::Hint(_), Event::Call(id), Event::Tool(row)] | [Event::Call(id), Event::Tool(row)] if id == "c1" && row == "Bash ls"), "{events:?}");
}

/// What the prompts before a failure consumed is known, and Grok says it in a place of its own.
#[test]
fn what_was_consumed_before_a_failure_is_kept() {
    let mut acp = acp(Agent::Grok, Mode::Auto);
    call(&mut acp, "c1", "git push -f", &skipped());
    assert_eq!(acp.consumed(), None);
    end(&mut acp, json!({"stopReason":"end_turn","_meta":{"usage":{"inputTokens":50,"outputTokens":25}}}));
    acp.parse(&json!({"id": acp.prompt_id, "error": {"code": 1, "message": "boom"}}));
    assert_eq!(acp.consumed().map(|u| (u.input_tokens, u.output_tokens)), Some((50, 25)));
}

#[test]
fn a_no_of_the_persons_ends_the_turn_as_before_and_one_with_nobody_there_does_not() {
    for (mode, there) in [(Mode::Ask, None), (Mode::Edit, None), (Mode::Auto, Some(false)), (Mode::Auto, None), (Mode::Plan, Some(true))] {
        for (stop, failure) in [("cancelled", "antigravity ACP stopped: cancelled"), ("end_turn", "the CLI returned an empty response")] {
            let mut acp = acp(Agent::Antigravity, mode);
            acp.set_unattended(there);
            call(&mut acp, "c1", "git push -f", &Decision::Deny { reason: "a hook refused it: use a branch".into() });
            let (events, prompt) = end(&mut acp, json!({"stopReason": stop}));
            if there == Some(true) || (there.is_none() && mode == Mode::Auto) {
                assert!(prompt.unwrap().contains("Why: a hook refused it: use a branch"));
                continue;
            }
            assert_eq!(prompt, None);
            assert!(matches!(events.last(), Some(Event::Failed { message }) if message == failure), "{mode} {stop}: {events:?}");
        }
    }
}

#[test]
fn it_is_told_again_until_nothing_new_comes_of_it() {
    let mut acp = acp(Agent::Antigravity, Mode::Auto);
    call(&mut acp, "c1", "git push -f", &skipped());
    for told in 1..=4 {
        let (_, prompt) = end(&mut acp, json!({"stopReason":"end_turn"}));
        assert!(prompt.unwrap().contains("git push -f"), "{told}: named again to an agent that stays silent");
    }
    let (events, prompt) = end(&mut acp, json!({"stopReason":"end_turn"}));
    assert_eq!(prompt, None);
    assert!(matches!(events.last(), Some(Event::Failed { message }) if message.contains("empty response")), "{events:?}");

    let mut acp = super::go_on::acp(Agent::Antigravity, Mode::Auto);
    let steps = (0..40).take_while(|step| {
        call(&mut acp, &format!("c{step}"), &format!("npm publish part{step}"), &skipped());
        end(&mut acp, json!({"stopReason":"end_turn"})).1.is_some()
    });
    assert_eq!(steps.count(), 10, "each is a step of its own, but not for ever");

    let mut acp = super::go_on::acp(Agent::Antigravity, Mode::Auto);
    let mut prompts = 0;
    for turn in 0..400 {
        call(&mut acp, &format!("a{turn}"), "cargo test", &Decision::Allow);
        ends(&mut acp, &format!("a{turn}"), "completed");
        call(&mut acp, &format!("b{turn}"), &format!("git push -f v{turn}"), &skipped());
        say(&mut acp, "Stopped.");
        let (events, prompt) = end(&mut acp, json!({"stopReason":"cancelled"}));
        if prompt.is_none() {
            assert!(matches!(events.last(), Some(Event::Finished(f)) if f.text.starts_with("Stopped.")), "what it said is the answer: {events:?}");
            break;
        }
        prompts += 1;
    }
    assert_eq!(prompts, crate::domain::left_out::IN_A_TURN);
}

#[test]
fn an_agent_that_only_ever_tries_the_same_call_again_is_not_told_for_ever() {
    let mut acp = acp(Agent::Antigravity, Mode::Auto);
    let prompts = (0..40).take_while(|turn| {
        call(&mut acp, &format!("a{turn}"), "ls", &Decision::Allow);
        ends(&mut acp, &format!("a{turn}"), "completed");
        call(&mut acp, &format!("b{turn}"), "git push -f", &skipped());
        end(&mut acp, json!({"stopReason":"cancelled"})).1.is_some()
    });
    assert_eq!(prompts.count(), 4, "the first, and three that had nothing new to say");
}

#[test]
fn an_agent_that_gets_on_with_the_task_may_meet_the_same_refusals_all_night() {
    let mut acp = acp(Agent::Antigravity, Mode::Auto);
    for step in 0..60 {
        call(&mut acp, &format!("a{step}"), &format!("cargo test -p part{step}"), &Decision::Allow);
        ends(&mut acp, &format!("a{step}"), "completed");
        for (again, command) in ["git push -f", "npm publish"].into_iter().enumerate() {
            call(&mut acp, &format!("b{step}-{again}"), command, &skipped());
            assert!(end(&mut acp, json!({"stopReason":"end_turn"})).1.is_some(), "step {step}, {command}");
        }
    }
}

#[test]
fn text_and_consumption_of_the_prompts_add_up() {
    let mut acp = acp(Agent::Antigravity, Mode::Auto);
    say(&mut acp, "I'll push.");
    call(&mut acp, "c1", "git push -f", &skipped());
    acp.parse(&update(json!({"sessionUpdate":"usage_update","used":7_000,"size":1_000_000})));
    let (events, _) = end(&mut acp, json!({"stopReason":"end_turn","usage":{"inputTokens":1_000,"outputTokens":50,"cachedReadTokens":800}}));
    assert_eq!(events.iter().filter(|e| matches!(e, Event::Text(_))).count(), 0, "said before the call, and shown then: {events:?}");
    acp.parse(&update(json!({"sessionUpdate":"usage_update","used":9_000})));
    say(&mut acp, "Done without it.");
    let (events, _) = end(&mut acp, json!({"stopReason":"end_turn","usage":{"inputTokens":2_000,"outputTokens":7,"cachedReadTokens":1_500}}));
    let [Event::Text(said), Event::Finished(finish)] = &events[..] else { panic!("{events:?}") };
    assert_eq!((said.as_str(), finish.text.as_str()), ("Done without it.", "I'll push.\n\nDone without it."));
    let usage = finish.usage;
    assert_eq!((usage.measurement, usage.input_tokens, usage.cached_input_tokens, usage.output_tokens), (Measurement::Reported, 3_000, 2_300, 57));
    assert_eq!((usage.context_tokens, usage.window_tokens), (Some(9_000), Some(1_000_000)));

    let mut acp = super::go_on::acp(Agent::Antigravity, Mode::Auto);
    call(&mut acp, "c1", "git push -f", &skipped());
    end(&mut acp, json!({"stopReason":"end_turn"}));
    say(&mut acp, "Done.");
    let (events, _) = end(&mut acp, json!({"stopReason":"end_turn","usage":{"inputTokens":2_000,"outputTokens":7}}));
    assert!(matches!(events.last(), Some(Event::Finished(f)) if f.usage.measurement == Measurement::Unavailable), "half of it would understate the turn: {events:?}");
}

#[test]
fn a_call_that_runs_across_the_prompts_keeps_its_row_and_an_id_used_again_is_a_new_call() {
    let mut acp = acp(Agent::Antigravity, Mode::Auto);
    call(&mut acp, "long", "npm run dev", &Decision::Allow);
    ends(&mut acp, "long", "in_progress");
    call(&mut acp, "c1", "git push -f", &skipped());
    ends(&mut acp, "c1", "failed");
    let (events, prompt) = end(&mut acp, json!({"stopReason":"end_turn"}));
    assert!(prompt.is_some() && !events.iter().any(|e| matches!(e, Event::ToolResult { .. })), "{events:?}");
    let events = acp.parse(&update(json!({"sessionUpdate":"tool_call","toolCallId":"c1","name":"run_command","kind":"execute","status":"in_progress","rawInput":{"CommandLine":"ls"}})));
    assert!(matches!(&events[..], [Event::Call(id), Event::Tool(row)] if id == "c1" && row == "Bash ls"), "{events:?}");
    assert!(matches!(&ends(&mut acp, "c1", "completed")[..], [Event::Call(_), Event::ToolResult { ok: true, .. }]));
    assert!(matches!(&ends(&mut acp, "long", "completed")[..], [Event::Call(id), Event::ToolResult { ok: true, .. }] if id == "long"));
}

#[test]
fn a_question_nobody_answered_in_auto_mode_is_followed_by_a_prompt_to_pick() {
    let ask = |acp: &mut Acp, mode: &str| {
        acp.parse(&json!({"id":70,"method":"elicitation/create","params":{"sessionId":"s","mode":mode,"message":"Which port?",
            "requestedSchema":{"type":"object","properties":{"port":{"type":"string"}}}}}))
    };
    for mode in [Mode::Auto, Mode::Ask] {
        let mut acp = acp(Agent::Antigravity, mode);
        let events = ask(&mut acp, "form");
        let [Event::ElicitationRequest(req)] = &events[..] else { panic!("{events:?}") };
        acp.elicitation_answer(req, &ElicitationAnswer::Decline).unwrap();
        let (_, prompt) = end(&mut acp, json!({"stopReason":"end_turn"}));
        assert_eq!(prompt.is_some_and(|p| p.contains("Which port?") && p.contains("pick the most sensible choice yourself")), mode == Mode::Auto, "{mode}");
    }
    let mut acp = acp(Agent::Antigravity, Mode::Auto);
    assert!(ask(&mut acp, "audio").is_empty());
    acp.drain();
    assert!(end(&mut acp, json!({"stopReason":"end_turn"})).1.is_some(), "one Kael can't show is not answered either");
}

#[test]
fn a_usage_limit_is_not_talked_over() {
    let mut acp = acp(Agent::Antigravity, Mode::Auto);
    call(&mut acp, "c1", "git push -f", &skipped());
    say(&mut acp, "\u{26a0} 5-hour third-party usage limit reached. Resets in 3h.");
    let (events, prompt) = end(&mut acp, json!({"stopReason":"end_turn"}));
    assert_eq!(prompt, None);
    assert!(matches!(&events[..], [Event::Failed { message }] if message.contains("usage limit")), "{events:?}");
}
