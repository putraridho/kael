//! What is the person's and what is not: the messages, titles and calls of a chat, and which file
//! of a chat counts.

use super::apps::{answered, claude_line, codex_answer, codex_user, grok_asks, grok_says, grok_update, said};
use super::lists::{all, codex_thread, titles, TYPED};
use super::turns::TurnBuilder;
use super::*;
use kael_shared::domain::path_text::{glob_matches, mentioned_paths};

/// One line of a Codex file about something other than a message.
fn codex_event(payload: &str) -> String {
    format!("{{\"type\":\"event_msg\",\"payload\":{payload}}}\n")
}

/// The file Codex goes on in after the person went back in thread `id`: `base` is the file before
/// and how much of it counts.
fn gone_back(homes: &Homes, project: &Path, (id, segment): (&str, &str), base: Option<(&str, usize)>, rest: &str) {
    let base = base.map_or("null".to_string(), |(of, end)| format!("{{\"thread_id\":\"{of}\",\"end_byte_offset\":{end}}}"));
    let meta = format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"cwd\":{},\"history_base\":{base}}}}}\n", json(project));
    write(&homes.codex.join(format!("sessions/2026/11/18/rollout-2-{id}_{segment}.jsonl")), &(meta + rest));
}

#[test]
fn a_codex_chat_the_person_went_back_in_is_one_chat_as_it_is_now() {
    let (homes, project) = home("segments");
    codex_thread(&homes, &project, "t", "");
    let first = homes.codex.join("sessions/2026/11/17/rollout-1-t.jsonl");
    let kept = std::fs::read_to_string(&first).unwrap();
    std::fs::write(&first, format!("{kept}{}{}", codex_answer("1"), codex_user("user.text", "taken back"))).unwrap();
    let chat = OwnChat { provider: ProviderId::Codex, thread: "t".into(), path: first, turns: 2 };
    assert_eq!(prompts(&chat_now(&chat).unwrap().turns), ["ask t", "taken back"]);

    gone_back(&homes, &project, ("t", "0a"), Some(("t", kept.len())), &codex_user("user.text", "another way"));
    let end = std::fs::read_to_string(homes.codex.join("sessions/2026/11/18/rollout-2-t_0a.jsonl")).unwrap().len();
    let found = all(&homes, &project);
    assert_eq!(titles(&found), ["ask t"], "listed once, by the first message it still has");
    assert_eq!(prompts(&load(Source::Codex, &found[0].path).unwrap()), ["ask t", "another way"]);
    assert_eq!(prompts(&chat_now(&chat).unwrap().turns), ["ask t", "another way"], "whichever file it was opened from");

    gone_back(&homes, &project, ("t", "0b"), Some(("0a", end)), &codex_user("user.text", "third"));
    assert_eq!(prompts(&chat_now(&chat).unwrap().turns), ["ask t", "another way", "third"], "the file before is named by its segment");
    gone_back(&homes, &project, ("t", "0c"), None, &codex_user("user.text", "from the start"));
    assert_eq!(titles(&all(&homes, &project)), ["from the start"]);
}

#[test]
fn codex_threads_that_are_not_the_persons_or_not_whole_are_not_listed() {
    let (homes, project) = home("codex-theirs");
    codex_thread(&homes, &project, "from-an-app", ",\"source\":{\"custom\":\"chatgpt\"}");
    codex_thread(&homes, &project, "mcp", ",\"source\":\"mcp\"");
    codex_thread(&homes, &project, "before-the-rename", ",\"originator\":\"jev-code\"");
    codex_thread(&homes, &project, "--settings=x", "");
    codex_thread(&homes, Path::new("."), "nowhere", "");
    let of = |id: &str| homes.codex.join(format!("sessions/2026/11/17/rollout-1-{id}.jsonl"));
    std::fs::copy(of("from-an-app"), of("a-copy-by-hand")).unwrap();
    assert_eq!(titles(&all(&homes, &project)), ["ask from-an-app"]);
}

#[test]
fn an_editors_words_around_a_message_are_left_out() {
    let codex = codex_user("user.text", "# Context from my IDE setup:\\n\\n## Active file: a.rs\\n\\n## My request for Codex:\\nfix the bug");
    assert_eq!(prompts(&turns_of(Source::Codex, "ide-codex", &codex)), ["fix the bug"]);
    let blocks = "{\"content\":[{\"type\":\"text\",\"text\":\"<ide_opened_file>a.rs</ide_opened_file>\"},{\"type\":\"text\",\"text\":\"fix it\"}]}";
    let claude = [claude_line("a", "", "user", blocks), claude_line("b", "a", "user", &said("see\\n<pasted_content id=\\\"1\\\">\\nline\\n</pasted_content>\\nok"))].concat();
    assert_eq!(prompts(&turns_of(Source::ClaudeCode, "ide-claude", &claude)), ["fix it", "see\nline\nok"]);
}

