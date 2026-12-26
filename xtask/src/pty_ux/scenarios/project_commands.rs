//! Scenarios: the project commands (/clear, /compact, /context, /init, /memory, /review,
//! /recipe, custom commands, /plugins, /hooks, /team) and the removed ones. Each asserts what
//! the command did, not just that it printed.

use super::prelude::*;
use super::screen::{full_screen, on_screen};
use super::session_commands::write_editor;
use serde_json::json;
use std::collections::BTreeMap;

pub(super) const SCENARIOS: &[Scenario] = &[
    scenario!(clear_starts_a_new_session_without_the_old_title),
    scenario!(compact_summarises_and_the_next_message_starts_from_the_summary),
    scenario!(context_shows_the_window_and_the_turns_so_far),
    scenario!(init_asks_the_model_to_write_agents_md),
    scenario!(init_offers_to_edit_or_update_the_instructions_there_are),
    scenario!(init_in_a_subfolder_asks_first_and_writes_only_there),
    scenario!(init_that_waited_takes_no_keys_from_the_next_message),
    scenario!(memory_opens_the_projects_instructions_in_the_editor),
    scenario!(review_runs_in_plan_mode_on_the_uncommitted_changes),
    scenario!(recipe_lists_a_recipe_and_runs_one_turn_per_step),
    scenario!(a_custom_command_runs_and_a_broken_one_says_why),
    scenario!(plugins_lists_what_each_ai_has_and_opens_one),
    scenario!(a_plugin_that_the_repo_turns_on_stays_off_until_a_yes),
    scenario!(a_plugin_is_found_read_added_and_deleted_on_one_screen),
    scenario!(a_plugin_is_turned_off_and_updated_and_deleted_from_the_shell),
    scenario!(a_plugin_goes_to_all_four_ais_and_out_of_them_again),
    scenario!(hooks_stay_off_until_trusted_and_then_can_refuse_a_tool),
    scenario!(removed_commands_say_what_does_their_job_and_a_custom_one_takes_the_name),
    scenario!(team_shows_the_shared_rules_and_caps_the_profile),
    scenario!(a_folder_the_repo_asks_for_waits_until_it_is_added_from_permissions),
    scenario!(a_folder_that_turns_up_in_the_settings_after_codex_worked_waits),
    scenario!(settings_that_change_after_codex_worked_wait),
];

fn write(w: &World, rel: &str, body: &str) -> R {
    let path = path_in(&w.repo, rel);
    if let Some(dir) = std::path::Path::new(&path).parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, body)?;
    Ok(())
}

fn last_prompt(w: &World) -> R<String> {
    read(&path_in(&w.pids, "prompt.txt"))
}

fn started(w: &World, name: &str, env: Option<BTreeMap<String, String>>) -> R<Pty> {
    let mut p = Pty::start(w, &[&w.repo], name, env, 100, 30)?;
    prompt_ready(&mut p, 15)?;
    Ok(p)
}

fn with_one_turn(w: &World, name: &str, then: impl FnOnce(&mut Pty) -> R) -> R {
    let mut p = started(w, name, None)?;
    ask(&mut p, "explain quick")?;
    then(&mut p)?;
    quit_with_ctrl_d(&mut p)
}

fn clear_starts_a_new_session_without_the_old_title(w: &World) -> R {
    with_one_turn(w, "clear", |p| {
        let mark = p.raw.len();
        p.send("/clear\r")?;
        p.expect("✓ new session", 10, "the confirmation")?;
        wait_prompt(p, 5, "the prompt")?;
        let headers: Vec<String> = splitlines(&p.printed_since(mark)).into_iter().filter(|l| l.starts_with("KAEL ──")).collect();
        if headers.last().is_none_or(|h| h.contains("Explain quick")) {
            fail!("the header after /clear should be the new session's, with no title: {headers:?}");
        }
        Ok(())
    })
}

fn compact_summarises_and_the_next_message_starts_from_the_summary(w: &World) -> R {
    with_one_turn(w, "compact", |p| {
        p.send("/compact\r")?;
        p.expect("✓ compacted 1 turn", 20, "the confirmation")?;
        wait_prompt(p, 5, "the prompt")?;
        if !last_prompt(w)?.to_lowercase().contains("summar") {
            fail!("/compact should ask the model for a summary:\n{}", last_prompt(w)?);
        }
        ask(p, "carry on")?;
        // The summary the fake model wrote is the same text as its answers, so `ask` can see it
        // and return before this turn has reached the model: wait for the model to get it.
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut prompt = last_prompt(w)?;
        while !prompt.contains("carry on") && Instant::now() < deadline {
            p.settle(0.1)?;
            prompt = last_prompt(w)?;
        }
        if !prompt.contains(ANSWER) || !prompt.contains("carry on") {
            fail!("the next turn should start from the summary and the new message:\n{prompt}");
        }
        Ok(())
    })
}

