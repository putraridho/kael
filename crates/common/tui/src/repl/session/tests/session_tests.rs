//! Commands on the session and its settings.

use super::*;

#[tokio::test]
async fn settings_commands_change_the_engine_and_say_so() {
    let mut r = rig("settings", ANSWER);
    run(&mut r, "/model codex").await;
    assert_eq!(r.repl.engine.pin().to_string(), "codex");
    run(&mut r, "/provider off").await;
    assert!(!r.repl.engine.enabled());
    run(&mut r, "/agents on").await;
    assert!(r.repl.engine.orchestrate());
    run(&mut r, "/thinking on").await;
    assert!(r.repl.console.show_thinking());
    run(&mut r, "/thinking").await;
    run(&mut r, "/thinking off").await;
    assert!(!r.repl.console.show_thinking());
    run(&mut r, "/tools detail").await;
    assert!(r.repl.console.show_tools());
    run(&mut r, "/tools").await;
    run(&mut r, "/tools show").await;
    run(&mut r, "/tools minimal").await;
    assert!(!r.repl.console.show_tools());
    run(&mut r, "/model").await;
    run(&mut r, "/model nonsense").await;
    let o = r.out.text();
    assert!(o.contains("model: codex") && o.contains("routing: off (by tier)") && o.contains("workers: on"), "{o}");
    assert!(o.contains("thinking: on") && o.contains("thinking: off"), "{o}");
    assert!(o.contains("tools: detail") && o.contains("tools: minimal") && o.contains("no tool calls recorded"), "{o}");
    assert!(o.contains("✗ unknown provider"), "{o}");
    run(&mut r, "/providers").await;
    assert!(r.out.text().contains("● claude"), "{}", r.out.text());
}

#[tokio::test]
async fn routing_off_keeps_any_providers_pin_without_a_warning() {
    let mut r = rig("pin-routing-off", ANSWER);
    run(&mut r, "/provider off").await;
    for pin in ["/model sonnet", "/model codex", "/model antigravity"] {
        run(&mut r, pin).await;
    }
    let o = r.out.text();
    assert!(o.contains("model: codex") && !o.contains("is not used"), "routing off honours every provider's pin: {o}");
}

#[tokio::test]
async fn new_and_resume_without_a_saved_session_say_so_plainly() {
    let mut r = rig("resume", ANSWER);
    run(&mut r, "/resume").await;
    assert!(r.out.text().contains("Nothing to resume"), "{}", r.out.text());
    run(&mut r, "/new").await;
    assert!(r.out.text().contains("✓ new session"));
}

#[tokio::test]
async fn cache_and_effort_commands_read_and_set_the_session() {
    let mut r = rig("cache-effort", ANSWER);
    run(&mut r, "/cache").await;
    assert!(r.out.text().contains("No cache data yet"), "{}", r.out.text());
    run(&mut r, "/effort").await;
    assert!(r.out.text().contains("effort: auto"), "a new session starts on auto: {}", r.out.text());
    run(&mut r, "/effort default").await;
    assert!(r.out.text().contains("effort: default") && r.repl.engine.effort().to_string() == "default", "{}", r.out.text());
    run(&mut r, "/effort high").await;
    assert!(r.out.text().contains("effort: high") && r.repl.engine.effort().to_string() == "high", "{}", r.out.text());
    send(&mut r, "change a").await;
    r.out.clear();
    run(&mut r, "/cache").await;
    let o = r.out.text();
    assert!(o.contains("CACHE BY PROVIDER") && o.contains("claude") && o.contains("hit  50%") && o.contains("WARM NOW"), "{o}");
    r.out.clear();
    run(&mut r, "/cost").await;
    assert!(r.out.text().contains("CACHE BY PROVIDER"), "{}", r.out.text());
}

