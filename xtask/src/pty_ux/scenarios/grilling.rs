//! Scenarios: risky work that another worker grills before it merges, and the person's say in it.

use super::prelude::*;

pub(super) const SCENARIOS: &[Scenario] = &[
    scenario!(risky_work_asks_while_its_workers_run_and_only_the_merge_waits),
    scenario!(skipped_grilling_merges_the_work_on_its_tests),
    scenario!(always_grilling_is_kept_said_and_undone_in_settings),
    scenario!(workers_that_do_not_agree_ask_what_to_do_and_dropped_work_stays_out),
    scenario!(grill_and_orchestrate_in_a_message_need_no_question),
    scenario!(what_is_typed_over_the_grill_card_is_a_message_and_answers_nothing),
    scenario!(risky_work_that_no_worker_does_asks_nothing_and_says_it_was_not_grilled),
    scenario!(what_the_planner_changes_beside_its_workers_is_said_not_to_be_grilled),
    scenario!(esc_over_the_grill_card_stops_the_turn_and_answers_nothing),
    scenario!(stopped_workers_take_their_question_along),
    scenario!(a_new_conversation_leaves_the_questions_of_the_old_one_behind),
    scenario!(a_recipe_as_the_first_line_asks_too),
    scenario!(the_grill_question_is_asked_once_when_the_model_changes_mid_turn),
    scenario!(the_grill_question_is_asked_again_when_kael_is_reopened),
    scenario!(always_settles_a_second_message_whose_workers_run_beside_the_first),
    scenario!(the_check_the_person_asked_for_runs_after_the_grilling),
    scenario!(a_reviewer_that_does_not_accept_never_counts_as_accepting),
    scenario!(a_rejection_without_the_form_sends_the_work_back),
    scenario!(a_card_that_comes_while_a_plan_step_is_typed_takes_none_of_it),
    scenario!(merge_it_anyway_is_the_yes_in_ask_mode_and_grilled_work_shows_its_changes),
    scenario!(plan_steps_follow_what_the_grilling_did_with_their_work),
    scenario!(a_grilling_longer_than_the_idle_limit_does_not_end_a_one_shot_turn),
    scenario!(finished_work_that_waits_on_the_card_outlives_its_background_process),
];

const QUESTION: &str = "Should another worker grill the code before it merges?";
const REJECTED: &str = "PROBLEM: one.txt:1 - the empty case is lost\nVERDICT: REJECT";

fn in_repo(w: &World, file: &str) -> bool {
    exists(&path_in(&w.repo, file))
}

/// How often a worker looked for what is wrong with a piece.
fn grills(w: &World) -> usize {
    read(&path_in(&w.pids, "grills")).map_or(0, |text| text.lines().count())
}

/// Answer the card that is up: move to choice `number`, then take it.
fn choose(p: &mut Pty, number: u8) -> R {
    p.settle(0.5)?;
    p.send(&number.to_string())?;
    p.settle(0.2)?;
    p.send("\r")
}

fn open(w: &World, name: &str) -> R<Pty> {
    w.add_planner()?;
    let mut p = Pty::new(w, &[&w.repo], name)?;
    prompt_ready(&mut p, 15)?;
    Ok(p)
}

fn let_both_finish(w: &World) -> R {
    w.let_worker_finish("one")?;
    w.let_worker_finish("two")
}

/// Delete what the workers made, so that the same prompt has them make it again: they start from
/// the working tree, and one that changes nothing has nothing to grill.
fn take_the_work_out(w: &World) -> R {
    for made in ["one.txt", "two.txt"] {
        std::fs::remove_file(path_in(&w.repo, made))?;
    }
    Ok(())
}