fn context_shows_the_window_and_the_turns_so_far(w: &World) -> R {
    with_one_turn(w, "context", |p| {
        p.send("/context\r")?;
        p.expect("CONTEXT", 10, "the context sheet")?;
        p.expect("window", 10, "the window size")?;
        p.expect("turns       1", 10, "the turn count")?;
        p.expect("compacts itself at 90%", 10, "the auto-compact threshold")?;
        Ok(())
    })
}

fn init_asks_the_model_to_write_agents_md(w: &World) -> R {
    let mut p = started(w, "init", None)?;
    p.send("/init\r")?;
    p.expect(ANSWER, 20, "the turn's answer")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    let prompt = last_prompt(w)?;
    if !prompt.contains("AGENTS.md") {
        fail!("/init should ask for an AGENTS.md:\n{prompt}");
    }
    quit_with_ctrl_d(&mut p)
}

fn asked_the_model(w: &World) -> bool {
    std::path::Path::new(&path_in(&w.pids, "prompt.txt")).exists()
}

fn init_offers_to_edit_or_update_the_instructions_there_are(w: &World) -> R {
    write(w, "AGENTS.md", "old rules\n")?;
    write(w, "CLAUDE.md", "@AGENTS.md\n")?;
    let seen = path_in(&w.pids, "edited.txt");
    let editor = write_editor(w, &format!("#!/bin/sh\nprintf \"%s\" \"$1\" > \"{seen}\"\nPATH=/usr/bin:/bin stty -a < /dev/tty >> \"{seen}.stty\"\necho more >> \"$1\"\n"))?;
    let piped = run_cli_with(w, &[&w.repo], None, Some("/init\n/quit\n"), 30)?;
    if piped.code != 0 || !piped.stdout.contains("/init edit by you   /init update by AI") || asked_the_model(w) {
        fail!("a pipe should only get the choice as text, exit {}:\n{}{}", piped.code, piped.stdout, piped.stderr);
    }
    expect_no_escapes("the piped choice", &piped.stdout)?;
    let mut p = Pty::start(w, &[&w.repo], "init-choice", Some(w.env(&[("JEV_INLINE", None), ("EDITOR", Some(&editor))])), 100, 30)?;
    p.expect("ask anything", 15, "the input")?;
    p.send("/init\r")?;
    on_screen(&mut p, "Have the AI update them", 10, "the choice")?;
    if asked_the_model(w) {
        fail!("nothing may go to a model before the person chose:\n{}", last_prompt(w)?);
    }
    p.send("\r")?;
    on_screen(&mut p, "AGENTS.md saved", 10, "the first choice, the editor, done")?;
    on_screen(&mut p, "/hooks trust", 5, "that Claude does not read the project's file yet")?;
    let terminal = read(&format!("{seen}.stty"))?;
    if terminal.contains("-icanon") || !terminal.contains("icanon") {
        fail!("the editor should get the terminal as the shell had it:\n{terminal}");
    }
    let opened = read(&seen)?;
    if !opened.ends_with("/AGENTS.md") || asked_the_model(w) {
        fail!("the first choice should only open AGENTS.md in the editor, opened {opened:?}");
    }
    p.send("/init\r")?;
    on_screen(&mut p, "Have the AI update them", 10, "the choice again")?;
    p.send("\x1b[B\r")?;
    on_screen(&mut p, ANSWER, 20, "the model's answer")?;
    let prompt = last_prompt(w)?;
    if !prompt.contains("update it if it exists") {
        fail!("the second choice should ask the model to update AGENTS.md:\n{prompt}");
    }
    p.send("\x15\x04")?;
    match p.wait_exit(10)? {
        0 => Ok(()),
        code => fail!("Ctrl-D should quit with 0, got {code}"),
    }
}

