//! Which files a chat of an app's own had to do with, as each app writes it down.

use super::*;
use crate::domain::files_seen::FilesSeen;
use kael_shared::domain::path_text::glob_matches;
use serde_json::{json, Value};

fn lines(all: &[Value]) -> String {
    all.iter().map(|line| format!("{line}\n")).collect()
}

fn asks(text: &str) -> Value {
    json!({ "type": "user", "message": { "role": "user", "content": text } })
}

fn calls(id: &str, name: &str, input: Value) -> Value {
    json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } })
}

fn gives(id: &str, content: Value) -> Value {
    json!({ "type": "user", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": id, "content": content }] } })
}

fn claude(name: &str, all: &[Value]) -> ChatNow {
    let file = temp(name).join("chat.jsonl");
    write(&file, &lines(all));
    load_all(Source::ClaudeCode, &file).unwrap()
}

fn has(files: &FilesSeen, path: &str) -> bool {
    files.named().any(|named| named == path)
}

fn untold(files: &FilesSeen) -> Vec<&str> {
    files.untold().map(|(path, _)| path).collect()
}

#[test]
fn a_claude_call_is_seen_from_the_folder_the_app_was_in() {
    let mut there = calls("1", "Bash", json!({ "command": "cat live/key.yml && grep -rn KEY more" }));
    there["cwd"] = json!("/p/ops");
    let chat = claude("files-cwd", &[asks("look"), there, gives("1", json!([{ "type": "text", "text": "more/a.yml:3:KEY" }]))]);
    let files = &chat.turns[0].shown.files;
    assert!(["ops/live/key.yml", "live/key.yml", "ops/more/a.yml"].iter().all(|path| has(files, path)), "{files:?}");
    assert_eq!(untold(files), [""; 0]);
    let mut here = calls("1", "Bash", json!({ "command": "cat live/key.yml" }));
    here["cwd"] = json!("/p");
    let files = claude("files-here", &[asks("look"), here]).files;
    assert!(has(&files, "live/key.yml") && files.named().count() == 2, "{files:?}");
}

#[test]
fn what_an_agent_of_claude_code_read_is_in_the_chat_that_agent_had() {
    let agent = |id: &str| calls(id, "Agent", json!({ "description": "find the key", "prompt": "look in ops", "subagent_type": "Explore" }));
    let mut done = gives("1", json!("found it"));
    done["toolUseResult"] = json!({ "agentId": "a1", "content": [] });
    let file = temp("files-agent").join("chat.jsonl");
    write(&file, &lines(&[asks("look"), agent("1"), done.clone(), asks("again"), calls("9", "Read", json!({ "file_path": "/p/a.rs" }))]));
    let any = load_all(Source::ClaudeCode, &file).unwrap();
    assert_eq!((untold(&any.turns[0].shown.files), untold(&any.turns[1].shown.files)), (vec!["**"], vec![]), "its chat is gone");
    let its = [calls("x", "Bash", json!({ "command": "rg KEY" })), gives("x", json!("secrets/a.yml:1:KEY"))].map(|mut line| {
        line["isSidechain"] = json!(true);
        line
    });
    write(&file.with_extension("").join("subagents/agent-a1.jsonl"), &lines(&its));
    let known = load_all(Source::ClaudeCode, &file).unwrap();
    assert!(has(&known.turns[0].shown.files, "secrets/a.yml") && untold(&known.turns[0].shown.files).is_empty());
    write(&file, &lines(&[asks("look"), agent("1")]));
    assert_eq!(untold(&load_all(Source::ClaudeCode, &file).unwrap().turns[0].shown.files), ["**"], "it has not answered yet");
}

#[test]
fn a_file_the_app_shows_the_model_itself_is_known() {
    let shown = json!({ "type": "attachment", "uuid": "b", "parentUuid": "a", "attachment": { "type": "file", "filename": "/p/secrets/a b.png" } });
    let mut read = gives("1", json!([{ "type": "image", "source": {} }]));
    read["toolUseResult"] = json!({ "type": "image", "file": { "filePath": "/p/secrets/c.png" } });
    let chat = claude("files-shown", &[asks("look at @secrets"), shown, calls("1", "Read", json!({ "file_path": "c.png" })), read]);
    assert!(has(&chat.turns[0].shown.files, "secrets/a b.png") && has(&chat.turns[0].shown.files, "secrets/c.png"));
}

#[test]
fn what_was_run_or_shown_beside_a_message_belongs_to_the_next_answer() {
    let chat = claude("files-beside", &[json!({ "type": "user", "message": { "role": "user", "content": "<bash-input>cd ops && cat live/key.yml</bash-input>" } }), asks("what is it?"), calls("1", "Bash", json!({ "command": "ls" }))]);
    assert_eq!(prompts(&chat.turns), ["what is it?"]);
    assert!(has(&chat.turns[0].shown.files, "ops/live/key.yml"), "{:?}", chat.turns[0].shown.files);
}

#[test]
fn what_a_tool_wrote_or_looked_for_is_no_file_it_read() {
    let calls = [
        calls("1", "Write", json!({ "file_path": "/p/.gitignore", "content": ".env\ntarget\n" })),
        calls("2", "Edit", json!({ "file_path": "/p/a.py", "old_string": "x", "new_string": "import secrets\nsecrets.token()" })),
        calls("3", "Bash", json!({ "command": "echo \"stop logging secrets\"", "description": "Say something of secrets" })),
        calls("4", "Grep", json!({ "pattern": "secrets", "output_mode": "content" })),
        calls("5", "Bash", json!({ "command": "ls -R" })),
        gives("5", json!(".env\nsecrets\nsecrets/prod.yml")),
    ];
    let files = claude("files-written", &[&[asks("go")], &calls[..]].concat()).files;
    let is_covered = |rule: &str| files.named().any(|path| glob_matches(rule, path));
    assert!(!is_covered(".env") && !is_covered("secrets/**") && untold(&files).is_empty(), "{files:?}");
    let files = claude("files-written-path", &[asks("go"), json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "1", "name": "Write", "input": { "file_path": "/p/.env", "content": "" } }] } })]).files;
    assert!(has(&files, ".env"), "the file it wrote is one it knows");
}

