//! Tests for reading the chats that were started in a provider's own app.

mod apps;
mod files;
mod kept_apart;
mod lists;

use std::path::{Path, PathBuf};

use super::*;
use kael_backend::ProviderId;
use crate::domain::tool_trail;

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jev-imp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

const CLAUDE: &str = r#"{"type":"summary","summary":"x"}
{"type":"user","message":{"role":"user","content":"fix the parser"}}
{"type":"user","isMeta":true,"message":{"role":"user","content":"Caveat: meta"}}
{"type":"assistant","message":{"model":"claude-sonnet-5-5","content":[{"type":"thinking","thinking":"hm"},{"type":"text","text":"Looking."},{"type":"tool_use","id":"1","name":"Edit","input":{"file_path":"/p/src/parser.rs","old_string":"a"}}]}}
{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"1","content":"ok"}]}}
{"type":"assistant","message":{"model":"claude-sonnet-5-5","content":[{"type":"text","text":"Fixed it."}]}}
{"type":"user","message":{"role":"user","content":"<command-name>/clear</command-name>"}}
{"type":"user","message":{"role":"user","content":[{"type":"text","text":"now add tests"}]}}
{"type":"assistant","message":{"content":[{"type":"tool_use","id":"2","name":"Bash","input":{"command":"cargo test"}},{"type":"text","text":"Tests pass."}]}}
this line is not json
"#;

const CODEX: &str = r#"{"type":"session_meta","payload":{"id":"x","cwd":"/p"}}
{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context>..</environment_context>"}]}}
{"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"list the files"}]}}
{"type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{\"command\":[\"bash\",\"-lc\",\"ls -la\"]}"}}
{"type":"response_item","payload":{"type":"custom_tool_call","name":"apply_patch","arguments":"{\"input\":\"*** Begin Patch\\n*** Update File: src/a.rs\\n@@\"}"}}
{"type":"response_item","payload":{"type":"custom_tool_call","name":"exec","input":"print(1)\nprint(2)"}}
{"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Here they are."}]}}
{"type":"event_msg","payload":{"type":"token_count"}}
"#;

/// The project these chats are about.
const PROJECT: &str = "/p";

fn load(source: Source, path: &Path) -> Result<Vec<TurnRecord>, String> {
    super::load(source, path, Path::new(PROJECT))
}

fn load_all(source: Source, path: &Path) -> Result<ChatNow, String> {
    super::load_all(source, path, Path::new(PROJECT))
}

fn chat_now(chat: &OwnChat) -> Option<ChatNow> {
    super::chat_now(chat, Path::new(PROJECT))
}

/// The files that the privacy rules know a chat had to do with.
fn named(chat: &ChatNow) -> String {
    chat.files.named().collect::<Vec<_>>().join("\n")
}

fn prompts(turns: &[TurnRecord]) -> Vec<&str> {
    turns.iter().map(|t| t.prompt.as_str()).collect()
}

/// The turns of a file with this text.
fn turns_of(source: Source, name: &str, text: &str) -> Vec<TurnRecord> {
    let file = temp(name).join("chat.jsonl");
    std::fs::write(&file, text).unwrap();
    load(source, &file).unwrap()
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A home with the usual folder of each app, and a project in it.
fn home(name: &str) -> (Homes, PathBuf) {
    let home = temp(name);
    let project = home.join("work").join("my.app");
    std::fs::create_dir_all(&project).unwrap();
    (Homes::of(&home, &|_| None), project)
}

/// `folder` as JSON text has it, in the form the apps write.
fn json(folder: &Path) -> String {
    serde_json::to_string(&session_file::project_key(folder)).unwrap()
}

#[test]
fn claude_code_history_becomes_turns_with_tools_and_the_whole_answer() {
    let turns = turns_of(Source::ClaudeCode, "claude", CLAUDE);
    assert_eq!(prompts(&turns), ["fix the parser", "now add tests"]);
    assert_eq!(turns[0].reply, "Looking.\n\nFixed it.");
    assert_eq!(turns[0].model, "claude-sonnet-5-5");
    assert_eq!(turns[0].tools, ["Edit /p/src/parser.rs"]);
    assert_eq!(turns[1].tools, ["Bash cargo test"]);
    assert_eq!(turns[1].reply, "Tests pass.");
    assert!(turns.iter().all(|t| t.provider == ProviderId::Claude && t.ok));
    assert_eq!(tool_trail::files_touched(&turns[0].tools), ["/p/src/parser.rs"]);
    assert_eq!(tool_trail::commands_run(&turns[1].tools), ["cargo test"]);
}

#[test]
fn codex_history_skips_injected_context_and_names_shell_and_patch_calls() {
    let turns = turns_of(Source::Codex, "codex", CODEX);
    assert_eq!(prompts(&turns), ["list the files"]);
    assert_eq!(turns[0].tools, ["bash ls -la", "apply_patch src/a.rs", "exec print(1)"]);
    assert_eq!(turns[0].reply, "Here they are.");
    assert_eq!(turns[0].provider, ProviderId::Codex);
    assert_eq!(tool_trail::files_touched(&turns[0].tools), ["src/a.rs"]);
}

#[test]
fn a_history_without_a_message_is_an_error() {
    let empty = temp("load").join("e.jsonl");
    std::fs::write(&empty, "{\"type\":\"summary\"}\n").unwrap();
    assert!(load(Source::ClaudeCode, &empty).is_err());
    assert!(load(Source::Codex, &empty.with_file_name("gone.jsonl")).is_err());
}
