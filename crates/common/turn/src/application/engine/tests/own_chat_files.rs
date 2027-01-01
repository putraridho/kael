//! The privacy rules on a chat that was started in a provider's own app: what its tools had to do
//! with holds back every provider that gets something of the chat, on every way there.

use super::*;
use super::orchestration::orchestrating;
use super::persistence::{persisting, StateDir};
use crate::domain::privacy::{Policy, Source as From};
use kael_session::domain::own_chat::OwnChat;
use kael_session::infrastructure::session_import::{self, Source};
use serde_json::json;

const ANSWER: &str = "The launch word is mango.";

fn claude_chat(calls: &[serde_json::Value], result: &str) -> String {
    let calls: Vec<_> = calls.iter().enumerate().map(|(n, input)| json!({ "type": "tool_use", "id": format!("c{n}"), "name": if input.get("subagent_type").is_some() { "Task" } else { "Bash" }, "input": input })).collect();
    let results: Vec<_> = (0..calls.len()).map(|n| json!({ "type": "tool_result", "tool_use_id": format!("c{n}"), "content": result })).collect();
    let lines = [json!({ "type": "user", "message": { "role": "user", "content": "look around" } }), json!({ "type": "assistant", "message": { "content": calls } }), json!({ "type": "user", "message": { "role": "user", "content": results } }), json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": ANSWER }] } })];
    lines.map(|line| format!("{line}\n")).concat()
}

fn codex_chat(call: serde_json::Value, result: &str) -> String {
    let said = |role: &str, text: &str| json!({ "payload": { "type": "message", "role": role, "content": [{ "text": text }] } });
    [json!({ "type": "session_meta", "payload": { "id": "theirs" } }), said("user", "look around"), json!({ "payload": call }), json!({ "payload": { "type": "function_call_output", "call_id": "c", "output": result } }), said("assistant", ANSWER)].map(|line| format!("{line}\n")).concat()
}

fn antigravity_chat(name: &str, args: serde_json::Value, result: &str) -> String {
    let lines = [json!({ "source": "USER_EXPLICIT", "type": "USER_INPUT", "content": "look around" }), json!({ "type": "PLANNER_RESPONSE", "tool_calls": [{ "name": name, "args": args }] }), json!({ "type": "TOOL", "content": result }), json!({ "type": "PLANNER_RESPONSE", "content": ANSWER })];
    lines.map(|line| format!("{line}\n")).concat()
}

fn grok_chat(command: &str, result: &str) -> String {
    let update = |update: serde_json::Value| json!({ "params": { "update": update } });
    let lines = [
        json!({ "sessionUpdate": "user_message_chunk", "content": { "type": "text", "text": "look around" }, "_meta": { "promptIndex": 0 } }),
        json!({ "sessionUpdate": "tool_call", "toolCallId": "c", "title": format!("Execute `{command}`"), "rawInput": { "command": command } }),
        json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c", "content": [{ "type": "content", "content": { "type": "text", "text": result } }] }),
        json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": ANSWER } }),
    ];
    lines.map(|line| format!("{}\n", update(line))).concat()
}

/// Opens `text` as a chat of `source`'s app.
fn reads(r: &mut Rig, repo: &Repo, source: Source, text: &str) {
    let (path, file) = match source {
        Source::Antigravity => (repo.0.join("theirs"), ".system_generated/logs/transcript.jsonl"),
        Source::Grok => (repo.0.join("theirs"), "updates.jsonl"),
        Source::ClaudeCode | Source::Codex => (repo.0.join("theirs.jsonl"), ""),
    };
    let file = if file.is_empty() { path.clone() } else { path.join(file) };
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, text).unwrap();
    let turns = session_import::load(source, &path, &repo.0).unwrap();
    assert_eq!((turns.len(), turns[0].reply.as_str()), (1, ANSWER));
    r.engine.read_own_chat(OwnChat { provider: source.provider(), thread: "theirs".into(), path, turns: 1 }, turns, None, NOW);
}

fn rule(r: &mut Rig, rule: &str) {
    r.engine.guards.privacy = Policy::parse(rule, From::User).0;
}

fn told(r: &Rig, provider: ProviderId) -> usize {
    r.started().iter().filter(|started| started.provider == provider).count()
}