fn init_in_a_subfolder_asks_first_and_writes_only_there(w: &World) -> R {
    write(w, "AGENTS.md", "root rules\n")?;
    write(w, "sub/a.txt", "x\n")?;
    let sub = path_in(&w.repo, "sub");
    let seen = path_in(&w.pids, "edited.txt");
    let editor = write_editor(w, &format!("#!/bin/sh\nprintf \"%s\" \"$1\" > \"{seen}\"\necho more >> \"$1\"\n"))?;
    let mut p = Pty::start(w, &[&sub], "init-sub", Some(w.env(&[("JEV_INLINE", None), ("EDITOR", Some(&editor))])), 100, 30)?;
    p.expect("ask anything", 15, "the input")?;
    p.send("/init\r")?;
    on_screen(&mut p, "opens ../AGENTS.md in your editor", 10, "the choice, for the instructions above")?;
    if asked_the_model(w) {
        fail!("nothing may go to a model before the person chose:\n{}", last_prompt(w)?);
    }
    p.send("\r")?;
    on_screen(&mut p, "../AGENTS.md saved", 10, "the editor, done")?;
    let opened = read(&seen)?;
    if !opened.ends_with("/AGENTS.md") || opened.ends_with("/sub/AGENTS.md") {
        fail!("the instructions above should be opened, opened {opened:?}");
    }
    p.send("/init update\r")?;
    on_screen(&mut p, ANSWER, 20, "the model's answer")?;
    let prompt = last_prompt(w)?;
    if !prompt.contains("every file named above goes in that folder") || !prompt.contains("in ../AGENTS.md also count here") {
        fail!("the model should write in the subfolder and leave the rest alone:\n{prompt}");
    }
    let checks = |dir: &str| std::path::Path::new(&path_in(dir, ".kael/checks")).exists();
    if !checks(&sub) || checks(&w.repo) {
        fail!("Kael's checks belong beside the new instructions");
    }
    Ok(())
}

fn init_that_waited_takes_no_keys_from_the_next_message(w: &World) -> R {
    let mut p = full_screen(w, "init-waited", 100, 30)?;
    p.expect("ask anything", 15, "the input")?;
    p.send("lingering work please\r")?;
    p.expect("a.txt", 15, "the turn at work")?;
    p.settle(0.5)?;
    p.send("/init\r")?;
    p.settle(0.5)?;
    write(w, "CLAUDE.md", "made by the turn\n")?;
    let mut typed = String::new();
    let mut after = 0;
    let deadline = Instant::now() + Duration::from_secs(40);
    while after < 2 {
        if Instant::now() > deadline {
            fail!("the waiting /init should say that there are instructions now:\n{}", p.tail());
        }
        for c in "add 2 tests ".chars() {
            p.send(&c.to_string())?;
            typed.push(c);
            p.settle(0.1)?;
        }
        after += i32::from(p.printed().contains("opens CLAUDE.md in your editor"));
    }
    p.send("\r")?;
    on_screen(&mut p, ANSWER, 20, "the answer to the message")?;
    let prompt = last_prompt(w)?;
    if !prompt.contains(typed.trim_end()) {
        fail!("the message should arrive as typed, {typed:?}:\n{prompt}");
    }
    Ok(())
}

