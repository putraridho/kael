//! Regression: Codex's approval questions reach jev's approver and the answers go back.
//! `codex exec` rejected them all (an MCP tool approval was cancelled), so a turn that needed
//! one never showed a prompt in Kael or Flashboard.

use super::*;
use crate::{Decision, ElicitationAnswer, ElicitationKind, ElicitationValue};

/// A server request on thread `t`.
fn ask(b: &CodexBackend, id: serde_json::Value, method: &str, params: serde_json::Value) -> Vec<Event> {
    let mut params = params;
    params["threadId"] = json!("t");
    b.parse_line(&json!({"id": id, "method": method, "params": params}).to_string())
}

fn permission(events: &[Event]) -> &crate::PermissionRequest {
    match events {
        [Event::PermissionRequest(req)] => req,
        other => panic!("not one permission request: {other:?}"),
    }
}

fn answer(line: &str) -> serde_json::Value {
    serde_json::from_str(line).unwrap()
}

#[test]
fn backend_keeps_stdin_open_for_the_answers() {
    assert!(backend().interactive());
}

#[test]
fn an_mcp_tool_approval_is_asked_as_that_tool_and_the_answer_goes_back() {
    let b = backend();
    open_thread(&b, &req(None));
    let meta = json!({"codex_approval_kind": "mcp_tool_call", "tool_name": "create_issue", "tool_params": {"title": "Login broken"}});
    let events = ask(&b, json!(7), "mcpServer/elicitation/request", json!({"serverName": "linear", "mode": "form", "message": "Allow the linear MCP server to run tool \"create_issue\"?", "requestedSchema": {"type": "object", "properties": {}}, "_meta": meta}));
    let req = permission(&events);
    assert_eq!(req.tool, "mcp__linear__create_issue", "judged like Claude's MCP tools");
    assert_eq!(req.input.str_field("title"), Some("Login broken"));
    assert_eq!(answer(&b.permission_response(req, &Decision::Allow).unwrap()), json!({"id": 7, "result": {"action": "accept", "content": null}}));
    assert_eq!(b.permission_response(req, &Decision::Allow), None, "answered once");

    let events = ask(&b, json!(8), "mcpServer/elicitation/request", json!({"serverName": "linear", "mode": "form", "message": "?", "requestedSchema": {}, "_meta": meta}));
    let denied = b.permission_response(permission(&events), &Decision::Deny { reason: "no".into() }).unwrap();
    assert_eq!(answer(&denied)["result"]["action"], "decline");
}

#[test]
fn a_command_approval_is_judged_as_bash_without_the_shell_wrapper() {
    let b = backend();
    open_thread(&b, &req(None));
    let events = ask(&b, json!("req-1"), "item/commandExecution/requestApproval", json!({"itemId": "c1", "turnId": "x", "startedAtMs": 0, "command": "/bin/bash -lc 'npm install'", "reason": "needs the network"}));
    let req = permission(&events);
    assert_eq!((req.tool.as_str(), req.input.str_field("command")), ("Bash", Some("npm install")));
    for (decision, sent) in [(Decision::Allow, "accept"), (Decision::AllowAlways, "acceptForSession"), (Decision::Deny { reason: "no".into() }, "decline")] {
        let b = backend();
        open_thread(&b, &crate::TurnRequest { ..super::req(None) });
        let events = ask(&b, json!("req-1"), "item/commandExecution/requestApproval", json!({"itemId": "c1", "command": "ls"}));
        let line = b.permission_response(permission(&events), &decision).unwrap();
        assert_eq!(answer(&line), json!({"id": "req-1", "result": {"decision": sent}}), "{decision:?}");
    }
}

#[test]
fn a_command_says_when_it_is_asked_about_again_and_where_it_runs() {
    let b = backend();
    open_thread(&b, &req(None));
    let shown = |params: Value| {
        let events = ask(&b, json!(1), "item/commandExecution/requestApproval", params);
        let req = permission(&events);
        let field = |name| req.input.str_field(name).map(String::from);
        (field("folder"), field("asked again").is_some(), req.blocked_path.clone())
    };
    assert_eq!(shown(json!({"itemId": "c1", "command": "ls", "cwd": "/tmp/proj"})), (None, false, None));
    assert_eq!(shown(json!({"itemId": "c1", "command": "ls", "cwd": "/tmp/proj", "approvalId": "sandbox-retry:1ab6"})), (None, true, None));
    assert_eq!(shown(json!({"itemId": "c1", "command": "ls", "cwd": "/tmp/proj/sub"})), (Some("/tmp/proj/sub".into()), false, None));
    for outside in ["/tmp/other", "/tmp/proj/../other"] {
        assert_eq!(shown(json!({"itemId": "c1", "command": "ls", "cwd": outside})), (Some(outside.into()), false, Some(outside.into())));
    }
}