#[tokio::test]
async fn another_provider_than_the_chats_own_does_not_get_an_answer_from_a_protected_file() {
    let script = |script: &str| json!({ "type": "custom_tool_call", "name": "exec", "call_id": "c", "input": script });
    let chats = [
        (Source::ClaudeCode, claude_chat(&[json!({ "command": "ls\ncat secrets/prod.yml" })], "")),
        (Source::ClaudeCode, claude_chat(&[json!({ "command": "D=secrets; cat $D/prod.yml" })], "")),
        (Source::ClaudeCode, claude_chat(&[json!({ "command": "grep -rn KEY ." })], "./secrets/prod.yml:1:KEY: mango")),
        (Source::ClaudeCode, claude_chat(&[json!({ "command": "git log -p" })], "commit 1\ndiff --git a/secrets/prod.yml b/secrets/prod.yml\n+KEY")),
        (Source::ClaudeCode, claude_chat(&[json!({ "command": "cat $FILE" })], "")),
        (Source::ClaudeCode, claude_chat(&[json!({ "subagent_type": "Explore", "prompt": "find the key" })], "It is mango")),
        (Source::ClaudeCode, claude_chat(&(0..40).map(|n| json!({ "command": format!("cat src/{n}.rs") })).chain([json!({ "command": "cat secrets/prod.yml" })]).collect::<Vec<_>>(), "")),
        (Source::Codex, codex_chat(json!({ "type": "function_call", "name": "shell", "call_id": "c", "arguments": json!({ "command": ["bash", "-lc", "ls\ncat secrets/prod.yml"] }).to_string() }), "")),
        (Source::Codex, codex_chat(json!({ "type": "function_call", "name": "exec_command", "call_id": "c", "arguments": json!({ "cmd": "cat prod.yml", "workdir": "secrets" }).to_string() }), "")),
        (Source::Codex, codex_chat(json!({ "type": "function_call", "name": "exec_command", "call_id": "c", "arguments": json!({ "cmd": "rg KEY" }).to_string() }), "secrets/prod.yml:KEY: mango")),
        (Source::Codex, codex_chat(script("await tools.exec_command({cmd:\"ls\"}); await tools.exec_command({cmd:\"cat prod.yml\", workdir:\"secrets\"})"), "")),
        (Source::Codex, codex_chat(script("const f = names[0]; await tools.exec_command({cmd:\"cat \" + f})"), "")),
        (Source::Codex, codex_chat(script("apply_patch(\"*** Begin Patch\\n*** Update File: a.md\\n+x\\n*** Update File: secrets/prod.yml\\n+y\\n*** End Patch\")"), "")),
        (Source::Antigravity, antigravity_chat("view_file", json!({ "AbsolutePath": "\"file:///p/../secrets/prod.yml\"" }), "")),
        (Source::Antigravity, antigravity_chat("run_command", json!({ "CommandLine": "\"cat prod.yml\"", "Cwd": "\"secrets\"" }), "")),
        (Source::Antigravity, antigravity_chat("grep_search", json!({ "Query": "\"KEY\"", "SearchPath": "\".\"" }), "File Path: `secrets/prod.yml`\nsecrets/prod.yml:1:KEY")),
        (Source::Grok, grok_chat("cat secrets/prod.yml", "")),
        (Source::Grok, grok_chat("cd secrets && cat prod.yml", "")),
        (Source::Grok, grok_chat("rg -n KEY", "secrets/prod.yml\n1:KEY: mango")),
    ];
    for (n, (source, text)) in chats.into_iter().enumerate() {
        let repo = Repo::new(&format!("files-other-{n}"), false);
        let other = if source == Source::Codex { Claude } else { Codex };
        for refused in [other, source.provider()] {
            let mut r = rig_in(repo.0.clone(), &states_for(&[other, source.provider()]), OK);
            reads(&mut r, &repo, source, &text);
            rule(&mut r, &format!("block secrets/** from {refused}"));
            r.engine.set_pin(Pin::Provider(refused));
            let report = r.turn("go on", want(TaskType::Feature)).await;
            let nobody_can_tell = r.engine.sessions.files().values().all(|files| files.untold().count() > 0);
            if refused == source.provider() && nobody_can_tell {
                continue;
            }
            assert_eq!(told(&r, refused), 0, "{text}");
            assert!(report.message.contains("block secrets/** from"), "{}", report.message);
        }
        let mut r = rig_in(repo.0.clone(), &states_for(&[other]), OK);
        reads(&mut r, &repo, source, &text);
        rule(&mut r, &format!("block keys/** from {other}"));
        r.turn("go on", want(TaskType::Feature)).await;
        let is_any = r.engine.sessions.files().values().any(|files| files.untold().any(|(path, _)| path.starts_with("**")));
        assert_eq!(told(&r, other), usize::from(!is_any), "{text}");
    }
}

