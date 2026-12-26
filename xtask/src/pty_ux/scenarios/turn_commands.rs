//! Scenarios: slash commands typed while a turn or workers run.

use super::prelude::*;
use crate::pty_ux::Fail;

pub(super) const SCENARIOS: &[Scenario] = &[
    scenario!(another_model_takes_the_running_answer_over_at_once),
    scenario!(plan_mode_reaches_the_running_answer_and_auto_answers_its_questions),
    scenario!(a_stopped_turn_takes_its_command_with_it),
    scenario!(plan_mode_refuses_a_change_without_asking),
    scenario!(the_diff_shows_what_the_running_turn_changed_so_far),
    scenario!(a_new_conversation_stops_the_turn_and_starts_at_once),
    scenario!(a_new_conversation_drops_the_message_a_compaction_ran_before),
    scenario!(a_new_conversation_ends_a_check_that_would_be_fixed),
    scenario!(a_mode_set_while_kael_compacts_reaches_the_message_after_it),
    scenario!(a_command_typed_during_a_turn_runs_at_once_and_only_messages_wait),
    scenario!(undo_stops_the_turn_and_takes_back_what_it_changed),
    scenario!(a_saved_session_picked_during_a_turn_stops_it_and_opens),
    scenario!(commands_run_at_once_while_workers_run_and_a_moved_planner_knows_them),
    scenario!(a_check_runs_beside_the_turn_and_ctrl_c_stops_it),
    scenario!(a_question_behind_an_open_picker_says_so_and_waits),
    scenario!(auto_mode_typed_over_a_question_answers_it_without_a_rule),
    scenario!(a_command_typed_over_a_question_keeps_the_draft_and_saves_no_rule),
    scenario!(a_check_ends_with_its_conversation),
    scenario!(a_new_conversation_asked_for_while_the_turn_stops_opens),
    scenario!(an_undo_asked_for_while_the_turn_stops_takes_it_back),
    scenario!(a_name_given_while_kael_names_the_session_is_kept),
    scenario!(rename_alone_during_a_turn_names_the_session_before_the_turn_ends),
    scenario!(a_name_given_after_rename_alone_is_kept),
    scenario!(a_name_that_comes_while_the_chat_is_compacted_is_saved),
    scenario!(rename_alone_typed_after_new_is_for_the_next_chat),
    scenario!(quitting_before_an_asked_name_came_says_that_the_name_stays),
    scenario!(the_first_answer_can_be_undone_while_kael_names_the_session),
    scenario!(plan_mode_reaches_every_step_of_a_recipe_with_a_mode_of_its_own),
    scenario!(a_setting_changed_back_during_a_turn_stays_changed_back),
    scenario!(a_model_picked_during_the_collecting_turn_collects),
    scenario!(plan_mode_holds_the_merge_and_leaving_it_goes_on),
    scenario!(passing_plan_mode_on_the_way_does_not_leave_the_merge),
    scenario!(a_conversation_left_while_kael_merges_goes_on_when_it_is_open_again),
];

/// Wait until the turn works.
fn working(p: &mut Pty) -> R {
    p.expect("a.txt", 15, "the turn at work")?;
    Ok(())
}

fn another_model_takes_the_running_answer_over_at_once(w: &World) -> R {
    w.add_codex()?;
    let mut p = Pty::new(w, &["--model", "claude", &w.repo], "model-during")?;
    prompt_ready(&mut p, 15)?;
    p.send("lingering work please\r")?;
    working(&mut p)?;
    p.settle(0.5)?;
    p.send("/model codex\r")?;
    p.expect("model: codex", 5, "the setting set at once")?;
    p.expect("→ moved to codex", 5, "the running answer moved over")?;
    p.expect("FAKE CODEX ANSWER", 15, "its answer")?;
    p.expect("✓ codex", 10, "one turn, ended by codex")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    let sent = std::fs::read_to_string(path_in(&w.pids, "codex-prompt.txt"))?;
    if !sent.contains("[continue]") || !sent.trim_end().contains("lingering work please") {
        fail!("codex should be told to go on with the request:\n{sent}");
    }
    p.send("/effort high\r")?;
    p.expect("high", 5, "the setting, between turns")?;
    quit_with_ctrl_d(&mut p)
}