#[tokio::test]
async fn cost_context_copy_and_export_read_the_session() {
    let mut r = rig("session-cmds", ANSWER);
    run(&mut r, "/cost").await;
    run(&mut r, "/context").await;
    run(&mut r, "/export").await;
    let o = r.out.text();
    assert!(o.contains("No turns in this session yet") && o.contains("No turn has run yet") && o.contains("Nothing to export yet"), "{o}");
    send(&mut r, "change a").await;
    r.out.clear();
    run(&mut r, "/cost").await;
    let o = r.out.text();
    assert!(o.contains("COST THIS SESSION") && o.contains("1 turn") && o.contains("2K / "), "{o}");
    r.out.clear();
    run(&mut r, "/context").await;
    let o = r.out.text();
    assert!(o.contains("2K of") && o.contains("· 1 turn"), "{o}");
    r.out.clear();
    run(&mut r, "/export session.md").await;
    assert!(r.out.text().contains("✓ saved 1 turns to"), "{}", r.out.text());
    let md = std::fs::read_to_string(r.dir.join("session.md")).unwrap();
    assert!(md.contains("> change a") && md.contains("the answer"), "{md}");
    r.out.clear();
    run(&mut r, "/export session.md").await;
    assert!(r.out.text().contains("exists already"), "an export never overwrites: {}", r.out.text());
    assert_eq!(r.repl.log().last_answer(), Some("the answer"));
    run(&mut r, "/new").await;
    assert!(r.repl.log().is_empty(), "a new session starts a new log");
}

#[tokio::test]
async fn a_shell_command_shows_its_output_and_goes_with_the_next_message() {
    let mut r = rig("bang", "read -r first; printf 'FIN:%s\\n' \"$first\"");
    run(&mut r, "!echo hello-from-shell").await;
    let o = r.out.text();
    assert!(o.contains("hello-from-shell") && o.contains("┄ ✓ exit 0 · ") && o.contains("goes with your next message"), "{o}");
    assert_eq!(r.repl.carry.len(), 1);
    assert!(r.repl.with_carry("now fix it").starts_with("I ran `echo hello-from-shell` in the shell; it exited 0."));
    assert!(r.repl.with_carry("now fix it").ends_with("---\n\nnow fix it"));
    send(&mut r, "now fix it").await;
    assert!(r.repl.carry.is_empty(), "the note went with the message");
    assert_eq!(r.repl.log().turns()[0].prompt, "now fix it", "the log keeps what the person typed");
}

#[tokio::test]
async fn a_failed_turn_keeps_the_notes_for_the_next_message() {
    let mut r = rig("bang-fail", "printf 'FAIL:segmentation fault\\n'");
    run(&mut r, "!echo kept").await;
    send(&mut r, "use it").await;
    assert_eq!(r.repl.carry.len(), 1, "the shell output still waits for a turn that answers");
}

#[tokio::test]
async fn why_config_and_terminal_setup_print_their_screens() {
    let mut r = rig("why", ANSWER);
    run(&mut r, "/why").await;
    assert!(r.out.text().contains("No turn has been routed yet"), "{}", r.out.text());
    send(&mut r, "change a").await;
    r.out.clear();
    run(&mut r, "/why").await;
    let o = r.out.text();
    assert!(o.contains("WHY") && o.contains("ran on claude") && o.contains("the router picks per turn"), "{o}");
    r.out.clear();
    run(&mut r, "/config").await;
    let o = r.out.text();
    assert!(o.contains("mode") && o.contains("JEV_API_KEY") && o.contains("permissions"), "{o}");
    assert!(!o.contains("sk-"), "no key value is ever shown");
    r.out.clear();
    run(&mut r, "/terminal-setup").await;
    assert!(r.out.text().contains("Shift-Enter for a new line"), "{}", r.out.text());
    r.out.clear();
    run(&mut r, "/mcp").await;
    assert!(r.out.text().contains("MCP SERVERS"), "{}", r.out.text());
}