#[cfg(unix)]
#[test]
fn a_link_in_the_project_is_known_by_where_it_leads() {
    let project = std::fs::canonicalize(temp("files-links")).unwrap();
    write(&project.join("secrets/prod.yml"), "KEY");
    std::os::unix::fs::symlink("secrets/prod.yml", project.join("notes.yml")).unwrap();
    std::os::unix::fs::symlink("secrets", project.join("conf")).unwrap();
    let chat = project.join("chat.jsonl");
    write(&chat, &lines(&[asks("go"), calls("1", "Bash", json!({ "command": "cat notes.yml" })), asks("more"), calls("2", "Read", json!({ "file_path": project.join("conf/prod.yml") }))]));
    let chat = super::super::load_all(Source::ClaudeCode, &chat, &project).unwrap();
    assert!(chat.turns.iter().all(|turn| has(&turn.shown.files, "secrets/prod.yml")), "{:?}", chat.turns);
}

#[test]
fn a_codex_script_runs_where_it_says_and_what_it_puts_together_can_be_any() {
    let codex = |script: &str| {
        let all = [json!({ "payload": { "cwd": "/p", "model": "m" } }), json!({ "payload": { "type": "message", "role": "user", "content": [{ "text": "go" }] } }), json!({ "payload": { "type": "custom_tool_call", "name": "exec", "call_id": "c", "input": script } })];
        let file = temp("files-script").join("chat.jsonl");
        write(&file, &lines(&all));
        load_all(Source::Codex, &file).unwrap().files
    };
    let files = codex("const r = await tools.exec_command({\"cmd\": 'cat key.yml', workdir: \"ops/live\"}); text(r.output)");
    assert!(has(&files, "ops/live/key.yml") && untold(&files).is_empty(), "{files:?}");
    for script in ["await tools.exec_command({cmd})", "await tools.exec_command({cmd: `cat ${file}`})", "await tools.exec_command({cmd: \"cat \" + file})", "await tools.exec_command({cmd: line})"] {
        assert_eq!(untold(&codex(script)), ["**"], "{script}");
    }
    let agent = json!({ "payload": { "type": "function_call", "name": "spawn_agent", "call_id": "c", "arguments": "{\"message\":\"find it\"}" } });
    let file = temp("files-spawn").join("chat.jsonl");
    write(&file, &lines(&[json!({ "payload": { "type": "message", "role": "user", "content": [{ "text": "go" }] } }), agent]));
    assert_eq!(untold(&load_all(Source::Codex, &file).unwrap().files), ["**"]);
}