#[tokio::test]
async fn a_name_that_the_shell_filled_in_holds_back_the_chats_own_provider_only_where_the_rule_covers_it() {
    for (command, sent) in [("cat s*/prod.yml", 0), ("cat src/*.rs", 1), ("cat $FILE", 1)] {
        let repo = Repo::new("files-own", false);
        let mut r = rig_in(repo.0.clone(), &states_for(&[Claude]), OK);
        reads(&mut r, &repo, Source::ClaudeCode, &claude_chat(&[json!({ "command": command })], ""));
        rule(&mut r, "block secrets/** from claude");
        r.turn("go on", want(TaskType::Feature)).await;
        assert_eq!(told(&r, Claude), sent, "{command}");
    }
}

const READS_IT: &str = "ls\ncat secrets/prod.yml";

#[tokio::test]
async fn a_chat_with_a_protected_file_does_not_go_to_a_refused_provider_when_its_own_one_fails() {
    let repo = Repo::new("files-failover", false);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Claude, Codex]), OK);
    reads(&mut r, &repo, Source::ClaudeCode, &claude_chat(&[json!({ "command": READS_IT })], ""));
    rule(&mut r, "block secrets/** from codex");
    r.script(Claude, QUOTA);
    r.turn("go on", want(TaskType::Feature)).await;
    assert!(told(&r, Claude) > 0 && told(&r, Codex) == 0, "{:?}", r.started());
}

#[tokio::test]
async fn a_chat_that_was_copied_saved_and_opened_again_still_knows_its_files() {
    let (repo, state) = (Repo::new("files-saved", false), StateDir::new("files-saved"));
    let mut r = persisting(&repo, &state, &[Claude, Codex]);
    reads(&mut r, &repo, Source::ClaudeCode, &claude_chat(&[json!({ "command": READS_IT }), json!({ "command": "cat ops/$NAME" })], ""));
    let known = r.engine.sessions.files();
    r.engine.set_pin(Pin::Provider(Claude));
    r.turn("go on", want(TaskType::Feature)).await;
    assert!(r.engine.sessions.own_chat_of(Claude).is_none(), "the copy was made");
    for (rules, sent) in [("block secrets/** from codex", 0), ("block ops/** from codex", 0), ("block keys/** from codex", 1)] {
        let mut r = persisting(&repo, &state, &[Claude, Codex]);
        r.engine.resume().unwrap();
        assert_eq!(r.engine.sessions.files(), known);
        rule(&mut r, rules);
        r.engine.set_pin(Pin::Provider(Codex));
        r.turn("and on", want(TaskType::Feature)).await;
        assert_eq!(told(&r, Codex), sent, "{rules}");
    }
}

#[tokio::test]
async fn what_sums_a_chat_up_and_what_is_forked_from_it_keep_its_files() {
    let repo = Repo::new("files-compact", false);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Claude, Codex]), OK);
    reads(&mut r, &repo, Source::ClaudeCode, &claude_chat(&[json!({ "command": READS_IT }), json!({ "command": "cat ops/$NAME" })], ""));
    let known = r.engine.sessions.files();
    assert_eq!(r.engine.sessions.forked(1).files(), known);
    r.engine.set_pin(Pin::Provider(Codex));
    for rules in ["block secrets/** from codex", "block ops/** from codex"] {
        rule(&mut r, rules);
        r.engine.summary_context(None).engine.run("sum it up", &mut r.ui).await;
        assert_eq!(told(&r, Codex), 0, "{rules}");
    }
    r.engine.continue_session();
    assert_eq!((r.engine.sessions.turns(), r.engine.sessions.files()), (0, known.clone()));
    r.turn("a summary, then: go on", want(TaskType::Feature)).await;
    assert_eq!(told(&r, Codex), 0);
    r.engine.set_pin(Pin::Provider(Claude));
    r.turn("a summary, then: go on", want(TaskType::Feature)).await;
    assert_eq!(told(&r, Claude), 1, "it ran those turns itself");
    assert_eq!(r.engine.sessions.compacted(None).files(), known, "however often it is summed up");
}

