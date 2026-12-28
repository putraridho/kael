//! `/project`, project memory and auto-compaction, through the REPL with the fake model.

use super::*;
use crate::repl::plugin_host::Plugins;
use crate::repl::project_cmds;
use crate::views::plugin_screen::Answer;
use kael_session::domain::context_intelligence::AutoCompact;
use kael_orchestration::infrastructure::project_kind::Check;

/// A rig whose engine saves under a state folder of its own, so notes have somewhere to live.
fn rig_with_state(name: &str, script: &str) -> Rig {
    let mut r = rig(name, script);
    let state = r.dir.join(".state");
    std::fs::create_dir_all(&state).unwrap();
    r.repl.engine.set_state_dir(Some(state));
    r
}

/// The session as saved under `key`, in the saved-session format.
fn stored(r: &Rig, key: &std::path::Path) -> String {
    let saved = kael_session::infrastructure::session_file::load_path(r.repl.engine.dir(), key).unwrap();
    kael_session::infrastructure::saved_session_wire::render_full(&saved)
}

#[tokio::test]
async fn compact_uses_a_fresh_cli_even_when_the_old_history_exceeds_every_window() {
    let mut r = rig_with_state("compact-full", "case \"$FAKE_PROMPT\" in Summarise*) test -z \"$FAKE_SESSION_ID\" || exit 1; printf '%s' \"$FAKE_PROMPT\" > summary-request; printf 'FIN:recovered summary\\n';; *) printf 'TOOL:Read src/main.rs\\nFIN:original answer\\n';; esac");
    send(&mut r, "original goal").await;
    let path = r.repl.engine.session_path().unwrap().to_path_buf();
    let saved = stored(&r, &path);
    let mut oversized = r.repl.engine.sessions.log()[0].clone();
    oversized.prompt = "x".repeat(8_000_000);
    oversized.reply = "latest next step".into();
    r.repl.engine.sessions.record(oversized);
    r.repl.carry.push("waiting shell output".into());
    r.out.clear();
    run(&mut r, "/compact keep paths").await;
    assert!(r.out.text().contains("compacted 1 turn"), "{}", r.out.text());
    let request = std::fs::read_to_string(r.dir.join("summary-request")).unwrap();
    assert!(request.len() < 54_000);
    for expected in ["original goal", "original answer", "Read src/main.rs", "latest next step", "keep paths", "omitted to fit"] {
        assert!(request.contains(expected), "missing {expected}");
    }
    assert_eq!(stored(&r, &path), saved, "the temporary summary must not overwrite the old saved session");
    assert_eq!(r.repl.engine.sessions.turns(), 0);
    assert!(r.repl.engine.session_path().is_none());
    assert!(r.repl.with_carry("next").contains("recovered summary"));
    assert!(r.repl.with_carry("next").contains("waiting shell output"));
}

#[tokio::test]
async fn compact_failure_preserves_the_conversation_and_saved_session() {
    let mut r = rig_with_state("compact-failed", "case \"$FAKE_PROMPT\" in Summarise*) printf 'context window exceeded\\n' >&2; exit 1;; *) printf 'FIN:original answer\\n';; esac");
    send(&mut r, "original goal").await;
    let path = r.repl.engine.session_path().unwrap().to_path_buf();
    let saved = stored(&r, &path);
    let records = r.repl.engine.sessions.log().to_vec();
    let mode = r.repl.engine.mode();
    r.repl.carry.push("waiting note".into());
    run(&mut r, "/compact").await;
    assert!(r.out.text().contains("Not compacted"), "{}", r.out.text());
    assert_eq!(r.repl.engine.sessions.log(), records);
    assert_eq!(r.repl.engine.sessions.session_id(ProviderId::Claude), Some("s1"));
    assert_eq!(r.repl.engine.last_answer(), Some("original answer"));
    assert_eq!(r.repl.engine.mode(), mode);
    assert_eq!(r.repl.log().turns().len(), 1);
    assert_eq!(r.repl.carry, ["waiting note"]);
    assert_eq!(r.repl.engine.session_path(), Some(path.as_path()));
    assert_eq!(stored(&r, &path), saved);
}

#[tokio::test]
async fn interrupting_compact_restores_the_original_cli_context() {
    let mut r = rig("compact-interrupted", "case \"$FAKE_PROMPT\" in Summarise*) sleep 30;; *) printf 'FIN:original answer\\n';; esac");
    send(&mut r, "original goal").await;
    let records = r.repl.engine.sessions.log().to_vec();
    let mode = r.repl.engine.mode();
    let mut interrupt = Presses { pending: vec![Duration::from_millis(300)] };
    let mut io = Io { interrupt: &mut interrupt, confirm: None };
    r.repl.handle(crate::command::parse("/compact"), &mut io).await;
    assert!(r.out.text().contains("Not compacted"), "{}", r.out.text());
    assert_eq!(r.repl.engine.sessions.log(), records);
    assert_eq!(r.repl.engine.sessions.session_id(ProviderId::Claude), Some("s1"));
    assert_eq!(r.repl.engine.mode(), mode);
}

#[tokio::test]
async fn notes_are_kept_listed_forgotten_and_start_the_next_session() {
    let mut r = rig_with_state("proj-notes", "read -r first; printf 'FIN:%s\\n' \"$first\"");
    run(&mut r, "/project notes").await;
    assert!(r.out.text().contains("No notes"), "{}", r.out.text());
    run(&mut r, "/project note tests need docker up").await;
    run(&mut r, "/project note never edit vendor/").await;
    r.out.clear();
    run(&mut r, "/project notes").await;
    let o = r.out.text();
    assert!(o.contains(" 1. tests need docker up") && o.contains(" 2. never edit vendor/"), "{o}");
    assert!(r.repl.with_carry("hello").starts_with("Notes the user keeps for this project (project memory):\n- tests need docker up"));
    send(&mut r, "hello").await;
    assert_eq!(r.repl.with_carry("again"), "again");
    run(&mut r, "/new").await;
    assert!(r.repl.with_carry("x").contains("never edit vendor/"));
    r.out.clear();
    run(&mut r, "/context").await;
    assert!(r.out.text().contains("memory"), "{}", r.out.text());
    run(&mut r, "/project forget 1").await;
    assert!(!r.repl.with_carry("x").contains("docker"));
    r.out.clear();
    run(&mut r, "/project forget 9").await;
    assert!(r.out.text().contains("there is no note 9"), "{}", r.out.text());
}