#[test]
fn what_a_program_printed_is_read_from_groks_bytes_too() {
    let update = |update: Value| json!({ "params": { "update": update } });
    let printed = |text: &str| text.bytes().collect::<Vec<u8>>();
    let all = [
        update(json!({ "sessionUpdate": "user_message_chunk", "content": { "type": "text", "text": "look" }, "_meta": { "promptIndex": 0 } })),
        update(json!({ "sessionUpdate": "tool_call", "toolCallId": "a", "title": "grep", "rawInput": { "pattern": "KEY" } })),
        update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "a", "status": "completed", "content": [{ "type": "content", "content": { "type": "text", "text": "found 1 match" } }], "rawOutput": { "type": "GrepSearch", "stdout": printed("Found 1 matching lines\n/p/secrets/a b.yml\n1:KEY: x\n") } })),
        update(json!({ "sessionUpdate": "tool_call", "toolCallId": "b", "title": "run_terminal_command", "rawInput": { "command": "cat key.yml" } })),
        update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "b", "status": "completed", "rawOutput": { "type": "Bash", "output": printed("KEY"), "command": "cat key.yml", "current_dir": "/p/ops/live" } })),
    ];
    let chat = temp("files-grok");
    write(&chat.join("updates.jsonl"), &lines(&all));
    let files = load_all(Source::Grok, &chat).unwrap().files;
    assert!(has(&files, "secrets/a b.yml") && has(&files, "ops/live/key.yml"), "{files:?}");
}

#[test]
fn what_grok_says_about_a_call_is_not_its_result() {
    let update = |update: Value| json!({ "params": { "update": update } });
    let text = |text: &str| json!([{ "type": "content", "content": { "type": "text", "text": text } }]);
    let input = json!({ "command": "git ls-files '*.rs' | xargs grep -n handle", "description": "look" });
    let all = [
        update(json!({ "sessionUpdate": "user_message_chunk", "content": { "type": "text", "text": "look" }, "_meta": { "promptIndex": 0 } })),
        update(json!({ "sessionUpdate": "tool_call", "toolCallId": "a", "title": "run_terminal_command", "rawInput": input })),
        update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "a", "rawInput": input, "content": text("look") })),
        update(json!({ "sessionUpdate": "tool_call_update", "toolCallId": "a", "status": "completed", "content": text("src/main.rs:2:fn handle() {") })),
    ];
    let chat = temp("files-grok-words");
    write(&chat.join("updates.jsonl"), &lines(&all));
    let files = load_all(Source::Grok, &chat).unwrap().files;
    assert!(has(&files, "src/main.rs") && untold(&files).is_empty(), "{files:?}");
}