fn plan_mode_reaches_the_running_answer_and_auto_answers_its_questions(w: &World) -> R {
    let mut p = Pty::new(w, &["--model", "claude", &w.repo], "mode-during")?;
    prompt_ready(&mut p, 15)?;
    p.send("lingering work please\r")?;
    working(&mut p)?;
    p.settle(0.5)?;
    p.send("/mode auto\r")?;
    p.expect("mode: auto", 5, "the setting set at once")?;
    p.settle(1.0)?;
    if p.printed().contains("goes on from the work so far") {
        fail!("auto needs no other attempt:\n{}", p.screen_tail());
    }
    p.send("/mode plan\r")?;
    p.expect("mode: plan", 5, "the setting set at once")?;
    p.expect("goes on from the work so far, now in plan mode", 5, "the running answer goes on read-only")?;
    p.expect("✓ claude", 20, "the end of the turn")?;
    let args = std::fs::read_to_string(path_in(&w.pids, "args.txt"))?;
    if !args.contains("--permission-mode\nplan") {
        fail!("claude should have been started in plan mode:\n{args}");
    }
    wait_prompt(&mut p, 10, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn a_stopped_turn_takes_its_command_with_it(w: &World) -> R {
    let mut p = Pty::new(w, &["--model", "claude", "--mode", "auto", &w.repo], "stop-command")?;
    prompt_ready(&mut p, 15)?;
    p.send("owncommand please\r")?;
    p.expect("late.txt", 15, "the command at work")?;
    p.settle(0.5)?;
    p.send("\x1b")?;
    p.expect("Stopped after", 10, "the end of the turn")?;
    p.settle(2.5)?;
    if std::path::Path::new(&path_in(&w.repo, "late.txt")).exists() {
        fail!("the command went on after the turn was stopped:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn plan_mode_refuses_a_change_without_asking(w: &World) -> R {
    let mut p = Pty::new(w, &["--model", "claude", "--mode", "plan", &w.repo], "plan-refuses")?;
    prompt_ready(&mut p, 15)?;
    p.send("approve this please\r")?;
    p.expect("not run: plan mode changes nothing", 15, "what became of the call")?;
    p.expect("FAKE DENIED", 10, "the answer")?;
    if p.printed().contains("ALLOW THIS COMMAND") {
        fail!("plan mode should not ask:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn the_diff_shows_what_the_running_turn_changed_so_far(w: &World) -> R {
    let mut p = Pty::new(w, &["--model", "claude", &w.repo], "diff-during")?;
    prompt_ready(&mut p, 15)?;
    p.send("leave it halfway please\r")?;
    working(&mut p)?;
    p.settle(1.0)?;
    p.send("/diff\r")?;
    p.expect("this turn so far", 10, "the changes of the running turn")?;
    p.expect("half of it", 5, "the line it added")?;
    p.expect("✓ claude", 20, "the end of the turn")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn a_new_conversation_stops_the_turn_and_starts_at_once(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "new-during")?;
    prompt_ready(&mut p, 15)?;
    p.send("lingering work please\r")?;
    working(&mut p)?;
    p.settle(0.3)?;
    p.send("for the old one\r")?;
    p.expect("#1 for the old one", 5, "a waiting message")?;
    p.send("/new\r")?;
    p.expect("dropped 1 queued message", 5, "what happened to it")?;
    p.expect("Stopped after", 10, "the stopped turn")?;
    p.expect("new session", 10, "the new conversation")?;
    p.settle(0.5)?;
    if p.printed().contains("you    for the old one") {
        fail!("the old message must not run in the new conversation:\n{}", p.screen_tail());
    }
    p.send("hello\r")?;
    p.expect(ANSWER, 20, "an answer in it")?;
    quit_with_ctrl_d(&mut p)
}

/// A session whose window is nearly full, with `edit it halfway` sent and its compaction running.
fn compacting(w: &World, name: &str) -> Result<Pty, Fail> {
    let mut p = Pty::new(w, &["--model", "claude", "--mode", "edit", &w.repo], name)?;
    prompt_ready(&mut p, 15)?;
    for message in ["hello", "hello fullcontext"] {
        p.send(&format!("{message}\r"))?;
        p.expect("✓ claude", 20, "an answer")?;
        wait_prompt(&mut p, 10, "the prompt")?;
    }
    p.send("leave it halfway please\r")?;
    p.expect("compacting before this message", 10, "the compaction")?;
    p.settle(1.0)?;
    Ok(p)
}

fn a_new_conversation_drops_the_message_a_compaction_ran_before(w: &World) -> R {
    let mut p = compacting(w, "new-compacting")?;
    p.send("/new\r")?;
    p.expect("your message was not sent", 5, "what happened to it")?;
    p.expect("new session", 5, "the new conversation, at once")?;
    p.settle(1.0)?;
    if read(&path_in(&w.repo, "a.txt"))?.contains("half of it") {
        fail!("the message must not run after /new:\n{}", p.screen_tail());
    }
    p.send("hello\r")?;
    p.expect(ANSWER, 20, "an answer in it")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn a_mode_set_while_kael_compacts_reaches_the_message_after_it(w: &World) -> R {
    let mut p = compacting(w, "mode-compacting")?;
    p.send("/mode plan\r")?;
    p.expect("mode: plan", 5, "the setting set at once")?;
    p.expect("compacted 2 turns", 15, "the summary")?;
    p.expect("→ create a.txt", 20, "the change of the message")?;
    let args = read(&path_in(&w.pids, "args.txt"))?;
    if !read(&path_in(&w.pids, "prompt.txt"))?.contains("leave it halfway") || !args.contains("--permission-mode\nplan") {
        fail!("the message should run in plan mode:\n{args}");
    }
    wait_prompt(&mut p, 10, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn a_new_conversation_ends_a_check_that_would_be_fixed(w: &World) -> R {
    w.add_planner()?;
    std::fs::write(path_in(&w.bin, "npm"), "#!/bin/sh\nsleep 6\nexit 1\n")?;
    let mut p = Pty::new(w, &[&w.repo], "new-check-fix")?;
    prompt_ready(&mut p, 15)?;
    p.send("/project check test fix\r")?;
    p.expect("running npm test", 10, "the check")?;
    p.send("/new\r")?;
    p.expect("test stopped", 5, "the stopped check")?;
    p.expect("new session", 5, "the new conversation, at once")?;
    p.settle(1.0)?;
    if p.printed().contains("attempt 2") || std::path::Path::new(&path_in(&w.pids, "prompt.txt")).exists() {
        fail!("a stopped check must not go to the model:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn a_command_typed_during_a_turn_runs_at_once_and_only_messages_wait(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "commands-during")?;
    prompt_ready(&mut p, 15)?;
    p.send("lingering work please\r")?;
    working(&mut p)?;
    p.settle(0.3)?;
    p.send("/cost\r")?;
    p.expect("COST THIS SESSION", 5, "/cost shown at once, while the turn works")?;
    p.send("/thinking on\r")?;
    p.expect("thinking: on", 5, "the setting set at once")?;
    p.send("/doctor\r")?;
    p.expect("checking the setup", 5, "a check that takes a while, at once too")?;
    p.expect("DOCTOR", 20, "what it found, while the turn works")?;
    p.send("/sessions\r")?;
    p.expect("No chat of this folder matches", 5, "the saved sessions, none yet")?;
    p.send("and then hello\r")?;
    p.expect("#1 and then hello", 5, "the message waiting above the box")?;
    if p.printed().contains("#1 /") || p.printed().contains("#2 /") {
        fail!("no command should wait in the queue:\n{}", p.screen_tail());
    }
    p.expect("✓ claude", 20, "the end of the long turn")?;
    p.expect("you    and then hello", 10, "the waiting message run next")?;
    wait_prompt(&mut p, 20, "the next prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn undo_stops_the_turn_and_takes_back_what_it_changed(w: &World) -> R {
    let mut p = Pty::new(w, &["--model", "claude", &w.repo], "undo-during")?;
    prompt_ready(&mut p, 15)?;
    p.send("leave it halfway please\r")?;
    working(&mut p)?;
    p.settle(1.0)?;
    p.send("/undo\r")?;
    p.expect("Stopped after", 10, "the stopped turn")?;
    p.expect("Revert 1 file?", 10, "the question before it")?;
    p.settle(CARD_GRACE)?;
    p.send("y")?;
    let file = path_in(&w.repo, "a.txt");
    if !wait_until(&mut p, |_| read(&file).is_ok_and(|t| t == "one\n"), 10)? {
        fail!("/undo should take back the line of the stopped turn:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn a_saved_session_picked_during_a_turn_stops_it_and_opens(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "resume-during")?;
    prompt_ready(&mut p, 15)?;
    p.send("the first conversation\r")?;
    p.expect(ANSWER, 20, "its answer")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    p.send("/new\r")?;
    p.expect("new session", 10, "another conversation")?;
    p.send("lingering work please\r")?;
    working(&mut p)?;
    p.settle(0.5)?;
    p.send("/resume no such words\r")?;
    p.expect("No chat of this folder matches", 5, "a search that finds nothing")?;
    if p.printed().contains("Stopped after") {
        fail!("nothing was found, so the turn goes on:\n{}", p.screen_tail());
    }
    p.send("/resume fake session\r")?;
    p.expect("Stopped after", 10, "the stopped turn")?;
    p.expect("you    /resume ", 10, "the command, without the file it found")?;
    p.expect("resumed", 10, "the saved conversation, open")?;
    quit_with_ctrl_d(&mut p)
}

fn commands_run_at_once_while_workers_run_and_a_moved_planner_knows_them(w: &World) -> R {
    w.add_planner()?;
    w.add_codex()?;
    let mut p = Pty::new(w, &["--model", "claude", &w.repo], "workers-commands")?;
    prompt_ready(&mut p, 15)?;
    p.send("swarm splitwork and lingeron please\r")?;
    if !wait_until(&mut p, |_| exists(&path_in(&w.pids, "worker-one.pid")) || exists(&path_in(&w.pids, "worker-two.pid")), 30)? {
        fail!("a worker should run:\n{}", p.screen_tail());
    }
    p.settle(1.0)?;
    p.send("/cost\r")?;
    p.expect("COST THIS SESSION", 5, "/cost while the planner and its workers work")?;
    p.send("/model codex\r")?;
    p.expect("→ moved to codex", 5, "the planner's turn moved over")?;
    p.expect("FAKE CODEX ANSWER", 20, "its answer")?;
    let sent = read(&path_in(&w.pids, "codex-prompt.txt"))?;
    if !sent.contains("Workers already have these pieces") || !sent.contains("(being worked on)") {
        fail!("the new planner should know what is handed out:\n{sent}");
    }
    wait_prompt(&mut p, 10, "the prompt while workers run")?;
    p.send("/effort low\r")?;
    p.expect("effort: low", 5, "a setting while only workers run")?;
    p.send("/diff\r")?;
    p.settle(1.0)?;
    w.let_worker_finish("one")?;
    w.let_worker_finish("two")?;
    p.expect("TEAM DONE", 40, "the workers' pieces, collected after all these commands")?;
    if !exists(&path_in(&w.repo, "one.txt")) || !exists(&path_in(&w.repo, "two.txt")) {
        fail!("both pieces should be merged:\n{}", p.screen_tail());
    }
    wait_prompt(&mut p, 10, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn a_check_runs_beside_the_turn_and_ctrl_c_stops_it(w: &World) -> R {
    w.add_planner()?;
    let pid = path_in(&w.pids, "npm.pid");
    std::fs::write(path_in(&w.bin, "npm"), format!("#!/bin/sh\necho $$ > {pid}\nsleep 60\n"))?;
    let mut p = Pty::new(w, &[&w.repo], "check-during")?;
    prompt_ready(&mut p, 15)?;
    p.send("slow work please\r")?;
    working(&mut p)?;
    p.settle(0.3)?;
    p.send("/project check test\r")?;
    p.expect("it runs beside the answer", 5, "the check, at once")?;
    p.expect("✓ claude", 20, "the end of the turn, which it did not stop")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    let running: u32 = read(&pid)?.trim().parse().map_err(|e| Fail(format!("npm's pid: {e}")))?;
    p.send("\x03")?;
    p.expect("test stopped", 10, "the stopped check")?;
    wait_dead(running, "the check, after ctrl-c", 5.0)?;
    quit_with_ctrl_d(&mut p)
}

fn a_question_behind_an_open_picker_says_so_and_waits(w: &World) -> R {
    let mut p = Pty::start(w, &[&w.repo], "question-behind", Some(w.env(&[("JEV_INLINE", None)])), 120, 40)?;
    p.expect("ask anything", 15, "the input")?;
    p.send("approve asklater please\r")?;
    p.settle(0.8)?;
    p.send("/model\r")?;
    p.expect("type to filter", 5, "the model picker, at once while the turn works")?;
    p.expect("Kael waits for an answer from you", 10, "the note that a question came")?;
    p.settle(1.0)?;
    p.send("\x1b")?;
    p.expect("cargo test --quiet", 5, "the question")?;
    p.settle(1.0)?;
    p.send("y")?;
    p.expect("FAKE ALLOWED", 10, "the answer after it")?;
    p.settle(0.5)?;
    p.send("/quit\r")?;
    let code = p.wait_exit(15)?;
    if code != 0 {
        fail!("/quit should exit with 0, got {code}:\n{}", p.tail());
    }
    Ok(())
}

fn auto_mode_typed_over_a_question_answers_it_without_a_rule(w: &World) -> R {
    let mut p = Pty::new(w, &["--model", "claude", "--mode", "ask", &w.repo], "mode-over-question")?;
    prompt_ready(&mut p, 15)?;
    p.send("approve please\r")?;
    p.expect("cargo test --quiet", 10, "the question")?;
    p.settle(0.5)?;
    p.send("/mode auto")?;
    p.expect("Kael waits for an answer from you", 5, "the box over the question")?;
    p.send("\r")?;
    p.expect("FAKE ALLOWED", 10, "the answer after it")?;
    if exists(&path_in(&w.repo, ".claude/settings.local.json")) {
        fail!("no rule was asked for:\n{}", p.screen_tail());
    }
    wait_prompt(&mut p, 10, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn a_command_typed_over_a_question_keeps_the_draft_and_saves_no_rule(w: &World) -> R {
    let mut p = Pty::new(w, &["--model", "claude", "--mode", "ask", &w.repo], "draft-over-question")?;
    prompt_ready(&mut p, 15)?;
    p.send("approve asklater please\r")?;
    p.settle(1.0)?;
    p.send("then update the changelog")?;
    p.expect("cargo test --quiet", 10, "the question, over the draft")?;
    p.settle(1.0)?;
    p.send("/mode auto\r")?;
    p.expect("FAKE ALLOWED", 10, "the answer after it")?;
    wait_prompt_with(&mut p, "then update the changelog")?;
    if exists(&path_in(&w.repo, ".claude/settings.local.json")) {
        fail!("no rule was asked for:\n{}", p.screen_tail());
    }
    p.send("\x15")?;
    p.settle(0.3)?;
    quit_with_ctrl_d(&mut p)
}

/// Wait until the box holds `draft`.
fn wait_prompt_with(p: &mut Pty, draft: &str) -> R {
    if !wait_until(p, |p| p.screen_tail().contains(&format!("› {draft}")), 10)? {
        fail!("the draft should be back in the box:\n{}", p.screen_tail());
    }
    Ok(())
}

/// A turn that changed a file and was stopped with Esc, in a project whose git is slow: it is
/// still stopping.
fn stopping(w: &World, name: &str) -> Result<Pty, Fail> {
    w.slow_tool("git", 0.25)?;
    let mut p = Pty::new(w, &["--model", "claude", "--mode", "edit", &w.repo], name)?;
    prompt_ready(&mut p, 20)?;
    p.send("leave it halfway please\r")?;
    p.expect("create a.txt", 20, "the change")?;
    p.settle(0.5)?;
    p.send("\x1b")?;
    p.settle(0.3)?;
    Ok(p)
}

fn a_new_conversation_asked_for_while_the_turn_stops_opens(w: &World) -> R {
    let mut p = stopping(w, "new-stopping")?;
    p.send("/new\r")?;
    p.expect("Stopped after", 15, "the stopped turn")?;
    p.expect("new session", 15, "the new conversation")?;
    p.settle(1.0)?;
    wait_prompt(&mut p, 10, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn an_undo_asked_for_while_the_turn_stops_takes_it_back(w: &World) -> R {
    let mut p = stopping(w, "undo-stopping")?;
    p.send("/undo\r")?;
    p.expect("Revert 1 file", 15, "the question, once the turn has stopped")?;
    p.settle(0.5)?;
    if p.printed().contains("Nothing to undo") {
        fail!("the turn did change a file:\n{}", p.screen_tail());
    }
    p.send("y")?;
    let file = path_in(&w.repo, "a.txt");
    if !wait_until(&mut p, |_| read(&file).is_ok_and(|t| t == "one\n"), 15)? {
        fail!("a.txt should be as it was:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn a_check_ends_with_its_conversation(w: &World) -> R {
    let pid = path_in(&w.pids, "npm.pid");
    w.add_planner()?;
    std::fs::write(path_in(&w.bin, "npm"), format!("#!/bin/sh\necho $$ > {pid}\nsleep 60\n"))?;
    let mut p = Pty::new(w, &[&w.repo], "check-new")?;
    prompt_ready(&mut p, 15)?;
    p.send("lingering work please\r")?;
    working(&mut p)?;
    p.send("/project check test\r")?;
    p.expect("it runs beside the answer", 5, "the check")?;
    if !wait_until(&mut p, |_| exists(&pid), 10)? {
        fail!("the check never started:\n{}", p.screen_tail());
    }
    let running: u32 = read(&pid)?.trim().parse().map_err(|e| Fail(format!("npm's pid: {e}")))?;
    p.send("/new\r")?;
    p.expect("new session", 10, "the new conversation")?;
    p.expect("test stopped", 10, "the stopped check")?;
    wait_dead(running, "the check, after /new", 5.0)?;
    p.send("hello\r")?;
    p.expect(ANSWER, 20, "an answer in it")?;
    if read(&path_in(&w.pids, "prompt.txt"))?.contains("npm test") {
        fail!("the old conversation's check is no news here:\n{}", p.screen_tail());
    }
    wait_prompt(&mut p, 10, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn a_name_given_while_kael_names_the_session_is_kept(w: &World) -> R {
    std::fs::write(path_in(&w.pids, "naming-slow"), "")?;
    let mut p = Pty::new(w, &[&w.repo], "rename-during")?;
    prompt_ready(&mut p, 15)?;
    p.send("hello there\r")?;
    p.expect(ANSWER, 20, "the answer")?;
    p.settle(0.5)?;
    p.send("/rename my own name\r")?;
    p.expect("this session is now called", 5, "the name, at once")?;
    p.send("/new\r")?;
    p.expect("new session", 5, "the new conversation, without waiting for the naming")?;
    p.settle(0.3)?;
    p.send("/sessions\r")?;
    p.expect("my own name", 10, "the name in the saved sessions")?;
    quit_with_ctrl_d(&mut p)
}

fn rename_alone_during_a_turn_names_the_session_before_the_turn_ends(w: &World) -> R {
    let mut p = Pty::new(w, &["--model", "claude", &w.repo], "rename-auto-during")?;
    prompt_ready(&mut p, 15)?;
    p.send("hello quick\r")?;
    p.expect(ANSWER, 20, "the first answer")?;
    p.expect("✓ claude", 10, "the end of the first turn")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    p.send("lingering work please\r")?;
    working(&mut p)?;
    p.send("/rename\r")?;
    p.expect("now called \u{201c}Fake title of it all\u{201d}", 5, "the name")?;
    if p.visible().matches("✓ claude").count() > 1 {
        fail!("the name should not wait for the turn:\n{}", p.screen_tail());
    }
    p.expect("✓ claude", 20, "the end of the turn")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    p.send("/sessions\r")?;
    p.expect("Fake title of it all", 10, "the name is saved with the turn")?;
    quit_with_ctrl_d(&mut p)
}

fn a_name_given_after_rename_alone_is_kept(w: &World) -> R {
    let mut p = Pty::new(w, &["--model", "claude", &w.repo], "rename-auto-given")?;
    prompt_ready(&mut p, 15)?;
    p.send("hello quick\r")?;
    p.expect(ANSWER, 20, "the answer")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    std::fs::write(path_in(&w.pids, "renaming-slow"), "")?;
    p.send("/rename\r")?;
    p.expect("naming this session", 5, "word that it is at it")?;
    p.send("/rename my own name\r")?;
    p.expect("now called \u{201c}my own name\u{201d}", 5, "their own name, at once")?;
    p.settle(4.5)?;
    if !p.visible().lines().any(|row| row.starts_with("KAEL") && row.contains("\u{201c}my own name\u{201d}")) || p.printed().contains("Fake title of it all") {
        fail!("the name given meanwhile stays:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn a_name_that_comes_while_the_chat_is_compacted_is_saved(w: &World) -> R {
    let mut p = Pty::new(w, &["--model", "claude", &w.repo], "rename-auto-compact")?;
    prompt_ready(&mut p, 15)?;
    ask(&mut p, "now fullcontext quick")?;
    p.send("/rename my work\r")?;
    p.expect("now called \u{201c}my work\u{201d}", 5, "a name of their own")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/compact\r")?;
    working(&mut p)?;
    p.send("/rename\r")?;
    p.expect("now called \u{201c}Fake title of it all\u{201d} (it was \u{201c}my work\u{201d})", 5, "the name")?;
    p.expect("compacted 1 turn", 15, "the end of the compaction")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/rename\r")?;
    p.expect("nothing is answered since you compacted the chat", 5, "why there is nothing to name it from")?;
    quit_with_ctrl_d(&mut p)?;
    drop(p);
    let mut q = Pty::new(w, &[&w.repo], "rename-auto-compact-2")?;
    prompt_ready(&mut q, 15)?;
    q.send("/sessions\r")?;
    q.expect("Fake title of it all", 10, "the name in the saved sessions")?;
    quit_with_ctrl_d(&mut q)
}

fn rename_alone_typed_after_new_is_for_the_next_chat(w: &World) -> R {
    let mut p = Pty::new(w, &["--model", "claude", &w.repo], "rename-auto-next")?;
    prompt_ready(&mut p, 15)?;
    ask(&mut p, "hello quick")?;
    p.send("lingering work please\r")?;
    working(&mut p)?;
    p.send("/new\r/rename\r")?;
    p.expect("This session has no name yet: there is no answer yet to name it from", 15, "the new chat is asked")?;
    if p.printed().contains("Fake title of it all") {
        fail!("the chat before it was renamed:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn quitting_before_an_asked_name_came_says_that_the_name_stays(w: &World) -> R {
    let mut p = Pty::new(w, &["--model", "claude", &w.repo], "rename-auto-quit")?;
    prompt_ready(&mut p, 15)?;
    ask(&mut p, "hello quick")?;
    std::fs::write(path_in(&w.pids, "renaming-slow"), "")?;
    p.send("/rename\r")?;
    p.expect("naming this session", 5, "word that it is at it")?;
    quit_with_ctrl_d(&mut p)?;
    if !p.visible().contains("Kael quit before the new name came, so the chat keeps its name.") {
        fail!("nothing says that no name came:\n{}", p.screen_tail());
    }
    Ok(())
}

fn a_setting_changed_back_during_a_turn_stays_changed_back(w: &World) -> R {
    let mut p = Pty::new(w, &["--model", "claude", &w.repo], "mode-back")?;
    prompt_ready(&mut p, 15)?;
    p.send("lingering work please\r")?;
    working(&mut p)?;
    p.send("/mode auto\r")?;
    p.expect("mode: auto", 5, "the setting set at once")?;
    p.settle(1.0)?;
    p.send("/mode edit\r")?;
    p.expect("mode: edit", 5, "and set back")?;
    p.expect("✓ claude", 20, "the end of the turn")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    p.settle(1.0)?;
    if !footer(&p).starts_with("EDIT") {
        fail!("the mode should stay as it was left:\n{}", p.screen_tail());
    }
    p.send("approve it quick\r")?;
    p.expect("cargo test --quiet", 10, "a question, for edit mode asks before commands")?;
    p.expect("esc", 5, "its keys")?;
    p.settle(CARD_GRACE)?;
    p.send("y")?;
    p.expect("FAKE ALLOWED", 10, "the answer")?;
    quit_with_ctrl_d(&mut p)
}

/// Kael in the turn that collects two finished pieces, whose planner has them but merged nothing.
fn merging(w: &World, name: &str) -> Result<Pty, Fail> {
    w.add_planner()?;
    std::fs::write(path_in(&w.pids, "planner-slow"), "x")?;
    let vars = w.env(&[("JEV_AUTO_MERGE", Some("off"))]);
    let mut p = Pty::start(w, &["--model", "claude", "--mode", "edit", &w.repo], name, Some(vars), 100, 30)?;
    prompt_ready(&mut p, 15)?;
    p.send("swarm splitwork please\r")?;
    p.expect("FAKE HANDED OUT", 30, "the planner's answer while its workers run")?;
    w.let_worker_finish("one")?;
    w.let_worker_finish("two")?;
    if !wait_until(&mut p, |_| exists(&path_in(&w.pids, "planner-waits")), 40)? {
        fail!("Kael never collected:\n{}", p.screen_tail());
    }
    Ok(p)
}

fn plan_mode_holds_the_merge_and_leaving_it_goes_on(w: &World) -> R {
    let mut p = merging(w, "collect-plan")?;
    p.send("/mode plan\r")?;
    p.expect("2 workers finished. Nothing merges in plan mode", 10, "why the merge stopped")?;
    p.settle(1.0)?;
    if p.printed().contains("TEAM DONE") || p.printed().contains("after your next message") || exists(&path_in(&w.repo, "one.txt")) {
        fail!("nothing is merged, and only one line says when it will be:\n{}", p.screen_tail());
    }
    p.send("/mode edit\r")?;
    p.expect("TEAM DONE", 40, "the work, collected with no message")?;
    if !exists(&path_in(&w.repo, "one.txt")) || !exists(&path_in(&w.repo, "two.txt")) {
        fail!("both pieces should be merged:\n{}", p.screen_tail());
    }
    wait_prompt(&mut p, 10, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn passing_plan_mode_on_the_way_does_not_leave_the_merge(w: &World) -> R {
    let mut p = merging(w, "collect-flip")?;
    p.send("/mode plan\r")?;
    p.settle(0.1)?;
    p.send("/mode auto\r")?;
    p.expect("TEAM DONE", 40, "the work, collected with no message")?;
    if !exists(&path_in(&w.repo, "one.txt")) || !exists(&path_in(&w.repo, "two.txt")) || p.printed().contains("To merge it, send") {
        fail!("both pieces should be merged:\n{}", p.screen_tail());
    }
    wait_prompt(&mut p, 10, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn a_conversation_left_while_kael_merges_goes_on_when_it_is_open_again(w: &World) -> R {
    let mut p = merging(w, "collect-new")?;
    p.send("/new\r")?;
    p.expect("2 workers finished work for the conversation you left", 10, "what becomes of the work")?;
    p.expect("new session", 5, "the new conversation")?;
    p.settle(1.0)?;
    if exists(&path_in(&w.repo, "one.txt")) || p.printed().contains("after your next message") {
        fail!("nothing merges into the new conversation:\n{}", p.screen_tail());
    }
    p.send("/resume 1\r")?;
    p.expect("FAKE COLLECTED", 40, "the work, collected once the conversation is open again")?;
    if !exists(&path_in(&w.repo, "one.txt")) || !exists(&path_in(&w.repo, "two.txt")) {
        fail!("both pieces should be merged:\n{}", p.screen_tail());
    }
    wait_prompt(&mut p, 10, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn a_model_picked_during_the_collecting_turn_collects(w: &World) -> R {
    w.add_planner()?;
    w.add_codex()?;
    std::fs::write(path_in(&w.pids, "planner-slow"), "x")?;
    let vars = w.env(&[("JEV_AUTO_MERGE", Some("off"))]);
    let mut p = Pty::start(w, &["--model", "claude", &w.repo], "collect-moved", Some(vars), 100, 30)?;
    prompt_ready(&mut p, 15)?;
    p.send("swarm splitwork please\r")?;
    p.expect("FAKE HANDED OUT", 30, "the planner's answer while its workers run")?;
    w.let_worker_finish("one")?;
    w.let_worker_finish("two")?;
    if !wait_until(&mut p, |_| exists(&path_in(&w.pids, "planner-waits")), 40)? {
        fail!("Kael never collected:\n{}", p.screen_tail());
    }
    p.send("/model codex\r")?;
    p.expect("→ moved to codex", 5, "the collecting turn moved over")?;
    p.expect("FAKE CODEX ANSWER", 20, "its answer")?;
    let sent = read(&path_in(&w.pids, "codex-prompt.txt"))?;
    if !sent.contains("Every task you handed to workers has ended") {
        fail!("codex should be asked to collect:\n{sent}");
    }
    quit_with_ctrl_d(&mut p)
}

fn the_first_answer_can_be_undone_while_kael_names_the_session(w: &World) -> R {
    std::fs::write(path_in(&w.pids, "naming-slow"), "")?;
    let mut p = Pty::new(w, &["--model", "claude", &w.repo], "undo-naming")?;
    prompt_ready(&mut p, 15)?;
    p.send("leave it halfway please\r")?;
    p.expect(ANSWER, 20, "the first answer")?;
    p.expect("/undo to revert", 20, "the end of the turn")?;
    p.settle(0.4)?;
    p.send("/cost\r")?;
    p.expect("COST THIS SESSION", 5, "what the first answer used")?;
    p.send("/diff\r")?;
    p.expect("half of it", 5, "the line it added")?;
    p.send("/undo\r")?;
    p.expect("Revert 1 file?", 5, "the question before it is undone")?;
    p.settle(CARD_GRACE)?;
    p.send("y")?;
    let file = path_in(&w.repo, "a.txt");
    if !wait_until(&mut p, |_| read(&file).is_ok_and(|t| t == "one\n"), 10)? {
        fail!("/undo should take the line back:\n{}", p.screen_tail());
    }
    p.send("hello\r")?;
    p.expect(ANSWER, 10, "the next answer, without waiting for the naming")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn plan_mode_reaches_every_step_of_a_recipe_with_a_mode_of_its_own(w: &World) -> R {
    let recipes = path_in(&path_in(&w.repo, ".kael"), "recipes");
    std::fs::create_dir_all(&recipes)?;
    std::fs::write(path_in(&recipes, "multi.md"), "---\nmode: edit\n---\n## One\n\nlingering work, step one\n\n## Two\n\nhello, step two\n")?;
    let mut p = Pty::new(w, &["--model", "claude", "--mode", "auto", &w.repo], "recipe-mode")?;
    prompt_ready(&mut p, 15)?;
    p.send("/recipe multi\r")?;
    working(&mut p)?;
    p.settle(0.5)?;
    p.send("/mode plan\r")?;
    p.expect("now in plan mode", 5, "the running step goes on read-only")?;
    p.expect("step 2/2", 25, "the next step")?;
    p.expect("✓ claude", 20, "its end")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    let args = read(&path_in(&w.pids, "args.txt"))?;
    if !args.contains("--permission-mode\nplan") || !footer(&p).starts_with("PLAN") {
        fail!("the next step should be read-only too:\n{args}\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}
