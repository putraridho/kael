//! The app-server conversation of one turn: the handshake, the thread and the turn requests.

use super::*;

/// The JSON of the one message in `sent` that calls `method`.
fn sent_call(sent: &[String], method: &str) -> serde_json::Value {
    sent.iter()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|m| m["method"] == method)
        .unwrap_or_else(|| panic!("no {method} in {sent:?}"))
}

#[test]
fn a_new_turn_initializes_starts_a_thread_and_sends_the_prompt_as_its_input() {
    let b = backend();
    let sent = open_thread(&b, &req(None));
    assert_eq!(sent_call(&sent, "initialize")["id"], 1);
    assert!(sent_call(&sent, "initialized").get("id").is_none(), "initialized is a notification");
    let thread = sent_call(&sent, "thread/start");
    assert_eq!(thread["params"]["cwd"], "/tmp/proj");
    assert_eq!(thread["params"]["model"], "gpt-x");
    assert_eq!(thread["params"]["approvalsReviewer"], "user", "questions come to the person, not a reviewer model");
    let turn = sent_call(&sent, "turn/start");
    assert_eq!(turn["params"]["threadId"], "t");
    assert_eq!(turn["params"]["input"][0]["text"], "hi");
    assert!(sent.iter().all(|line| line.ends_with('\n') && line.matches('\n').count() == 1), "one message a line: {sent:?}");
}

#[test]
fn a_saved_thread_is_resumed_with_the_same_policy() {
    let sent = open_thread(&backend(), &req(Some("thread-1")));
    let thread = sent_call(&sent, "thread/resume");
    assert_eq!(thread["params"]["threadId"], "thread-1");
    assert_eq!(thread["params"]["approvalPolicy"], "on-request");
    assert!(!sent.iter().any(|line| line.contains("thread/start")));
}

#[test]
fn a_copy_of_a_thread_is_forked_with_the_same_policy_and_never_resumed() {
    let mut b = backend();
    assert!(b.copy_session(None));
    let sent = open_thread(&b, &req(Some("thread-1")));
    let params = &sent_call(&sent, "thread/fork")["params"];
    assert_eq!((params["threadId"].as_str(), params["approvalPolicy"].as_str()), (Some("thread-1"), Some("on-request")));
    assert_eq!(params["excludeTurns"], true, "the whole history would come back on one line");
    assert!(!sent.iter().any(|line| line.contains("thread/resume")));
    assert_eq!(sent_call(&sent, "turn/start")["params"]["threadId"], "t", "the turn goes to the copy");
}