#[test]
fn a_message_that_is_only_a_picture_is_a_message() {
    let picture = "{\"content\":[{\"type\":\"image\",\"source\":{}}]}";
    assert_eq!(prompts(&turns_of(Source::ClaudeCode, "picture-claude", &claude_line("a", "", "user", picture))), ["[Image]"]);
    let parts = "[{\"type\":\"input_text\",\"text\":\"<image name=[Image #1]>\"},{\"type\":\"input_image\",\"image_url\":\"data:\"},{\"type\":\"input_text\",\"text\":\"</image>\"}]";
    let about = ",\"internal_chat_message_metadata_passthrough\":{\"content_item_kinds\":[\"images.wrapper\",\"user.image\",\"images.wrapper\"]}";
    for about in [about, ""] {
        let codex = format!("{{\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":{parts}{about}}}}}\n");
        assert_eq!(prompts(&turns_of(Source::Codex, "picture-codex", &codex)), ["[Image]"]);
    }
    let chat = temp("picture-grok");
    write(&chat.join("updates.jsonl"), &grok_update("user_message_chunk", ",\"content\":{\"type\":\"image\",\"mimeType\":\"image/png\",\"data\":\"\"},\"_meta\":{\"promptIndex\":0}"));
    assert_eq!(prompts(&load(Source::Grok, &chat).unwrap()), ["[Image]"]);
    let chat = temp("picture-agy");
    write(&chat.join(".system_generated/logs/transcript.jsonl"), "{\"source\":\"USER_EXPLICIT\",\"type\":\"USER_INPUT\"}\n");
    assert_eq!(prompts(&load(Source::Antigravity, &chat).unwrap()), ["[Image]"]);
}

#[test]
fn claude_code_says_whose_message_it_is() {
    let by = |uuid: &str, parent: &str, who: &str, text: &str| claude_line(uuid, parent, "user", &said(text)).replace("\"type\"", &format!("\"origin\":{{\"kind\":\"{who}\"}},\"type\""));
    let text = [by("a", "", "human", "<user_info> what is that tag?"), by("b", "a", "task-notification", "a task ended"), claude_line("c", "b", "assistant", &answered("m", "noted"))].concat();
    let turns = turns_of(Source::ClaudeCode, "origin", &text);
    assert_eq!((prompts(&turns), turns[0].reply.as_str()), (vec!["<user_info> what is that tag?"], "noted"));
}

#[test]
fn claude_code_speaking_for_the_model_is_no_answer() {
    let text = [claude_line("a", "", "user", &said("hi")), claude_line("b", "a", "assistant", "{\"model\":\"<synthetic>\",\"content\":[{\"type\":\"text\",\"text\":\"No response requested.\"}]}")].concat();
    let turns = turns_of(Source::ClaudeCode, "synthetic", &text);
    assert_eq!((turns[0].reply.as_str(), turns[0].model.as_str(), turns[0].ok), ("", "", false));
}

#[test]
fn a_compacted_claude_chat_goes_on_from_the_last_line_that_was_kept() {
    let text = [
        claude_line("a", "", "user", &said("one")),
        claude_line("b", "a", "assistant", &answered("m1", "first")),
        claude_line("c", "a", "user", &said("taken back")),
        "{\"type\":\"system\",\"uuid\":\"d\",\"parentUuid\":null,\"logicalParentUuid\":\"c\",\"compactMetadata\":{\"preservedSegment\":{\"tailUuid\":\"b\"}}}\n".to_string(),
        claude_line("e", "d", "user", &said("two")),
    ]
    .concat();
    assert_eq!(prompts(&turns_of(Source::ClaudeCode, "kept-tail", &text)), ["one", "two"]);
}

#[test]
fn the_end_of_a_claude_chat_shows_nothing_that_was_gone_back_from() {
    let file = temp("claude-end").join("chat.jsonl");
    let long = claude_line("l", "", "user", &said(&"x".repeat(PREVIEW as usize)));
    let text = [long, claude_line("lost", "gone", "user", &said("taken back")), claude_line("m", "l", "user", &said("kept"))].concat();
    write(&file, &text);
    assert_eq!(prompts(&last_turns(Source::ClaudeCode, &file)), ["kept"]);
}

#[test]
fn a_last_turn_longer_than_a_preview_is_shown_all_the_same() {
    let file = temp("long-end").join("rollout.jsonl");
    write(&file, &(codex_user("user.text", "one") + &codex_answer(&"y".repeat(PREVIEW as usize + 10))));
    assert_eq!(prompts(&last_turns(Source::Codex, &file)), ["one"]);
}