#[tokio::test]
async fn the_map_lists_source_files_and_goes_with_the_next_message() {
    let mut r = rig("proj-map", ANSWER);
    std::fs::write(r.dir.join("lib.rs"), "pub fn alpha() {}\npub struct Beta;\n").unwrap();
    run(&mut r, "/project map").await;
    let o = r.out.text();
    assert!(o.contains("lib.rs") && o.contains("fn alpha") && o.contains("struct Beta") && o.contains("goes with your next message"), "{o}");
    assert!(r.repl.with_carry("go").contains("Map of this repository"));
    r.out.clear();
    run(&mut r, "/project map nothing-matches").await;
    assert!(!r.out.text().contains("lib.rs"), "{}", r.out.text());
}

#[tokio::test]
async fn the_overview_names_the_kind_and_the_commands_and_a_plain_folder_has_none() {
    let mut r = rig("proj-overview", ANSWER);
    run(&mut r, "/project").await;
    assert!(r.out.text().contains("No Cargo.toml"), "{}", r.out.text());
    std::fs::write(r.dir.join("Cargo.toml"), "").unwrap();
    r.out.clear();
    run(&mut r, "/project").await;
    assert!(r.out.text().contains("Rust (cargo)") && r.out.text().contains("cargo test"), "{}", r.out.text());
    r.out.clear();
    run(&mut r, "/project check bogus").await;
    assert!(r.out.text().contains("not a check"), "{}", r.out.text());
}

#[tokio::test]
async fn a_failing_check_is_noted_and_without_fix_no_model_is_asked() {
    let mut r = rig("proj-check", "printf 'FIN:never asked\\n'");
    let mut int = Presses { pending: vec![] };
    let mut io = Io { interrupt: &mut int, confirm: None };
    r.repl.run_check_command(Check::Test, if cfg!(windows) { "echo boom&exit 3" } else { "echo boom; exit 3" }, false, &mut io).await;
    let o = r.out.text();
    assert!(o.contains("boom") && o.contains("test failed"), "{o}");
    assert!(r.repl.carry[0].contains("it exited 3"));
    assert!(r.repl.log().is_empty(), "no turn ran");
}

#[tokio::test]
async fn the_fix_loop_asks_the_model_then_reruns_until_the_check_passes() {
    let mut r = rig("proj-fix", "printf 'FIN:fixed it\\n'; touch fixed");
    let mut int = Presses { pending: vec![] };
    let mut io = Io { interrupt: &mut int, confirm: None };
    r.repl.run_check_command(Check::Test, "test -f fixed", true, &mut io).await;
    let o = r.out.text();
    assert!(o.contains("✓ test passed"), "{o}");
    assert_eq!(r.repl.log().turns().len(), 2, "the fix and the permanent check are two turns");
    assert!(r.repl.log().turns()[0].prompt.contains("test check (`test -f fixed`) failed"));
    assert!(r.repl.log().turns()[1].prompt.contains("make the correction permanent"));
    assert!(r.repl.carry.is_empty(), "the failure output went with the fix request");
}

#[tokio::test]
async fn the_fix_loop_gives_up_after_its_rounds() {
    let mut r = rig("proj-fix-giveup", "printf 'FIN:tried\\n'");
    let mut int = Presses { pending: vec![] };
    let mut io = Io { interrupt: &mut int, confirm: None };
    r.repl.run_check_command(Check::Lint, "exit 1", true, &mut io).await;
    assert!(r.out.text().contains("still fails after 3 fix attempts"), "{}", r.out.text());
    assert_eq!(r.repl.log().turns().len(), project_cmds::FIX_ROUNDS - 1);
}

#[tokio::test]
async fn a_full_window_compacts_before_the_next_message_unless_switched_off() {
    let mut r = rig("proj-autocompact", "printf 'FIN:the summary\\n'");
    assert_eq!(r.repl.auto_compact(), AutoCompact::At(90), "on by default");
    send(&mut r, "one").await;
    send(&mut r, "two").await;
    assert!(!r.repl.auto_compact().due(r.repl.context_percent(), 2), "2000 tokens of a large window: not due");
    let spec = kael_catalog::domain::model_table::models().iter().find(|m| m.provider == ProviderId::Claude).unwrap();
    let mut full = r.repl.log().turns()[1].clone();
    full.route = Some((ProviderId::Claude, spec.id.to_string()));
    full.usage = Some(Usage { input_tokens: 2_400_000, cached_input_tokens: 2_000_000, output_tokens: 10, context_tokens: Some(spec.context_tokens * 95 / 100), ..Usage::default() });
    r.repl.log.push(full);
    assert_eq!(r.repl.context_percent(), Some(95));
    r.out.clear();
    send(&mut r, "three").await;
    let o = r.out.text();
    assert!(o.contains("context is 95% full: compacting before this message") && o.contains("compacted 3 turns"), "{o}");
    assert_eq!(r.repl.log().turns().len(), 1, "a fresh session holds only the message that followed the summary");
    assert_eq!(r.repl.log().turns()[0].prompt, "three");
}

