//! Scenarios: talking to Kael while the workers of an earlier message run.

use super::prelude::*;

pub(super) const SCENARIOS: &[Scenario] = &[
    scenario!(messages_run_while_workers_work_and_their_work_is_collected_by_itself),
    scenario!(esc_twice_stops_the_workers_and_nothing_of_theirs_lands),
    scenario!(finished_work_waits_for_plan_mode_and_survives_leaving_kael),
];

/// Hand the two pieces out; the planner's turn ends while both workers still run.
fn hand_out(p: &mut Pty) -> R {
    p.send("swarm splitwork please\r")?;
    p.expect("FAKE HANDED OUT", 30, "the planner's answer while its workers run")?;
    p.expect("2 workers keep working", 10, "what goes on after the planner's turn")?;
    Ok(())
}

fn in_repo(w: &World, file: &str) -> bool {
    exists(&path_in(&w.repo, file))
}

fn messages_run_while_workers_work_and_their_work_is_collected_by_itself(w: &World) -> R {
    w.add_planner()?;
    let mut p = Pty::new(w, &[&w.repo], "workers")?;
    prompt_ready(&mut p, 15)?;
    hand_out(&mut p)?;
    p.send("hello there\r")?;
    p.expect(ANSWER, 20, "the answer to a message sent while workers run")?;
    let sent = read(&path_in(&w.pids, "prompt.txt"))?;
    if !sent.contains("the first file") || !sent.contains("Do not do them again") {
        fail!("the model should know which pieces are still with workers:\n{sent}");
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
    quit_with_ctrl_d(&mut p)
}

fn finished_work_waits_for_plan_mode_and_survives_leaving_kael(w: &World) -> R {
    w.add_planner()?;
    let mut p = Pty::new(w, &[&w.repo], "workers-plan")?;
    prompt_ready(&mut p, 15)?;
    hand_out(&mut p)?;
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
    p.send("/mode edit\r")?;
    p.expect("FAKE COLLECTED", 40, "the work collected once the conversation is open again")?;
    if !in_repo(w, "one.txt") || !in_repo(w, "two.txt") {
        fail!("both pieces should be merged:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn esc_twice_stops_the_workers_and_nothing_of_theirs_lands(w: &World) -> R {
    w.add_planner()?;
    let mut p = Pty::new(w, &[&w.repo], "workers-stop")?;
    prompt_ready(&mut p, 15)?;
    hand_out(&mut p)?;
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
    if p.printed().contains("process is gone") {
        fail!("they were stopped, not lost:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}