#[test]
fn a_claude_chat_of_commands_alone_and_one_begun_again_have_the_right_title() {
    let (homes, project) = home("claude-titles");
    let dir = claude_project_dir(&homes.claude, &project);
    let command = said("<command-name>/init</command-name>\\n<command-args></command-args>");
    write(&dir.join("command.jsonl"), &[claude_line("a", "", "user", &command), claude_line("b", "a", "assistant", &answered("m", "done"))].concat());
    write(&dir.join("shell.jsonl"), &claude_line("a", "", "user", &said("<bash-input>ls</bash-input>")));
    write(&dir.join("again.jsonl"), &[claude_line("a", "", "user", &said("typo")), claude_line("b", "", "user", &said("right")), claude_line("c", "b", "user", &said("next"))].concat());
    assert_eq!(titles(&all(&homes, &project)), ["/init", "right"], "nothing answered the shell line");
}

#[test]
fn a_shell_line_the_model_answers_is_a_turn() {
    let text = [claude_line("a", "", "user", &said("<bash-input>ls</bash-input>")), claude_line("b", "a", "user", &said("<bash-stdout>x</bash-stdout>")), claude_line("c", "b", "assistant", &answered("m", "one file"))].concat();
    assert_eq!(prompts(&turns_of(Source::ClaudeCode, "shell", &text)), ["!ls"]);
}

#[test]
fn a_codex_review_is_a_turn_and_a_summary_is_no_answer() {
    let review = |hint: &str| codex_event(&format!("{{\"type\":\"item_completed\",\"item\":{{\"type\":\"EnteredReviewMode\",\"user_facing_hint\":\"{hint}\"}}}}"));
    let compacted = "{\"type\":\"compacted\",\"payload\":{\"message\":\"Here is a summary:\\nall is well\"}}\n".to_string();
    let text = [
        codex_user("user.text", "one"),
        codex_answer("1"),
        codex_answer("all is well"),
        compacted,
        review("current changes"),
        codex_user("unknown", "<user_action>a review</user_action>"),
        codex_answer("looks good"),
        codex_event("{\"type\":\"entered_review_mode\",\"user_facing_hint\":\"never ended\"}"),
        codex_user("user.text", "two"),
    ]
    .concat();
    let turns = turns_of(Source::Codex, "review", &text);
    assert_eq!(prompts(&turns), ["one", "/review current changes", "two"]);
    assert_eq!((turns[0].reply.as_str(), turns[1].reply.as_str()), ("1", "looks good"));
}

#[test]
fn what_was_typed_while_codex_worked_leaves_the_message_before_it_unfailed() {
    let (started, ended) = (codex_event("{\"type\":\"task_started\"}"), codex_event("{\"type\":\"task_complete\"}"));
    let steered = [started.clone(), codex_user("user.text", "work"), codex_user("user.text", "and this"), codex_answer("both"), ended].concat();
    let stopped = [started.clone(), codex_user("user.text", "stop me"), codex_event("{\"type\":\"turn_aborted\"}")].concat();
    let next = [started, codex_user("user.text", "next"), codex_answer("ok")].concat();
    let turns = turns_of(Source::Codex, "steered", &[codex_user("user.text", "zero"), codex_answer("0"), steered.clone(), stopped, next].concat());
    assert_eq!(turns.iter().map(|t| (t.prompt.as_str(), t.ok)).collect::<Vec<_>>(), [("zero", true), ("work", true), ("and this", true), ("stop me", false), ("next", true)]);
    let back = codex_event("{\"type\":\"thread_rolled_back\",\"num_turns\":1}");
    let turns = turns_of(Source::Codex, "steered-back", &[codex_user("user.text", "zero"), codex_answer("0"), steered, back].concat());
    assert_eq!(prompts(&turns), ["zero"], "both were one turn");
}