#[tokio::test]
async fn compact_starts_fresh_with_the_summary_waiting() {
    let mut r = rig("compact", "printf 'FIN:SUMMARY of it all\\n'");
    run(&mut r, "/compact").await;
    assert!(r.out.text().contains("Nothing to compact yet"), "{}", r.out.text());
    send(&mut r, "first").await;
    let mode = r.repl.engine.mode();
    r.out.clear();
    run(&mut r, "/compact keep names").await;
    let o = r.out.text();
    assert!(o.contains("✓ compacted 1 turn"), "{o}");
    assert_eq!(r.repl.engine.mode(), mode, "the mode is put back after the read-only summary");
    assert!(r.repl.log().is_empty());
    assert!(r.repl.with_carry("next").starts_with("Summary of our conversation so far") && r.repl.with_carry("next").contains("SUMMARY of it all"));
}

#[tokio::test]
async fn review_runs_read_only_and_puts_the_mode_back() {
    let mut r = rig("review", ANSWER);
    run(&mut r, "/mode auto").await;
    send(&mut r, "/review").await;
    assert!(r.err.text().contains("/review runs in plan mode"), "{}", r.err.text());
    assert_eq!(r.repl.engine.mode(), kael_approval::domain::mode::Mode::Auto);
    assert_eq!(r.repl.log().turns()[0].prompt, "/review");
}

#[tokio::test]
async fn permissions_lists_adds_removes_and_adds_folders() {
    let mut r = rig("perms", ANSWER);
    run(&mut r, "/permissions").await;
    let o = r.out.text();
    assert!(o.contains("PERMISSIONS") && o.contains("none yet"), "{o}");
    r.out.clear();

    run(&mut r, "/permissions allow Bash(cargo test:*)").await;
    run(&mut r, "/permissions allow Bash(cargo test:*)").await;
    let o = r.out.text();
    assert!(o.contains("✓ allowed Bash(cargo test:*)") && o.contains("already allowed"), "{o}");
    r.out.clear();

    std::fs::create_dir_all(r.dir.join("data")).unwrap();
    run(&mut r, "/permissions dir data").await;
    run(&mut r, "/permissions dir nowhere").await;
    let o = r.out.text();
    assert!(o.contains("✓ added folder") && o.contains("data") && o.contains("✗ "), "{o}");
    r.out.clear();

    run(&mut r, "/permissions").await;
    let o = r.out.text();
    assert!(o.contains("Bash(cargo test:*)") && o.contains("FOLDERS"), "{o}");
    let file = std::fs::read_to_string(r.dir.join(".claude/settings.local.json")).unwrap();
    assert!(file.contains("Bash(cargo test:*)") && file.contains("additionalDirectories"), "{file}");
    r.out.clear();

    run(&mut r, "/permissions remove Bash(cargo test:*)").await;
    run(&mut r, "/permissions remove Bash(cargo test:*)").await;
    let o = r.out.text();
    assert!(o.contains("✓ removed Bash(cargo test:*)") && o.contains("is not among the project's rules or folders"), "{o}");
    r.out.clear();

    run(&mut r, "/permissions allow nonsense(").await;
    assert!(r.out.text().contains("not a permission rule"), "{}", r.out.text());
    std::fs::write(r.dir.join(".claude/settings.local.json"), "{ broken").unwrap();
    r.out.clear();
    run(&mut r, "/permissions allow WebSearch").await;
    assert!(r.out.text().contains("not valid JSON") && r.out.text().contains("left as it is"), "{}", r.out.text());
    assert_eq!(std::fs::read_to_string(r.dir.join(".claude/settings.local.json")).unwrap(), "{ broken");
}

