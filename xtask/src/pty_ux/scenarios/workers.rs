//! Scenarios: talking to Kael while the workers of an earlier message run.

use super::prelude::*;

pub(super) const SCENARIOS: &[Scenario] = &[
    scenario!(messages_run_while_workers_work_and_their_work_is_collected_by_itself),
    scenario!(esc_twice_stops_the_workers_and_nothing_of_theirs_lands),
    scenario!(finished_work_waits_for_plan_mode_and_survives_leaving_kael),
    scenario!(what_waits_for_the_next_message_survives_collecting_the_workers),
    scenario!(a_compacted_conversation_still_collects_its_workers),
    scenario!(workers_that_end_right_after_compacting_are_collected_with_the_summary),
    scenario!(closing_kael_while_it_collects_goes_on_when_it_is_open_again),
    scenario!(a_window_closed_while_kael_collects_goes_on_though_a_setting_changed),
    scenario!(a_window_closed_while_kael_collects_goes_on_with_the_daemon_off),
    scenario!(work_left_by_esc_is_merged_with_the_daemon_off_and_with_a_setting_changed),
    scenario!(work_kael_gave_up_on_is_merged_by_the_message_it_names),
    scenario!(a_recipes_next_step_waits_for_the_workers_of_the_one_before),
    scenario!(a_check_runs_again_only_when_the_workers_fix_is_merged),
    scenario!(a_model_ruled_out_in_the_request_stays_out_when_the_work_is_collected),
    scenario!(a_model_ruled_out_never_steps_in_for_a_planner_at_its_limit),
    scenario!(a_model_ruled_out_stays_out_when_the_work_is_collected_by_hand),
    scenario!(the_model_named_to_collect_the_work_wins_over_an_earlier_ask),
    scenario!(back_to_auto_can_have_the_work_collected_in_the_same_message),
    scenario!(a_limit_hit_halfway_through_collecting_leaves_nothing_behind),
    scenario!(work_finished_before_a_long_weekend_is_there_after_it),
    scenario!(finished_work_is_collected_with_the_daemon_off_after_it_died),
    scenario!(workers_are_collected_after_the_daemon_was_switched_off),
    scenario!(with_the_daemon_off_the_planner_is_never_told_to_leave_its_workers),
    scenario!(two_terminals_on_one_conversation_collect_the_workers_once),
    scenario!(workers_of_a_conversation_left_with_new_are_collected_when_it_is_resumed),
    scenario!(workers_are_collected_after_settings_changed),
    scenario!(finished_work_is_merged_though_the_background_process_died),
    scenario!(a_call_back_that_fails_says_the_work_is_kept_and_is_made_again),
];

/// Hand the two pieces out; the planner's turn ends while both workers still run. Where one of them
/// doesn't, only what the planner was told says why.
fn hand_out(p: &mut Pty, w: &World) -> R {
    p.send("swarm splitwork please\r")?;
    p.expect("FAKE HANDED OUT", 30, "the planner's answer while its workers run")?;
    p.expect("2 workers keep working", 10, "what goes on after the planner's turn").map_err(|why| {
        let told = read(&path_in(&w.pids, "planner-hand-out.jsonl")).unwrap_or_default();
        crate::pty_ux::Fail(format!("{why}\n  the planner was told:\n{told}"))
    })?;
    Ok(())
}

fn in_repo(w: &World, file: &str) -> bool {
    exists(&path_in(&w.repo, file))
}

fn messages_run_while_workers_work_and_their_work_is_collected_by_itself(w: &World) -> R {
    w.add_planner()?;
    let mut p = Pty::new(w, &[&w.repo], "workers")?;
    prompt_ready(&mut p, 15)?;
    hand_out(&mut p, w)?;
    p.send("hello there\r")?;
    p.expect(ANSWER, 20, "the answer to a message sent while workers run")?;
    let sent = read(&path_in(&w.pids, "prompt.txt"))?;
    if !sent.contains("the first file (being worked on)") || !sent.contains("Do not do them again") {
        fail!("the model should know which pieces are still with workers:\n{sent}");
    }
    if sent.contains("The user asked for a swarm") {
        fail!("the name of a worker's piece starts no swarm:\n{sent}");
    }
    w.let_worker_finish("one")?;
    p.settle(2.0)?;
    if p.printed().contains("finished. Kael") || in_repo(w, "one.txt") {
        fail!("nothing is collected while a worker still runs:\n{}", p.screen_tail());
    }
    w.let_worker_finish("two")?;
    p.expect("2 workers finished. Kael collects the work now.", 20, "the planner called back once every worker ended")?;
    p.expect("FAKE COLLECTED", 30, "its report")?;
    if !in_repo(w, "one.txt") || !in_repo(w, "two.txt") {
        fail!("both pieces should be merged:\n{}\n{}", read(&path_in(&w.pids, "planner-collect.jsonl"))?, p.screen_tail());
    }
    p.expect("TEAM DONE", 10, "the team's summary, once its work is in")?;
    if p.printed().matches("workers keep working").count() != 1 {
        fail!("that workers go on is said once, not after every turn:\n{}", p.screen_tail());
    }
    ask(&mut p, "thank you")?;
    p.send("/compact\r")?;
    p.expect("compacted", 20, "the compacted conversation")?;
    if read(&path_in(&w.pids, "prompt.txt"))?.contains("not merged yet") {
        fail!("merged work is not summed up as unmerged");
    }
    quit_with_ctrl_d(&mut p)
}