fn risky_work_asks_while_its_workers_run_and_only_the_merge_waits(w: &World) -> R {
    w.grills_say(&[REJECTED])?;
    let mut p = open(w, "grill-ask")?;
    p.send("riskywork splitwork please\r")?;
    p.expect(QUESTION, 30, "the question about the risky work")?;
    w.pid_file("worker-one.pid")?;
    w.pid_file("worker-two.pid")?;
    let_both_finish(w)?;
    p.settle(4.0)?;
    if grills(w) > 0 || in_repo(w, "one.txt") || p.printed().contains("Kael collects the work now") {
        fail!("with no answer nothing is grilled and nothing merges:\n{}", p.screen_tail());
    }
    choose(&mut p, 1)?;
    p.expect("Another worker grills this work before it merges.", 10, "the answer, taken")?;
    p.expect("found 1 problem, fixed", 30, "what the grilling caught")?;
    p.expect("found nothing wrong", 30, "and of the other piece")?;
    p.expect("FAKE COLLECTED", 40, "the work collected once it was grilled")?;
    let shown = p.printed();
    if shown.find("found 1 problem, fixed") > shown.find("Kael collects the work now") {
        fail!("what the grilling caught is said before the work is collected:\n{}", p.screen_tail());
    }
    let files = [read(&path_in(&w.repo, "one.txt"))?, read(&path_in(&w.repo, "two.txt"))?];
    if files.iter().filter(|text| text.contains("fixed")).count() != 1 {
        fail!("the piece that was sent back merges with its fix: {files:?}");
    }
    if grills(w) != 3 {
        fail!("one piece is looked at twice and the other once, not {} times", grills(w));
    }
    quit_with_ctrl_d(&mut p)
}

fn a_grilling_longer_than_the_idle_limit_does_not_end_a_one_shot_turn(w: &World) -> R {
    w.add_planner()?;
    let_both_finish(w)?;
    std::fs::write(path_in(&w.pids, "grill-seconds"), "12")?;
    let env = w.env(&[("CODE_IDLE_TIMEOUT_SECS", Some("9"))]);
    let out = run_cli_with(w, &["-p", "grill this: splitwork please", &w.repo], Some(env), None, 90)?;
    if !out.stdout.contains("FAKE HANDED OUT") || grills(w) != 2 || !in_repo(w, "one.txt") || !in_repo(w, "two.txt") {
        fail!("both pieces are grilled once and merge ({} grillings):\n{}\n{}", grills(w), out.stdout, out.stderr);
    }
    Ok(())
}