#[test]
fn a_file_is_kept_with_the_first_turn_that_had_to_do_with_it() {
    let read = |id: &str, path: &str| calls(id, "Read", json!({ "file_path": path }));
    let chat = claude("files-once", &[asks("one"), read("1", "/p/a.rs"), asks("two"), read("2", "/p/a.rs"), read("3", "/p/b.rs")]);
    let of = |turn: usize| chat.turns[turn].shown.files.named().collect::<Vec<_>>();
    assert_eq!((of(0), of(1)), (vec!["a.rs"], vec!["b.rs"]));
}

fn attached(attachment: Value) -> Value {
    json!({ "type": "attachment", "uuid": "b", "parentUuid": "a", "attachment": attachment })
}

#[test]
fn what_claude_code_puts_beside_a_message_names_its_files() {
    let hook = |fields: Value| {
        let mut hook = json!({ "type": "hook_success", "hookEvent": "SessionStart", "command": "cat secrets/prod.yml" });
        hook.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        hook
    };
    for (n, attachment) in [
        json!({ "type": "instructions", "files": [{ "path": "/p/CLAUDE.md", "content": "x" }, { "path": "/p/secrets/prod.yml", "content": "KEY" }] }),
        hook(json!({ "content": "KEY: x", "stdout": "" })),
        json!({ "type": "hook_blocking_error", "blockingError": { "blockingError": "KEY: x", "command": "cat secrets/prod.yml" } }),
        json!({ "type": "diagnostics", "files": [{ "uri": "file:///p/secrets/prod.yml", "diagnostics": [] }] }),
        json!({ "type": "relevant_memories", "memories": [{ "path": "/p/secrets/prod.yml", "content": "KEY" }] }),
    ].into_iter().enumerate() {
        let chat = claude(&format!("files-attached-{n}"), &[asks("go"), attached(attachment.clone()), calls("1", "Bash", json!({ "command": "ls" }))]);
        assert!(has(&chat.turns[0].shown.files, "secrets/prod.yml"), "{attachment}: {:?}", chat.files);
    }
    let quiet = claude("files-quiet-hook", &[asks("go"), attached(hook(json!({ "content": "", "stdout": "", "stderr": "" }))), calls("1", "Bash", json!({ "command": "ls" }))]);
    assert!(quiet.files.named().eq(["ls"]), "a hook that said nothing gave the model nothing: {:?}", quiet.files);
}

#[test]
fn a_command_file_says_what_it_ran_for_its_text() {
    let project = temp("files-skill");
    write(&project.join(".claude/commands/team/peek.md"), "Say it: !`cat secrets/prod.yml`");
    write(&project.join(".claude/skills/look/SKILL.md"), "The key: !`cd ops && cat key.yml`");
    let chat = project.join("chat.jsonl");
    write(&chat, &lines(&[asks("<command-name>/team:peek</command-name>"), json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "yes" }] } }), asks("more"), calls("1", "Skill", json!({ "skill": "look" }))]));
    let chat = super::super::load_all(Source::ClaudeCode, &chat, &project).unwrap();
    assert!(has(&chat.turns[0].shown.files, "secrets/prod.yml") && has(&chat.turns[1].shown.files, "ops/key.yml"), "{:?}", chat.turns);
}

#[test]
fn a_result_settles_what_its_call_left_open() {
    let of = |name: &str, command: &str, result: Option<&str>| {
        let all: Vec<Value> = [asks("go"), calls("1", "Bash", json!({ "command": command }))].into_iter().chain(result.map(|text| gives("1", json!([{ "type": "text", "text": text }])))).collect();
        claude(name, &all).files
    };
    assert!(untold(&of("files-open-1", "rg KEY $DIR", Some("src/a.rs:1:KEY"))).is_empty());
    assert_eq!(untold(&of("files-open-2", "rg KEY $DIR", Some("KEY: x"))), ["**"]);
    assert_eq!(untold(&of("files-open-3", "rg KEY $DIR", None)), ["**"], "nobody knows what it printed");
    let files = of("files-open-4", "git grep -n KEY", Some("client data/a.txt:1:KEY\nsecrets/b:KEY"));
    assert!(has(&files, "client data/a.txt") && has(&files, "secrets/b"), "{files:?}");
}