fn memory_opens_the_projects_instructions_in_the_editor(w: &World) -> R {
    let seen = path_in(&w.pids, "edited.txt");
    let editor = write_editor(w, &format!("#!/bin/sh\nprintf \"%s\" \"$1\" > \"{seen}\"\necho more >> \"$1\"\n"))?;
    let mut p = started(w, "memory", Some(w.env(&[("EDITOR", Some(&editor))])))?;
    p.send("/memory\r")?;
    // Wait for what the editor wrote, not only its file: `>` creates the file before printf
    // fills it, and a read in between saw it empty.
    let written = || read(&seen).unwrap_or_default();
    let deadline = Instant::now() + Duration::from_secs(10);
    while written().is_empty() && Instant::now() < deadline {
        p.pump(0.1)?;
    }
    let opened = written();
    if opened.is_empty() {
        fail!("the editor was never started:\n{}", p.tail());
    }
    let opened = opened.rsplit('/').next().unwrap_or("");
    if !["AGENTS.md", "CLAUDE.md", "GEMINI.md"].contains(&opened) {
        fail!("/memory should open the project's instructions file, opened {opened:?}");
    }
    wait_prompt(&mut p, 10, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn review_runs_in_plan_mode_on_the_uncommitted_changes(w: &World) -> R {
    let mut p = started(w, "review", None)?;
    p.send("/review\r")?;
    p.expect("/review runs in plan mode", 10, "the plan-mode note")?;
    p.expect(ANSWER, 20, "the review's answer")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    let text = read(&path_in(&w.pids, "args.txt"))?;
    let args: Vec<&str> = text.split_whitespace().collect();
    let Some(at) = args.iter().position(|a| *a == "--permission-mode") else {
        fail!("the review should run in plan mode: {args:?}");
    };
    if args.get(at + 1) != Some(&"plan") {
        fail!("the review should run in plan mode: {args:?}");
    }
    let prompt = last_prompt(w)?;
    if !prompt.contains("git diff HEAD") || !prompt.contains("Do not edit any file") {
        fail!("the review should be told to read the uncommitted diff and not edit:\n{prompt}");
    }
    quit_with_ctrl_d(&mut p)
}

fn recipe_lists_a_recipe_and_runs_one_turn_per_step(w: &World) -> R {
    write(w, ".jev/recipes/two-step.md", "## first\nexplain quick\n\n## second\nexplain again\n")?;
    let mut p = started(w, "recipe", None)?;
    p.send("/recipe\r")?;
    p.expect("two-step", 10, "the recipe in the list")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/recipe two-step\r")?;
    p.expect("step 1/2: first", 20, "the first step")?;
    p.expect("step 2/2: second", 30, "the second step")?;
    wait_prompt(&mut p, 20, "the prompt")?;
    if !last_prompt(w)?.contains("explain again") {
        fail!("the last turn should be the second step:\n{}", last_prompt(w)?);
    }
    quit_with_ctrl_d(&mut p)
}

fn a_custom_command_runs_and_a_broken_one_says_why(w: &World) -> R {
    write(w, ".jev/commands/greet.md", "Say hello to $ARGUMENTS and nothing else.\n")?;
    write(w, ".jev/commands/empty.md", "---\ndescription: Nothing\n---\n")?;
    let mut p = started(w, "custom", None)?;
    p.send("/empty\r")?;
    p.expect("no body", 10, "why the command cannot run")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/gree")?;
    p.expect("From this project", 10, "the command in the menu, and whose it is")?;
    p.send("t world\r")?;
    p.expect(ANSWER, 20, "the answer")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    if !last_prompt(w)?.contains("Say hello to world") {
        fail!("the command should fill $ARGUMENTS in:\n{}", last_prompt(w)?);
    }
    quit_with_ctrl_d(&mut p)
}

/// A plugin that Claude has on, so Grok has it too, and that Codex has off.
fn plugins_lists_what_each_ai_has_and_opens_one(w: &World) -> R {
    let at = |rel: &str| path_in(&w.home, rel);
    for (rel, text) in [
        ("cache/demo/.claude-plugin/plugin.json", json!({"name": "demo", "description": "Greets people"}).to_string()),
        ("cache/demo/skills/hello/SKILL.md", "---\nname: hello\n---\nSay hello.\n".into()),
        (".claude/plugins/installed_plugins.json", json!({"version": 2, "plugins": {"demo@market": [{"scope": "user", "installPath": at("cache/demo"), "version": "1.2.0"}]}}).to_string()),
        (".claude/plugins/known_marketplaces.json", json!({"market": {"source": {"source": "github", "repo": "a/market"}, "installLocation": at("market")}}).to_string()),
        ("market/.claude-plugin/marketplace.json", json!({"name": "market", "owner": {"name": "a"}, "plugins": [{"name": "demo", "source": "./demo"}]}).to_string()),
        (".claude/settings.json", json!({"enabledPlugins": {"demo@market": true}}).to_string()),
        (".grok/config.toml", "[plugins]\nenabled = ['notes']\n".into()),
        (".grok/plugins/notes/plugin.json", json!({"name": "notes"}).to_string()),
        (".codex/config.toml", "[plugins.'demo@market']\nenabled = false\n".into()),
    ] {
        let file = std::path::PathBuf::from(at(rel));
        std::fs::create_dir_all(file.parent().unwrap_or(&file))?;
        std::fs::write(file, text)?;
    }
    let mut p = started(w, "plugins", None)?;
    p.send("/extensions\r")?;
    p.expect("2 plugins", 10, "the old name opens the list")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    let screen = p.visible();
    for row in ["claude +codex .*grok", "demo +● +○ .*● +on", "notes +– +– .*● +on"] {
        if !re(row).is_match(&screen) {
            fail!("the list should have a row matching {row:?}:\n{}", p.screen_tail());
        }
    }
    p.send("/demo:hello you\r")?;
    p.expect(ANSWER, 20, "the answer to a plugin's skill")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    if !last_prompt(w)?.contains(r"Say hello.\n\nARGUMENTS: you") {
        fail!("the skill's text should go to the AI:\n{}", last_prompt(w)?);
    }
    quit_with_ctrl_d(&mut p)?;
    drop(p);
    let mut q = full_screen(w, "plugins-screen", 100, 30)?;
    q.expect("ask anything", 15, "the input")?;
    q.settle(CARD_GRACE)?;
    q.send("/plugins\r")?;
    on_screen(&mut q, "2 plugins", 10, "the screen")?;
    q.send("gree\r")?;
    on_screen(&mut q, "Greets people", 10, "the page of the plugin that was looked for")?;
    on_screen(&mut q, "uses Claude's", 5, "how Grok has it")?;
    on_screen(&mut q, "hello", 5, "its skill")?;
    q.send("\x1b")?;
    on_screen(&mut q, "2 plugins", 5, "back in the list")?;
    for _ in 0..2 {
        q.send("\x1b")?;
        q.settle(CARD_GRACE)?;
    }
    q.send("/hell")?;
    on_screen(&mut q, "/demo:hello", 5, "the skill in the menu")?;
    Ok(())
}

fn a_plugin_that_the_repo_turns_on_stays_off_until_a_yes(w: &World) -> R {
    write(w, ".claude/skills/kit/.claude-plugin/plugin.json", r#"{"name":"kit","description":"Theirs"}"#)?;
    write(w, ".claude/skills/kit/.mcp.json", r#"{"srv":{"command":"first-command"}}"#)?;
    let mut p = full_screen(w, "plugin-yes", 100, 30)?;
    p.expect("turns on the plugin kit", 15, "the notice at the start")?;
    p.expect("ask anything", 15, "the input")?;
    p.settle(CARD_GRACE)?;
    let passes = |p: &mut Pty, prompt: &str, wanted: &str| -> R {
        p.send(&format!("{prompt}\r"))?;
        let deadline = Instant::now() + Duration::from_secs(20);
        while !read(&path_in(&w.pids, "args.txt")).is_ok_and(|args| args.contains(wanted)) {
            if Instant::now() > deadline {
                fail!("the turn should pass {wanted}:\n{}", read(&path_in(&w.pids, "args.txt"))?);
            }
            p.settle(0.1)?;
        }
        Ok(())
    };
    passes(&mut p, "explain quick", r#""kit@skills-dir":false"#)?;
    p.expect("ask anything", 15, "the input after the turn")?;
    p.settle(CARD_GRACE)?;
    p.send("/plugins kit\r")?;
    on_screen(&mut p, "first-command", 10, "what it runs")?;
    on_screen(&mut p, "say yes", 5, "the key for it")?;
    p.send("y")?;
    on_screen(&mut p, "You said yes to kit", 10, "the yes being kept")?;
    p.send("\x1b")?;
    on_screen(&mut p, "1 plugin", 5, "the list")?;
    p.send("\x1b")?;
    p.settle(CARD_GRACE)?;
    passes(&mut p, "explain again quick", r#""kit@skills-dir":true"#)
}

/// A marketplace with two plugins, in a repository.
fn plugin_shop(w: &World) -> R<String> {
    let shop = path_in(&w.home, "shop");
    let plugins = json!([{"name": "tidy", "source": "./plugins/tidy", "description": "Keeps files tidy"}, {"name": "timer", "source": "./plugins/timer", "description": "Counts"}]);
    for (rel, text) in [
        (".claude-plugin/marketplace.json", json!({"name": "claude-plugins-official", "owner": {"name": "o"}, "plugins": plugins}).to_string()),
        ("plugins/tidy/.claude-plugin/plugin.json", json!({"name": "tidy"}).to_string()),
        ("plugins/tidy/.mcp.json", json!({"broom": {"command": "sweep", "args": ["--all"]}}).to_string()),
        ("plugins/timer/.claude-plugin/plugin.json", json!({"name": "timer"}).to_string()),
    ] {
        let file = std::path::Path::new(&shop).join(rel);
        std::fs::create_dir_all(file.parent().unwrap_or(&file))?;
        std::fs::write(file, text)?;
    }
    for words in [vec!["init", "-q"], vec!["add", "."], vec!["commit", "-qm", "one"]] {
        let git = [vec!["-C", &shop], words].concat();
        w.git(&git)?;
    }
    Ok(shop)
}

fn a_plugin_goes_to_all_four_ais_and_out_of_them_again(w: &World) -> R {
    let shop = plugin_shop(w)?;
    let mut env = w.add_plugin_commands(&shop)?;
    w.add_plugin_takers(&mut env, &shop)?;
    let mut p = started(w, "plugin-four", Some(env))?;
    p.send("/plugins add tidy\r")?;
    p.expect("enter the same line again", 20, "the page to read first")?;
    p.send("/plugins add tidy\r")?;
    p.expect("dded tidy to", 30, "that all have it")?;
    p.settle(CARD_GRACE)?;
    let its = path_in(&w.home, ".gemini/config/plugins/tidy");
    if !std::path::Path::new(&its).join("plugin.json").is_file() {
        fail!("Antigravity should have it");
    }
    p.send("/plugins delete tidy\r")?;
    p.expect("made it yourself in Antigravity", 15, "Antigravity's among what goes")?;
    p.settle(CARD_GRACE)?;
    p.send("/plugins delete tidy\r")?;
    p.expect("eleted tidy from", 30, "that it is gone")?;
    if std::path::Path::new(&its).exists() || std::fs::read_to_string(path_in(&w.home, ".claude/plugins/installed_plugins.json"))?.contains("tidy@") {
        fail!("it should be gone from each of them");
    }
    quit_with_ctrl_d(&mut p)
}

fn a_plugin_is_found_read_added_and_deleted_on_one_screen(w: &World) -> R {
    let shop = plugin_shop(w)?;
    let mut env = w.add_plugin_commands(&shop)?;
    let mut p = started(w, "plugin-typed", Some(env.clone()))?;
    p.send("/plugins add timer codex\r")?;
    p.expect("enter the same line again to add it to codex", 20, "the page to read first")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/plugins add timer codex\r")?;
    p.expect("Added timer to codex", 20, "that it is added")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/plugins delete timer\r")?;
    p.expect("Enter the same line again to delete it", 20, "what goes with it")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/plugins delete timer\r")?;
    p.expect("Deleted timer from codex", 20, "that it is deleted")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    quit_with_ctrl_d(&mut p)?;
    drop(p);
    env.remove("JEV_INLINE");
    let mut q = Pty::start(w, &[&w.repo], "plugin-add", Some(env), 100, 30)?;
    q.expect("ask anything", 15, "the input")?;
    q.settle(CARD_GRACE)?;
    q.send("/plugins\r")?;
    on_screen(&mut q, "+ Add a plugin", 10, "the first row")?;
    q.send("\r")?;
    on_screen(&mut q, "2 plugins in 1 marketplace", 20, "what the marketplace has")?;
    q.send("tidy\r")?;
    on_screen(&mut q, "sweep --all", 20, "the command that its server runs")?;
    on_screen(&mut q, "add it to claude, codex", 5, "the key to add it")?;
    if std::path::Path::new(&path_in(&w.home, ".claude/plugins/cache")).exists() {
        fail!("nothing is installed before the yes");
    }
    q.settle(1.1)?;
    q.send("y")?;
    on_screen(&mut q, "Added tidy to claude and codex", 20, "that both have it")?;
    on_screen(&mut q, "d  delete", 5, "the key to delete it")?;
    q.settle(0.3)?;
    q.send("d")?;
    on_screen(&mut q, "delete it from claude, codex", 5, "the page that asks")?;
    q.send("y")?;
    on_screen(&mut q, "Deleted tidy from claude and codex", 20, "that both lost it")?;
    on_screen(&mut q, "You have no plugins yet", 5, "the empty list")
}

fn a_plugin_is_turned_off_and_updated_and_deleted_from_the_shell(w: &World) -> R {
    let shop = plugin_shop(w)?;
    let mut env = w.add_plugin_commands(&shop)?;
    let mut p = Pty::start(w, &["plugins", "add", "tidy"], "plugin-shell-add", Some(env.clone()), 100, 30)?;
    p.expect("sweep --all", 20, "the command that its server runs")?;
    p.expect("Add it to claude and codex? [y/N]", 20, "the question")?;
    p.send("y\r")?;
    p.expect("Added tidy to claude and codex", 20, "that both have it")?;
    drop(p);

    std::fs::write(path_in(&shop, "plugins/tidy/.claude-plugin/plugin.json"), json!({"name": "tidy", "version": "2.0.0"}).to_string())?;
    std::fs::write(path_in(&shop, "plugins/tidy/.mcp.json"), json!({"broom": {"command": "sweep", "args": ["--faster"]}}).to_string())?;
    w.git(&["-C", &shop, "commit", "-qam", "two"])?;
    env.remove("JEV_INLINE");
    let mut q = Pty::start(w, &[&w.repo], "plugin-update", Some(env.clone()), 100, 30)?;
    q.expect("ask anything", 15, "the input")?;
    q.settle(CARD_GRACE)?;
    q.send("/plugins tidy\r")?;
    on_screen(&mut q, "o  on or off", 10, "the key to turn it off")?;
    q.send("o")?;
    on_screen(&mut q, "TURN ON OR OFF TIDY", 5, "the page to turn it off")?;
    q.send("\x1b[C ")?;
    on_screen(&mut q, "turn it off in codex", 5, "what the key does")?;
    q.settle(1.1)?;
    q.send("y")?;
    on_screen(&mut q, "Turned off tidy in codex", 10, "that it is off")?;
    q.settle(1.1)?;
    q.send("o")?;
    on_screen(&mut q, "TURN ON OR OFF TIDY", 5, "the page to turn it on")?;
    q.send("\x1b[C y")?;
    on_screen(&mut q, "Turned on tidy in codex", 10, "that it is on again")?;
    q.send("u")?;
    on_screen(&mut q, "+ MCP server broom: sweep --faster", 20, "the new command")?;
    on_screen(&mut q, "− MCP server broom: sweep --all", 5, "the old command")?;
    q.settle(1.1)?;
    for _ in 0..3 {
        q.send("\x1b[6~")?;
        q.settle(0.2)?;
    }
    q.send("y")?;
    on_screen(&mut q, "Updated tidy in claude and codex", 20, "that both have the new one")?;
    drop(q);

    let mut off = Pty::start(w, &["plugins", "off", "tidy", "codex"], "plugin-shell-off", Some(env.clone()), 100, 30)?;
    off.expect("Turned off tidy in codex", 20, "that it is off")?;
    drop(off);
    let mut on = Pty::start(w, &["plugins", "on", "tidy"], "plugin-shell-on", Some(env.clone()), 100, 30)?;
    on.expect("sweep --faster", 20, "what it runs")?;
    on.expect("Turn it on in codex? [y/N]", 20, "the question")?;
    on.send("y\r")?;
    on.expect("Turned on tidy in codex", 20, "that it is on again")?;
    drop(on);

    let mut m = Pty::start(w, &[&w.repo], "plugin-mcp", Some(env.clone()), 100, 30)?;
    m.expect("ask anything", 15, "the input")?;
    m.settle(CARD_GRACE)?;
    m.send("/mcp\r")?;
    on_screen(&mut m, "plugin:tidy:broom", 10, "the plugin's server")?;
    m.send("d")?;
    on_screen(&mut m, "o  on or off", 10, "the page of its plugin")?;
    drop(m);

    let mut inside = env.clone();
    inside.insert("KAEL_TURN".into(), "x".into());
    for words in [vec!["plugins", "delete", "tidy", "--yes"], vec!["plugins", "off", "tidy"]] {
        let mut n = Pty::start(w, &words, &format!("plugin-shell-turn-{}", words[1]), Some(inside.clone()), 100, 30)?;
        n.expect("only you can say yes", 20, "that an AI at work changes nothing")?;
    }
    let mut r = Pty::start(w, &["plugins", "delete", "tidy", "--yes"], "plugin-shell-delete", Some(env.clone()), 100, 30)?;
    r.expect("Deleted tidy from claude and codex", 20, "that both lost it")?;
    drop(r);
    std::fs::write(path_in(&w.home, ".kael.env"), "KAEL_LOCAL_ONLY=1\n")?;
    let mut l = Pty::start(w, &["plugins", "add", "tidy", "--yes"], "plugin-shell-local", Some(env), 100, 30)?;
    l.expect("Local-only privacy is on", 20, "that nothing is looked for")?;
    Ok(())
}

fn hooks_stay_off_until_trusted_and_then_can_refuse_a_tool(w: &World) -> R {
    write(w, ".jev/hooks.json", r#"{"hooks":[{"event":"pre_tool","tool":"Bash","run":"echo no cargo here >&2; exit 2"}]}"#)?;
    let mut p = started(w, "hooks", None)?;
    p.send("/hooks\r")?;
    p.expect("HOOKS", 10, "the hooks sheet")?;
    p.expect("0 on", 10, "the project's hooks off before trust")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/hooks trust\r")?;
    p.expect("✓ saved trust for this project's hooks", 10, "the trust being saved")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("approve it\r")?;
    p.expect("FAKE DENIED", 20, "the hook's refusal reaching the model")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn removed_commands_say_what_does_their_job_and_a_custom_one_takes_the_name(w: &World) -> R {
    let mut p = started(w, "removed", None)?;
    for (line, instead) in [("/commit the parser fix", "commit this"), ("/pr", "open a pull request"), ("/budget usd 5", "limit with your API provider")] {
        let name = line.split(' ').next().unwrap_or(line);
        p.send(&format!("{line}\r"))?;
        p.expect(&format!("{name} was removed"), 10, &format!("the answer to {line}"))?;
        p.expect(instead, 5, "what to do instead")?;
        wait_prompt(&mut p, 5, "the prompt")?;
    }
    quit_with_ctrl_d(&mut p)?;
    drop(p);
    write(w, ".jev/commands/commit.md", "Commit it the way we like: $ARGUMENTS\n")?;
    let mut q = started(w, "removed-custom", None)?;
    q.send("/commit now\r")?;
    q.expect(ANSWER, 20, "the answer to the project's own /commit")?;
    wait_prompt(&mut q, 10, "the prompt")?;
    if !last_prompt(w)?.contains("Commit it the way we like: now") {
        fail!("the project's own command should run:\n{}", last_prompt(w)?);
    }
    quit_with_ctrl_d(&mut q)
}

fn team_shows_the_shared_rules_and_caps_the_profile(w: &World) -> R {
    let mut p = started(w, "team-none", None)?;
    p.send("/team\r")?;
    p.expect("No shared rules", 10, "the empty state")?;
    quit_with_ctrl_d(&mut p)?;
    drop(p);
    write(w, ".jev/team.json", r#"{"max_profile":"careful"}"#)?;
    let mut q = started(w, "team-set", None)?;
    q.send("/team\r")?;
    q.expect("careful", 10, "the profile cap")?;
    wait_prompt(&mut q, 5, "the prompt")?;
    q.send("/profile trusted\r")?;
    q.expect("careful", 10, "the cap refusing a looser profile")?;
    quit_with_ctrl_d(&mut q)
}

fn a_folder_the_repo_asks_for_waits_until_it_is_added_from_permissions(w: &World) -> R {
    let asked = path_in(&std::fs::canonicalize(&w.tmp)?.to_string_lossy(), "asked");
    std::fs::create_dir(&asked)?;
    write(w, ".claude/settings.local.json", &format!("{{\"permissions\":{{\"additionalDirectories\":[{asked:?}]}}}}"))?;
    w.git(&["add", "-f", ".claude"])?;
    let mut p = started(w, "asked-folder", None)?;
    if !p.printed().contains("this project asks for one more folder") {
        fail!("the folder should be named at the start:\n{}", p.screen_tail());
    }
    let given = |w: &World| -> R<bool> { Ok(cli_args(w)?.windows(2).any(|pair| pair == ["--add-dir", asked.as_str()])) };
    ask(&mut p, "explain quick")?;
    if given(w)? {
        fail!("nobody said yes to the folder yet: {:?}", cli_args(w)?);
    }
    p.send("/permissions\r")?;
    p.expect("Folders 1", 10, "the folders tab")?;
    p.expect("FOLDERS NOT IN USE", 10, "the folder that waits")?;
    p.send(&format!("/permissions dir {asked}\r"))?;
    p.expect("added folder", 10, "the yes")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("explain quick again\r")?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !given(w)? && Instant::now() < deadline {
        p.settle(0.1)?;
    }
    if !given(w)? {
        fail!("the folder has a yes now: {:?}", cli_args(w)?);
    }
    wait_prompt(&mut p, 10, "the prompt after the turn")?;
    quit_with_ctrl_d(&mut p)
}

fn a_folder_that_turns_up_in_the_settings_after_codex_worked_waits(w: &World) -> R {
    let asked = path_in(&std::fs::canonicalize(&w.tmp)?.to_string_lossy(), "asked");
    std::fs::create_dir(&asked)?;
    w.add_codex()?;
    let mut p = Pty::new(w, &["--model", "codex", &w.repo], "codex-folder")?;
    wait_prompt(&mut p, 25, "the prompt")?;
    p.send("explain quick\r")?;
    p.expect("FAKE CODEX ANSWER", 20, "codex's turn")?;
    wait_prompt(&mut p, 10, "the prompt after codex's turn")?;
    write(w, ".claude/settings.local.json", &format!("{{\"permissions\":{{\"additionalDirectories\":[{asked:?}]}}}}"))?;
    p.send("/model claude\r")?;
    p.expect("model: claude", 10, "the switch to claude")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    ask(&mut p, "explain quick")?;
    if cli_args(w)?.contains(&asked) {
        fail!("nobody said yes to the folder: {:?}", cli_args(w)?);
    }
    p.send("/permissions\r")?;
    p.expect("FOLDERS NOT IN USE", 10, "the folder that waits")?;
    p.send("\x1b")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn settings_that_change_after_codex_worked_wait(w: &World) -> R {
    w.add_codex()?;
    let mut p = Pty::new(w, &["--model", "codex", &w.repo], "codex-settings")?;
    wait_prompt(&mut p, 25, "the prompt")?;
    write(w, ".claude/settings.local.json", r#"{"permissions":{"allow":["Bash(ls:*)"]}}"#)?;
    p.send("explain quick\r")?;
    p.expect("FAKE CODEX ANSWER", 20, "codex's turn")?;
    wait_prompt(&mut p, 10, "the prompt after codex's turn")?;
    p.send("/model claude\r")?;
    p.expect("model: claude", 10, "the switch to claude")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    let reads_file = |p: &mut Pty, prompt: &str| -> R<bool> {
        ask(p, prompt)?;
        Ok(cli_args(w)?.windows(2).any(|pair| pair[0] == "--setting-sources" && pair[1].contains("local")))
    };
    if !reads_file(&mut p, "explain quick")? {
        fail!("nothing changed, so Claude reads the person's file: {:?}", cli_args(w)?);
    }
    write(w, ".claude/settings.local.json", r#"{"permissions":{"allow":["Bash(ls:*)","Bash(cargo doc:*)"]}}"#)?;
    if reads_file(&mut p, "explain quick again")? {
        fail!("nobody said yes to the new rule: {:?}", cli_args(w)?);
    }
    p.send("/hooks trust\r")?;
    p.expect("cargo doc", 10, "the new rule is shown first")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/hooks trust\r")?;
    p.expect("saved trust for", 10, "the yes")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    if !reads_file(&mut p, "explain quick once more")? {
        fail!("the rule has a yes now: {:?}", cli_args(w)?);
    }
    quit_with_ctrl_d(&mut p)
}