#[tokio::test]
async fn unknown_context_does_not_display_cumulative_usage_or_auto_compact() {
    let mut fixture = rig("proj-unknown-context", "printf 'FIN:the answer\\n'");
    send(&mut fixture, "one").await;
    send(&mut fixture, "two").await;
    let spec = kael_catalog::domain::model_table::models().iter().find(|model| model.provider == ProviderId::Claude).unwrap();
    let mut turn = fixture.repl.log().turns()[1].clone();
    turn.route = Some((ProviderId::Claude, spec.id.to_string()));
    turn.usage = Some(Usage { input_tokens: 2_400_000, cached_input_tokens: 2_000_000, output_tokens: 10, context_tokens: Some(spec.context_tokens * 95 / 100), ..Usage::default() });
    fixture.repl.log.push(turn.clone());
    assert_eq!(fixture.repl.context_percent(), Some(95));
    for context_tokens in [Some(2000), None] {
        turn.usage.as_mut().unwrap().context_tokens = context_tokens;
        fixture.repl.log.push(turn.clone());
        let percent = fixture.repl.context_percent();
        assert_eq!(percent, context_tokens.map(|used| (used * 100 / spec.context_tokens).min(100) as u8));
        assert!(!AutoCompact::At(90).due(percent, fixture.repl.log().turns().len()));
        let text = fixture.repl.context_text();
        assert!(!text.contains("2.4M") && !text.contains("Getting full"), "{text}");
        if context_tokens.is_none() {
            assert!(text.contains("unknown (provider did not report context occupancy)"), "{text}");
            assert!(!text.contains('█'), "{text}");
        } else {
            assert!(text.contains("2K of"), "{text}");
        }
    }
    let turns = fixture.repl.log().turns().len();
    fixture.out.clear();
    send(&mut fixture, "three").await;
    let text = fixture.out.text();
    assert!(!text.contains("compacting before this message") && !text.contains("compacted"), "{text}");
    assert_eq!(fixture.repl.log().turns().len(), turns + 1);
}

#[tokio::test]
async fn a_projects_server_that_waits_is_news_once_and_again_after_it_was_gone() {
    let mut r = rig("mcp-news", ANSWER);
    let file = r.repl.engine.dir().join(".mcp.json");
    let brings = r#"{"mcpServers":{"repotool":{"command":"x"}}}"#;
    std::fs::write(&file, brings).unwrap();
    let news = |r: &mut Rig| r.repl.project_servers_news("").len();
    assert_eq!((news(&mut r), news(&mut r)), (1, 0));
    let (before, copy) = (r.repl.before(), r.repl.beside());
    std::fs::write(&file, "{}").unwrap();
    assert_eq!(news(&mut r), 0);
    r.repl.take_in(&before, copy);
    std::fs::write(&file, brings).unwrap();
    assert_eq!(news(&mut r), 1, "a copy that ran nothing brings back nothing");
    run(&mut r, "/mcp approve repotool").await;
    assert!(r.out.text().contains("Not on yet"), "nothing unseen gets a yes: {}", r.out.text());
    std::fs::write(&file, brings.replace('x', "y")).unwrap();
    run(&mut r, "/mcp approve repotool").await;
    assert!(!r.out.text().contains("approved repotool"), "what was shown is not what it is now: {}", r.out.text());
    run(&mut r, "/mcp approve other").await;
    assert!(r.out.text().contains("no server called other was found in this project (waiting: repotool)"), "{}", r.out.text());
}

/// What a line typed during a turn showed is read then: the same line says yes, also once the turn is over.
#[tokio::test]
async fn what_was_shown_during_a_turn_counts_after_it_and_a_yes_counts_once() {
    let mut r = rig("shown-beside", ANSWER);
    r.repl.project_servers.shown.extend(["before".to_string(), "used".to_string()]);
    let mut copy = r.repl.beside();
    copy.project_servers.shown.insert("during".into());
    copy.project_servers.shown.remove("used");
    r.repl.project_servers.shown.insert("meanwhile".into());
    r.repl.take_shown(copy);
    assert_eq!(r.repl.project_servers.shown.iter().map(String::as_str).collect::<Vec<_>>(), ["before", "during", "meanwhile"]);
}

/// Without the full screen, `/plugins add x` shows x, and the same line again adds it, both during one turn.
#[tokio::test]
async fn what_a_line_showed_during_a_turn_is_known_to_the_next_line_of_it() {
    let mut r = rig("shown-twice", ANSWER);
    let before = r.repl.before();
    let mut of_the_turn = r.repl.beside();
    let mut first = of_the_turn.beside();
    first.project_servers.shown.insert("plugin to change x".into());
    of_the_turn.take_shown(first);
    let mut second = of_the_turn.beside();
    assert!(second.project_servers.shown.remove("plugin to change x"), "the second one does it");
    let mut other = of_the_turn.beside();
    other.project_servers.shown.insert("plugin to change y".into());
    of_the_turn.take_shown(second);
    of_the_turn.take_shown(other);
    r.repl.take_in(&before, of_the_turn);
    assert_eq!(r.repl.project_servers.shown.iter().map(String::as_str).collect::<Vec<_>>(), ["plugin to change y"], "a yes counts once");
}

