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
fn a_file_is_kept_with_the_first_turn_that_had_to_do_with_it() {
    let read = |id: &str, path: &str| calls(id, "Read", json!({ "file_path": path }));
    let chat = claude("files-once", &[asks("one"), read("1", "/p/a.rs"), asks("two"), read("2", "/p/a.rs"), read("3", "/p/b.rs")]);
    let of = |turn: usize| chat.turns[turn].shown.files.named().collect::<Vec<_>>();
    assert_eq!((of(0), of(1)), (vec!["a.rs"], vec!["b.rs"]));
}