#[tokio::test]
async fn session_configs_persist_across_commands() {
    let mut r = rig("persist_cfg", ANSWER);
    let state = std::env::temp_dir().join(format!("jev-session-cfg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&state);
    std::fs::create_dir_all(&state).unwrap();
    r.repl = r.repl.with_state_dir(Some(state.clone()));

    run(&mut r, "/mode auto").await;
    run(&mut r, "/model codex").await;
    run(&mut r, "/effort high").await;
    run(&mut r, "/verify cargo check").await;
    run(&mut r, "/agents off").await;
    run(&mut r, "/provider off").await;
    run(&mut r, "/thinking on").await;
    run(&mut r, "/tools detail").await;
    run(&mut r, "/settings grilling always").await;
    run(&mut r, "/settings uncensored nanogpt/z-ai/glm-5.3-uncensored").await;
    assert_eq!(r.repl.engine.uncensored_model().map(|m| m.id), Some("nanogpt/z-ai/glm-5.3-uncensored"));

    let saved = crate::app::preferences::Saved::load(&state);
    assert_eq!(
        saved,
        crate::app::preferences::Saved {
            mode: Some(kael_approval::domain::mode::Mode::Auto),
            orchestrate: Some(false),
            routing: Some(false),
            thinking: Some(true),
            tools: Some(true),
            auto_guard: None,
            uncensored_model: kael_catalog::domain::uncensored::find("nanogpt/z-ai/glm-5.3-uncensored"),
            pin: Some(kael_routing::domain::decide::Pin::Provider(kael_shared::ProviderId::Codex)),
            effort: Some(kael_turn::domain::effort::EffortSetting::Fixed(kael_backend::Effort::High)),
            verify: Some(kael_turn::domain::verify_mode::VerifyMode::Command("cargo check".into())),
            grilling: Some(kael_turn::domain::team_choice::Grilling::Always),
        }
    );
    let _ = std::fs::remove_dir_all(&state);
}


#[tokio::test]
async fn model_asks_shows_and_drops_what_messages_asked_for_the_session() {
    let mut r = rig("model-asks", ANSWER);
    run(&mut r, "/model asks").await;
    assert!(r.out.text().contains("session: no asks"), "{}", r.out.text());
    r.repl.engine.read_prompt_route("from now on never use claude");
    run(&mut r, "/model asks").await;
    assert!(r.out.text().contains("session: avoid claude"), "{}", r.out.text());
    run(&mut r, "/model codex").await;
    assert!(r.out.text().contains("this session still asks: avoid claude, which comes before /model"), "{}", r.out.text());
    run(&mut r, "/model asks clear").await;
    assert!(r.out.text().contains("session asks dropped") && r.repl.engine.session_asks().is_empty(), "{}", r.out.text());
    run(&mut r, "/model asks clear").await;
    assert!(r.out.text().contains("session: no asks to drop"), "{}", r.out.text());
}

#[tokio::test]
async fn init_opens_its_choice_when_typed_and_only_prints_it_when_it_waited() {
    use crate::console::front::{Front, FrontMsg};
    use crate::repl::session_cmds::instructions::InitCmd;
    let mut r = rig("init-waited", ANSWER);
    std::fs::write(r.dir.join("CLAUDE.md"), "rules").unwrap();
    let (front, mut heard) = Front::channel();
    r.repl.console = r.repl.console.clone().with_front(front);
    let mut int = Presses { pending: vec![] };
    let mut io = Io { interrupt: &mut int, confirm: None };
    r.repl.handle(crate::command::Command::Init(InitCmd::WriteOrChoose), &mut io).await;
    assert!(matches!(heard.try_recv(), Ok(FrontMsg::Pick { .. })));
    r.repl.handle(crate::command::Command::Init(InitCmd::Waited), &mut io).await;
    let Ok(FrontMsg::Print(text)) = heard.try_recv() else { panic!("an open choice would take the keys of someone who types") };
    assert!(text.contains("opens CLAUDE.md in your editor") && text.contains("/init update by AI"), "{text}");
    assert!(heard.try_recv().is_err() && r.repl.log.turns().is_empty() && !r.dir.join(".kael").exists(), "nothing was sent or written");
}

/// `/init update` with no instructions, some in the folder, and some in the repository above it, in
/// folders that differ in name only and with a rule for each of their names.
#[tokio::test]
async fn the_name_of_the_folder_neither_steers_nor_holds_back_init() {
    use kael_turn::domain::privacy::{Policy, Source};
    let mut routes = std::collections::BTreeSet::new();
    for name in ["app", "auth-service", "frontend"] {
        for instructions in ["", "AGENTS.md", "../AGENTS.md"] {
            let mut r = rig(&format!("{name}-{}/{name}", std::process::id()), ANSWER);
            if !instructions.is_empty() {
                std::fs::write(r.dir.join(instructions), "rules").unwrap();
            }
            let repo = r.dir.parent().unwrap().to_path_buf();
            if instructions.starts_with("..") {
                std::fs::rename(r.dir.join(".git"), repo.join(".git")).unwrap();
            }
            let rules: Vec<String> = r.dir.ancestors().filter_map(|folder| Some(format!("block {} from all", folder.file_name()?.to_str()?))).collect();
            let (policy, errors) = Policy::parse(&rules.join("\n"), Source::User);
            assert!(errors.is_empty(), "{errors:?}");
            r.repl.engine.guards.privacy = policy;
            run(&mut r, "/init update").await;
            let said = r.err.text();
            let route = said.lines().find(|l| l.contains("→ claude")).unwrap_or_else(|| panic!("held back in {name}, {instructions:?}: {}{said}", r.out.text()));
            routes.insert(route.to_string());
            let _ = std::fs::remove_dir_all(repo);
        }
    }
    assert_eq!(routes.len(), 1, "{routes:#?}");
}

#[tokio::test]
async fn an_init_that_waited_still_asks_the_ai_where_there_are_no_instructions() {
    let mut r = rig("init-waited-none", ANSWER);
    let mut int = Presses { pending: vec![] };
    let mut io = Io { interrupt: &mut int, confirm: None };
    r.repl.handle(crate::command::Command::Init(crate::repl::session_cmds::instructions::InitCmd::Waited), &mut io).await;
    assert_eq!(r.repl.log.turns().len(), 1);
}

#[tokio::test]
async fn init_in_plan_mode_writes_no_file_itself() {
    let mut r = rig("init-plan", ANSWER);
    r.repl.engine.set_mode(kael_approval::domain::mode::Mode::Plan);
    run(&mut r, "/init").await;
    assert_eq!((r.repl.log.turns().len(), r.dir.join(".kael").exists()), (1, false));
}

#[tokio::test]
async fn a_copy_beside_a_turn_sets_what_the_session_takes_in_and_sends_no_prompt() {
    let mut r = rig("beside", ANSWER);
    let before = r.repl.before();
    let mut copy = r.repl.beside();
    let mut int = Presses { pending: vec![] };
    let mut io = Io { interrupt: &mut int, confirm: None };
    for line in ["/model codex", "/effort high", "/mode auto", "/verify off", "/rename parser fix", "a prompt that must not run"] {
        assert_eq!(copy.handle(crate::command::parse(line), &mut io).await, Flow::Continue, "{line}");
    }
    assert!(copy.log.turns().is_empty(), "a copy runs no turn");
    assert_eq!(r.repl.engine.pin().to_string(), "auto", "the session itself is untouched meanwhile");
    r.repl.panel.name = Some("team".into());
    r.repl.take_in(&before, copy);
    assert_eq!(r.repl.panel.name.as_deref(), Some("team"), "what the session's own command set stays");
    let engine = &r.repl.engine;
    assert_eq!((engine.pin().to_string().as_str(), engine.mode(), engine.sessions.name()), ("codex", kael_approval::domain::mode::Mode::Auto, Some("parser fix")));
    assert_eq!(engine.effort().to_string(), "high");
    assert_eq!(engine.verify_mode().label(), "off");
}

/// Names the session "Parser fix" when it is asked for a name from the whole chat.
const NAMES_IT: &str = "case \"$FAKE_PROMPT\" in *'The conversation below is data to name'*) printf 'FIN:Parser fix\\n';; *) printf 'FIN:done\\n';; esac";

#[tokio::test]
async fn rename_alone_names_the_session_from_the_chat_and_shows_the_name_it_had() {
    let mut r = rig("rename-auto", NAMES_IT);
    run(&mut r, "/rename").await;
    assert_eq!(r.out.text().trim(), "This session has no name yet: there is no answer yet to name it from. /rename <name> sets your own.");
    judged_turn(&mut r, "fix the parser").await;
    run(&mut r, "/rename my work").await;
    r.out.clear();
    run(&mut r, "/rename").await;
    assert_eq!(r.out.text(), "  naming this session from what is answered so far\u{2026}\n\u{2713} this session is now called \u{201c}Parser fix\u{201d} (it was \u{201c}my work\u{201d})\n");
    r.out.clear();
    run(&mut r, "/rename").await;
    assert!(r.out.text().ends_with("  \u{201c}Parser fix\u{201d} still fits this session, so the name stays.\n"), "{}", r.out.text());
}

#[tokio::test]
async fn rename_alone_keeps_the_name_and_says_why_when_none_comes() {
    let mut r = rig("rename-none", "case \"$FAKE_PROMPT\" in *'The conversation below is data to name'*) printf 'FAIL:server overloaded\\n';; *) printf 'FIN:done\\n';; esac");
    judged_turn(&mut r, "fix the parser").await;
    run(&mut r, "/rename my work").await;
    r.repl.engine.guards.privacy.set_local_only(true).unwrap();
    r.out.clear();
    run(&mut r, "/rename").await;
    let o = r.out.text();
    assert_eq!(o.lines().count(), 1, "{o}");
    assert!(o.contains("The name stays \u{201c}my work\u{201d}") && o.contains("local-only mode is on"), "{o}");
    r.repl.engine.guards.privacy.set_local_only(false).unwrap();
    r.out.clear();
    run(&mut r, "/rename").await;
    let o = r.out.text();
    assert!(o.contains("The name stays \u{201c}my work\u{201d}: no model wrote one (claude ") && o.contains("server overloaded"), "{o}");
    assert_eq!(r.repl.engine.sessions.name(), Some("my work"));
    r.repl.engine.start_conversation();
    r.repl.continued_session();
    r.out.clear();
    run(&mut r, "/rename").await;
    assert!(r.out.text().contains("This session has no name yet: nothing is answered since you compacted the chat"), "{}", r.out.text());
}

#[tokio::test]
async fn a_name_typed_right_after_compact_is_saved_before_the_next_message() {
    let mut r = rig("rename-compacted", NAMES_IT);
    r.repl.engine.set_state_dir(Some(r.dir.join("state")));
    judged_turn(&mut r, "fix the parser").await;
    let before = r.repl.engine.session_path().unwrap().to_path_buf();
    r.repl.continued_session();
    run(&mut r, "/rename my work").await;
    assert!(r.out.text().ends_with("this session is now called \u{201c}my work\u{201d}\n"), "{}", r.out.text());
    r.repl.engine.resume_from(&before).unwrap();
    assert_eq!(r.repl.engine.sessions.name(), Some("my work"));
}

#[tokio::test]
async fn ctrl_c_stops_the_naming_and_the_name_stays() {
    let mut r = rig("rename-stopped", "case \"$FAKE_PROMPT\" in *'The conversation below is data to name'*) sleep 20;; *) printf 'FIN:done\\n';; esac");
    judged_turn(&mut r, "fix the parser").await;
    run(&mut r, "/rename my work").await;
    r.out.clear();
    let mut stop = Presses { pending: vec![Duration::from_millis(200)] };
    let mut io = Io { interrupt: &mut stop, confirm: None };
    let naming = r.repl.handle(crate::command::parse("/rename"), &mut io);
    assert_eq!(tokio::time::timeout(Duration::from_secs(10), naming).await.unwrap(), Flow::Continue);
    assert!(r.out.text().ends_with("  Stopped: the name stays as it was.\n"), "{}", r.out.text());
    assert_eq!(r.repl.engine.sessions.name(), Some("my work"));
}

#[tokio::test]
async fn a_ctrl_c_from_before_does_not_stop_the_naming() {
    let mut r = rig("rename-old-press", NAMES_IT);
    judged_turn(&mut r, "fix the parser").await;
    let mut old = Presses { pending: vec![Duration::ZERO] };
    r.repl.handle(crate::command::parse("/rename"), &mut Io { interrupt: &mut old, confirm: None }).await;
    assert_eq!(r.repl.engine.sessions.name(), Some("Parser fix"), "{}", r.out.text());
}