fn finished_work_that_waits_on_the_card_outlives_its_background_process(w: &World) -> R {
    let mut p = open(w, "grill-died")?;
    p.send("riskywork splitwork please\r")?;
    p.expect(QUESTION, 30, "the question about the risky work")?;
    let_both_finish(w)?;
    let waits = || {
        let logs = std::fs::read_dir(path_in(&w.jev_state(), "workers")).map(|files| files.flatten().filter_map(|f| std::fs::read_to_string(f.path()).ok()).filter(|t| t.contains("\"grilling\":true")).count());
        logs.unwrap_or(0) == 2
    };
    let by = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !waits() {
        if std::time::Instant::now() > by {
            fail!("both pieces should wait for the answer:\n{}", p.screen_tail());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    for pid in w.daemons() {
        kill(pid);
    }
    p.expect("The finished work of 2 workers is kept, but its", 15, "what became of the work")?;
    p.expect("FAKE COLLECTED", 40, "the work collected")?;
    if !in_repo(w, "one.txt") || !in_repo(w, "two.txt") {
        fail!("both finished pieces are there:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn skipped_grilling_merges_the_work_on_its_tests(w: &World) -> R {
    let mut p = open(w, "grill-skip")?;
    p.send("riskywork splitwork please\r")?;
    p.expect(QUESTION, 30, "the question about the risky work")?;
    choose(&mut p, 3)?;
    p.expect("Not grilled: this work merges the usual way.", 10, "the answer, taken")?;
    let_both_finish(w)?;
    p.expect("FAKE COLLECTED", 40, "the work collected")?;
    if grills(w) > 0 || !in_repo(w, "one.txt") || !in_repo(w, "two.txt") {
        fail!("both pieces merge and nobody grills them:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn always_grilling_is_kept_said_and_undone_in_settings(w: &World) -> R {
    let mut p = open(w, "grill-always")?;
    p.send("riskywork splitwork please\r")?;
    p.expect(QUESTION, 30, "the question about the risky work")?;
    choose(&mut p, 2)?;
    p.expect("grilling: always", 10, "the choice, kept")?;
    let_both_finish(w)?;
    p.expect("FAKE COLLECTED", 40, "the work collected")?;
    if grills(w) != 2 {
        fail!("both pieces are grilled, not {}", grills(w));
    }
    p.send("\x04")?;
    p.wait_exit(10)?;
    take_the_work_out(w)?;
    let mut p = Pty::new(w, &[&w.repo], "grill-always-again")?;
    prompt_ready(&mut p, 15)?;
    p.send("riskywork splitwork again\r")?;
    p.expect("so another worker grills it before it merges (/settings grilling)", 30, "that it is grilled without asking, and where to change that")?;
    p.expect("FAKE COLLECTED", 40, "the work collected")?;
    if grills(w) != 4 || p.printed().contains("Skip it") {
        fail!("always asks nothing and grills: {} grillings\n{}", grills(w), p.screen_tail());
    }
    p.send("/settings grilling ask\r")?;
    p.expect("grilling: ask", 10, "the choice taken back")?;
    take_the_work_out(w)?;
    p.send("riskywork splitwork once more\r")?;
    p.expect(QUESTION, 30, "the question again")?;
    choose(&mut p, 3)?;
    p.expect("FAKE COLLECTED", 40, "the work collected")?;
    quit_with_ctrl_d(&mut p)
}

fn workers_that_do_not_agree_ask_what_to_do_and_dropped_work_stays_out(w: &World) -> R {
    w.let_worker_finish("one")?;
    w.grills_say(&[REJECTED, REJECTED, REJECTED])?;
    let mut p = open(w, "grill-stuck")?;
    p.send("grill this: splitwork please\r")?;
    p.expect("3 times and says this is still wrong", 40, "the work two workers do not agree on")?;
    p.expect("the empty case is lost", 5, "what is wrong with it")?;
    let builder = p.printed().split("grilled ").nth(1).and_then(|rest| rest.split('\'').next()).unwrap_or_default().to_string();
    p.settle(0.5)?;
    p.send(&format!("/agents {builder}\r"))?;
    p.expect("found: one.txt:1 - the empty case is lost", 10, "what the reviewer told it, among its steps")?;
    choose(&mut p, 3)?;
    p.expect("is dropped. Nothing of it was merged.", 10, "the answer, taken")?;
    w.let_worker_finish("two")?;
    p.expect("FAKE COLLECTED", 40, "the rest collected")?;
    if in_repo(w, "one.txt") || !in_repo(w, "two.txt") {
        fail!("the dropped piece stays out and the other merges:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn grill_and_orchestrate_in_a_message_need_no_question(w: &World) -> R {
    let_both_finish(w)?;
    let mut p = open(w, "grill-words")?;
    p.send("riskywork: orchestrate this and grill it: splitwork\r")?;
    p.expect("FAKE COLLECTED", 60, "the work collected")?;
    if grills(w) != 2 || p.printed().contains(QUESTION) {
        fail!("asked for in the message, it is grilled without a question: {} grillings\n{}", grills(w), p.screen_tail());
    }
    p.send("riskywork splitwork, no grilling\r")?;
    p.expect("FAKE COLLECTED", 60, "the next message's work collected")?;
    p.settle(0.5)?;
    if grills(w) != 2 || p.printed().contains(QUESTION) {
        fail!("refused in the message, it is not grilled and not asked about:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn what_is_typed_over_the_grill_card_is_a_message_and_answers_nothing(w: &World) -> R {
    let mut p = open(w, "grill-typing")?;
    p.send("riskywork splitwork please\r")?;
    p.expect(QUESTION, 30, "the question about the risky work")?;
    p.settle(0.5)?;
    for c in "2 more files please".chars() {
        p.send(&c.to_string())?;
    }
    p.expect("Kael has a question: send or clear your message to see it", 10, "the question waits behind the message")?;
    p.expect("2 more files please", 5, "the whole message, in the box")?;
    if p.printed().contains("grills this work before it merges.") || p.printed().contains("Not grilled") {
        fail!("typing answers nothing:\n{}", p.screen_tail());
    }
    p.settle(0.5)?;
    let typed = p.raw.len();
    p.send("\x15")?;
    p.settle(1.5)?;
    if !p.printed_since(typed).contains(QUESTION) {
        fail!("the question is back once the box is free:\n{}", p.screen_tail());
    }
    choose(&mut p, 3)?;
    let_both_finish(w)?;
    p.expect("FAKE COLLECTED", 40, "the work collected")?;
    quit_with_ctrl_d(&mut p)
}

fn risky_work_that_no_worker_does_asks_nothing_and_says_it_was_not_grilled(w: &World) -> R {
    let mut p = open(w, "grill-alone")?;
    p.send("riskywork lingering edit please\r")?;
    p.expect("it was not grilled: one model made the changes itself", 40, "that nobody grilled it")?;
    if p.printed().contains(QUESTION) || grills(w) > 0 {
        fail!("there is no worker whose work could be grilled:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

const BESIDE: &str = "The planner changed some files itself, and only what workers change is grilled.";

fn what_the_planner_changes_beside_its_workers_is_said_not_to_be_grilled(w: &World) -> R {
    let_both_finish(w)?;
    let mut p = open(w, "grill-beside")?;
    p.send("orchestrate this and grill it: splitwork\r")?;
    p.expect("FAKE COLLECTED", 60, "the work collected")?;
    p.settle(1.0)?;
    if p.printed().contains(BESIDE) {
        fail!("the planner changed nothing itself:\n{}", p.screen_tail());
    }
    take_the_work_out(w)?;
    std::fs::write(path_in(&w.pids, "planner-edits"), "")?;
    p.send("orchestrate this and grill it: splitwork again\r")?;
    p.expect("FAKE COLLECTED", 60, "the work collected")?;
    p.expect(BESIDE, 10, "that its own change was not grilled")?;
    quit_with_ctrl_d(&mut p)
}

fn esc_over_the_grill_card_stops_the_turn_and_answers_nothing(w: &World) -> R {
    let mut p = open(w, "grill-esc")?;
    p.send("riskywork splitwork lingeron please\r")?;
    p.expect(QUESTION, 30, "the question about the risky work")?;
    p.settle(0.5)?;
    p.send("\x1b")?;
    p.expect("Stopped after", 10, "the turn, stopped")?;
    p.settle(1.0)?;
    if p.printed().contains("Not grilled") || !p.visible().contains(QUESTION) {
        fail!("Esc answers nothing, and the question waits:\n{}", p.screen_tail());
    }
    p.send("\x04")?;
    p.wait_exit(20).map(|_| ())
}

fn stopped_workers_take_their_question_along(w: &World) -> R {
    w.let_worker_finish("one")?;
    w.grills_say(&[REJECTED, REJECTED, REJECTED])?;
    let mut p = open(w, "grill-stopped")?;
    p.send("grill this: splitwork please\r")?;
    p.expect("3 times and says this is still wrong", 40, "the work two workers do not agree on")?;
    p.settle(0.5)?;
    p.send("\x1b")?;
    p.expect("esc again stops", 5, "what a second Esc does, over the card")?;
    p.send("\x1b")?;
    p.expect("Nothing of theirs was merged.", 10, "that they stopped")?;
    p.settle(1.5)?;
    let stopped = p.raw.len();
    p.send("/help\r")?;
    p.settle(1.5)?;
    if p.printed_since(stopped).contains("Merge it anyway") {
        fail!("there is nothing left to merge:\n{}", p.screen_tail());
    }
    p.send("\x04")?;
    p.wait_exit(20).map(|_| ())
}

fn a_new_conversation_leaves_the_questions_of_the_old_one_behind(w: &World) -> R {
    w.let_worker_finish("one")?;
    w.grills_say(&[REJECTED, REJECTED, REJECTED])?;
    let mut p = open(w, "grill-new")?;
    p.send("grill this: splitwork please\r")?;
    p.expect("3 times and says this is still wrong", 40, "the work two workers do not agree on")?;
    p.settle(0.5)?;
    p.send("/new\r")?;
    p.settle(1.5)?;
    let new = p.raw.len();
    p.send("explain quick\r")?;
    p.settle(3.0)?;
    if p.printed_since(new).contains("Merge it anyway") {
        fail!("the question is the old conversation's:\n{}", p.screen_tail());
    }
    p.send("\x04")?;
    p.wait_exit(20).map(|_| ())
}

fn a_recipe_as_the_first_line_asks_too(w: &World) -> R {
    let recipes = path_in(&w.repo, ".kael/recipes");
    std::fs::create_dir_all(&recipes)?;
    std::fs::write(path_in(&recipes, "ship.md"), "## first\nriskywork splitwork please\n\n## second\nexplain quick\n")?;
    let mut p = open(w, "grill-recipe")?;
    p.send("/recipe ship\r")?;
    p.expect(QUESTION, 40, "the question about the risky work")?;
    choose(&mut p, 3)?;
    p.expect("Not grilled: this work merges the usual way.", 10, "the answer, taken")?;
    let_both_finish(w)?;
    p.expect("FAKE ANSWER", 40, "the second step")?;
    if p.printed().contains("it was not grilled") {
        fail!("workers made it, not the planner:\n{}", p.screen_tail());
    }
    p.settle(1.0)?;
    quit_with_ctrl_d(&mut p)
}

fn the_grill_question_is_asked_once_when_the_model_changes_mid_turn(w: &World) -> R {
    let mut p = open(w, "grill-once")?;
    p.send("riskywork splitwork lingeron fail\r")?;
    p.expect(QUESTION, 30, "the question about the risky work")?;
    choose(&mut p, 3)?;
    p.expect("Not grilled: this work merges the usual way.", 10, "the answer, taken")?;
    p.expect("continuing on", 40, "another model takes the message up")?;
    let answered = p.printed().matches(QUESTION).count();
    p.settle(4.0)?;
    if p.printed().matches(QUESTION).count() > answered {
        fail!("an answered question is not asked again:\n{}", p.screen_tail());
    }
    let_both_finish(w)?;
    p.expect("FAKE COLLECTED", 40, "the work collected")?;
    quit_with_ctrl_d(&mut p)
}

fn the_grill_question_is_asked_again_when_kael_is_reopened(w: &World) -> R {
    let mut p = open(w, "grill-left")?;
    p.send("riskywork splitwork please\r")?;
    p.expect("FAKE HANDED OUT", 30, "the workers handed out")?;
    p.expect(QUESTION, 30, "the question about the risky work")?;
    p.send("\x04")?;
    p.wait_exit(20)?;
    let_both_finish(w)?;
    let mut p = Pty::new(w, &["-c", &w.repo], "grill-back")?;
    p.expect(QUESTION, 20, "the question, for whoever opens the conversation")?;
    choose(&mut p, 1)?;
    p.expect("found nothing wrong", 40, "the grilling")?;
    p.expect("FAKE COLLECTED", 40, "the work collected")?;
    quit_with_ctrl_d(&mut p)
}

const REFUSED: &str = "no new worker can start";

fn always_settles_a_second_message_whose_workers_run_beside_the_first(w: &World) -> R {
    let mut p = open(w, "grill-two")?;
    p.send("riskywork splitwork please\r")?;
    p.expect(QUESTION, 30, "the question about the first message")?;
    p.expect("FAKE HANDED OUT", 30, "the first message's workers")?;
    p.settle(1.0)?;
    p.send("riskywork splitwork too\r")?;
    p.expect("splitwork too", 10, "the second message, sent")?;
    p.expect("FAKE HANDED OUT", 30, "the second message's workers")?;
    let told = read(&path_in(&w.pids, "planner-hand-out.jsonl"))?;
    if told.contains(REFUSED) || told.matches("started task").count() != 2 {
        fail!("workers start beside those of an earlier message: {told}");
    }
    p.settle(1.5)?;
    choose(&mut p, 2)?;
    p.expect("grilling: always", 10, "the choice, kept")?;
    p.settle(3.0)?;
    if p.screen_tail().contains("GRILL THIS WORK?") {
        fail!("always answers the second question too:\n{}", p.screen_tail());
    }
    let_both_finish(w)?;
    p.expect("FAKE COLLECTED", 40, "the work collected")?;
    if grills(w) < 4 {
        fail!("the pieces of both messages are grilled, not {}", grills(w));
    }
    quit_with_ctrl_d(&mut p)
}

fn the_check_the_person_asked_for_runs_after_the_grilling(w: &World) -> R {
    std::fs::write(path_in(&w.pids, "planner-checks"), "once")?;
    let mut p = open(w, "grill-check")?;
    p.send("use 2 agents and grill it, a separate agent checks it: splitwork\r")?;
    let_both_finish(w)?;
    p.expect("found nothing wrong", 40, "the grilling")?;
    p.expect("FAKE COLLECTED", 40, "the work collected")?;
    let told = read(&path_in(&w.pids, "planner-collect.jsonl"))?;
    if told.contains(REFUSED) || !told.contains("started task") {
        fail!("the check starts in the turn that collects the work: {told}");
    }
    p.expect("TEAM DONE", 40, "the check collected too")?;
    quit_with_ctrl_d(&mut p)
}

fn a_reviewer_that_does_not_accept_never_counts_as_accepting(w: &World) -> R {
    w.grills_say(&["The login accepts any password.\nVERDICT: ACCEPT once that is fixed"; 4])?;
    let mut p = open(w, "grill-unclear")?;
    p.send("grill this: splitwork please\r")?;
    let_both_finish(w)?;
    p.expect("FAKE COLLECTED", 60, "the planner, which looks at it itself")?;
    if in_repo(w, "one.txt") || in_repo(w, "two.txt") || p.printed().contains("found nothing wrong") {
        fail!("work nobody accepted does not merge by itself:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

/// The two workers start side by side, so either can be `w1`: the name comes from the screen.
fn a_rejection_without_the_form_sends_the_work_back(w: &World) -> R {
    w.let_worker_finish("one")?;
    w.grills_say(&["The login accepts any password.\nVERDICT: REJECT", "VERDICT: ACCEPT"])?;
    let mut p = open(w, "grill-own-words")?;
    p.send("grill this: splitwork please\r")?;
    p.expect("found 1 problem, fixed", 40, "the rejection, taken as one")?;
    p.settle(0.5)?;
    let screen = p.screen_tail();
    let Some(first) = screen.split(" (the first file)").next().and_then(|before| before.rsplit(' ').next()).filter(|name| name.starts_with('w')) else {
        fail!("the worker of the first file has a short name:\n{screen}");
    };
    p.send(&format!("/agents {first}\r"))?;
    p.expect("found: The login accepts any password.", 10, "a merged worker's steps, by its short name")?;
    w.let_worker_finish("two")?;
    p.expect("FAKE COLLECTED", 40, "the work collected")?;
    if !in_repo(w, "one.txt") {
        fail!("the fixed work merges:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn plan_steps_follow_what_the_grilling_did_with_their_work(w: &World) -> R {
    w.grills_say(&[REJECTED, REJECTED, REJECTED])?;
    let mut p = open(w, "grill-plan")?;
    p.send("/plan add write the first file\r")?;
    p.expect("write the first file", 10, "the first step")?;
    p.send("/plan add write the second file\r")?;
    p.expect("write the second file", 10, "the second step")?;
    w.let_worker_finish("one")?;
    p.send("grill this: splitwork please\r")?;
    p.expect("3 times and says this is still wrong", 40, "the work two workers do not agree on")?;
    choose(&mut p, 3)?;
    p.expect("is dropped. Nothing of it was merged.", 10, "the answer, taken")?;
    w.let_worker_finish("two")?;
    p.expect("FAKE COLLECTED", 40, "the work collected")?;
    p.settle(1.5)?;
    p.send("/plan\r")?;
    p.settle(1.0)?;
    let shown = p.screen_tail();
    if !shown.contains("○  1  write the first file") || !shown.contains("✓  2  write the second file") {
        fail!("dropped work leaves its step to do, and merged work ticks its own:\n{shown}");
    }
    quit_with_ctrl_d(&mut p)
}

fn a_card_that_comes_while_a_plan_step_is_typed_takes_none_of_it(w: &World) -> R {
    w.grills_say(&[REJECTED, REJECTED, REJECTED])?;
    let mut p = open(w, "grill-typing")?;
    p.send("/plan add write the first file\r")?;
    p.expect("write the first file", 10, "the first step")?;
    p.send("grill this: splitwork please\r")?;
    p.expect("FAKE HANDED OUT", 30, "the workers handed out")?;
    p.settle(0.5)?;
    p.send("\x0f")?;
    p.settle(0.3)?;
    p.send("acover")?;
    w.let_worker_finish("one")?;
    p.expect("Kael has a question: leave this list to see it", 40, "that a question waits")?;
    p.settle(1.0)?;
    p.send(" empty input in 3 places\r")?;
    p.expect("cover empty input in 3 places", 10, "the step, as typed")?;
    p.settle(1.0)?;
    if p.printed().contains("is dropped") {
        fail!("nothing typed into the plan answers the card:\n{}", p.screen_tail());
    }
    p.send("\x1b")?;
    p.settle(0.5)?;
    p.send("\x1b")?;
    p.expect("says this is still wrong", 10, "the card, once the plan is left")?;
    choose(&mut p, 3)?;
    p.expect("is dropped. Nothing of it was merged.", 10, "the answer, taken")?;
    w.let_worker_finish("two")?;
    p.expect("FAKE COLLECTED", 40, "the work collected")?;
    quit_with_ctrl_d(&mut p)
}

fn merge_it_anyway_is_the_yes_in_ask_mode_and_grilled_work_shows_its_changes(w: &World) -> R {
    w.grills_say(&[REJECTED, REJECTED, REJECTED])?;
    w.add_planner()?;
    let mut p = Pty::new(w, &["--mode", "ask", &w.repo], "grill-asks")?;
    prompt_ready(&mut p, 15)?;
    w.let_worker_finish("one")?;
    p.send("grill this: splitwork please\r")?;
    p.expect("3 times and says this is still wrong", 40, "the work two workers do not agree on")?;
    choose(&mut p, 2)?;
    p.expect("work merges as it is.", 10, "the answer, taken")?;
    w.let_worker_finish("two")?;
    p.expect("ALLOW THIS COMMAND?", 40, "Kael's own check of what merged")?;
    answer_card(&mut p, "y")?;
    p.expect("FAKE COLLECTED", 40, "the work collected")?;
    if !in_repo(w, "one.txt") {
        fail!("\"merge it anyway\" is the yes that ask mode needs:\n{}", p.screen_tail());
    }
    if in_repo(w, "two.txt") {
        fail!("in ask mode grilled work still waits until the person saw its changes:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}