#[tokio::test]
async fn a_refused_provider_does_not_name_the_chat_either() {
    let repo = Repo::new("files-name", false);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Codex]), OK);
    reads(&mut r, &repo, Source::ClaudeCode, &claude_chat(&[json!({ "command": READS_IT })], ""));
    rule(&mut r, "block secrets/** from codex");
    assert!(r.engine.ask_for_a_name(|| {}).await.is_err());
    assert_eq!(told(&r, Codex), 0);
}

#[tokio::test]
async fn the_person_hears_which_rule_keeps_the_chat_from_its_own_provider() {
    let repo = Repo::new("files-why", false);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Claude, Codex]), OK);
    reads(&mut r, &repo, Source::ClaudeCode, &claude_chat(&[json!({ "command": READS_IT })], ""));
    rule(&mut r, "block secrets/** from claude");
    r.turn("go on", want(TaskType::Feature)).await;
    assert_eq!((told(&r, Claude), told(&r, Codex)), (0, 1));
    assert!(r.ui.notes.iter().any(|note| note.contains("keep this chat from claude") && note.contains("block secrets/** from claude") && note.contains("codex gets the chat as text")), "{:?}", r.ui.notes);
    assert!(r.engine.sessions.log().last().unwrap().shown.route.contains("keep this chat from claude"));
}

#[tokio::test]
async fn the_judge_hears_nothing_of_a_chat_that_every_other_provider_is_refused() {
    for (command, rules, may) in [("cat $FILE", "block secrets/** from all", false), (READS_IT, "block secrets/** from all", false), ("cat $FILE", "block secrets/** from codex", true), ("cat a.rs", "block secrets/** from all", true)] {
        let repo = Repo::new("files-judge", false);
        let mut r = rig_in(repo.0.clone(), &states_for(&[Claude]), OK);
        reads(&mut r, &repo, Source::ClaudeCode, &claude_chat(&[json!({ "command": command })], ""));
        rule(&mut r, rules);
        assert_eq!(r.engine.guards.may_leave_with(&repo.0, r.engine.sessions.files_of_turns()), may, "{command} {rules}");
        r.engine.judge("go on", &mut r.ui).await;
        assert_eq!(r.ui.notes.iter().any(|note| note.contains("[jev] not asked: the privacy policy")), !may, "{command} {rules}: {:?}", r.ui.notes);
    }
}

#[tokio::test]
async fn the_audit_log_has_a_refusal_of_a_pinned_provider() {
    use crate::application::privacy_audit::AuditLog;
    let repo = Repo::new("files-audit", false);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Claude, Codex]), OK);
    let log = repo.0.join("audit.jsonl");
    r.engine.guards.audit = Some(AuditLog::new(log.clone(), Arc::new(crate::infrastructure::privacy_audit::FilePrivacyAudit)));
    reads(&mut r, &repo, Source::ClaudeCode, &claude_chat(&[json!({ "command": READS_IT })], ""));
    rule(&mut r, "block secrets/** from codex");
    r.engine.set_pin(Pin::Provider(Codex));
    r.turn("go on", want(TaskType::Feature)).await;
    let logged = std::fs::read_to_string(&log).unwrap();
    assert!(logged.lines().any(|line| line.contains("blocked") && line.contains("codex")), "{logged}");
}

#[tokio::test]
async fn a_fork_of_a_chat_that_was_summed_up_keeps_its_files() {
    let repo = Repo::new("files-fork", false);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Claude, Codex]), OK);
    reads(&mut r, &repo, Source::ClaudeCode, &claude_chat(&[json!({ "command": READS_IT })], ""));
    let known = r.engine.sessions.files();
    r.engine.continue_session();
    r.engine.set_pin(Pin::Provider(Claude));
    r.turn("a summary, then: go on", want(TaskType::Feature)).await;
    let fork = r.engine.sessions.forked(1);
    assert_eq!((fork.turns(), fork.files()), (1, known));
}

#[tokio::test]
async fn a_lost_thread_goes_on_as_text_only_where_the_rules_let_it() {
    let repo = Repo::new("files-lost", false);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Claude, Codex]), OK);
    reads(&mut r, &repo, Source::ClaudeCode, &claude_chat(&[json!({ "command": READS_IT })], ""));
    rule(&mut r, "block secrets/** from codex");
    assert!(!r.engine.may_have_the_chat(Codex));
    rule(&mut r, "block keys/** from codex");
    assert!(r.engine.may_have_the_chat(Codex));
}