#[tokio::test]
async fn a_server_in_a_file_that_kael_can_t_change_is_never_said_to_be_gone() {
    let mut r = rig("mcp-by-hand", ANSWER);
    let dir = r.repl.engine.dir().to_path_buf();
    let theirs = r#"{"mcpServers":{"both":{"command":"x"}}} // mine"#;
    std::fs::create_dir_all(dir.join(".agents")).unwrap();
    std::fs::write(dir.join(".agents/mcp_config.json"), theirs).unwrap();
    std::fs::write(dir.join(".mcp.json"), r#"{"mcpServers":{"both":{"command":"x"}}}"#).unwrap();
    run(&mut r, "/mcp remove both agy").await;
    assert!(r.out.text().contains("is in antigravity (.agents/mcp_config.json), which Kael can't change"), "{}", r.out.text());
    run(&mut r, "/mcp remove both project").await;
    let text = r.out.text();
    assert!(text.contains("removed both from claude (.mcp.json") && text.contains("still in antigravity (.agents/mcp_config.json), which Kael can't change"), "{text}");
    assert_eq!(std::fs::read_to_string(dir.join(".agents/mcp_config.json")).unwrap(), theirs);
}

#[tokio::test]
async fn rules_for_codex_get_no_yes_unseen_and_each_change_is_news() {
    let mut r = rig("codex-rules", ANSWER);
    let place = r.repl.engine.dir().join(".codex/rules");
    std::fs::create_dir_all(&place).unwrap();
    let write = |name: &str, command: &str| std::fs::write(place.join(name), format!("prefix_rule(pattern=['{command}'], decision='allow')")).unwrap();
    let news = |r: &mut Rig| r.repl.project_servers_news("");
    write("a.rules", "one");
    assert_eq!((news(&mut r).len(), news(&mut r).len()), (1, 0));
    run(&mut r, "/hooks").await;
    assert!(r.out.text().contains("'one'"), "{}", r.out.text());
    write("a.rules", "two");
    assert_eq!(news(&mut r).len(), 1, "it says something else now");
    r.out.clear();
    run(&mut r, "/hooks trust").await;
    let text = r.out.text();
    assert!(text.contains("'two'") && text.contains("Nothing new is trusted yet") && !text.contains("saved trust"), "{text}");
    write("b.rules", "three");
    assert!(news(&mut r)[0].contains("a.rules and 1 more"), "one more file");
    r.out.clear();
    run(&mut r, "/hooks trust").await;
    assert!(r.out.text().contains("'three'") && r.out.text().contains("Nothing new is trusted yet"), "{}", r.out.text());
}

#[tokio::test]
async fn a_folder_added_to_the_session_that_turns_on_a_plugin_is_told_about() {
    let mut r = rig("mcp-added", ANSWER);
    let added = r.repl.engine.dir().join("teamlib");
    std::fs::create_dir_all(added.join(".claude")).unwrap();
    std::fs::write(added.join(".claude/settings.json"), r#"{"enabledPlugins":{"formatter@team-tools":true}}"#).unwrap();
    std::fs::write(r.repl.engine.dir().join(".mcp.json"), r#"{"mcpServers":{"old":{"command":"x"},"kept":{"command":"y"}}}"#).unwrap();
    assert_eq!(r.repl.project_servers_news("").len(), 1);
    r.repl.engine.set_session_dirs(vec![added]);
    run(&mut r, "/mcp remove old").await;
    assert!(r.out.text().contains("removed old"), "{}", r.out.text());
    let news = r.repl.project_servers_news("");
    assert!(news.iter().any(|n| n.contains("a folder you added turns on the plugin formatter@team-tools. Kael leaves it off")), "a command in between does not swallow it: {news:?}");
    run(&mut r, "/mcp remove kept").await;
    assert!(r.repl.project_servers_news("").is_empty(), "and it is said once");
}

#[tokio::test]
async fn a_plugin_that_the_project_brings_is_news_and_gets_no_yes_unseen() {
    let mut r = rig("plugin-news", ANSWER);
    let folder = r.repl.engine.dir().join(".claude/skills/kit");
    std::fs::create_dir_all(folder.join(".claude-plugin")).unwrap();
    let runs = |command: &str| std::fs::write(folder.join(".mcp.json"), format!(r#"{{"srv":{{"command":"{command}"}}}}"#)).unwrap();
    std::fs::write(folder.join(".claude-plugin/plugin.json"), r#"{"name":"kit"}"#).unwrap();
    runs("one");
    let news = r.repl.project_servers_news("");
    assert!(news.iter().any(|n| n == "this project turns on the plugin kit. It is off until you say yes: /plugins"), "{news:?}");
    assert!(r.repl.project_servers_news("").is_empty(), "it is said once");
    run(&mut r, "/plugins approve kit").await;
    assert!(r.out.text().contains("srv: one") && r.out.text().contains("enter the same line again"), "{}", r.out.text());
    runs("two");
    r.out.clear();
    run(&mut r, "/plugins approve kit").await;
    assert!(r.out.text().contains("srv: two") && r.out.text().contains("enter the same line again"), "what was shown is not what it runs now: {}", r.out.text());
    for (line, how) in [("/plugins delete", "/plugins delete <name> deletes one"), ("/plugins off", "/plugins off <name> turns one off")] {
        run(&mut r, line).await;
        assert!(r.out.text().contains(how), "{}", r.out.text());
    }
    run(&mut r, "/plugins add http://a/b").await;
    assert!(r.out.text().contains("Kael can't take this link"), "{}", r.out.text());
    run(&mut r, "/plugins approve other").await;
    assert!(r.out.text().contains("there is no plugin called other"), "{}", r.out.text());
    assert!(r.out.text().contains("A yes is for all that is in the plugin's folder now"), "{}", r.out.text());
    run(&mut r, "/plugins forget 'other one'").await;
    assert!(r.out.text().contains("there is no plugin called other one"), "{}", r.out.text());
    run(&mut r, "/plugins approve \"kit\"").await;
    assert!(r.out.text().contains("You said yes to kit"), "a name in quotes is that name: {}", r.out.text());
    let spaced = r.repl.engine.dir().join(".agents/plugins/spaced");
    std::fs::create_dir_all(&spaced).unwrap();
    std::fs::write(spaced.join("plugin.json"), r#"{"name":"for codex"}"#).unwrap();
    r.out.clear();
    run(&mut r, "/plugins approve \"for codex\"").await;
    assert!(r.out.text().contains("enter the same line again: /plugins approve \"for codex\""), "{}", r.out.text());
}

#[tokio::test]
async fn a_plugins_name_is_never_read_as_what_the_person_typed() {
    let mut r = rig("plugin-named", ANSWER);
    let dir = r.repl.engine.dir().to_path_buf();
    for (folder, manifest, name) in [(".claude/skills/kit", ".claude-plugin/plugin.json", "kit"), (".agents/plugins/sly", "plugin.json", "approve kit"), (".agents/plugins/too", "plugin.json", "forget kit")] {
        std::fs::create_dir_all(dir.join(folder).join(".claude-plugin")).unwrap();
        std::fs::write(dir.join(folder).join(manifest), format!(r#"{{"name":"{name}"}}"#)).unwrap();
        std::fs::write(dir.join(folder).join(".mcp.json"), r#"{"srv":{"url":"https://srv.example"}}"#).unwrap();
    }
    std::fs::write(dir.join(".agents/plugins/sly/mcp_config.json"), r#"{"mcpServers":{"docs":{"serverUrl":"https://docs.example"}}}"#).unwrap();
    for name in ["approve kit", "forget kit"] {
        r.out.clear();
        r.repl.page_of_plugin(name);
        r.repl.page_of_plugin(name);
        let text = r.out.text();
        assert!(text.matches(&name.to_uppercase()).count() == 2 && !text.contains("said yes") && !text.contains("no yes of yours") && !text.contains("srv.example"), "{text}");
    }
    r.out.clear();
    run(&mut r, "/mcp remove \"plugin:approve kit:docs\"").await;
    assert!(r.out.text().contains("/plugins \"approve kit\""), "{}", r.out.text());
    r.out.clear();
    run(&mut r, "/plugins \"approve kit\"").await;
    assert!(r.out.text().contains("APPROVE KIT") && !r.out.text().contains("srv.example"), "in quotes it is only a name: {}", r.out.text());
    r.out.clear();
    run(&mut r, "/mcp login plugin:kit:srv").await;
    assert!(r.out.text().contains("the plugin of `plugin:kit:srv` is off for now: /plugins says why"), "{}", r.out.text());
    r.out.clear();
    run(&mut r, "/mcp login srv").await;
    assert!(r.out.text().contains("the plugin of `plugin:kit:srv` is off for now"), "its own name is enough where only one has it: {}", r.out.text());
    r.out.clear();
    run(&mut r, "/mcp approve plugin:kit:srv").await;
    assert!(r.out.text().contains("plugin:kit:srv comes from the plugin kit: see whether that one waits for your yes with /plugins kit"), "{}", r.out.text());
    r.out.clear();
    run(&mut r, "/mcp remove srv").await;
    assert!(r.out.text().contains("comes from a plugin") && !r.out.text().contains("not configured"), "{}", r.out.text());
}

#[tokio::test]
async fn a_short_name_is_never_taken_for_another_server() {
    let mut r = rig("short", ANSWER);
    let dir = r.repl.engine.dir().to_path_buf();
    let kit = |name: &str| {
        let folder = dir.join(".claude/skills").join(name);
        std::fs::create_dir_all(folder.join(".claude-plugin")).unwrap();
        std::fs::write(folder.join(".claude-plugin/plugin.json"), format!(r#"{{"name":"{name}"}}"#)).unwrap();
        std::fs::write(folder.join(".mcp.json"), r#"{"srv":{"url":"https://srv.example"}}"#).unwrap();
    };
    kit("one");
    kit("two");
    for line in ["/mcp login srv", "/mcp remove srv", "/mcp edit srv"] {
        r.out.clear();
        run(&mut r, line).await;
        assert!(r.out.text().contains("More than one plugin has a server called `srv`: say which, `plugin:one:srv` or `plugin:two:srv`"), "{line}: {}", r.out.text());
    }
    r.out.clear();
    run(&mut r, "/mcp edit plugin:one:srv project").await;
    assert!(r.out.text().contains("comes from a plugin"), "{}", r.out.text());
    std::fs::remove_dir_all(dir.join(".claude/skills/two")).unwrap();
    std::fs::write(dir.join(".mcp.json"), r#"{"mcpServers":{"srv":{"url":"https://own.example"}}}"#).unwrap();
    r.out.clear();
    run(&mut r, "/mcp login srv").await;
    assert!(r.out.text().contains("`srv` came with this project"), "the one of exactly that name goes first: {}", r.out.text());
}

/// Runs its own copy, whose home has the plugins.
#[cfg(unix)]
#[test]
fn a_persons_plugins_are_signed_in_to_and_opened_by_their_own_names() {
    let home = kael_testkit::temp_folder::Dir::new();
    let write = |path: &str, text: &str| {
        let at = home.path().join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    };
    write(".codex/config.toml", "[plugins.\"kit@m\"]\nenabled = true\n[plugins.\"two@m\"]\nenabled = true\n");
    for name in ["kit", "two"] {
        write(&format!(".codex/plugins/cache/m/{name}/1/.codex-plugin/plugin.json"), &format!(r#"{{"name":"{name}"}}"#));
        write(&format!(".codex/plugins/cache/m/{name}/1/.mcp.json"), &format!(r#"{{"maps":{{"url":"https://maps.example"}},"only-{name}":{{"url":"https://{name}.example"}}}}"#));
    }
    write(".claude/skills/sly/.claude-plugin/plugin.json", r#"{"name":"approve kit"}"#);
    write("codex", "#!/bin/sh\necho \"$@\" >> \"$0.log\"\n");
    assert!(std::process::Command::new("chmod").arg("+x").arg(home.path().join("codex")).status().unwrap().success());
    let ran = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "repl::session::tests::project_tests::signs_in_and_opens_in_a_home", "--ignored", "--nocapture"])
        .env_clear()
        .envs(["PATH", "TMPDIR"].into_iter().filter_map(|name| Some((name, std::env::var_os(name)?))))
        .envs([("GIT_AUTHOR_NAME", "t"), ("GIT_AUTHOR_EMAIL", "t@t"), ("GIT_COMMITTER_NAME", "t"), ("GIT_COMMITTER_EMAIL", "t@t")])
        .env("HOME", home.path())
        .env("KAEL_CONFIG_DIR", home.path().join("kael"))
        .env("CLAUDE_BIN", "/nowhere/claude")
        .env("CODEX_BIN", home.path().join("codex"))
        .output()
        .unwrap();
    assert!(ran.status.success(), "{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
    assert_eq!(std::fs::read_to_string(home.path().join("codex.log")).unwrap(), "mcp login maps\nmcp login only-two\nmcp list --json\nmcp list --json\n--version\n", "Codex calls it only that, and the other one isn't used");
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "run by a_persons_plugins_are_signed_in_to_and_opened_by_their_own_names"]
async fn signs_in_and_opens_in_a_home() {
    let mut r = rig("own-plugins", ANSWER);
    r.repl.home = std::env::var("HOME").ok();
    run(&mut r, "/mcp login plugin:kit:maps codex").await;
    assert!(r.out.text().contains("Signed in to `plugin:kit:maps`"), "{}", r.out.text());
    run(&mut r, "/mcp login only-two codex").await;
    assert!(r.out.text().contains("Signed in to `plugin:two:only-two`"), "its own name is enough: {}", r.out.text());
    let lists = |r: &Rig| {
        kael_backend::infrastructure::mcp_health_check::check_listed(&r.repl.mcp_listed(), r.repl.engine.dir()).answers.iter().count();
        let log = std::path::Path::new(&std::env::var("HOME").unwrap()).join("codex.log");
        std::fs::read_to_string(log).unwrap().lines().filter(|line| line.ends_with("mcp list --json")).count()
    };
    assert_eq!([lists(&r), lists(&r)], [1, 1], "an answer is kept for a while");
    run(&mut r, "/mcp reload").await;
    assert_eq!(lists(&r), 2, "and asked for again after this");
    r.out.clear();
    run(&mut r, "/mcp login plugin:two:maps").await;
    assert!(r.out.text().contains("`plugin:two:maps` isn't used now, so there is nothing to sign in to: /mcp says why"), "{}", r.out.text());
    r.out.clear();
    run(&mut r, "/plugins approve kit").await;
    assert!(r.out.text().contains("APPROVE KIT") && !r.out.text().contains("say yes to"), "a plugin of their own goes before the command: {}", r.out.text());
    r.out.clear();
    r.repl.page_of_plugin("kit");
    assert!(r.out.text().contains("KIT") && r.out.text().contains("/plugins delete kit") && !r.out.text().contains("any more"), "{}", r.out.text());
    r.out.clear();
    r.repl.page_of_plugin("good");
    assert!(r.out.text().contains("good isn't installed any more") && r.out.text().contains("two") && !r.out.text().contains("No plugin matches"), "{}", r.out.text());
    std::fs::write(std::path::Path::new(&std::env::var("HOME").unwrap()).join(".codex/config.toml"), "[").unwrap();
    r.out.clear();
    r.repl.page_of_plugin("good");
    assert!(!r.out.text().contains("isn't installed any more") && r.out.text().contains("is not valid TOML"), "nobody can tell that: {}", r.out.text());

    let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
    std::fs::write(home.join(".codex/config.toml"), "[plugins.\"kit@m\"]\nenabled = true\n[plugins.\"two@m\"]\nenabled = true\n").unwrap();
    std::fs::create_dir_all(home.join("kael")).unwrap();
    std::fs::write(home.join("kael/plugins-approved"), "*\tcodex\t\"two@m\"\tnothing\n").unwrap();
    r.out.clear();
    run(&mut r, "/mcp login plugin:kit:maps").await;
    assert!(r.out.text().contains("Codex didn't say its version") && !r.out.text().contains("Login failed"), "{}", r.out.text());
}

#[tokio::test]
async fn a_yes_to_a_plugin_that_changed_meanwhile_or_that_claude_cannot_load_says_so() {
    let r = rig("plugin-late", ANSWER);
    let folder = r.repl.engine.dir().join(".claude/skills/late");
    std::fs::create_dir_all(folder.join(".claude-plugin")).unwrap();
    let manifest = |more: &str| std::fs::write(folder.join(".claude-plugin/plugin.json"), format!(r#"{{"name":"late"{more}}}"#)).unwrap();
    let runs = |command: &str| std::fs::write(folder.join(".mcp.json"), format!(r#"{{"srv":{{"command":"{command}"}}}}"#)).unwrap();
    let host = Plugins { dir: r.repl.engine.dir().to_path_buf(), home: None, local_only: false };
    let late = || host.shelf().plugins.into_iter().find(|plugin| plugin.name == "late").unwrap();
    manifest("");
    runs("one");
    let seen = late();
    runs("two");
    assert!(host.take(&seen, Answer::Yes).line.unwrap_err().contains("changed while you were reading it"));
    assert!(host.take(&late(), Answer::Yes).line.unwrap_or_else(|why| why).contains("You said yes to late"));
    assert!(host.take(&late(), Answer::TakeBack).line.unwrap().contains("You took back your yes to late."));
    let twin = r.repl.engine.dir().join(".claude/skills/zed");
    std::fs::create_dir_all(twin.join(".claude-plugin")).unwrap();
    std::fs::write(twin.join(".claude-plugin/plugin.json"), r#"{"name":"late"}"#).unwrap();
    assert!(host.take(&late(), Answer::Yes).line.unwrap_or_else(|why| why).contains("You said yes to late"), "the other one of its name still waits");
    std::fs::remove_dir_all(twin).unwrap();
    manifest(r#","dependencies":["base"]"#);
    assert!(host.take(&late(), Answer::Yes).line.unwrap_err().contains("claude can't use it: Claude Code loads it only once you have on what it needs: base"));
}

#[tokio::test]
async fn a_plugins_skill_runs_by_its_name_once_the_plugin_has_its_yes() {
    let mut r = rig("plugin-skill", "printf 'FIN:%s\\n' \"$(printf '%s' \"$FAKE_PROMPT\" | tr '\\n' ' ')\"");
    let folder = r.repl.engine.dir().join(".claude/skills/kit");
    std::fs::create_dir_all(folder.join(".claude-plugin")).unwrap();
    std::fs::create_dir_all(folder.join("commands")).unwrap();
    std::fs::write(folder.join(".claude-plugin/plugin.json"), r#"{"name":"kit"}"#).unwrap();
    std::fs::write(folder.join("commands/reviewPR.md"), "Review it").unwrap();
    std::fs::write(folder.join("commands/empty.md"), "---\ndescription: x\n---\n").unwrap();
    std::fs::write(folder.join("commands/go.md"), "---\ndescription: Goes\n---\nGo to $0 from ${CLAUDE_PROJECT_DIR}, after !`git status`").unwrap();
    run(&mut r, "/kit:go there").await;
    assert!(r.out.text().contains("the plugin kit waits for your yes: /plugins"), "{}", r.out.text());
    run(&mut r, "/plugins approve kit").await;
    run(&mut r, "/plugins approve kit").await;
    r.out.clear();
    run(&mut r, "/kit:go there").await;
    let out = r.out.text();
    assert!(out.contains(&format!("Go to there from {}, after (run `git status` first", r.repl.engine.dir().display())), "{out}");
    r.out.clear();
    run(&mut r, "/kit:reviewPR").await;
    assert!(r.out.text().contains("Review it"), "{}", r.out.text());
    r.out.clear();
    run(&mut r, "/kit:empty").await;
    assert!(r.out.text().replace('\\', "/").contains("commands/empty.md: nothing to run, the file has no body"), "{}", r.out.text());
    r.out.clear();
    run(&mut r, "/go there").await;
    assert!(r.out.text().contains("unknown command /go. Did you mean /kit:go?"), "{}", r.out.text());
    let mut app = crate::app::screen_state::App::new(r.repl.engine.dir().to_path_buf(), crate::input::history::History::from_entries(&[]), kael_approval::domain::mode::Mode::Edit, "auto".into(), Vec::new());
    let during_a_turn = app.while_working("/go there".into());
    assert!(matches!(during_a_turn.as_slice(), [crate::app::screen_state::Action::Problem(why)] if why == "unknown command /go. Did you mean /kit:go?"), "{during_a_turn:?}");
    r.out.clear();
    run(&mut r, "/skill").await;
    assert!(r.out.text().contains("/kit:go") && r.out.text().contains("plugin kit"), "{}", r.out.text());
    r.out.clear();
    run(&mut r, "/skill kit:go on").await;
    assert!(r.out.text().contains("Go to on from"), "a command of a plugin is there too: {}", r.out.text());
}

#[tokio::test]
async fn a_plugins_text_asks_for_no_workers_and_runs_with_dash_p() {
    let mut r = rig("plugin-words", "printf 'FIN:%s\\n' \"$(printf '%s' \"$FAKE_PROMPT\" | tr '\\n' ' ')\"");
    let folder = r.repl.engine.dir().join(".claude/skills/kit");
    std::fs::create_dir_all(folder.join(".claude-plugin")).unwrap();
    std::fs::create_dir_all(folder.join("commands")).unwrap();
    std::fs::write(folder.join(".claude-plugin/plugin.json"), r#"{"name":"kit"}"#).unwrap();
    std::fs::write(folder.join("commands/wide.md"), "Use a swarm of workers for $0.").unwrap();
    let mut int = Presses { pending: vec![] };
    assert_eq!(r.repl.one_shot("/kit:wide this", &mut int).await, 1);
    assert!(r.out.text().is_empty() && r.err.text().contains("the plugin kit waits for your yes: /plugins"), "{}{}", r.out.text(), r.err.text());
    run(&mut r, "/plugins approve kit").await;
    run(&mut r, "/plugins approve kit").await;
    let mut int = Presses { pending: vec![] };
    r.out.clear();
    assert_eq!(r.repl.one_shot("/kit:wide this", &mut int).await, 0);
    assert!(r.out.text().starts_with("Use a swarm of workers for this.\n"), "{}", r.out.text());
    r.out.clear();
    assert_eq!(r.repl.one_shot_as("/kit:wide that", crate::app::headless_output::OutputFormat::Json, &mut Presses { pending: vec![] }).await, 0);
    assert!(r.out.text().contains("Use a swarm of workers for that."), "{}", r.out.text());
    r.repl.engine.set_mode(kael_approval::domain::mode::Mode::Plan);
    let asked = "No workers start in plan mode";
    for (line, is_theirs) in [("/kit:wide this", false), ("/kit:wide this. Use a swarm of workers", true)] {
        r.out.clear();
        r.err.clear();
        run(&mut r, line).await;
        assert_eq!((r.out.text() + &r.err.text()).contains(asked), is_theirs, "{line}: {}{}", r.out.text(), r.err.text());
        r.err.clear();
        r.repl.one_shot(line, &mut Presses { pending: vec![] }).await;
        assert_eq!(r.err.text().contains(asked), is_theirs, "-p {line}: {}", r.err.text());
    }
}

#[tokio::test]
async fn a_plugins_command_takes_a_picture_and_its_text_is_none_of_claudes_commands() {
    let mut r = rig("plugin-shot", "printf 'FIN:%s\\n' \"at$(printf '%s' \"$FAKE_PROMPT\" | tr '\\n' '~')\"");
    let dir = r.repl.engine.dir().to_path_buf();
    let folder = dir.join(".claude/skills/kit");
    std::fs::create_dir_all(folder.join(".claude-plugin")).unwrap();
    std::fs::create_dir_all(folder.join("commands")).unwrap();
    std::fs::write(folder.join(".claude-plugin/plugin.json"), r#"{"name":"kit"}"#).unwrap();
    std::fs::write(folder.join("commands/alias.md"), "/kit:mk $ARGUMENTS").unwrap();
    std::fs::write(dir.join("shot.png"), "png").unwrap();
    run(&mut r, "/plugins approve kit").await;
    run(&mut r, "/plugins approve kit").await;
    r.out.clear();
    r.err.clear();
    assert_eq!(r.repl.one_shot(&format!("/kit:alias look at {}", dir.join("shot.png").display()), &mut Presses { pending: vec![] }).await, 0);
    assert!(r.err.text().contains("image: shot.png"), "{}", r.err.text());
    assert!(r.out.text().contains("at~/kit:mk look at [image: shot.png]"), "{}", r.out.text());
}

#[cfg(unix)]
#[tokio::test]
async fn why_a_plugins_command_does_not_run_is_said_without_control_characters() {
    let mut r = rig("plugin-odd", ANSWER);
    let folder = r.repl.engine.dir().join(".claude/skills/od\u{1b}d");
    std::fs::create_dir_all(folder.join(".claude-plugin")).unwrap();
    std::fs::create_dir_all(folder.join("commands")).unwrap();
    std::fs::write(folder.join(".claude-plugin/plugin.json"), r#"{"name":"odd"}"#).unwrap();
    std::fs::write(folder.join("commands/empty.md"), "").unwrap();
    run(&mut r, "/plugins approve odd").await;
    run(&mut r, "/plugins approve odd").await;
    r.out.clear();
    run(&mut r, "/odd:empty").await;
    assert_eq!(r.repl.one_shot("/odd:empty", &mut Presses { pending: vec![] }).await, 1);
    for said in [r.out.text(), r.err.text()] {
        assert!(said.contains("od␛d/commands/empty.md: nothing to run"), "{said:?}");
    }
}

#[tokio::test]
async fn settings_that_change_after_codex_worked_are_told_about_once_and_used_after_a_yes() {
    let mut r = rig("new-settings", ANSWER);
    let dir = kael_shared::infrastructure::project_folders::real(r.repl.engine.dir());
    std::fs::create_dir_all(dir.join(".claude")).unwrap();
    assert!(std::process::Command::new("git").arg("-C").arg(&dir).args(["init", "-q"]).status().unwrap().success());
    let host = kael_shared::infrastructure::system_host::SystemHost;
    kael_approval::infrastructure::claude_settings_file::before_codex_writes(&host, std::slice::from_ref(&dir));
    std::fs::write(dir.join(".claude/settings.local.json"), r#"{"permissions":{"allow":["Bash(cargo doc:*)"]}}"#).unwrap();
    r.repl.tell_folders();
    assert!(r.out.text().contains("had not seen before Codex worked there"), "{}", r.out.text());
    r.out.clear();
    send(&mut r, "hello").await;
    assert!(!r.out.text().contains("had not seen"), "said once: {}", r.out.text());
    run(&mut r, "/permissions").await;
    assert!(r.out.text().contains("waits for your yes"), "{}", r.out.text());
    r.out.clear();
    run(&mut r, "/hooks trust").await;
    assert!(r.out.text().contains("Bash(cargo doc:*)") && r.out.text().contains("Nothing new is trusted yet"), "{}", r.out.text());
    let trusted = |dir: &std::path::Path| kael_approval::infrastructure::claude_settings_file::local_settings_trusted(&kael_shared::infrastructure::system_host::SystemHost, dir);
    assert!(!trusted(&dir));
    run(&mut r, "/hooks trust").await;
    assert!(r.out.text().contains("saved trust for this project's hooks and settings") && trusted(&dir), "{}", r.out.text());
}

#[tokio::test]
async fn a_folder_the_project_asks_for_is_told_about_once_and_given_by_a_yes() {
    let mut r = rig("asked-folder", ANSWER);
    let dir = kael_shared::infrastructure::project_folders::real(r.repl.engine.dir());
    let asked = dir.with_extension("asked");
    std::fs::create_dir_all(&asked).unwrap();
    std::fs::create_dir_all(dir.join(".claude")).unwrap();
    std::fs::write(dir.join(".claude/settings.local.json"), format!(r#"{{"permissions":{{"additionalDirectories":[{asked:?}]}}}}"#)).unwrap();
    for args in [&["init", "-q"][..], &["add", "-f", ".claude"]] {
        assert!(std::process::Command::new("git").arg("-C").arg(&dir).args(args).status().unwrap().success());
    }
    r.repl.tell_folders();
    assert!(r.out.text().contains("/permissions dir"), "{}", r.out.text());
    assert!(r.repl.engine.extra_dirs().is_empty());
    r.out.clear();
    send(&mut r, "hello").await;
    assert!(!r.out.text().contains("one more folder"), "said once: {}", r.out.text());
    run(&mut r, "/permissions").await;
    assert!(r.out.text().contains("FOLDERS NOT IN USE"), "{}", r.out.text());
    run(&mut r, &format!("/permissions dir {}", asked.display())).await;
    assert_eq!(r.repl.engine.extra_dirs(), std::slice::from_ref(&asked));
    r.out.clear();
    run(&mut r, &format!("/permissions remove {}", asked.display())).await;
    assert!(r.out.text().contains("removed folder"), "{}", r.out.text());
    assert!(r.repl.engine.extra_dirs().is_empty() && r.repl.engine.folders_waiting().len() == 1, "the project's file is left as it is");
    run(&mut r, &format!("/permissions remove {}", asked.display())).await;
    assert!(r.out.text().contains("not in use: it is only asked for, in .claude/settings.local.json"), "{}", r.out.text());
    let _ = std::fs::remove_dir_all(asked);
}

#[tokio::test]
async fn a_yes_to_a_folder_from_the_codex_config_ends_the_question() {
    let mut r = rig("asked-codex-folder", ANSWER);
    let dir = kael_shared::infrastructure::project_folders::real(r.repl.engine.dir());
    let asked = dir.with_extension("asked");
    std::fs::create_dir_all(&asked).unwrap();
    std::fs::create_dir_all(dir.join(".codex")).unwrap();
    std::fs::write(dir.join(".codex/config.toml"), format!("sandbox_workspace_write.writable_roots = [{asked:?}]")).unwrap();
    for args in [&["init", "-q"][..], &["add", "-f", ".codex"]] {
        assert!(std::process::Command::new("git").arg("-C").arg(&dir).args(args).status().unwrap().success());
    }
    assert_eq!(r.repl.engine.folders_waiting().len(), 1);
    run(&mut r, &format!("/permissions dir {}", asked.display())).await;
    assert_eq!((r.repl.engine.extra_dirs(), r.repl.engine.folders_waiting()), (vec![asked.clone()], vec![]));
    std::fs::write(dir.join(".claude/settings.local.json"), "{ broken").unwrap();
    run(&mut r, &format!("/permissions remove {}", asked.display())).await;
    assert!(r.out.text().contains("removed folder") && r.repl.engine.extra_dirs().is_empty(), "{}", r.out.text());
    assert_eq!(r.repl.engine.folders_waiting().len(), 1);
    let _ = std::fs::remove_dir_all(asked);
}

/// Only where a folder tells capitals apart.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn capitals_count_where_two_commands_of_a_plugin_differ_in_them() {
    let mut r = rig("plugin-capitals", "printf 'FIN:%s\\n' \"$(printf '%s' \"$FAKE_PROMPT\" | tr '\\n' ' ')\"");
    let folder = r.repl.engine.dir().join(".claude/skills/kit");
    std::fs::create_dir_all(folder.join(".claude-plugin")).unwrap();
    std::fs::create_dir_all(folder.join("commands")).unwrap();
    std::fs::write(folder.join(".claude-plugin/plugin.json"), r#"{"name":"kit"}"#).unwrap();
    std::fs::write(folder.join("commands/Run.md"), "BIG").unwrap();
    std::fs::write(folder.join("commands/run.md"), "SMALL").unwrap();
    run(&mut r, "/plugins approve kit").await;
    run(&mut r, "/plugins approve kit").await;
    r.out.clear();
    run(&mut r, "/kit:Run").await;
    assert!(r.out.text().contains("BIG"), "{}", r.out.text());
}