#[test]
fn the_results_of_claude_calls_that_ran_at_once_all_count() {
    let at = |id: &str, parent: &str, mut line: Value| {
        line["uuid"] = json!(id);
        line["parentUuid"] = json!(parent);
        line
    };
    let look = |id: &str| calls(id, "Bash", json!({ "command": if id == "2" { "grep -rn KEY ." } else { "pwd" } }));
    let hook = json!({ "type": "attachment", "attachment": { "type": "nested_memory", "path": "/p/ops/CLAUDE.md" } });
    let all = [
        at("q", "", asks("look")),
        at("a1", "q", look("1")),
        at("a2", "a1", look("2")),
        at("a3", "a2", look("3")),
        at("r1", "a1", gives("1", json!("/p"))),
        at("r2", "a2", gives("2", json!("ops/key.yml:1:KEY: x"))),
        at("h2", "r2", hook),
        at("r3", "a3", gives("3", json!("/p"))),
        at("b", "r3", json!({ "type": "assistant", "message": { "content": [{ "type": "text", "text": "x" }] } })),
    ];
    let files = claude("files-at-once", &all).files;
    assert!(has(&files, "ops/key.yml") && has(&files, "ops/CLAUDE.md"), "{files:?}");
    let back = [all.as_slice(), &[at("q2", "q", asks("again"))]].concat();
    assert_eq!(claude("files-gone-back", &back).files.named().count(), 0, "the person went back to before them");
}

#[test]
fn a_damaged_line_with_a_call_can_be_of_any_file() {
    let file = temp("files-damaged").join("chat.jsonl");
    write(&file, &format!("{}{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\"\n{}", lines(&[asks("go")]), lines(&[asks("more")])));
    assert_eq!(untold(&load_all(Source::ClaudeCode, &file).unwrap().files), ["**"]);
}

fn codex(name: &str, payloads: &[Value]) -> ChatNow {
    let file = temp(name).join("chat.jsonl");
    write(&file, &lines(&[&[json!({ "payload": { "cwd": "/p", "model": "m" } }), json!({ "payload": { "type": "message", "role": "user", "content": [{ "text": "go" }] } })], payloads].concat()));
    load_all(Source::Codex, &file).unwrap()
}

#[test]
fn codex_says_itself_what_ran_in_a_script() {
    let ran = json!({ "payload": { "type": "item_completed", "item": { "type": "CommandExecution", "id": "e", "command": ["/bin/bash", "-lc", "cat key.yml; rg -n KEY"], "cwd": "file:///p/my%20ops", "aggregated_output": "KEY: x\nlive/a.yml:1:KEY" } } });
    let files = codex("files-ran", &[json!({ "payload": { "type": "custom_tool_call", "name": "exec", "call_id": "c", "input": "text(await run())" } }), ran]).files;
    assert!(has(&files, "my ops/key.yml") && has(&files, "my ops/live/a.yml"), "{files:?}");
    let call = json!({ "payload": { "type": "custom_tool_call", "name": "exec", "call_id": "c", "input": "for (const f of names) await tools.exec_command({cmd: `cat ${f}`})" } });
    let each = |file: &str| json!({ "payload": { "type": "item_completed", "item": { "type": "CommandExecution", "command": ["bash", "-lc", format!("cat {file}")], "cwd": "file:///p", "aggregated_output": "x" } } });
    let files = codex("files-loop", &[call.clone(), each("a.rs"), each("b.rs"), json!({ "payload": { "type": "custom_tool_call_output", "call_id": "c", "output": "x" } })]).files;
    assert!(has(&files, "b.rs") && untold(&files).is_empty(), "{files:?}");
    assert_eq!(untold(&codex("files-loop-silent", &[call, json!({ "payload": { "type": "custom_tool_call_output", "call_id": "c", "output": "x" } })]).files), ["**"]);
    let printed = json!({ "payload": { "type": "custom_tool_call_output", "call_id": "c", "output": [{ "type": "input_text", "text": "Script completed\nOutput:\n" }, { "type": "input_text", "text": "{\"output\":\"./secrets/a.yml:1:KEY\\n\"}" }] } });
    let files = codex("files-json", &[json!({ "payload": { "type": "custom_tool_call", "name": "exec", "call_id": "c", "input": "const r = await tools.exec_command({cmd: \"grep -rn KEY .\"}); text(r)" } }), printed]).files;
    assert!(has(&files, "./secrets/a.yml") && untold(&files).is_empty(), "{files:?}");
}