#[tokio::test]
async fn a_provider_that_lost_its_thread_gets_no_text_that_a_new_rule_keeps_from_it() {
    for (rules, runs) in [("block secrets/** from claude", 1), ("block keys/** from claude", 2)] {
        let repo = Repo::new("files-lost-thread", false);
        let mut r = rig_in(repo.0.clone(), &states_for(&[Claude]), OK);
        reads(&mut r, &repo, Source::ClaudeCode, &claude_chat(&[json!({ "command": READS_IT })], ""));
        r.engine.set_pin(Pin::Provider(Claude));
        r.turn("go on", want(TaskType::Feature)).await;
        let once = repo.0.join("lost");
        std::fs::write(&once, "").unwrap();
        r.script(Claude, format!("if [ -e '{0}' ]; then rm '{0}'; printf 'FAIL:{1}\\n'; else {OK}; fi", once.display(), kael_backend::LOST_THREAD).leak());
        rule(&mut r, rules);
        let before = told(&r, Claude);
        r.turn("and more", want(TaskType::Feature)).await;
        assert_eq!(told(&r, Claude) - before, runs, "{rules}: {:?}", r.ui.notes);
    }
}

#[tokio::test]
async fn what_an_app_read_after_its_chat_was_opened_is_known_once_it_is_copied() {
    let repo = Repo::new("files-grown", false);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Claude, Codex]), OK);
    let chat = claude_chat(&[json!({ "command": "ls" })], "");
    reads(&mut r, &repo, Source::ClaudeCode, &chat);
    rule(&mut r, "block secrets/** from codex");
    let call = json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "later", "name": "Bash", "input": { "command": READS_IT } }] } });
    std::fs::write(repo.0.join("theirs.jsonl"), format!("{chat}{call}\n")).unwrap();
    assert!(r.engine.may_have_the_chat(Codex), "nobody has it from Kael yet");
    r.engine.set_pin(Pin::Provider(Claude));
    r.turn("go on", want(TaskType::Feature)).await;
    assert!(!r.engine.may_have_the_chat(Codex), "{:?}", r.engine.sessions.files());
}

#[tokio::test]
async fn no_worker_runs_on_a_provider_that_may_not_have_the_chat() {
    for (rules, is_kept) in [("block secrets/** from codex", true), ("block keys/** from codex", false)] {
        let repo = Repo::new("files-workers", false);
        let mut r = orchestrating(rig_in(repo.0.clone(), &states_for(&[Claude, Codex]), OK));
        reads(&mut r, &repo, Source::ClaudeCode, &claude_chat(&[json!({ "command": READS_IT })], ""));
        rule(&mut r, rules);
        r.engine.set_pin(Pin::Provider(Claude));
        r.turn("swarm: rename this field everywhere", want(TaskType::Feature)).await;
        let attached = r.attached.lock().unwrap().clone();
        let args = &attached[0].1.args;
        let avoid = args.iter().position(|arg| arg == "--avoid").map(|at| args[at + 1].clone()).unwrap_or_default();
        assert_eq!(avoid.contains("codex:"), is_kept, "{rules}: {avoid}");
    }
}

#[tokio::test]
async fn a_harmless_star_keeps_a_chat_from_others_and_not_from_its_own_provider() {
    for (command, own) in [("cp dist/* public/; cat docs/*", true), ("cat secrets/*", false)] {
        let repo = Repo::new("files-star", false);
        let mut r = rig_in(repo.0.clone(), &states_for(&[Claude, Codex]), OK);
        reads(&mut r, &repo, Source::ClaudeCode, &claude_chat(&[json!({ "command": command })], ""));
        rule(&mut r, "block **/*.pem from all\nblock secrets/** from all");
        assert_eq!((r.engine.may_have_the_chat(Claude), r.engine.may_have_the_chat(Codex)), (own, false), "{command}");
    }
}

#[tokio::test]
async fn what_the_chats_own_provider_copies_is_checked_as_it_is_now() {
    let repo = Repo::new("files-now", false);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Claude]), OK);
    reads(&mut r, &repo, Source::ClaudeCode, &claude_chat(&[json!({ "command": "cat a.rs" })], ""));
    rule(&mut r, "block secrets/** from claude");
    assert!(r.engine.may_have_the_chat(Claude));
    std::fs::write(repo.0.join("theirs.jsonl"), claude_chat(&[json!({ "command": READS_IT })], "")).unwrap();
    assert!(!r.engine.may_have_the_chat(Claude), "it read the file since it was opened");
}
