use super::*;

#[test]
fn all_modes_and_resumed_sessions_complete_setup() {
    for mode in Mode::ALL {
        for session in [None, Some("s")] {
            setup(&mut Acp::default(), mode, session);
        }
    }
}

#[test]
fn occupancy_updates_do_not_report_consumed_usage_and_each_turn_resets_it() {
    for agent in [Agent::Antigravity, Agent::Grok] {
        for context_tokens in [None, Some(0), Some(50_000)] {
            let mut acp = Acp::for_agent(agent);
            setup(&mut acp, Mode::Ask, None);
            if let Some(used) = context_tokens {
                acp.parse(&update(json!({"sessionUpdate":"usage_update","used":used})));
            }
            acp.parse(&update(json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"done"}})));
            let events = acp.parse(&json!({"id":5,"result":{"stopReason":"end_turn"}}));
            let Some(Event::Finished(finish)) = events.last() else { panic!("{events:?}") };
            assert_eq!(finish.usage, Usage { measurement: Measurement::Unavailable, context_tokens, ..Usage::default() });
            acp.start(&request(Mode::Ask, Some("s")));
            assert_eq!(acp.usage, Usage { measurement: Measurement::Unavailable, ..Usage::default() });
        }
    }
}


#[test]
fn consumption_reported_with_the_finished_prompt_is_used_and_half_reports_are_not() {
    let finish = |usage: Value| {
        let mut acp = Acp::for_agent(Agent::Antigravity);
        setup(&mut acp, Mode::Ask, None);
        acp.parse(&update(json!({"sessionUpdate":"usage_update","used":7_000})));
        acp.parse(&update(json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"done"}})));
        let events = acp.parse(&json!({"id":5,"result":{"stopReason":"end_turn","usage":usage}}));
        let Some(Event::Finished(finish)) = events.last() else { panic!("{events:?}") };
        finish.usage
    };
    assert_eq!(
        finish(json!({"inputTokens":1_000,"outputTokens":50,"cachedReadTokens":800})),
        Usage { measurement: Measurement::Reported, input_tokens: 1_000, cached_input_tokens: 800, output_tokens: 50, context_tokens: Some(7_000),
            cache_written_tokens: None,
            cache_written_1h_tokens: None,
            window_tokens: None }
    );
    assert_eq!(finish(json!({"inputTokens":10,"outputTokens":0,"cachedReadTokens":99})).cached_input_tokens, 10, "the cached share cannot exceed the input");
    for half in [json!({"inputTokens":1_000}), json!({"outputTokens":5}), json!({"inputTokens":"1","outputTokens":2}), json!(null), json!("x")] {
        let usage = finish(half);
        assert_eq!((usage.measurement, usage.input_tokens, usage.output_tokens), (Measurement::Unavailable, 0, 0));
    }
}

#[test]
fn errors_cancellation_and_blank_answers_remain_failures() {
    let mut acp = Acp::default();
    setup(&mut acp, Mode::Edit, None);
    for ev in [
        json!({"id":3,"error":{"message":"unknown model"}}),
        json!({"id":5,"result":{"stopReason":"cancelled"}}),
        json!({"id":5,"result":{"stopReason":"end_turn"}}),
    ] {
        assert!(matches!(&acp.parse(&ev)[..], [Event::Failed { .. }]));
    }
}

#[test]
fn replayed_history_is_not_the_new_answer() {
    let mut acp = Acp::default();
    acp.start(&request(Mode::Edit, Some("s")));
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    assert!(acp
        .parse(&update(
            json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"old answer"}})
        ))
        .is_empty());
    assert!(acp.text.is_empty());
}

#[test]
fn the_size_of_a_usage_update_is_the_agents_own_context_window() {
    let mut acp = Acp::for_agent(Agent::Antigravity);
    setup(&mut acp, Mode::Ask, None);
    acp.parse(&update(json!({"sessionUpdate":"usage_update","used":7_000,"size":1_048_576})));
    acp.parse(
        &update(
            json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"done"}})
        )
    );
    let events = acp.parse(
        &json!({"id":5,"result":{"stopReason":"end_turn","usage":{"inputTokens":10,"outputTokens":1}}})
    );
    let Some(Event::Finished(finish)) = events.last() else { panic!("{events:?}") };
    assert_eq!(
        (finish.usage.context_tokens, finish.usage.window_tokens),
        (Some(7_000), Some(1_048_576))
    );
}