#[test]
fn a_codex_call_runs_in_the_folder_of_its_turn() {
    let files = codex("files-turn-cwd", &[json!({ "payload": { "cwd": "/p/ops/live", "model": "m" } }), json!({ "payload": { "type": "function_call", "name": "exec_command", "call_id": "c", "arguments": "{\"cmd\":\"cat key.yml\"}" } })]).files;
    assert!(has(&files, "ops/live/key.yml"), "{files:?}");
}

fn grok(name: &str, updates: &[Value]) -> (PathBuf, ChatNow) {
    let chat = temp(name).join("sessions/%2Fp/chat");
    let asked = json!({ "sessionUpdate": "user_message_chunk", "content": { "type": "text", "text": "look at @notes/a.md, please" }, "_meta": { "promptIndex": 0 } });
    write(&chat.join("updates.jsonl"), &lines(&std::iter::once(&asked).chain(updates).map(|update| json!({ "params": { "update": update } })).collect::<Vec<_>>()));
    let read = load_all(Source::Grok, &chat).unwrap();
    (chat, read)
}

#[test]
fn what_an_agent_of_grok_read_is_in_the_chat_that_agent_had() {
    let called = json!({ "sessionUpdate": "tool_call", "toolCallId": "a", "title": "workflow", "rawInput": { "steps": [] } });
    let updates = [called, json!({ "sessionUpdate": "subagent_spawned", "child_session_id": "child-1" }), json!({ "sessionUpdate": "subagent_finished", "child_session_id": "child-1", "output": "found" })];
    let (chat, gone) = grok("files-grok-agent", &updates);
    assert_eq!(untold(&gone.files), ["**"]);
    let its = json!({ "params": { "update": { "sessionUpdate": "tool_call", "toolCallId": "x", "title": "read_file", "rawInput": { "target_file": "secrets/prod.yml" } } } });
    write(&chat.with_file_name("child-1").join("updates.jsonl"), &format!("{its}\n"));
    let known = load_all(Source::Grok, &chat).unwrap();
    assert!(has(&known.files, "secrets/prod.yml") && untold(&known.files).is_empty(), "{:?}", known.files);
    let asked = json!({ "sessionUpdate": "tool_call", "toolCallId": "a", "title": "spawn_subagent", "rawInput": { "prompt": "find it" } });
    assert_eq!(untold(&grok("files-grok-silent", &[asked]).1.files), ["**"], "Grok doesn't say which chat it has");
}

#[test]
fn a_look_at_a_task_of_groks_is_no_agent_and_its_output_is_read() {
    let looked = json!({ "sessionUpdate": "tool_call", "toolCallId": "a", "title": "get_command_or_subagent_output", "rawInput": { "id": "t" } });
    let done = json!({ "sessionUpdate": "task_completed", "task_snapshot": { "command": "rg -n KEY", "output": "secrets/prod.yml:1:KEY" } });
    let placed = json!({ "sessionUpdate": "tool_call", "toolCallId": "b", "title": "edit", "locations": [{ "path": "/p/ops/b.yml" }] });
    let (_, chat) = grok("files-grok-task", &[looked, done, placed]);
    assert!(untold(&chat.files).is_empty(), "{:?}", chat.files);
    assert!(["secrets/prod.yml", "ops/b.yml", "notes/a.md"].iter().all(|path| has(&chat.files, path)), "{:?}", chat.files);
}

