//! What each app does to a chat, as its files show it: going back, copying, compacting.

use super::*;

fn claude_line(uuid: &str, parent: &str, kind: &str, message: &str) -> String {
    let parent = if parent.is_empty() { "null".to_string() } else { format!("\"{parent}\"") };
    format!("{{\"type\":\"{kind}\",\"uuid\":\"{uuid}\",\"parentUuid\":{parent},\"message\":{message}}}\n")
}

fn said(text: &str) -> String {
    format!("{{\"role\":\"user\",\"content\":\"{text}\"}}")
}

fn answered(id: &str, text: &str) -> String {
    format!("{{\"id\":\"{id}\",\"content\":[{{\"type\":\"text\",\"text\":\"{text}\"}}]}}")
}

#[test]
fn what_the_person_went_back_from_in_claude_code_does_not_count() {
    let text = [
        claude_line("a", "", "user", &said("one")),
        claude_line("b", "a", "assistant", &answered("m1", "first")),
        claude_line("c", "b", "user", &said("wrong way")),
        claude_line("d", "c", "assistant", &answered("m2", "lost")),
        claude_line("e", "b", "user", &said("right way")),
        claude_line("f", "e", "assistant", &answered("m3", "kept")),
    ]
    .concat();
    let turns = turns_of(Source::ClaudeCode, "rewind", &text);
    assert_eq!(prompts(&turns), ["one", "right way"]);
    assert_eq!(turns[1].reply, "kept");
}

#[test]
fn a_damaged_claude_line_costs_itself_and_not_what_came_before_it() {
    let text = [
        claude_line("a", "", "user", &said("one")),
        "{\"type\":\"assistant\",\"uuid\":\"b\",\"par\n".to_string(),
        claude_line("c", "b", "user", &said("two")),
        claude_line("d", "c", "assistant", &answered("m2", "yes")),
        "{\"type\":\"user\",\"uuid\":\"e\",\"parentU".to_string(),
    ]
    .concat();
    let turns = turns_of(Source::ClaudeCode, "damaged", &text);
    assert_eq!(prompts(&turns), ["one", "two"]);
    assert!(!turns[0].ok, "its answer was the damaged line");
}

#[test]
fn claude_calls_that_ran_at_once_all_count() {
    let call = |file: &str| format!("{{\"id\":\"m1\",\"content\":[{{\"type\":\"tool_use\",\"id\":\"{file}\",\"name\":\"Read\",\"input\":{{\"file_path\":\"{file}\"}}}}]}}");
    let result = "{\"role\":\"user\",\"content\":[{\"type\":\"tool_result\",\"content\":\"ok\"}]}";
    let text = [
        claude_line("a", "", "user", &said("read both")),
        claude_line("b", "a", "assistant", &call("x.rs")),
        claude_line("c", "b", "assistant", &call("y.rs")),
        claude_line("d", "b", "user", result),
        claude_line("e", "c", "user", result),
        claude_line("f", "d", "assistant", &answered("m2", "done")),
    ]
    .concat();
    let turns = turns_of(Source::ClaudeCode, "at-once", &text);
    assert_eq!(turns[0].tools, ["Read x.rs", "Read y.rs"]);
    assert_eq!(turns[0].reply, "done");
}

#[test]
fn a_compacted_claude_chat_reads_from_its_beginning_without_the_summary() {
    let text = [
        claude_line("a", "", "user", &said("one")),
        claude_line("b", "a", "assistant", &answered("m1", "first")),
        "{\"type\":\"system\",\"subtype\":\"compact_boundary\",\"uuid\":\"c\",\"parentUuid\":null,\"logicalParentUuid\":\"b\"}\n".to_string(),
        format!("{{\"type\":\"user\",\"uuid\":\"d\",\"parentUuid\":\"c\",\"isCompactSummary\":true,\"message\":{}}}\n", said("This session is being continued")),
        claude_line("e", "d", "user", &said("two")),
        claude_line("f", "e", "assistant", &answered("m2", "second")),
    ]
    .concat();
    assert_eq!(prompts(&turns_of(Source::ClaudeCode, "compact", &text)), ["one", "two"]);
}

#[test]
fn a_claude_command_is_a_turn_only_when_the_model_answers_it() {
    let command = |name: &str| said(&format!("<command-message>x</command-message>\\n<command-name>{name}</command-name>\\n<command-args>src</command-args>"));
    let text = [
        claude_line("a", "", "user", &command("/clear")),
        claude_line("b", "a", "user", &command("/review")),
        claude_line("c", "b", "assistant", &answered("m1", "looks good")),
        claude_line("d", "c", "user", &said("<div> is not closed")),
        claude_line("e", "d", "assistant", &answered("m2", "closed it")),
    ]
    .concat();
    assert_eq!(prompts(&turns_of(Source::ClaudeCode, "command", &text)), ["/review src", "<div> is not closed"]);
}

fn codex_user(kind: &str, text: &str) -> String {
    format!("{{\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"{text}\"}}],\"internal_chat_message_metadata_passthrough\":{{\"content_item_kinds\":[\"{kind}\"]}}}}}}\n")
}

fn codex_answer(text: &str) -> String {
    format!("{{\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{{\"type\":\"output_text\",\"text\":\"{text}\"}}]}}}}\n")
}