fn finished_work_waits_for_plan_mode_and_survives_leaving_kael(w: &World) -> R {
    w.add_planner()?;
    let mut p = Pty::new(w, &[&w.repo], "workers-plan")?;
    prompt_ready(&mut p, 15)?;
    hand_out(&mut p, w)?;
    p.send("/mode plan\r")?;
    wait_prompt(&mut p, 10, "plan mode")?;
    w.let_worker_finish("one")?;
    w.let_worker_finish("two")?;
    p.expect("2 workers finished. Nothing merges in plan mode", 20, "why the finished work waits")?;
    p.settle(1.0)?;
    if in_repo(w, "one.txt") {
        fail!("plan mode changes nothing:\n{}", p.screen_tail());
    }
    p.send("\x04")?;
    p.wait_exit(10)?;
    let mut p = Pty::new(w, &[&w.repo, "-c"], "workers-back")?;
    p.expect("Nothing merges in plan mode", 30, "why it still waits in the reopened conversation")?;
    let shown = p.printed();
    if shown.find("Nothing merges in plan mode") < shown.find("resumed 1 turn") {
        fail!("what waits is said under the conversation, not above it:\n{}", p.screen_tail());
    }
    p.send("/mode edit\r")?;
    p.expect("FAKE COLLECTED", 40, "the work collected once the conversation is open again")?;
    if !in_repo(w, "one.txt") || !in_repo(w, "two.txt") {
        fail!("both pieces should be merged:\n{}", p.screen_tail());
    }
    if p.printed().contains("Every task you handed") {
        fail!("Kael's own request is not shown as the person's:\n{}", p.screen_tail());
    }
    p.send("\x04")?;
    p.wait_exit(10)?;
    let mut p = Pty::new(w, &[&w.repo, "-c"], "workers-shown")?;
    p.expect("workers finished, Kael went to collect their work", 20, "the collecting turn in the reopened conversation")?;
    if p.printed().contains("Workers have these pieces") {
        fail!("nor what its models are told about the workers:\n{}", p.screen_tail());
    }
    if p.printed().contains("Every task you handed") {
        fail!("Kael's own request is not shown as the person's:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn esc_twice_stops_the_workers_and_nothing_of_theirs_lands(w: &World) -> R {
    w.add_planner()?;
    let mut p = Pty::new(w, &[&w.repo], "workers-stop")?;
    prompt_ready(&mut p, 15)?;
    hand_out(&mut p, w)?;
    let worker = w.pid_file("worker-one.pid")?;
    p.settle(0.5)?;
    p.send("\x1b")?;
    p.expect("esc again stops all 2 workers", 5, "what a second esc does")?;
    p.send("\x1b")?;
    p.expect("Stopped 2 workers. Nothing of theirs was merged.", 5, "that they stopped")?;
    wait_dead(worker, "the first worker", 10.0)?;
    p.settle(1.5)?;
    if p.printed().contains("FAKE COLLECTED") || in_repo(w, "one.txt") {
        fail!("stopped work is not collected:\n{}", p.screen_tail());
    }
    ask(&mut p, "thank you")?;
    if p.printed().contains("background process") {
        fail!("they were stopped, not lost:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn both_finish(p: &mut Pty, w: &World) -> R {
    w.let_worker_finish("one")?;
    w.let_worker_finish("two")?;
    p.expect("FAKE COLLECTED", 40, "the collected work")?;
    both_merged(p, w)
}

fn what_waits_for_the_next_message_survives_collecting_the_workers(w: &World) -> R {
    w.add_planner()?;
    let mut p = Pty::new(w, &[&w.repo], "workers-carry")?;
    prompt_ready(&mut p, 15)?;
    hand_out(&mut p, w)?;
    p.send("!echo SHELL$((40+2))MARK\r")?;
    p.expect("SHELL42MARK", 10, "the command's output")?;
    both_finish(&mut p, w)?;
    if read(&path_in(&w.pids, "prompt.txt"))?.contains("SHELL42MARK") {
        fail!("the output is for the person's next message, not for the planner's turn");
    }
    ask(&mut p, "what did that print")?;
    let sent = read(&path_in(&w.pids, "prompt.txt"))?;
    if !sent.contains("SHELL42MARK") {
        fail!("the command's output goes with the next message:\n{sent}");
    }
    quit_with_ctrl_d(&mut p)
}

fn a_compacted_conversation_still_collects_its_workers(w: &World) -> R {
    w.add_planner()?;
    let mut p = Pty::new(w, &[&w.repo], "workers-compact")?;
    prompt_ready(&mut p, 15)?;
    hand_out(&mut p, w)?;
    p.send("/compact\r")?;
    p.expect("compacted 1 turn", 20, "the compacted conversation")?;
    ask(&mut p, "hello there")?;
    let sent = read(&path_in(&w.pids, "prompt.txt"))?;
    if !sent.contains("the first file (being worked on)") {
        fail!("the model should still know which pieces are with workers:\n{sent}");
    }
    if p.printed().contains("conversation you left") {
        fail!("compacting leaves no conversation:\n{}", p.screen_tail());
    }
    p.send("\x04")?;
    p.wait_exit(10)?;
    let mut p = Pty::new(w, &[&w.repo, "-c"], "workers-compact-back")?;
    prompt_ready(&mut p, 15)?;
    both_finish(&mut p, w)?;
    quit_with_ctrl_d(&mut p)
}

fn workers_are_collected_after_settings_changed(w: &World) -> R {
    w.add_planner()?;
    let mut p = Pty::new(w, &[&w.repo], "workers-env")?;
    prompt_ready(&mut p, 15)?;
    hand_out(&mut p, w)?;
    p.send("\x04")?;
    p.wait_exit(10)?;
    let mut p = Pty::start(w, &[&w.repo, "-c"], "workers-env-back", Some(w.env(&[("JEV_BELL", Some("off"))])), 100, 30)?;
    prompt_ready(&mut p, 15)?;
    both_finish(&mut p, w)?;
    quit_with_ctrl_d(&mut p)
}

fn finished_work_is_merged_though_the_background_process_died(w: &World) -> R {
    w.add_planner()?;
    let mut p = Pty::new(w, &[&w.repo], "workers-died")?;
    prompt_ready(&mut p, 15)?;
    hand_out(&mut p, w)?;
    w.let_worker_finish("one")?;
    p.expect("1 LIVE · 1 TO REVIEW", 20, "the first worker done")?;
    p.settle(1.0)?;
    for pid in w.daemons() {
        kill(pid);
    }
    p.expect("ended before 1 worker finished, so that work is lost", 10, "what is lost")?;
    p.expect("1 worker finished. Kael collects the work now.", 10, "what is not")?;
    p.expect("FAKE COLLECTED", 30, "the collected work")?;
    if !in_repo(w, "one.txt") || in_repo(w, "two.txt") {
        fail!("the finished piece should be merged:\n{}\n{}", read(&path_in(&w.pids, "planner-collect.jsonl"))?, p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn a_call_back_that_fails_says_the_work_is_kept_and_is_made_again(w: &World) -> R {
    w.add_planner()?;
    let mut p = Pty::new(w, &[&w.repo], "workers-fail")?;
    prompt_ready(&mut p, 15)?;
    hand_out(&mut p, w)?;
    std::fs::write(path_in(&w.pids, "planner-fails"), "xx")?;
    w.let_worker_finish("one")?;
    w.let_worker_finish("two")?;
    p.expect("finished work is kept, but not merged yet. Kael tries again", 40, "that nothing is lost")?;
    ask(&mut p, "hello there")?;
    p.expect("FAKE COLLECTED", 40, "the collected work, after the next message")?;
    if !in_repo(w, "one.txt") || !in_repo(w, "two.txt") {
        fail!("both pieces should be merged:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn workers_of_a_conversation_left_with_new_are_collected_when_it_is_resumed(w: &World) -> R {
    w.add_planner()?;
    let mut p = Pty::new(w, &[&w.repo], "workers-new")?;
    prompt_ready(&mut p, 15)?;
    hand_out(&mut p, w)?;
    p.send("/new\r")?;
    p.expect("2 workers are still at work on the conversation you left", 10, "what becomes of the workers")?;
    w.let_worker_finish("one")?;
    w.let_worker_finish("two")?;
    ask(&mut p, "hello there")?;
    if read(&path_in(&w.pids, "prompt.txt"))?.contains("the first file") {
        fail!("a new conversation knows nothing of the other one's workers");
    }
    p.settle(1.5)?;
    if in_repo(w, "one.txt") {
        fail!("another conversation's work does not land here:\n{}", p.screen_tail());
    }
    p.send("/resume\r")?;
    p.expect("▸ Fake session title", 10, "the conversation it was left for")?;
    p.settle(0.5)?;
    p.send("\r")?;
    both_finish(&mut p, w)?;
    quit_with_ctrl_d(&mut p)
}

fn workers_that_end_right_after_compacting_are_collected_with_the_summary(w: &World) -> R {
    w.add_planner()?;
    let mut p = Pty::new(w, &[&w.repo], "workers-summary")?;
    prompt_ready(&mut p, 15)?;
    hand_out(&mut p, w)?;
    p.send("/compact\r")?;
    p.expect("compacted 1 turn", 20, "the compacted conversation")?;
    both_finish(&mut p, w)?;
    let sent = read(&path_in(&w.pids, "collect-prompt.txt"))?;
    if !sent.contains("Summary of our conversation so far") {
        fail!("the planner needs to know what the pieces were for:\n{sent}");
    }
    p.send("/new\r")?;
    p.expect("new session", 10, "a new conversation")?;
    p.send("/resume\r")?;
    p.expect("2 of 2", 10, "the list of conversations")?;
    p.settle(0.5)?;
    if p.printed().contains("[workers]") {
        fail!("the conversation is not named after Kael's own request:\n{}", p.screen_tail());
    }
    p.send("\x1b")?;
    quit_with_ctrl_d(&mut p)
}

fn two_terminals_on_one_conversation_collect_the_workers_once(w: &World) -> R {
    w.add_planner()?;
    let mut a = Pty::new(w, &[&w.repo], "workers-two-a")?;
    prompt_ready(&mut a, 15)?;
    hand_out(&mut a, w)?;
    let mut b = Pty::new(w, &[&w.repo, "-c"], "workers-two-b")?;
    prompt_ready(&mut b, 15)?;
    w.let_worker_finish("one")?;
    w.let_worker_finish("two")?;
    let calls = |p: &Pty| p.printed().matches("Kael collects the work now").count();
    let start = Instant::now();
    while since(start) < 8.0 {
        a.pump(0.05)?;
        b.pump(0.05)?;
    }
    if calls(&a) + calls(&b) != 1 || !in_repo(w, "one.txt") || !in_repo(w, "two.txt") {
        fail!("one terminal collects, once:\n{}\n{}", a.screen_tail(), b.screen_tail());
    }
    quit_with_ctrl_d(&mut a)?;
    quit_with_ctrl_d(&mut b)
}

fn with_the_daemon_off_the_planner_is_never_told_to_leave_its_workers(w: &World) -> R {
    w.add_planner()?;
    let mut p = Pty::start(w, &[&w.repo], "workers-no-daemon", Some(w.env(&[("JEV_DELEGATE_DAEMON", Some("off"))])), 100, 30)?;
    prompt_ready(&mut p, 15)?;
    w.let_worker_finish("one")?;
    w.let_worker_finish("two")?;
    p.send("swarm splitwork please\r")?;
    p.expect("FAKE HANDED OUT", 40, "the planner's answer")?;
    let sent = read(&path_in(&w.pids, "prompt.txt"))?;
    let told = read(&path_in(&w.pids, "planner-hand-out.jsonl"))?;
    if sent.contains("Kael starts your next turn") || told.contains("Kael starts your next turn") || !in_repo(w, "one.txt") {
        fail!("without the daemon the planner waits for its workers in its own turn:\n{sent}\n{told}");
    }
    quit_with_ctrl_d(&mut p)
}

/// A terminal on the repo with auto-merge off, so finished work waits for the planner's review,
/// and `more` set.
fn reviewing(w: &World, args: &[&str], name: &'static str, more: &[(&str, Option<&str>)]) -> R<Pty> {
    let vars: Vec<_> = [("JEV_AUTO_MERGE", Some("off"))].into_iter().chain(more.iter().copied()).collect();
    let args: Vec<&str> = std::iter::once(w.repo.as_str()).chain(args.iter().copied()).collect();
    let mut p = Pty::start(w, &args, name, Some(w.env(&vars)), 100, 30)?;
    prompt_ready(&mut p, 15)?;
    Ok(p)
}

/// Wait until the planner has its workers' results; it does nothing with them.
fn results_handed_over(p: &mut Pty, w: &World) -> R {
    if !wait_until(p, |_| exists(&path_in(&w.pids, "planner-waits")), 30)? {
        fail!("the planner never got the results:\n{}", p.screen_tail());
    }
    Ok(())
}

fn both_merged(p: &Pty, w: &World) -> R {
    if !in_repo(w, "one.txt") || !in_repo(w, "two.txt") {
        fail!("both pieces should be merged:\n{}\n{}", read(&path_in(&w.pids, "planner-collect.jsonl"))?, p.screen_tail());
    }
    Ok(())
}

/// Hand out, leave Kael with `leave` while it collects, and open it again with `then` set.
fn left_while_collecting(w: &World, leave: impl Fn(&mut Pty) -> R, then: &[(&str, Option<&str>)]) -> R {
    let mut p = reviewing(w, &[], "workers-closed", &[])?;
    hand_out(&mut p, w)?;
    std::fs::write(path_in(&w.pids, "planner-slow"), "x")?;
    w.let_worker_finish("one")?;
    w.let_worker_finish("two")?;
    results_handed_over(&mut p, w)?;
    leave(&mut p)?;
    let mut p = reviewing(w, &["-c"], "workers-reopened", then)?;
    p.expect("Kael was cut short while it collected your workers' work. It goes on with that now.", 20, "what goes on")?;
    p.expect("FAKE COLLECTED", 30, "the work collected after all")?;
    both_merged(&p, w)?;
    if p.printed().contains("ask again") || !read(&path_in(&w.pids, "collect-prompt.txt"))?.contains("An earlier turn that did this was cut short") {
        fail!("Kael goes on by itself, and its planner knows why:\n{}", p.screen_tail());
    }
    p.settle(1.5)?;
    if p.printed().matches("It goes on with that now").count() != 1 {
        fail!("it goes on once:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn exit_while_collecting(p: &mut Pty) -> R {
    p.send("/exit\r")?;
    p.expect("It goes on when you open this conversation again", 15, "what becomes of the workers' work")?;
    p.wait_exit(10)?;
    Ok(())
}

fn window_closed(p: &mut Pty) -> R {
    p.kill();
    Ok(())
}

fn closing_kael_while_it_collects_goes_on_when_it_is_open_again(w: &World) -> R {
    w.add_planner()?;
    left_while_collecting(w, exit_while_collecting, &[])
}

fn a_window_closed_while_kael_collects_goes_on_though_a_setting_changed(w: &World) -> R {
    w.add_planner()?;
    left_while_collecting(w, window_closed, &[("JEV_BELL", Some("off"))])
}

fn a_window_closed_while_kael_collects_goes_on_with_the_daemon_off(w: &World) -> R {
    w.add_planner()?;
    left_while_collecting(w, window_closed, &[("JEV_DELEGATE_DAEMON", Some("off"))])
}

fn merged_by_hand(p: &mut Pty, w: &World) -> R {
    p.send("swarm, collect the finished work\r")?;
    p.expect("FAKE MERGED BY HAND", 30, "the work merged")?;
    both_merged(p, w)
}

fn work_left_by_esc_is_merged_with_the_daemon_off_and_with_a_setting_changed(w: &World) -> R {
    w.add_planner()?;
    for (then, name) in [("JEV_DELEGATE_DAEMON", "workers-esc-off"), ("JEV_BELL", "workers-esc-bell")] {
        for left in ["go-one", "go-two", "planner-waits"] {
            let _ = std::fs::remove_file(path_in(&w.pids, left));
        }
        for file in ["one.txt", "two.txt"] {
            let _ = std::fs::remove_file(path_in(&w.repo, file));
        }
        let mut p = reviewing(w, &[], "workers-esc", &[])?;
        hand_out(&mut p, w)?;
        std::fs::write(path_in(&w.pids, "planner-slow"), "x")?;
        w.let_worker_finish("one")?;
        w.let_worker_finish("two")?;
        results_handed_over(&mut p, w)?;
        p.send("\x1b")?;
        p.expect("Kael stopped before it had dealt with everything: 2 workers' finished work is kept", 15, "what is left")?;
        p.send("\x04")?;
        p.wait_exit(10)?;
        let mut p = reviewing(w, &["-c"], name, &[(then, Some("off"))])?;
        merged_by_hand(&mut p, w)?;
        quit_with_ctrl_d(&mut p)?;
    }
    Ok(())
}

/// Two calls that fail, then Kael closed during the third: it stops trying, says what is true,
/// and the message it names merges the work for good.
fn work_kael_gave_up_on_is_merged_by_the_message_it_names(w: &World) -> R {
    w.add_planner()?;
    let mut p = reviewing(w, &[], "workers-spent", &[])?;
    hand_out(&mut p, w)?;
    std::fs::write(path_in(&w.pids, "planner-fails"), "xxxx")?;
    std::fs::write(path_in(&w.pids, "planner-slow"), "x")?;
    w.let_worker_finish("one")?;
    w.let_worker_finish("two")?;
    p.expect("Kael tries again after your next message", 40, "the first try")?;
    ask(&mut p, "hello there")?;
    if !wait_until(&mut p, |p| p.printed().matches("Kael tries again after your next message").count() == 2, 40)? {
        fail!("the second try fails too:\n{}", p.screen_tail());
    }
    p.send("and again\r")?;
    results_handed_over(&mut p, w)?;
    p.send("/exit\r")?;
    p.expect("open this conversation again (kael -c) and send: swarm, collect the finished work", 15, "that Kael stops trying")?;
    p.wait_exit(10)?;
    let mut p = reviewing(w, &["-c"], "workers-spent-back", &[("JEV_BELL", Some("off"))])?;
    p.expect("2 workers' finished work is kept, not merged", 15, "what is left")?;
    merged_by_hand(&mut p, w)?;
    p.send("\x04")?;
    p.wait_exit(10)?;
    if p.printed().contains("Kael collects the work when you open") {
        fail!("nothing is left to collect:\n{}", p.screen_tail());
    }
    let mut p = reviewing(w, &["-c"], "workers-spent-done", &[])?;
    p.settle(1.5)?;
    if p.printed().contains("not merged") || p.printed().contains("It goes on with that now") {
        fail!("the work is merged:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn a_recipes_next_step_waits_for_the_workers_of_the_one_before(w: &World) -> R {
    w.add_planner()?;
    std::fs::create_dir_all(path_in(&path_in(&w.repo, ".kael"), "recipes"))?;
    std::fs::write(path_in(&path_in(&path_in(&w.repo, ".kael"), "recipes"), "ship.md"), "## build\nswarm splitwork please\n\n## check\nexplain quick\n")?;
    let mut p = Pty::new(w, &[&w.repo], "workers-recipe")?;
    prompt_ready(&mut p, 15)?;
    p.send("/recipe ship\r")?;
    p.expect("step 1/2: build", 20, "the first step")?;
    if !wait_until(&mut p, |_| exists(&path_in(&w.pids, "worker-one.pid")) && exists(&path_in(&w.pids, "worker-two.pid")), 30)? {
        fail!("the workers never started:\n{}", p.screen_tail());
    }
    p.settle(1.5)?;
    if p.printed().contains("step 2/2") {
        fail!("the second step started before the work it checks was there:\n{}", p.screen_tail());
    }
    w.let_worker_finish("one")?;
    w.let_worker_finish("two")?;
    p.expect("step 2/2: check", 40, "the second step")?;
    both_merged(&p, w)?;
    p.expect("FAKE ANSWER hello", 20, "its answer")?;
    if p.printed().contains("Kael collects the work now") {
        fail!("the step collected its own workers:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn a_check_runs_again_only_when_the_workers_fix_is_merged(w: &World) -> R {
    w.add_planner()?;
    let npm = format!("#!/bin/sh\n[ \"$PWD\" != \"{}\" ] || {{ [ -e one.txt ] && [ -e two.txt ]; }}\n", w.repo);
    std::fs::write(path_in(&w.bin, "npm"), npm)?;
    let mut p = Pty::new(w, &[&w.repo], "workers-check")?;
    prompt_ready(&mut p, 15)?;
    p.send("/project check test fix\r")?;
    if !wait_until(&mut p, |_| exists(&path_in(&w.pids, "worker-one.pid")) && exists(&path_in(&w.pids, "worker-two.pid")), 30)? {
        fail!("the fix never went to workers:\n{}", p.screen_tail());
    }
    p.settle(1.5)?;
    if p.printed().contains("attempt 2 of 3") {
        fail!("the check ran again before the fix was there:\n{}", p.screen_tail());
    }
    w.let_worker_finish("one")?;
    w.let_worker_finish("two")?;
    p.expect("test passed", 40, "the check, passed")?;
    if p.printed().contains("attempt 3 of 3") || p.printed().contains("still fails") {
        fail!("one fix was enough:\n{}", p.screen_tail());
    }
    both_merged(&p, w)?;
    wait_prompt(&mut p, 20, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn a_model_ruled_out_in_the_request_stays_out_when_the_work_is_collected(w: &World) -> R {
    w.add_planner()?;
    w.add_codex()?;
    let mut p = Pty::new(w, &[&w.repo], "workers-avoid")?;
    prompt_ready(&mut p, 15)?;
    p.send("Don't use codex. swarm splitwork please\r")?;
    p.expect("2 workers keep working", 40, "what goes on after the planner's turn")?;
    ask(&mut p, "hello there")?;
    both_finish(&mut p, w)?;
    for step in ["hand-out", "collect"] {
        let config = read(&path_in(&w.pids, &format!("planner-{step}.config")))?;
        if !config.contains("--avoid") || !config.contains("codex:") {
            fail!("codex is ruled out for the whole request, the {step} turn too:\n{config}");
        }
    }
    quit_with_ctrl_d(&mut p)
}

fn a_model_ruled_out_never_steps_in_for_a_planner_at_its_limit(w: &World) -> R {
    w.add_planner()?;
    w.add_codex()?;
    std::fs::write(path_in(&w.pids, "planner-limit"), "")?;
    let mut p = Pty::new(w, &[&w.repo], "workers-limit")?;
    prompt_ready(&mut p, 15)?;
    p.send("Don't use codex. swarm splitwork please\r")?;
    p.expect("2 workers keep working", 40, "what goes on after the planner's turn")?;
    w.let_worker_finish("one")?;
    w.let_worker_finish("two")?;
    p.expect("finished work is kept, but no model can collect it now. claude: hit its usage limit", 40, "what becomes of the work, and why")?;
    if p.printed().contains("continuing on codex") || p.printed().contains("FAKE CODEX") || p.printed().contains("Your own rules") {
        fail!("codex was ruled out:\n{}", p.screen_tail());
    }
    let mark = p.raw.len();
    p.send("hello there\r")?;
    p.expect("FAKE CODEX", 30, "the answer, which the ask was not about")?;
    p.settle(2.0)?;
    if p.printed_since(mark).contains("finished work is kept") || p.printed_since(mark).contains("collects the work now") {
        fail!("that is said once, and nothing is tried meanwhile:\n{}", p.screen_tail());
    }
    p.send("/model asks clear\r")?;
    p.expect("asks dropped", 10, "the ask taken back")?;
    p.expect("Kael collects the work now", 10, "the work collected at once")?;
    p.expect("collects their", 20, "by a model that was ruled out before")?;
    p.expect("not merged yet", 30, "the end of that turn")?;
    wait_prompt(&mut p, 15, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn a_model_ruled_out_stays_out_when_the_work_is_collected_by_hand(w: &World) -> R {
    w.add_planner()?;
    w.add_codex()?;
    let mut p = reviewing(w, &[], "workers-by-hand", &[])?;
    p.send("from now on use codex, hello\r")?;
    p.expect("FAKE CODEX", 30, "an older word, for the session")?;
    wait_prompt(&mut p, 15, "the prompt")?;
    p.send("Don't use codex. swarm splitwork please\r")?;
    p.expect("2 workers keep working", 40, "what goes on after the planner's turn")?;
    std::fs::write(path_in(&w.pids, "planner-slow"), "x")?;
    w.let_worker_finish("one")?;
    w.let_worker_finish("two")?;
    results_handed_over(&mut p, w)?;
    p.send("\x1b")?;
    p.expect("send: swarm, collect the finished work", 15, "how to go on")?;
    p.send("use codex, hello there\r")?;
    p.expect("FAKE CODEX", 30, "an answer by codex, asked for by name")?;
    wait_prompt(&mut p, 15, "the prompt")?;
    merged_by_hand(&mut p, w)?;
    let config = read(&path_in(&w.pids, "planner-collect.config"))?;
    if !config.contains("--avoid") || !config.contains("\"--asked\",\"codex\"") {
        fail!("what the first message ruled out goes with its work:\n{config}");
    }
    quit_with_ctrl_d(&mut p)
}

fn the_model_named_to_collect_the_work_wins_over_an_earlier_ask(w: &World) -> R {
    codex_collects_after(w, "ok, use codex to collect the finished work\r")
}

fn back_to_auto_can_have_the_work_collected_in_the_same_message(w: &World) -> R {
    codex_collects_after(w, "back to auto, collect the finished work\r")
}

/// Codex was ruled out and claude is at its limit; then the person sends `message`.
fn codex_collects_after(w: &World, message: &str) -> R {
    w.add_planner()?;
    w.add_codex()?;
    std::fs::write(path_in(&w.pids, "planner-limit"), "")?;
    let mut p = Pty::new(w, &[&w.repo], "workers-named")?;
    prompt_ready(&mut p, 15)?;
    p.send("Don't use codex. swarm splitwork please\r")?;
    p.expect("2 workers keep working", 40, "what goes on after the planner's turn")?;
    w.let_worker_finish("one")?;
    w.let_worker_finish("two")?;
    p.expect("You asked not to use codex", 40, "why the work waits")?;
    wait_prompt(&mut p, 15, "the prompt")?;
    p.send(message)?;
    p.expect("FAKE CODEX", 30, "the turn, by codex")?;
    if p.printed().matches("leaves no model for this turn").count() > 1 {
        fail!("the newest word wins:\n{}", p.screen_tail());
    }
    p.expect("not merged yet", 30, "that this codex merged nothing")?;
    if !p.printed().contains("planner  codex") {
        fail!("codex has the tool that collects:\n{}", p.screen_tail());
    }
    wait_prompt(&mut p, 15, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn a_limit_hit_halfway_through_collecting_leaves_nothing_behind(w: &World) -> R {
    w.add_planner()?;
    w.add_codex()?;
    std::fs::write(path_in(&w.pids, "planner-limit-late"), "")?;
    let mut p = reviewing(w, &[], "workers-limit-late", &[])?;
    p.send("Don't use codex. swarm splitwork please\r")?;
    p.expect("2 workers keep working", 40, "what goes on after the planner's turn")?;
    w.let_worker_finish("one")?;
    w.let_worker_finish("two")?;
    p.expect("2 workers' finished work is kept, but no model can collect it now", 40, "what becomes of the work")?;
    if p.printed().contains("FAKE CODEX") {
        fail!("codex was ruled out:\n{}", p.screen_tail());
    }
    wait_prompt(&mut p, 15, "the prompt")?;
    p.send("/model asks clear\r")?;
    p.expect("cut short while it collected your workers' work. It goes on with that now", 15, "the rest collected at once")?;
    p.expect("FAKE CODEX", 30, "by another planner")?;
    wait_prompt(&mut p, 15, "the prompt")?;
    quit_with_ctrl_d(&mut p)
}

/// Make every worker record as old as one from before a long weekend.
fn age_the_workers(w: &World) -> R {
    let mut aged = 0;
    for f in std::fs::read_dir(path_in(&w.jev_state(), "workers"))?.flatten().filter(|f| f.path().extension().is_some_and(|x| x == "json")) {
        let mut record: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(f.path())?).unwrap_or_default();
        record["created_ms"] = serde_json::Value::from(record["created_ms"].as_u64().unwrap_or(0) - 90 * 3_600_000);
        std::fs::write(f.path(), record.to_string())?;
        aged += 1;
    }
    if aged != 2 {
        fail!("two workers should be on record, not {aged}");
    }
    Ok(())
}

fn work_finished_before_a_long_weekend_is_there_after_it(w: &World) -> R {
    w.add_planner()?;
    let mut p = Pty::new(w, &[&w.repo], "workers-friday")?;
    prompt_ready(&mut p, 15)?;
    hand_out(&mut p, w)?;
    w.let_worker_finish("one")?;
    p.expect("1 LIVE · 1 TO REVIEW", 20, "the first worker done")?;
    p.send("\x04")?;
    p.wait_exit(10)?;
    w.let_worker_finish("two")?;
    let ended = || std::fs::read_dir(path_in(&path_in(&w.jev_state(), "workers"), "tasks")).is_ok_and(|files| files.flatten().any(|f| std::fs::read_to_string(f.path()).is_ok_and(|t| t.contains("\"ended\":2"))));
    let by = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !ended() {
        if std::time::Instant::now() > by {
            fail!("the second worker never ended");
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    for pid in w.daemons() {
        kill(pid);
    }
    age_the_workers(w)?;
    let mut p = Pty::new(w, &[&w.repo, "-c"], "workers-monday")?;
    p.expect("FAKE COLLECTED", 30, "the collected work")?;
    both_merged(&p, w)?;
    quit_with_ctrl_d(&mut p)
}

fn finished_work_is_collected_with_the_daemon_off_after_it_died(w: &World) -> R {
    w.add_planner()?;
    let mut p = Pty::new(w, &[&w.repo], "workers-gone-off")?;
    prompt_ready(&mut p, 15)?;
    hand_out(&mut p, w)?;
    std::fs::write(path_in(&w.pids, "planner-fails"), "xx")?;
    w.let_worker_finish("one")?;
    w.let_worker_finish("two")?;
    p.expect("Kael tries again after your next message", 40, "the finished work")?;
    p.send("\x04")?;
    p.expect("2 workers finished. Kael collects the work when you open this conversation again: kael -c", 10, "what becomes of it")?;
    p.wait_exit(10)?;
    for pid in w.daemons() {
        kill(pid);
    }
    let mut p = Pty::start(w, &[&w.repo, "-c"], "workers-gone-off-back", Some(w.env(&[("JEV_DELEGATE_DAEMON", Some("off"))])), 100, 30)?;
    p.expect("FAKE COLLECTED", 30, "the collected work")?;
    both_merged(&p, w)?;
    p.settle(1.0)?;
    if p.printed().contains("not merged") {
        fail!("it is all merged:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn workers_are_collected_after_the_daemon_was_switched_off(w: &World) -> R {
    w.add_planner()?;
    let mut p = Pty::new(w, &[&w.repo], "workers-off")?;
    prompt_ready(&mut p, 15)?;
    hand_out(&mut p, w)?;
    p.send("\x04")?;
    p.expect("2 workers are still working. Kael collects the work when you open this conversation again: kael -c", 10, "what becomes of them")?;
    p.wait_exit(10)?;
    let mut p = Pty::start(w, &[&w.repo, "-c"], "workers-off-back", Some(w.env(&[("JEV_DELEGATE_DAEMON", Some("off"))])), 100, 30)?;
    prompt_ready(&mut p, 15)?;
    both_finish(&mut p, w)?;
    quit_with_ctrl_d(&mut p)
}