fn antigravity(name: &str, steps: &[Value]) -> ChatNow {
    let chat = temp(name);
    let asked = json!({ "source": "USER_EXPLICIT", "type": "USER_INPUT", "content": "go" });
    write(&chat.join(".system_generated/logs/transcript.jsonl"), &lines(&std::iter::once(&asked).chain(steps).cloned().collect::<Vec<_>>()));
    load_all(Source::Antigravity, &chat).unwrap()
}

#[test]
fn an_antigravity_call_is_read_however_it_is_written() {
    let path = json!({ "AbsolutePath": "\"/p/secrets/prod.yml\"" });
    for (n, step) in [
        json!({ "type": "PLANNER_RESPONSE", "tool_calls": [{ "tool_name": "view_file", "args": path }] }),
        json!({ "type": "PLANNER_RESPONSE", "toolCalls": [{ "name": "view_file", "arguments": path }] }),
        json!({ "type": "PLANNER_RESPONSE", "tool_calls": [{ "function": { "name": "view_file", "arguments": path.to_string() } }] }),
        json!({ "type": "PLANNER_RESPONSE", "model": { "id": "m" }, "tool_calls": [{ "name": "view_file", "argumentsJson": path.to_string() }] }),
        json!({ "type": "SOMETHING_ELSE", "tool_calls": [{ "name": "view_file", "args": path }] }),
        json!({ "type": "CHECKPOINT", "content": "I read /p/secrets/prod.yml and it says x" }),
    ].into_iter().enumerate() {
        let files = antigravity(&format!("files-agy-{n}"), std::slice::from_ref(&step)).files;
        assert!(has(&files, "secrets/prod.yml"), "{step}: {files:?}");
    }
}

#[test]
fn an_antigravity_step_that_cant_be_read_can_be_of_any_file() {
    let call = |name: &str, args: Value| json!({ "type": "PLANNER_RESPONSE", "tool_calls": [{ "name": name, "args": args }] });
    let search = || call("grep_search", json!({ "Query": "\"KEY\"", "SearchPath": "\"/p\"" }));
    let gave = |content: Value| json!({ "type": "TOOL", "content": content });
    for (n, steps) in [
        vec![json!({ "type": "PLANNER_RESPONSE", "tool_calls": [{ "args": {} }] })],
        vec![json!({ "type": "PLANNER_RESPONSE", "tool_calls": [{ "name": "run_command", "args": "cat <truncated 40 bytes>" }] })],
        vec![search(), gave(json!("KEY: x"))],
        vec![call("run_command", json!({ "CommandLine": "\"ls\"" })), gave(json!("a <truncated 40 bytes>"))],
        vec![json!({ "type": 5, "tool_calls": [] })],
    ].into_iter().enumerate() {
        assert_eq!(untold(&antigravity(&format!("files-agy-odd-{n}"), &steps).files), ["**"], "{steps:?}");
    }
    let found = antigravity("files-agy-found", &[search(), gave(json!([{ "File": "/p/secrets/prod.yml", "LineNumber": 1, "LineContent": "KEY" }]))]).files;
    assert!(has(&found, "secrets/prod.yml") && untold(&found).is_empty(), "{found:?}");
    let quiet = [search(), gave(json!("No results found")), call("view_file", json!({ "AbsolutePath": "\"/p/a.rs\"" })), gave(json!("x <truncated 40 bytes>")), call("manage_subagents", json!({ "Action": "list" })), call("notify_user", json!({ "Message": "no secrets here", "Summary": "about secrets" }))];
    let files = antigravity("files-agy-quiet", &quiet).files;
    assert!(untold(&files).is_empty() && !files.named().any(|path| glob_matches("secrets/**", path)), "{files:?}");
}