#[test]
fn extra_folders_ride_on_the_session_only_when_the_agent_takes_them() {
    let with_dirs = || TurnRequest { extra_dirs: vec!["/src/jev-sync".into()], ..request(Mode::Edit, None) };
    for agent in [Agent::Antigravity, Agent::Grok, Agent::DeepSeek] {
        let mut acp = Acp::for_agent(agent);
        acp.start(&with_dirs());
        let caps = json!({"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"additionalDirectories":{}}}});
        assert!(acp.parse(&json!({"id":1,"result":caps})).is_empty(), "{agent:?}");
        let sent: Value = serde_json::from_str(&acp.drain()[0]).unwrap();
        assert_eq!(sent["params"]["additionalDirectories"], json!(["/src/jev-sync"]), "{agent:?}");

        let mut acp = Acp::for_agent(agent);
        acp.start(&with_dirs());
        let events = acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
        if agent == Agent::Antigravity {
            assert!(events.is_empty(), "Antigravity passes extra_dirs via --add-dir: {events:?}");
            let sent: Value = serde_json::from_str(&acp.drain()[0]).unwrap();
            assert!(sent["params"].get("additionalDirectories").is_none(), "{sent}");
        } else {
            assert!(matches!(events.as_slice(), [Event::Failed { message }] if message.contains("can't reach the session's other folders")), "{agent:?}: {events:?}");
            assert!(acp.drain().is_empty(), "nothing is sent to an agent that would work without the folders");
        }
    }
}

#[test]
fn a_turn_without_extra_folders_never_sends_the_field() {
    let mut acp = Acp::default();
    acp.start(&request(Mode::Edit, None));
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1,"agentCapabilities":{"sessionCapabilities":{"additionalDirectories":{}}}}}));
    let sent: Value = serde_json::from_str(&acp.drain()[0]).unwrap();
    assert!(sent["params"].get("additionalDirectories").is_none(), "{sent}");
}

#[test]
fn antigravity_third_party_quota_banner_with_no_usage_fails_instead_of_finishing() {
    let banner = "\n⚠ Third-party quota reached. Please switch to Gemini models or upgrade your subscription to increase your limits. Resets in 40h18m44s.\n";
    let mut acp = Acp::for_agent(Agent::Antigravity);
    setup(&mut acp, Mode::Auto, None);
    acp.parse(&update(json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":banner}})));
    let events = acp.parse(&json!({"id":5,"result":{"stopReason":"end_turn"}}));
    assert!(
        matches!(events.as_slice(), [Event::Failed { message }] if message.contains("Third-party quota reached") && message.contains("40h18m44s")),
        "{events:?}"
    );

    let mut acp = Acp::for_agent(Agent::Antigravity);
    setup(&mut acp, Mode::Auto, None);
    let explanation = format!("Antigravity prints this when exhausted:\n```\n{banner}\n```\nYou can switch to Gemini.");
    acp.parse(&update(json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":explanation}})));
    let events = acp.parse(&json!({"id":5,"result":{"stopReason":"end_turn","usage":{"inputTokens":100,"outputTokens":25}}}));
    assert!(matches!(events.last(), Some(Event::Finished(_))), "a real answer quoting the banner finishes normally: {events:?}");
}

#[test]
fn antigravity_mid_turn_usage_limit_after_tool_calls_and_usage_fails_with_banner_line() {
    let mut acp = Acp::for_agent(Agent::Antigravity);
    setup(&mut acp, Mode::Auto, None);
    acp.parse(&update(json!({
        "sessionUpdate": "tool_call",
        "toolCallId": "call-1",
        "kind": "edit",
        "title": "Edit setup.mjs"
    })));
    acp.parse(&update(json!({
        "sessionUpdate": "tool_call_update",
        "toolCallId": "call-1",
        "status": "completed",
        "content": []
    })));
    acp.parse(&update(json!({
        "sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": "Now I'll stop the session and start it again.\n"}
    })));
    let banner = "⚠ 5-hour third-party usage limit reached. Switch to Gemini models or wait for your limit to reset. Resets in 3h37m33s.";
    acp.parse(&update(json!({
        "sessionUpdate": "agent_message_chunk",
        "content": {"type": "text", "text": banner}
    })));
    let events = acp.parse(&json!({
        "id": 5,
        "result": {"stopReason": "end_turn", "usage": {"inputTokens": 332000, "outputTokens": 1200}}
    }));
    assert_eq!(events, vec![Event::Failed { message: banner.to_string() }]);
}