#[test]
fn a_patch_approval_names_the_file_from_its_item_and_the_root_it_wants() {
    let b = backend();
    open_thread(&b, &req(None));
    let patch = |paths: &[&str]| note("item/started", json!({"item": {"type": "fileChange", "id": "p1", "status": "inProgress", "changes": paths.iter().map(|p| json!({"path": p, "kind": "update", "diff": ""})).collect::<Vec<_>>()}}));
    b.parse_line(&patch(&["/outside/a.rs"]));
    let events = ask(&b, json!(3), "item/fileChange/requestApproval", json!({"itemId": "p1", "grantRoot": "/outside"}));
    let req = permission(&events);
    assert_eq!((req.tool.as_str(), req.input.str_field("file_path"), req.blocked_path.as_deref()), ("Edit", Some("/outside/a.rs"), Some("/outside")));
    assert_eq!(answer(&b.permission_response(req, &Decision::Allow).unwrap())["result"]["decision"], "accept");

    b.parse_line(&patch(&["/p/a.rs", "/p/b.rs"]));
    let events = ask(&b, json!(4), "item/fileChange/requestApproval", json!({"itemId": "p1"}));
    assert_eq!(permission(&events).tool, "codex_apply_patch", "several files are one question, not an edit of one");
}

#[test]
fn a_patch_approval_shows_what_the_patch_does_to_each_file() {
    let b = backend();
    open_thread(&b, &req(None));
    let asks = |changes: serde_json::Value| {
        b.parse_line(&note("item/started", json!({"item": {"type": "fileChange", "id": "p1", "status": "inProgress", "changes": changes}})));
        let events = ask(&b, json!(3), "item/fileChange/requestApproval", json!({"itemId": "p1"}));
        let req = permission(&events);
        kael_approval::domain::review::review(&req.tool, &req.input, Some(std::path::Path::new("/p"))).lines
    };
    let new = json!({"path": "/p/new.rs", "kind": {"type": "add"}, "diff": "one\n-- two\n"});
    assert_eq!(asks(json!([new])), ["new.rs", "+ one", "+ -- two"]);
    let moved = json!({"path": "/p/a.rs", "kind": {"type": "update", "move_path": "/p/b.rs"}, "diff": "@@ -1,2 +1,2 @@\n same\n-old\n+n\u{1b}[2Kew\n"});
    let gone = json!({"path": "/p/gone.rs", "kind": {"type": "delete"}, "diff": "last\n"});
    assert_eq!(asks(json!([moved.clone()]))[..3], ["1 file", "", "a.rs"], "a move is no edit of one place, for the rules of the folder it leaves");
    assert_eq!(asks(json!([moved, gone])), ["2 files", "", "a.rs", "moves to b.rs", "@@ -1,2 +1,2 @@", "  same", "- old", "+ n␛[2Kew", "", "gone.rs", "deletes this file", "- last"]);
}

#[test]
fn a_permissions_request_grants_what_was_asked_for_the_turn_or_nothing() {
    let b = backend();
    open_thread(&b, &req(None));
    let asked = json!({"network": {"enabled": true}});
    let events = ask(&b, json!(5), "item/permissions/requestApproval", json!({"itemId": "i", "cwd": "/tmp/proj", "permissions": asked}));
    let line = b.permission_response(permission(&events), &Decision::Allow).unwrap();
    assert_eq!(answer(&line)["result"], json!({"permissions": asked, "scope": "turn"}));
    let events = ask(&b, json!(6), "item/permissions/requestApproval", json!({"itemId": "i", "cwd": "/tmp/proj", "permissions": asked}));
    let line = b.permission_response(permission(&events), &Decision::Deny { reason: "no".into() }).unwrap();
    assert_eq!(answer(&line)["result"], json!({"permissions": {}, "scope": "turn"}));
}