#[test]
fn the_copy_of_a_thread_is_named_before_the_turn_begins_and_is_never_the_original() {
    let forked = |session: Option<&str>, copies: bool, answer: &str| {
        let mut b = backend();
        if copies {
            b.copy_session(None);
        }
        b.stdin_payload(&req(session));
        b.parse_line(r#"{"id":1,"result":{}}"#);
        b.take_responses();
        let events = b.parse_line(&format!(r#"{{"id":2,"result":{{"thread":{{"id":"{answer}"}}}}}}"#));
        (events, b.take_responses().join("").contains("turn/start"))
    };
    assert_eq!(forked(Some("orig"), true, "copy"), (vec![Event::Copied("copy".into())], true));
    assert_eq!(forked(Some("orig"), true, "orig"), (vec![Event::Failed { message: crate::CANT_COPY.into() }], false));
    assert_eq!(forked(Some("orig"), false, "orig"), (vec![], true));
    assert_eq!(forked(None, true, "new"), (vec![], true));
}

#[test]
fn a_thread_that_is_gone_is_said_to_be_lost_only_when_one_was_asked_for() {
    let gone = [
        r#"{"id":2,"error":{"code":-32600,"message":"no rollout found for thread id 01a2"}}"#,
        r#"{"id":2,"error":{"code":-32600,"message":"invalid paginated history lineage for thread 01a2: missing source rollout for 01a1"}}"#,
    ];
    for answer in gone {
        for (session, lost) in [(Some("thread-1"), true), (None, false)] {
            let b = backend();
            b.stdin_payload(&req(session));
            b.parse_line(r#"{"id":1,"result":{}}"#);
            let events = b.parse_line(answer);
            assert!(matches!(&events[..], [Event::Failed { message }] if (message == crate::LOST_THREAD) == lost), "{events:?}");
        }
    }
}

#[test]
fn each_mode_sends_its_sandbox_and_approval_policy_and_never_less_sandbox() {
    use kael_approval::domain::mode::Mode;
    for (mode, sandbox, policy) in [
        (Mode::Ask, "workspace-write", "untrusted"),
        (Mode::Edit, "workspace-write", "on-request"),
        (Mode::Auto, "workspace-write", "on-request"),
        (Mode::Plan, "read-only", "never"),
    ] {
        for session in [None, Some("thread-1")] {
            let sent = open_thread(&CodexBackend::new("codex", "danger-full-access"), &TurnRequest { mode, ..req(session) });
            let method = if session.is_some() { "thread/resume" } else { "thread/start" };
            let params = &sent_call(&sent, method)["params"];
            assert_eq!((params["sandbox"].as_str(), params["approvalPolicy"].as_str()), (Some(sandbox), Some(policy)), "{mode}");
        }
    }
}

#[test]
fn the_turn_settings_go_in_the_config_of_a_new_and_a_resumed_thread() {
    let mut b = backend().with_network(true);
    b.set_effort(crate::Effort::Low);
    for (session, method) in [(None, "thread/start"), (Some("thread-1"), "thread/resume")] {
        let config = &sent_call(&open_thread(&b, &req(session)), method)["params"]["config"];
        assert_eq!(config["model_reasoning_effort"], "low", "{method}");
        assert_eq!(config["sandbox_workspace_write"]["network_access"], true, "{method}");
    }
    let quiet = backend().with_network(false);
    let config = &sent_call(&open_thread(&quiet, &req(None)), "thread/start")["params"]["config"];
    assert_eq!(*config, serde_json::json!({"projects": {"/tmp/proj": {"trust_level": "trusted"}}}), "a new folder is trusted for this thread, not written down as trusted; nothing else is set");
}

/// What a turn sends once Codex answered `config/read` with `answer`.
fn sent_after_config(show: bool, session: Option<&str>, answer: &str) -> Vec<String> {
    let mut b = backend();
    b.set_show_thinking(show);
    b.stdin_payload(&req(session));
    b.parse_line(r#"{"id":1,"result":{}}"#);
    let asked = b.take_responses();
    assert_eq!(sent_call(&asked, "config/read")["params"]["cwd"], "/tmp/proj");
    assert!(!asked.iter().any(|l| l.contains("\"thread/")), "the thread waits for the answer: {asked:?}");
    assert_eq!(b.parse_line(answer), vec![]);
    let mut sent = b.take_responses();
    b.parse_line(r#"{"id":2,"result":{"thread":{"id":"t"}}}"#);
    sent.extend(b.take_responses());
    sent
}

#[test]
fn codex_is_asked_for_a_reasoning_summary_only_while_the_person_reads_it() {
    let unset = r#"{"id":4,"result":{"config":{"model":"gpt-x","model_reasoning_summary":null}}}"#;
    for (session, method) in [(None, "thread/start"), (Some("thread-1"), "thread/resume")] {
        for (show, summary) in [(true, "auto"), (false, "none")] {
            let sent = sent_after_config(show, session, unset);
            assert_eq!(sent_call(&sent, method)["id"], 2);
            assert_eq!(sent_call(&sent, "turn/start")["params"]["summary"], summary, "{method}, shown: {show}");
        }
    }
    let sent = open_thread(&backend(), &req(None));
    assert!(sent_call(&sent, "turn/start")["params"].get("summary").is_none() && !sent.iter().any(|l| l.contains("config/read")), "a worker keeps what Codex does: {sent:?}");
}

#[test]
fn the_persons_own_reasoning_summary_setting_wins() {
    for own in ["none", "concise", "detailed"] {
        let answer = json!({"id": 4, "result": {"config": {"model_reasoning_summary": own}}}).to_string();
        for show in [true, false] {
            assert_eq!(sent_call(&sent_after_config(show, None, &answer), "turn/start")["params"]["summary"], own);
        }
    }
}

#[test]
fn an_account_without_summaries_gets_the_turn_once_more_without_one() {
    let refused = |b: &CodexBackend| {
        let error = json!({"message": "Your organization must be verified to generate reasoning summaries. Please go to: ..."});
        b.parse_line(&note("error", json!({"error": error, "willRetry": false})));
        b.parse_line(&note("turn/completed", json!({"turn": {"id": "u", "status": "failed", "error": error}})))
    };
    let asked = |config: &str| {
        let mut b = backend();
        b.set_show_thinking(true);
        b.stdin_payload(&req(None));
        for line in [r#"{"id":1,"result":{}}"#, config, r#"{"id":2,"result":{"thread":{"id":"t"}}}"#] {
            b.parse_line(line);
        }
        b.take_responses();
        b
    };
    let b = asked(r#"{"id":4,"result":{"config":{}}}"#);
    assert!(matches!(&refused(&b)[..], [Event::Hint(h)] if h.contains("/thinking off")));
    let again = sent_call(&b.take_responses(), "turn/start");
    assert_eq!((&again["params"]["summary"], &again["params"]["input"]), (&json!("none"), &json!([])), "the thread has the prompt already");
    assert!(matches!(&refused(&b)[..], [Event::Failed { .. }]), "once, not for ever");
    let own = asked(r#"{"id":4,"result":{"config":{"model_reasoning_summary":"detailed"}}}"#);
    assert!(matches!(&refused(&own)[..], [Event::Failed { .. }]) && own.take_responses().is_empty(), "the person's own setting is theirs to change");
}

#[test]
fn a_codex_that_cannot_say_its_settings_runs_the_turn_as_before() {
    for answer in [r#"{"id":4,"error":{"code":-32600,"message":"unknown variant `config/read`"}}"#, r#"{"id":4,"result":{}}"#] {
        let sent = sent_after_config(true, None, answer);
        assert!(sent_call(&sent, "turn/start")["params"].get("summary").is_none(), "{sent:?}");
    }
}

#[test]
fn every_image_is_attached_by_path_even_one_with_a_comma() {
    let mut r = req(Some("thread-1"));
    r.images = vec!["/tmp/picture.png".into(), "/tmp/shot 10,30.png".into()];
    let sent = open_thread(&backend(), &r);
    let input = &sent_call(&sent, "turn/start")["params"]["input"];
    assert_eq!(input[0]["text"], "hi", "the prompt is not padded with paths");
    assert_eq!(input[1], json!({"type": "localImage", "path": "/tmp/picture.png"}));
    assert_eq!(input[2], json!({"type": "localImage", "path": "/tmp/shot 10,30.png"}));
}

#[test]
fn a_refused_request_fails_the_turn_with_the_servers_reason() {
    let b = backend();
    b.stdin_payload(&req(Some("gone")));
    b.parse_line(r#"{"id":1,"result":{}}"#);
    let events = b.parse_line(r#"{"id":2,"error":{"code":-32600,"message":"thread gone is archived"}}"#);
    assert_eq!(events, vec![Event::Failed { message: "codex app-server: thread gone is archived".into() }]);
    assert!(b.parse_line(r#"{"id":2,"result":{"thread":{}}}"#).iter().all(|e| matches!(e, Event::Failed { .. })), "no thread id is a failure");
}

#[test]
fn the_recorded_first_turn_streams_tools_text_and_finish() {
    let mut b = backend();
    b.set_streaming(true);
    let all = parse_all(&b, TURN1);
    assert!(all.contains(&Event::TextDelta("hello".into())), "streaming emits delta: {all:?}");
    let Some(Event::Finished(f)) = all.last() else { panic!("{all:?}") };
    assert_eq!(f.session_id.as_deref(), Some("01a1e5a6-9f98-7c21-99f5-6468805d7543"));
    assert!(b.take_responses().iter().any(|l| l.contains("turn/start")), "the handshake ran to the turn");
}

#[test]
fn multi_agent_collab_tool_call_iterates_all_receiver_thread_ids() {
    use crate::{SubAgentKind, SubAgentStep};
    let b = backend();
    open_thread(&b, &req(None));
    let waited = b.parse_line(&note("item/completed", json!({
        "item": {
            "type": "collabAgentToolCall",
            "id": "c_multi",
            "tool": "wait",
            "receiverThreadIds": ["sub1", "sub2"],
            "status": "completed",
            "agentsStates": {
                "sub1": {"status": "completed", "message": "one"},
                "sub2": {"status": "running"}
            }
        }
    })));
    assert_eq!(
        waited,
        vec![
            Event::SubAgent(SubAgentStep { agent_id: "sub1".into(), nickname: None, model: None, prompt: None, kind: SubAgentKind::Done { message: "one".into() } }),
            Event::SubAgent(SubAgentStep { agent_id: "sub2".into(), nickname: None, model: None, prompt: None, kind: SubAgentKind::Running }),
        ]
    );
    let lookups: Vec<String> = b.take_responses().into_iter().filter(|l| l.contains("thread/read")).collect();
    assert_eq!(lookups.len(), 2, "{lookups:?}");
    assert!(lookups[0].contains("sub1") && lookups[1].contains("sub2"));
}

#[test]
fn thread_compacted_notification_emits_a_hint() {
    let b = backend();
    open_thread(&b, &req(None));
    let events = b.parse_line(&note("thread/compacted", json!({})));
    assert!(matches!(&events[..], [Event::Hint(h)] if h.contains("compacted")), "{events:?}");
}

/// A spawned agent's name is not on its own `collabAgentToolCall` item (VERIFIED against
/// installed codex-cli 0.177.4: only the agent's own thread carries `agentNickname`), so the
/// backend asks `thread/read` for it once the agent's id is known, and later rows of the same
/// agent show the resolved name once the answer is back.
#[test]
fn a_new_agents_name_is_looked_up_once_and_then_shown_on_its_later_rows() {
    use crate::{SubAgentKind, SubAgentStep};
    let b = backend();
    open_thread(&b, &req(None));
    let started = b.parse_line(&note("item/started", json!({"item": {"type": "collabAgentToolCall", "id": "c1", "tool": "spawnAgent", "receiverThreadIds": [], "prompt": "audit", "status": "inProgress"}})));
    assert_eq!(started, Vec::<Event>::new(), "no agent named yet");
    let completed = b.parse_line(&note("item/completed", json!({"item": {"type": "collabAgentToolCall", "id": "c1", "tool": "spawnAgent", "receiverThreadIds": ["sub1"], "model": "jitera", "prompt": "audit", "status": "completed", "agentsStates": {"sub1": {"status": "pendingInit"}}}})));
    assert_eq!(completed, vec![Event::SubAgent(SubAgentStep { agent_id: "sub1".into(), nickname: None, model: Some("jitera".into()), prompt: Some("audit".into()), kind: SubAgentKind::Spawned })], "not resolved yet");
    let lookup = b.take_responses().into_iter().find(|l| l.contains("thread/read")).unwrap_or_else(|| panic!("no thread/read sent"));
    let lookup: serde_json::Value = serde_json::from_str(&lookup).unwrap();
    assert_eq!(lookup["params"]["threadId"], "sub1");
    let lookup_id = lookup["id"].as_u64().unwrap();
    assert!(b.parse_line(&format!(r#"{{"id":{lookup_id},"result":{{"thread":{{"agentNickname":"Ptolemy"}}}}}}"#)).is_empty(), "a lookup answer is not shown");
    let waited = b.parse_line(&note("item/completed", json!({"item": {"type": "collabAgentToolCall", "id": "c2", "tool": "wait", "receiverThreadIds": ["sub1"], "status": "completed", "agentsStates": {"sub1": {"status": "completed", "message": "done"}}}})));
    assert_eq!(waited, vec![Event::SubAgent(SubAgentStep { agent_id: "sub1".into(), nickname: Some("Ptolemy".into()), model: None, prompt: None, kind: SubAgentKind::Done { message: "done".into() } })]);
    assert!(!b.take_responses().iter().any(|l| l.contains("thread/read")), "a resolved agent is not looked up again");
}

#[test]
fn a_message_typed_during_the_turn_is_steered_into_it_once_the_turn_has_an_id() {
    let b = backend();
    assert!(b.steerable());
    open_thread(&b, &req(None));
    assert_eq!(b.steer_line("also check the tests"), None, "turn/start has not answered: the message stays queued");
    b.parse_line(r#"{"id":3,"result":{"turn":{"id":"turn-1"}}}"#);
    let line = b.steer_line("also check the tests").expect("a turn/steer request");
    assert!(!line.contains('\n'), "the pump adds the line break");
    let steer: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(steer["method"], "turn/steer");
    assert_eq!(steer["params"]["threadId"], "t");
    assert_eq!(steer["params"]["expectedTurnId"], "turn-1");
    assert_eq!(steer["params"]["input"][0]["text"], "also check the tests");
    let id = steer["id"].as_u64().unwrap();
    let taken = b.parse_line(&json!({"id": id, "result": {"turnId": "turn-1"}}).to_string());
    assert_eq!(taken, vec![Event::Steered("also check the tests".into())]);

    let refused = b.steer_line("one more").unwrap();
    let id = serde_json::from_str::<serde_json::Value>(&refused).unwrap()["id"].as_u64().unwrap();
    let events = b.parse_line(&json!({"id": id, "error": {"code": -32600, "message": "no active turn"}}).to_string());
    assert!(events.is_empty(), "a refused message is not reported, so it runs as the next turn: {events:?}");
}

#[test]
fn a_resumed_thread_that_can_still_write_to_a_folder_held_back_is_refused() {
    let root = std::fs::canonicalize(kael_testkit::scratch_dir::scratch_dir("codex", "held-back")).unwrap();
    for folder in ["project/.codex", "asked", "unknown"] {
        std::fs::create_dir_all(root.join(folder)).unwrap();
    }
    std::fs::write(root.join("project/.codex/config.toml"), "sandbox_workspace_write.writable_roots = ['../../asked']").unwrap();
    let answer = |session: Option<&str>, given: &[&str], roots: &[&str]| {
        let folders = |names: &[&str]| names.iter().map(|name| root.join(name)).collect::<Vec<_>>();
        let b = backend();
        b.stdin_payload(&TurnRequest { dir: root.join("project"), extra_dirs: folders(given), ..req(session) });
        b.parse_line(r#"{"id":1,"result":{}}"#);
        let events = b.parse_line(&json!({"id": 2, "result": {"thread": {"id": "t"}, "sandbox": {"type": "workspaceWrite", "writableRoots": folders(roots)}}}).to_string());
        (events, b.take_responses().iter().any(|line| line.contains("turn/start")))
    };
    let refused = (vec![Event::Failed { message: crate::KEEPS_OLD_FOLDERS.into() }], false);
    assert_eq!(answer(Some("t"), &[], &["asked"]), refused);
    for (session, given, roots) in [(Some("t"), &["asked"][..], &["asked"][..]), (Some("t"), &[], &["unknown"]), (Some("t"), &[], &[]), (None, &[], &["asked"])] {
        assert_eq!(answer(session, given, roots), (vec![], true), "{session:?} {given:?} {roots:?}");
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_turn_may_write_to_its_folder_the_added_ones_the_threads_roots_and_temporary_ones() {
    let folders = |mode| backend().writable_folders(&TurnRequest { mode, dir: "/p".into(), extra_dirs: vec!["/added".into()], ..req(None) }, &json!({"writableRoots": ["/kept", "/added"]}));
    let writable = folders(crate::Mode::Edit);
    assert_eq!(writable[..3], ["/p", "/added", "/kept"].map(std::path::PathBuf::from));
    assert!(writable.contains(&std::env::temp_dir()));
    assert!(folders(crate::Mode::Plan).is_empty());
}

#[test]
fn a_folder_of_the_persons_own_codex_config_is_no_reason_to_leave_a_thread() {
    let root = std::fs::canonicalize(kael_testkit::scratch_dir::scratch_dir("codex", "own-root")).unwrap();
    let project = root.join("project");
    for folder in ["project/.claude", "project/.codex", "mine"] {
        std::fs::create_dir_all(root.join(folder)).unwrap();
    }
    let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(&project).args(args).status().unwrap().success());
    git(&["init", "-q"]);
    std::fs::write(project.join(".claude/settings.local.json"), r#"{"permissions":{"additionalDirectories":["../mine"]}}"#).unwrap();
    git(&["add", "-f", ".claude"]);
    let sandbox = json!({"writableRoots": [root.join("mine")]});
    let turn = TurnRequest { dir: project.clone(), ..req(Some("t")) };
    assert!(backend().has_held_back_roots(&turn, &sandbox));
    std::fs::write(project.join(".codex/config.toml"), "sandbox_workspace_write.writable_roots = ['../../mine']").unwrap();
    assert!(!backend().has_held_back_roots(&turn, &sandbox), "Codex has it from the person, whatever the project asks for");
    let _ = std::fs::remove_dir_all(root);
}