#[test]
fn codex_says_itself_what_a_person_typed() {
    let text = [
        "{\"type\":\"turn_context\",\"payload\":{\"model\":\"gpt-x\"}}\n".to_string(),
        codex_user("environments.environment_context", "you are in /p"),
        codex_user("user.text", "<environment_context> what is that tag?"),
        codex_answer("Codex adds it."),
    ]
    .concat();
    let turns = turns_of(Source::Codex, "kinds", &text);
    assert_eq!(prompts(&turns), ["<environment_context> what is that tag?"]);
    assert_eq!(turns[0].model, "gpt-x");
}

#[test]
fn turns_taken_back_in_codex_do_not_count() {
    let back = "{\"type\":\"event_msg\",\"payload\":{\"type\":\"thread_rolled_back\",\"num_turns\":2}}\n".to_string();
    let text = [codex_user("user.text", "one"), codex_answer("1"), codex_user("user.text", "two"), codex_answer("2"), codex_user("user.text", "three"), back, codex_user("user.text", "four"), codex_answer("4")].concat();
    assert_eq!(prompts(&turns_of(Source::Codex, "rollback", &text)), ["one", "four"]);
}

#[test]
fn a_codex_copy_reads_with_the_part_of_the_original_it_was_made_of() {
    let day = temp("base").join("sessions/2026/12/26");
    let before = ["{\"type\":\"session_meta\",\"payload\":{\"id\":\"orig\"}}\n".to_string(), codex_user("user.text", "one"), codex_answer("1")].concat();
    write(&day.join("rollout-1-orig.jsonl"), &format!("{before}{}", codex_user("user.text", "later in the original")));
    let copy = day.join("rollout-2-copy.jsonl");
    write(&copy, &format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"copy\",\"history_base\":{{\"thread_id\":\"orig\",\"end_byte_offset\":{}}}}}}}\n{}{}", before.len(), codex_user("user.text", "two"), codex_answer("2")));
    assert_eq!(prompts(&load(Source::Codex, &copy).unwrap()), ["one", "two"]);
}

fn grok_update(kind: &str, rest: &str) -> String {
    format!("{{\"method\":\"session/update\",\"params\":{{\"sessionId\":\"s\",\"update\":{{\"sessionUpdate\":\"{kind}\"{rest}}}}}}}\n")
}

fn grok_says(kind: &str, text: &str) -> String {
    grok_update(kind, &format!(",\"content\":{{\"type\":\"text\",\"text\":\"{text}\"}},\"_meta\":{{\"modelId\":\"grok-x\"}}"))
}

fn grok_turn(prompt: &str, answer: &str) -> String {
    let (start, end) = answer.split_at(1);
    [grok_says("user_message_chunk", prompt), grok_says("agent_message_chunk", start), grok_says("agent_message_chunk", end), grok_update("turn_completed", "")].concat()
}

#[test]
fn grok_pieces_join_into_messages_and_going_back_drops_turns() {
    let chat = temp("grok");
    let tool = grok_update("tool_call", ",\"title\":\"Edit a.rs\",\"content\":[]");
    let back = grok_update("rewind_marker", ",\"target_prompt_index\":1");
    write(&chat.join("updates.jsonl"), &[grok_turn("one", "first"), grok_turn("two", "lost"), back, grok_says("user_message_chunk", "three"), tool, grok_says("agent_message_chunk", "third")].concat());
    let turns = load(Source::Grok, &chat).unwrap();
    assert_eq!(prompts(&turns), ["one", "three"]);
    assert_eq!((turns[0].reply.as_str(), turns[1].reply.as_str()), ("first", "third"));
    assert_eq!(turns[1].tools, ["Edit a.rs"]);
    assert_eq!(turns[1].model, "grok-x");
}

#[test]
fn an_antigravity_transcript_reads_without_what_the_app_wrapped_around_it() {
    let chat = temp("agy");
    let steps = r#"{"step_index":0,"source":"USER_EXPLICIT","type":"USER_INPUT","content":"<USER_REQUEST>\nfix it\n</USER_REQUEST>\n<ADDITIONAL_METADATA>time</ADDITIONAL_METADATA>"}
{"step_index":1,"source":"MODEL","type":"PLANNER_RESPONSE","content":"On it.","tool_calls":[{"name":"view_file","args":{"AbsolutePath":"\"/p/a.rs\""}}]}
{"step_index":2,"source":"MODEL","type":"VIEW_FILE","content":"file text"}
{"step_index":3,"source":"SYSTEM","type":"USER_INPUT","content":"a reminder of the app's own"}
{"step_index":4,"source":"MODEL","type":"PLANNER_RESPONSE","content":"Fixed."}
"#;
    write(&chat.join(".system_generated/logs/transcript_full.jsonl"), steps);
    write(&chat.join(".system_generated/logs/transcript.jsonl"), "{}\n");
    let turns = load(Source::Antigravity, &chat).unwrap();
    assert_eq!(prompts(&turns), ["fix it"]);
    assert_eq!(turns[0].reply, "On it.\n\nFixed.");
    assert_eq!(turns[0].tools, ["view_file /p/a.rs"]);
    assert_eq!(turns[0].provider, ProviderId::Gemini);
}

#[test]
fn a_preview_reads_the_end_of_a_long_chat() {
    let file = temp("preview").join("rollout.jsonl");
    let turn = |n: usize| [codex_user("user.text", &format!("{n} {}", "x".repeat(4000))), codex_answer("ok")].concat();
    write(&file, &(0..500).map(turn).collect::<String>());
    let last = last_turns(Source::Codex, &file);
    assert!(last.len() < 400, "read {} turns", last.len());
    assert!(last.last().unwrap().prompt.starts_with("499 "));
    assert_eq!(load(Source::Codex, &file).unwrap().len(), 500);
}