#[test]
fn codex_calls_say_what_they_ran_and_everything_they_got_is_kept() {
    let call = |payload: &str| format!("{{\"type\":\"response_item\",\"payload\":{payload}}}\n");
    let text = [
        codex_user("user.text", "go"),
        call(r#"{"type":"custom_tool_call","name":"exec","input":"// @exec: {}\nconst r = await tools.exec_command({cmd:\"ls -la\\ncat .env\"});"}"#),
        call(r#"{"type":"custom_tool_call","name":"exec","input":"await tools.apply_patch(\"*** Begin Patch\\n*** Add File: b.txt\\n+hi\\n*** Update File: c.txt\");"}"#),
        call(r#"{"type":"local_shell_call","action":{"type":"exec","command":["ls","-l"]}}"#),
        call(r#"{"type":"custom_tool_call","name":"exec","input":"// @exec: {}\nprint(1)"}"#),
    ]
    .concat();
    let file = temp("codex-calls").join("chat.jsonl");
    write(&file, &text);
    let chat = load_all(Source::Codex, &file).unwrap();
    assert_eq!(chat.turns[0].tools, ["bash ls -la", "apply_patch b.txt", "bash ls -l", "exec print(1)"]);
    assert!(named(&chat).lines().any(|path| path == ".env") && named(&chat).contains("c.txt"), "{}", named(&chat));
}

fn at(ms: u64, line: String) -> String {
    line.replace("\"sessionId\"", &format!("\"_meta\":{{\"agentTimestampMs\":{ms}}},\"sessionId\""))
}

#[test]
fn grok_gives_the_number_of_a_message_that_was_taken_back_to_the_next() {
    let shell = |command: &str| grok_update("user_message_chunk", &format!(",\"content\":{{\"type\":\"text\",\"text\":\"{command}\",\"_meta\":{{\"bash_command\":\"{command}\"}}}},\"_meta\":{{}}")) + &grok_update("tool_call", ",\"title\":\"Execute\"");
    let of_grok = grok_asks(2, "a task ended").replace("\"promptIndex\"", "\"syntheticPrompt\":true,\"promptIndex\"");
    let ok = || grok_says("agent_message_chunk", "ok");
    let back = grok_update("rewind_marker", ",\"target_prompt_index\":1");
    let chat = temp("grok-numbers");
    let text = [grok_asks(0, "zero"), ok(), shell("ls"), at(1, grok_asks(1, "wrong")), at(2, grok_asks(1, "right")), ok(), of_grok, ok(), back, shell("pwd"), grok_asks(1, "last")].concat();
    write(&chat.join("updates.jsonl"), &text);
    assert_eq!(prompts(&load(Source::Grok, &chat).unwrap()), ["zero", "!ls", "!pwd", "last"], "a shell line stays with the message before it");
    let before = text.split("rewind_marker").next().unwrap().rsplit_once('\n').unwrap().0.to_string();
    write(&chat.join("updates.jsonl"), &before);
    let turns = load(Source::Grok, &chat).unwrap();
    assert_eq!((prompts(&turns), turns[2].reply.as_str()), (vec!["zero", "!ls", "right"], "ok\n\nok"));
}

#[test]
fn grok_says_later_what_a_call_is() {
    let chat = temp("grok-calls");
    let call = |kind: &str, id: &str, rest: &str| grok_update(kind, &format!(",\"toolCallId\":\"{id}\"{rest}"));
    let text = [
        grok_asks(0, "go"),
        call("tool_call", "1", ",\"title\":\"run_terminal_command\",\"rawInput\":{\"command\":\"ls\"}"),
        call("tool_call", "2", ",\"title\":\"read_file\",\"rawInput\":{}"),
        call("tool_call_update", "1", ",\"title\":\"Execute `ls`\",\"rawInput\":{\"command\":\"ls\\ncat .env\"}"),
        call("tool_call_update", "2", ",\"title\":\"It failed\",\"status\":\"failed\""),
        call("tool_call", "3", ",\"title\":\"list_dir\",\"rawInput\":{\"path\":\"src\"}"),
    ]
    .concat();
    write(&chat.join("updates.jsonl"), &text);
    let now = load_all(Source::Grok, &chat).unwrap();
    assert_eq!(now.turns[0].tools, ["Execute `ls`", "read_file", "list_dir src"]);
    assert!(named(&now).lines().any(|path| path == ".env"));
}

#[test]
fn grok_has_a_chat_under_the_folder_it_was_told() {
    let chat = temp("grok-folder").join("%2Fa%2Flink/01-a");
    write(&chat.join("updates.jsonl"), &grok_asks(0, "hi"));
    let of = |provider: ProviderId| OwnChat { provider, thread: "01-a".into(), path: chat.clone(), turns: 1 };
    assert_eq!(chat_now(&of(ProviderId::Grok)).unwrap().started_in, Some("/a/link".into()));
}

#[test]
fn an_antigravity_chat_of_one_message_is_found_by_what_it_says() {
    let (homes, project) = home("agy-first");
    let typed = |text: &str, folder: &Path, id: &str| format!("{{\"display\":\"{text}\",\"workspace\":{}{id}}}\n", json(folder));
    let other = homes.claude.clone();
    let history = [typed("only here", &project, ""), typed("in both", &project, ""), typed("in both", &other, ""), typed("theirs", &project, ""), typed("theirs too", &other, ",\"conversationId\":\"c-3\"")].concat();
    write(&homes.antigravity.join("history.jsonl"), &history);
    for (id, first) in [("c-1", "only here"), ("c-2", "in both"), ("c-3", "theirs"), ("c-4", "never typed here")] {
        let step = format!("{{\"source\":\"USER_EXPLICIT\",\"type\":\"USER_INPUT\",\"content\":\"<USER_REQUEST>\\n{first}\\n</USER_REQUEST>\"}}\n");
        write(&homes.antigravity.join(format!("brain/{id}/.system_generated/logs/transcript.jsonl")), &step);
    }
    assert_eq!(titles(&all(&homes, &project)), ["only here"]);
    let step = |said: &str| format!("{{\"source\":\"USER_EXPLICIT\",\"type\":\"USER_INPUT\",\"content\":\"{said}\"}}\n");
    write(&homes.antigravity.join("brain/kaels/.system_generated/logs/transcript.jsonl"), &(step("only here") + &step("more\\n\\n(kael: a note")));
    assert_eq!(all(&homes, &project).len(), 1, "a copy that Kael went on in is not the person's");
}

#[test]
fn a_message_that_began_one_antigravity_chat_begins_no_other() {
    let (homes, project) = home("agy-one-each");
    let other = homes.claude.clone();
    let typed = |text: &str, folder: &Path, rest: &str| format!("{{\"display\":\"{text}\",\"workspace\":{}{rest}}}\n", json(folder));
    let at = |ms: u64| format!(",\"timestamp\":{ms}");
    let begins = |id: &str, first: &str, created: &str| {
        let step = format!("{{\"source\":\"USER_EXPLICIT\",\"type\":\"USER_INPUT\",\"created_at\":\"{created}\",\"content\":\"{first}\"}}\n");
        write(&homes.antigravity.join(format!("brain/{id}/.system_generated/logs/transcript.jsonl")), &step);
    };
    let ids = || all(&homes, &project).into_iter().map(|f| f.id).collect::<std::collections::BTreeSet<_>>().into_iter().collect::<Vec<_>>();
    let history = homes.antigravity.join("history.jsonl");
    write(&history, &(typed("continue", &project, "") + &typed("more", &project, ",\"conversationId\":\"mine-1\"")));
    begins("mine-1", "continue", "");
    begins("an-editors", "continue", "");
    assert_eq!(ids(), ["mine-1"], "the only one that was typed is the first message of mine-1");
    write(&history, &(typed("go", &project, &at(1_798_279_200_000)) + &typed("go", &other, &at(1_798_286_400_000))));
    begins("here", "go", "2026-12-26T10:00:03Z");
    begins("there", "go", "2026-12-26T12:00:03Z");
    begins("much-later", "go", "2026-12-26T15:00:00Z");
    assert_eq!(ids(), ["here"]);
}

#[test]
fn antigravity_chats_are_found_however_it_writes_the_time() {
    let (homes, project) = home("agy-times");
    let other = homes.claude.clone();
    let typed = |text: &str, folder: &Path, rest: &str| format!("{{\"display\":\"{text}\",\"workspace\":{}{rest}}}\n", json(folder));
    let begins = |id: &str, first: &str, created: &str| {
        let step = format!("{{\"source\":\"USER_EXPLICIT\",\"type\":\"USER_INPUT\",\"created_at\":{created},\"content\":\"{first}\"}}\n");
        write(&homes.antigravity.join(format!("brain/{id}/.system_generated/logs/transcript.jsonl")), &step);
    };
    let ids = |kaels: &[&str]| {
        let mut ids: Vec<_> = discover(&homes, &project, &[Source::Antigravity], &kaels.iter().map(|id| id.to_string()).collect()).into_iter().map(|f| f.id).collect();
        ids.sort();
        ids
    };
    let history = homes.antigravity.join("history.jsonl");
    write(&history, &(typed("hi", &other, "") + &typed("hi", &project, "") + &typed("more", &project, ",\"conversationId\":\"mine\"")));
    begins("mine", "hi", "\"soon\"");
    begins("theirs", "hi", "null");
    assert_eq!(ids(&[]), ["mine"], "a chat that is known takes the message of its own folder");
    let near = |ms: u64| format!(",\"timestamp\":{ms}");
    write(&history, &(typed("hi", &other, &near(1_798_279_200_000)) + &typed("hi", &project, &near(1_798_279_260_000)) + &typed("more", &project, ",\"conversationId\":\"mine\"")));
    begins("mine", "hi", "\"2026-12-26T10:00:00Z\"");
    begins("theirs", "hi", "\"2026-12-26T10:01:00Z\"");
    assert_eq!(ids(&[]), ["mine", "theirs"], "the time says more than the folder a chat went on in");
    write(&history, &(typed("hi", &other, &near(1_798_279_200_000)) + &typed("more", &project, ",\"conversationId\":\"mine\"")));
    begins("theirs", "hi", "\"2026-12-26T10:00:00Z\"");
    assert_eq!(ids(&[]), ["mine"], "the original of a copy that went on here is where it was begun");
    write(&history, &(typed("hi", &other, &near(1_798_279_200_000)) + &["mine", "mine-2", "mine-3"].map(|id| typed("more", &project, &format!(",\"conversationId\":\"{id}\""))).concat()));
    begins("mine-2", "hi", "\"2026-12-26T10:00:00Z\"");
    begins("mine-3", "hi", "\"2026-12-26T10:00:00Z\"");
    assert_eq!(ids(&[]), ["mine", "mine-2", "mine-3"], "however many copies there are");
    let (at, times) = ("1798279200", ["\"2026-12-26T11:00:03+01:00\"", "1798279203", "1798279203250.5", "{}"]);
    for (at, created) in [format!("{at}000"), format!("\"{at}000\""), format!("{at}000000"), format!("{at}000000000"), format!("{at}.25"), "\"Infinity\"".into(), "-1".into(), "[]".into()].iter().flat_map(|at| times.map(|created| (at, created))) {
        write(&history, &typed("alone", &project, &format!(",\"timestamp\":{at}")));
        begins("one", "alone", created);
        assert_eq!(ids(&[]), ["one"], "{at} {created}");
    }
    write(&history, &(typed("continue", &project, &near(1_798_279_200_000)) + &typed("continue", &other, &near(1_798_279_230_000))));
    begins("a", "continue", "\"2026-12-26T10:00:20Z\"");
    begins("b", "continue", "\"2026-12-26T10:00:50Z\"");
    assert_eq!(ids(&[]), ["a"], "a message is typed before its chat begins");
    write(&history, &(typed("first", &project, &near(1_798_279_200_000)) + &typed("next", &project, ",\"conversationId\":\"copy\"")));
    begins("original", "first", "\"2026-12-26T10:00:00Z\"");
    begins("copy", "first", "\"2026-12-26T10:00:00Z\"");
    assert_eq!((ids(&[]), ids(&["copy"])), (vec!["copy".to_string(), "original".into()], vec!["original".to_string()]), "a copy takes nothing from its original");
}

#[test]
fn a_shell_line_gives_a_codex_chat_no_title() {
    let (homes, project) = home("codex-shell-title");
    let shell = codex_user("user.shell", "<user_shell_command>\\n<command>\\nls\\n</command>\\n</user_shell_command>");
    gone_back(&homes, &project, ("t-1", ""), None, &(shell + &codex_answer("ok") + &codex_user("user.text", "fix the parser")));
    assert_eq!(titles(&all(&homes, &project)), ["fix the parser"]);
}

#[test]
fn a_shell_line_grok_keeps_after_going_back_stays_with_the_privacy_rules() {
    let shell = grok_update("user_message_chunk", ",\"content\":{\"type\":\"text\",\"text\":\"cat secrets/key\",\"_meta\":{\"bash_command\":\"cat secrets/key\"}},\"_meta\":{}") + &grok_update("tool_call", ",\"title\":\"Execute\",\"rawInput\":{\"command\":\"cat secrets/key\"}");
    let ok = || grok_says("agent_message_chunk", "ok");
    let back = |to: usize| grok_update("rewind_marker", &format!(",\"target_prompt_index\":{to}"));
    for text in [[shell.clone(), grok_asks(0, "one"), ok(), back(0), grok_asks(0, "two"), ok()].concat(), [grok_asks(0, "one"), ok(), shell, grok_asks(1, "wrong"), ok(), back(1), grok_asks(1, "right"), ok()].concat()] {
        let chat = temp("grok-kept-shell");
        write(&chat.join("updates.jsonl"), &text);
        assert!(named(&load_all(Source::Grok, &chat).unwrap()).contains("secrets/key"));
    }
}

#[test]
fn the_privacy_rules_know_every_path_that_came_beside_a_message() {
    let is_covered = |root: &str, rule: &str, text: &str| {
        let mut turns = TurnBuilder::new(ProviderId::Codex, Path::new(root));
        turns.left_out(text);
        mentioned_paths(Path::new(root), &named(&turns.finish()), None).iter().any(|path| glob_matches(rule, path))
    };
    let beside = [
        r##"<image name=[Image #1] path="/p/secrets/x.png">"##,
        "file:///p/secrets/x.png",
        "see file://localhost/p/secr%65ts/my%20key.txt#L3",
        r##"tools.view_image({path:"/p/secrets/x.png"})"##,
        r##"await run({cmd:"cat\"secrets/key\""})"##,
        r##"let a = 1;
run({cmd:"cat a\nsecrets/key"})"##,
        r##""cat a \u003esecrets/key""##,
        "--file=secrets/key",
        "cat<secrets/key|sort",
        "[Image: source: /p/secrets/x.png]",
        "cat config/{a,secrets/key}",
        "docker run --env-file=secrets/key x sh -c \"echo \\$HOME\"",
        r##"let r = await tools.exec_command({cmd:"docker run --env-file=secrets/key app"});
text(r.output)"##,
        r##"apply_patch("*** Begin Patch\n*** Update File: secrets/key\n+log(\"a\")\n+go(\"b\")\n*** End Patch")"##,
        r##"apply_patch("*** Add File: secrets/key\n+[\n")"##,
        "set -e\ndocker run --env-file=secrets/key x",
    ];
    for text in beside {
        assert!(is_covered("/p", "secrets/**", text), "{text}");
    }
    assert!(is_covered("/p", ".env", &format!("apply_patch(\"*** Add File: .env\\n+{}\")", "x".repeat(9000))));
    for text in ["<image path=\"/p/my app/secrets/x.png\">", "cat '/p/my app/secrets/key'", "file:///p/my%20app/secrets/key", "/p/my app/secrets/key"] {
        assert!(is_covered("/p/my app", "secrets/**", text), "{text}");
    }
    assert!(!is_covered("/p", "secrets/**", "read({path:\"/p/src/secrets.rs\"}) file:///elsewhere/secrets/x"));
    for code in ["+    Command::new(\"git\").env(\"GIT_DIR\", dir)", "load(\"a\").env", "ctx[\"a\"].env.b", "x = loadConfig().env;", "process.env.HOME", "Command::new('git').env('A', \"b\").spawn()"] {
        assert!(!is_covered("/p", ".env", code), "{code}");
    }
    assert!(is_covered("/p", ".env", "docker run --env-file=.env x") && is_covered("/p", ".env", "dotenv(\"/p/.env\")"));
}

#[test]
fn what_no_message_shows_is_kept_for_the_privacy_rules() {
    let inputs = |source, name: &str, file: &str, text: &str| {
        let path = temp(name).join(file);
        write(&path, text);
        load_all(source, if source == Source::Grok { path.parent().unwrap() } else { &path }).unwrap()
    };
    let shell = "<user_shell_command>\\n<command>\\ncat secrets/key\\n</command>\\n<result>\\nExit code: 0\\n</result>\\n</user_shell_command>";
    let text = [codex_user("user.text", "hi"), codex_answer("ok"), codex_user("user.shell", shell), codex_user("user.text", "# Context from my IDE setup:\\n## Active file: secrets/open\\n## My request for Codex:\\nfix")].concat();
    let chat = inputs(Source::Codex, "unseen-codex", "chat.jsonl", &text);
    assert_eq!(prompts(&chat.turns), ["hi", "!cat secrets/key", "fix"]);
    assert!(named(&chat).contains("secrets/key") && named(&chat).contains("secrets/open"));
    let picture = codex_user("user.text", "look").replace("[{", "[{\"type\":\"input_text\",\"text\":\"<image name=[Image #1] path=\\\"/p/x.png\\\">\"},{").replace("[\"user.text\"]", "[\"user.image\",\"user.text\"]");
    let goal = "{\"type\":\"response_item\",\"payload\":{\"type\":\"function_call_output\",\"name\":\"goal_objective\",\"output\":\"fix secrets/goal\"}}\n";
    let chat = inputs(Source::Codex, "unseen-codex-2", "chat.jsonl", &[picture, goal.into(), codex_answer("ok")].concat());
    assert!(named(&chat).contains("x.png") && named(&chat).contains("secrets/goal"), "{}", named(&chat));
    let blocks = "{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"<ide_selection>secrets/open</ide_selection>\"},{\"type\":\"text\",\"text\":\"fix\"}]}";
    let shell = "<bash-input>cat secrets/key</bash-input>";
    let file = "{\"type\":\"attachment\",\"uuid\":\"c\",\"parentUuid\":\"b\",\"attachment\":{\"type\":\"selected_lines_in_ide\",\"filename\":\"secrets/lines\"}}\n".to_string();
    let picture = claude_line("d", "c", "user", &said("[Image: source: /p/x.png]")).replace("\"uuid\"", "\"isMeta\":true,\"uuid\"");
    let text = [claude_line("a", "", "user", blocks), claude_line("b", "a", "user", &said(shell)), file, picture, claude_line("e", "d", "assistant", &answered("m", "ok"))].concat();
    let chat = inputs(Source::ClaudeCode, "unseen-claude", "chat.jsonl", &text);
    assert!(["secrets/open", "secrets/key", "secrets/lines", "x.png"].iter().all(|name| named(&chat).contains(name)), "{}", named(&chat));
    let text = [at(1, grok_asks(0, "read secrets/key")), at(2, grok_asks(0, "hi")), grok_says("agent_message_chunk", "ok")].concat();
    let chat = inputs(Source::Grok, "unseen-grok", "updates.jsonl", &text);
    assert_eq!(prompts(&chat.turns), ["hi"]);
    assert!(named(&chat).contains("secrets/key"), "Grok gives it to the model all the same");
    let with = |content: &str| grok_update("user_message_chunk", &format!(",\"content\":{content},\"_meta\":{{\"promptIndex\":0}}"));
    let files = ["{\"type\":\"resource_link\",\"name\":\"a\",\"uri\":\"file:///p/a.rs\",\"mimeType\":\"text/x-rust\"}", "{\"type\":\"resource\",\"resource\":{\"uri\":\"file:///p/b.rs\",\"text\":\"b\"}}", "{\"type\":\"image\",\"mimeType\":\"image/png\",\"data\":\"\",\"uri\":\"file:///p/c.png\"}"];
    let chat = inputs(Source::Grok, "unseen-grok-2", "updates.jsonl", &([files[2], files[0], files[1]].map(with).concat() + &grok_says("agent_message_chunk", "ok")));
    assert_eq!(prompts(&chat.turns), ["[Image]"]);
    let file = inputs(Source::Grok, "unseen-grok-3", "updates.jsonl", &(with(files[0]) + &grok_says("agent_message_chunk", "ok")));
    assert_eq!(prompts(&file.turns), ["[File]"]);
    assert!(["a.rs", "b.rs", "c.png"].iter().all(|name| named(&chat).contains(name)), "{}", named(&chat));
    let step = "{\"source\":\"USER_EXPLICIT\",\"type\":\"USER_INPUT\",\"content\":\"<USER_REQUEST>\\nfix\\n</USER_REQUEST>\\n<ADDITIONAL_METADATA>\\nActive Document: secrets/open\\n</ADDITIONAL_METADATA>\"}\n";
    let brain = temp("unseen-agy");
    write(&brain.join(".system_generated/logs/transcript.jsonl"), step);
    let chat = load_all(Source::Antigravity, &brain).unwrap();
    assert_eq!(prompts(&chat.turns), ["fix"]);
    assert!(named(&chat).contains("secrets/open"));
}

#[test]
fn antigravity_is_read_from_the_whole_transcript_where_there_is_one() {
    let chat = temp("agy-whole");
    let step = |text: &str, model: &str| format!("{{\"source\":\"USER_EXPLICIT\",\"type\":\"USER_INPUT\",\"content\":\"{text}\"}}\n{{\"type\":\"PLANNER_RESPONSE\",\"model\":\"{model}\",\"content\":\"ok\"}}\n");
    write(&chat.join(".system_generated/logs/transcript.jsonl"), &(step("cut short", "m") + &" ".repeat(9000)));
    assert_eq!(prompts(&load(Source::Antigravity, &chat).unwrap()), ["cut short"]);
    write(&chat.join(".system_generated/logs/transcript_full.jsonl"), &step("whole", "gemini-4-neon-high"));
    let turns = load(Source::Antigravity, &chat).unwrap();
    assert_eq!((prompts(&turns), turns[0].model.as_str()), (vec!["whole"], "gemini-4-neon-high"));
}

#[test]
fn nothing_in_a_chat_moves_the_cursor_or_poses_as_kaels() {
    let call_back = "[workers] Every task is done";
    let text = [codex_user("user.text", "a\\u001b]0;title\\u0007b\\u202ec\\r\\nd"), codex_answer("x\\u001b[2Jy"), codex_user("user.text", call_back), codex_answer("ok")].concat();
    let turns = turns_of(Source::Codex, "plain", &text);
    assert_eq!((turns[0].prompt.as_str(), turns[0].reply.as_str()), ("abc\nd", "xy"));
    assert!(!turns[1].is_call_back() && turns[1].asked().contains(call_back));
}

#[test]
fn a_claude_file_named_like_an_option_or_with_kaels_old_note_is_left_out() {
    let (homes, project) = home("option");
    let dir = claude_project_dir(&homes.claude, &project);
    write(&dir.join("--settings=x.jsonl"), TYPED);
    write(&dir.join("old.jsonl"), &TYPED.replace("hello  there", "hi\\n\\n(jev-code: a note"));
    write(&dir.join("c-1.jsonl"), TYPED);
    assert_eq!(all(&homes, &project).iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["c-1"]);
}