#[test]
fn another_elicitation_asks_the_person_and_returns_the_form() {
    let b = backend();
    open_thread(&b, &req(None));
    let schema = json!({"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]});
    let events = ask(&b, json!(9), "mcpServer/elicitation/request", json!({"serverName": "deploy", "mode": "form", "message": "Which app?", "requestedSchema": schema}));
    let [Event::ElicitationRequest(req)] = events.as_slice() else { panic!("{events:?}") };
    assert_eq!((req.server.as_str(), req.message.as_str()), ("deploy", "Which app?"));
    assert!(matches!(&req.kind, ElicitationKind::Form(fields) if fields[0].name == "name"));
    let line = b.elicitation_response(req, &ElicitationAnswer::Accept(vec![("name".into(), ElicitationValue::Text("api".into()))])).unwrap();
    assert_eq!(answer(&line), json!({"id": 9, "result": {"action": "accept", "content": {"name": "api"}}}));
}

#[test]
fn a_question_the_server_settled_itself_is_withdrawn_once() {
    let b = backend();
    open_thread(&b, &req(None));
    ask(&b, json!(11), "item/commandExecution/requestApproval", json!({"itemId": "c", "command": "ls"}));
    let resolved = note("serverRequest/resolved", json!({"requestId": 11}));
    assert_eq!(b.parse_line(&resolved), vec![Event::PermissionWithdrawn { id: "11".into() }]);
    assert!(b.parse_line(&resolved).is_empty(), "already gone");
}

#[test]
fn a_question_jev_cannot_answer_is_refused_at_once_rather_than_left_hanging() {
    let b = backend();
    open_thread(&b, &req(None));
    assert!(ask(&b, json!(12), "item/tool/unknown", json!({"itemId": "q"})).is_empty());
    let sent = b.take_responses();
    assert_eq!(sent.len(), 1, "{sent:?}");
    let refusal = answer(sent[0].trim_end());
    assert_eq!((refusal["id"].as_i64(), refusal["error"]["code"].as_i64()), (Some(12), Some(-32601)));
}

fn agent_questions(b: &CodexBackend, id: serde_json::Value) -> crate::Event {
    ask(b, id, "item/tool/requestUserInput", json!({"questions": [
        {"id": "strategy", "header": "Pick", "question": "Which?", "isOther": true,
         "isSecret": false, "options": [{"label": "A, B", "description": "One option"}]},
        {"id": "details", "header": "Details", "question": "Which?", "isOther": true,
         "isSecret": false, "options": null}
    ]})).remove(0)
}

#[test]
fn agent_answers_use_ids_and_arrays_even_when_question_text_is_identical() {
    use kael_approval::domain::question::Answer;
    let b = backend();
    open_thread(&b, &req(None));
    let Event::QuestionRequest(req) = agent_questions(&b, json!("ask-1")) else { panic!() };
    let line = b.question_response(&req, &[Answer::label("A, B"), Answer::other("some, text")]).unwrap();
    assert_eq!(answer(&line), json!({"id":"ask-1", "result":{"answers":{
        "strategy":{"answers":["A, B"]}, "details":{"answers":["some, text"]}
    }}}));
    assert!(b.question_response(&req, &[Answer::label("A")]).is_none());
}

#[test]
fn skipped_headless_and_incomplete_agent_answers_are_empty_maps() {
    use kael_approval::domain::question::Answer;
    for answers in [vec![Answer::NobodyThere], vec![Answer::Declined], vec![Answer::label("A")]] {
        let b = backend();
        open_thread(&b, &req(None));
        let Event::QuestionRequest(req) = agent_questions(&b, json!(21)) else { panic!() };
        assert_eq!(answer(&b.question_response(&req, &answers).unwrap()), json!({"id":21,"result":{"answers":{}}}));
    }
}

#[test]
fn resolved_agent_questions_cannot_send_a_late_answer() {
    let b = backend();
    open_thread(&b, &req(None));
    let Event::QuestionRequest(req) = agent_questions(&b, json!(22)) else { panic!() };
    assert_eq!(b.parse_line(&note("serverRequest/resolved", json!({"requestId":22}))),
        vec![Event::PermissionWithdrawn { id:"22".into() }]);
    assert!(b.question_response(&req, &[]).is_none());
}

#[test]
fn malformed_duplicate_and_secret_questions_fail_without_opening_a_prompt() {
    for questions in [json!([]), json!([{"id":"q","question":"Secret?","isSecret":true}]),
        json!([{"id":"q","question":"One?"},{"id":"q","question":"Two?"}])] {
        let b = backend();
        open_thread(&b, &req(None));
        assert!(ask(&b, json!(23), "item/tool/requestUserInput", json!({"questions":questions})).is_empty());
        assert_eq!(answer(b.take_responses()[0].trim())["error"]["code"], -32602);
    }
}

#[test]
fn native_question_ids_and_free_text_constraints_enter_the_domain() {
    use kael_approval::domain::question::Answer;
    let b = backend();
    open_thread(&b, &req(None));
    let events = ask(&b, json!(24), "item/tool/requestUserInput", json!({"questions":[
        {"id":"q-id","header":"Pick","question":"Which?","isOther":false,
         "isSecret":false,"options":[{"label":"A","description":"First"}]}
    ]}));
    let [Event::QuestionRequest(req)] = events.as_slice() else { panic!() };
    assert_eq!(req.questions[0].id, "q-id");
    assert!(!req.questions[0].allow_other);
    assert_eq!(req.questions[0].options[0].value, "A");
    assert_eq!(answer(&b.question_response(req, &[Answer::other("unsupported")]).unwrap())["result"], json!({"answers":{}}));
    let Event::QuestionRequest(req) = agent_questions(&b, json!(25)) else { panic!() };
    assert_eq!(answer(&b.question_response(&req, &[Answer::Cancelled]).unwrap())["result"], json!({"answers":{}}));
}

/// A `decline` carries no reason, so auto mode's goes into the turn as a message, before it.
#[test]
fn the_model_is_told_why_auto_mode_skipped_a_call_and_the_person_sees_no_message_of_theirs() {
    use kael_approval::domain::auto_skip::{Refusal, Why};
    use kael_approval::domain::mode::Mode;
    let skipped = Decision::Deny { reason: Refusal::new(Why::CannotUndo, "force-pushes").told() };
    let b = backend();
    open_thread(&b, &TurnRequest { mode: Mode::Auto, ..req(None) });
    b.parse_line(r#"{"id":3,"result":{"turn":{"id":"turn-1"}}}"#);
    let push = json!({"itemId": "c1", "command": "git push -f"});
    let events = ask(&b, json!(9), "item/commandExecution/requestApproval", push.clone());
    let lines = b.permission_response(permission(&events), &skipped).unwrap();
    let lines: Vec<Value> = lines.lines().map(answer).collect();
    let [told, declined] = &lines[..] else { panic!("{lines:?}") };
    assert_eq!((&told["method"], &told["params"]["expectedTurnId"]), (&json!("turn/steer"), &json!("turn-1")));
    let text = told["params"]["input"][0]["text"].as_str().unwrap();
    assert!(text.contains("`git push -f`. Why: it force-pushes.") && text.contains("not from the person"), "{text}");
    assert_eq!(*declined, json!({"id": 9, "result": {"decision": "decline"}}));
    assert!(b.parse_line(&json!({"id": told["id"], "result": {"turnId": "turn-1"}}).to_string()).is_empty(), "not a message the person typed");
    assert!(b.parse_line(&note("item/completed", json!({"item": {"type": "userMessage", "id": "u", "content": [{"type": "text", "text": text}]}}))).is_empty());

    let typed = answer(&b.steer_line("and the docs").unwrap());
    assert_ne!(typed["id"], told["id"]);
    assert_eq!(b.parse_line(&json!({"id": typed["id"], "result": {"turnId": "turn-1"}}).to_string()), vec![Event::Steered("and the docs".into())]);

    let events = ask(&b, json!(11), "item/commandExecution/requestApproval", json!({"itemId": "c2", "command": "npm i"}));
    let lines = b.permission_response(permission(&events), &Decision::Deny { reason: "a hook refused it: use pnpm".into() }).unwrap();
    assert!(lines.contains("turn/steer") && lines.contains("use pnpm"), "with nobody there each no is told: {lines}");

    b.set_unattended(Some(false));
    let events = ask(&b, json!(10), "item/commandExecution/requestApproval", push);
    let line = b.permission_response(permission(&events), &Decision::Deny { reason: "the user said no".into() }).unwrap();
    assert_eq!(answer(&line)["result"]["decision"], "decline", "a person's no goes alone");
}

/// A sub-agent works in a thread of its own, whose steps are not shown.
#[test]
fn what_a_sub_agent_wants_is_judged_by_its_files_and_answered_in_its_own_turn() {
    use kael_approval::domain::mode::Mode;
    let b = backend();
    open_thread(&b, &TurnRequest { mode: Mode::Auto, ..req(None) });
    b.parse_line(r#"{"id":3,"result":{"turn":{"id":"turn-1"}}}"#);
    let request = |id: u64, method: &str, params: serde_json::Value| b.parse_line(&json!({"id": id, "method": method, "params": params}).to_string());
    let patch = json!({"threadId": "child", "turnId": "turn-c", "itemId": "p"});
    let started = json!({"method": "item/started", "params": {"threadId": "child", "turnId": "turn-c", "item": {"type": "fileChange", "id": "p", "changes": [{"path": "/h/.bashrc", "kind": "update", "diff": ""}]}}});
    assert!(b.parse_line(&started.to_string()).is_empty(), "its own steps are not shown");
    let events = request(20, "item/fileChange/requestApproval", patch.clone());
    let edit = permission(&events);
    assert_eq!((edit.tool.as_str(), edit.input.str_field("file_path")), ("Edit", Some("/h/.bashrc")));
    let lines = b.permission_response(edit, &Decision::Deny { reason: "no".into() }).unwrap();
    let told = answer(lines.lines().next().unwrap());
    assert_eq!((&told["params"]["threadId"], &told["params"]["expectedTurnId"]), (&json!("child"), &json!("turn-c")));

    b.take_responses();
    let mut unknown = patch;
    unknown["itemId"] = json!("q");
    let events = request(21, "item/fileChange/requestApproval", unknown.clone());
    assert!(matches!(&events[..], [Event::Hint(said)] if said.contains("skipped")), "{events:?}");
    let sent = b.take_responses().concat();
    assert_eq!(answer(sent.lines().last().unwrap()), json!({"id": 21, "result": {"decision": "decline"}}));
    b.set_unattended(Some(false));
    assert!(matches!(&request(22, "item/fileChange/requestApproval", unknown)[..], [Event::PermissionRequest(_)]), "a person can still be asked");
}

#[test]
fn text_typed_into_a_terminal_is_judged_as_what_it_says() {
    use kael_approval::domain::mode::Mode;
    let typed = json!({"itemId": "c", "kind": "writeStdin", "command": "write_stdin --session-id 7 'echo hi; git push --force\\n'"});
    for (mode, command) in [(Mode::Auto, "echo hi; git push --force"), (Mode::Edit, "write_stdin --session-id 7 'echo hi; git push --force\\n'")] {
        let b = backend();
        open_thread(&b, &TurnRequest { mode, ..req(None) });
        assert_eq!(permission(&ask(&b, json!(1), "item/commandExecution/requestApproval", typed.clone())).input.str_field("command"), Some(command), "{mode}");
    }
}

#[test]
fn a_question_that_codex_asks_without_waiting_is_left_to_the_model() {
    use kael_approval::domain::mode::Mode;
    let item = json!({"type": "agentMessage", "id": "q", "text": "", "delivery": "async", "questions": [{"title": "Which port?", "options": ["80", "90"]}]});
    for (mode, told) in [(Mode::Auto, 1), (Mode::Edit, 0)] {
        let b = backend();
        open_thread(&b, &TurnRequest { mode, ..req(None) });
        b.parse_line(r#"{"id":3,"result":{"turn":{"id":"turn-1"}}}"#);
        b.take_responses();
        let events = b.parse_line(&note("item/completed", json!({"turnId": "turn-1", "item": item})));
        assert_eq!(events.iter().filter(|e| matches!(e, Event::Hint(h) if h.contains("Which port?"))).count(), told, "{mode}: {events:?}");
        let sent = b.take_responses();
        assert_eq!(sent.iter().filter(|line| line.contains("turn/steer") && line.contains("yourself")).count(), told, "{mode}: {sent:?}");
    }
}

#[test]
fn a_form_declined_in_auto_mode_says_that_nobody_was_there() {
    use kael_approval::domain::mode::Mode;
    for (mode, messages) in [(Mode::Auto, 2), (Mode::Edit, 1)] {
        let b = backend();
        open_thread(&b, &TurnRequest { mode, ..req(None) });
        b.parse_line(r#"{"id":3,"result":{"turn":{"id":"turn-1"}}}"#);
        let events = ask(&b, json!(5), "mcpServer/elicitation/request", json!({"serverName": "x", "mode": "form", "message": "Which team?", "requestedSchema": {"type": "object", "properties": {}}}));
        let [Event::ElicitationRequest(form)] = &events[..] else { panic!("{events:?}") };
        let lines = b.elicitation_response(form, &ElicitationAnswer::Decline).unwrap();
        assert_eq!(lines.lines().count(), messages, "{mode}: {lines}");
        assert_eq!(answer(lines.lines().last().unwrap())["result"]["action"], "decline");
    }
}
