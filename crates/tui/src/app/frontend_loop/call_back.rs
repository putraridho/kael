//! Calling a planner back: it hands pieces to workers and ends its turn, the person goes on
//! talking to Kael, and once every piece has ended the planner gets a turn of its own to
//! collect them. The delegate server keeps count ([`worker_tasks_file`]); the loop looks here
//! between turns.

use std::path::Path;

use kael_orchestration::domain::worker_part::WorkerState;
use kael_orchestration::infrastructure::worker_tasks_file::{self as tasks, Taken};
use kael_turn::application::engine::CallBackBlocked;

use crate::app::screen_state::{App, TeamSpan};

/// What the loop does about the conversation's open pieces between turns.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Next {
    Nothing,
    /// Give this planner (`provider:model`) a turn to collect them.
    CallBack { planner: String, ended: usize, cut_off: bool },
    /// They ended, but cannot be collected now: say so, once.
    Held { ended: usize, why: CallBackBlocked },
    /// Kael called their planner back often enough and they are still not collected: say so.
    GivenUp { ended: usize },
    /// Their server is gone, and with it the ones that still ran: say so.
    Lost { running: usize },
}

/// Read the open pieces of the app's conversation again.
pub(super) fn read(app: &mut App, state_dir: Option<&Path>) {
    app.open_tasks = state_dir.zip(app.conversation.as_deref()).and_then(|(state, conversation)| {
        tasks::note_cut_off(state, conversation);
        tasks::open_tasks(state, conversation)
    });
    if app.open_tasks.is_none() {
        app.held_said = false;
    }
    if app.running_workers() == 0 && app.stop_workers_asked.take().is_some() {
        app.notice = None;
    }
}

/// The session moved on to `conversation` (`/new`, `/resume`): what to tell the person about
/// pieces of the one it left, which go on and are collected when it is open again.
pub(super) fn left_behind(app: &mut App, conversation: Option<&str>) -> Option<String> {
    if app.conversation.as_deref() == conversation {
        return None;
    }
    (app.team, app.running_said, app.held_said) = (None, 0, false);
    let open = app.open_tasks.take()?;
    let (n, state) = if open.running > 0 { (open.running, "still at work on") } else { (open.ended, "done with") };
    Some(format!("{} {} {state} the conversation you left. Kael collects the work when you /resume it.", pieces(n), if n == 1 { "is" } else { "are" }))
}

/// Decide what to do about the open pieces, taking the call on when it is to be made. Called
/// between turns, with nothing queued: what the person typed goes first.
pub(super) fn next(app: &mut App, state_dir: Option<&Path>, blocked: Option<CallBackBlocked>) -> Next {
    let (Some(state), Some(conversation), Some(open)) = (state_dir, app.conversation.clone(), app.open_tasks.clone()) else { return Next::Nothing };
    if open.running > 0 {
        if tasks::server_alive(&open) {
            return Next::Nothing;
        }
        tasks::server_gone(state, &conversation, &open);
        read(app, state_dir);
        if app.open_tasks.is_none() {
            app.team = None;
        }
        return Next::Lost { running: open.running };
    }
    if !open.ready() {
        return Next::Nothing;
    }
    if let Some(why) = blocked {
        return if std::mem::replace(&mut app.held_said, true) { Next::Nothing } else { Next::Held { ended: open.ended, why } };
    }
    match tasks::take_call_back(state, &conversation, &open) {
        Taken::Yes => Next::CallBack { planner: open.planner, ended: open.ended, cut_off: open.cut_off },
        Taken::NotNow => Next::Nothing,
        Taken::GivenUp if std::mem::replace(&mut app.held_said, true) => Next::Nothing,
        Taken::GivenUp => Next::GivenUp { ended: open.ended },
    }
}

/// The turn that was to collect the pieces is over: what to tell the person when they are
/// still not in (a limit, Esc, a planner that did not collect them). `app` has read them again.
pub(super) fn call_ended(app: &mut App, state_dir: Option<&Path>, answered: bool) -> Option<String> {
    let tries = tasks::call_back_ended(state_dir?, app.conversation.as_deref()?);
    let Some(ended) = app.open_tasks.as_ref().map(|open| if open.ready() { open.ended } else { 0 }) else {
        let unmerged = app.workers.iter().filter(|w| w.state == WorkerState::Done && w.away.is_none()).count();
        return (!answered && unmerged > 0).then(|| format!("Kael stopped before it had dealt with everything: {}", kept(unmerged)));
    };
    if ended == 0 {
        return None;
    }
    if tries.is_some_and(|tries| tries >= tasks::CALL_BACK_TRIES) {
        app.held_said = true;
        return Some(given_up(ended));
    }
    let whose = if ended == 1 { "worker's" } else { "workers'" };
    Some(format!("The {whose} finished work is kept, but not merged yet. Kael tries again after your next message is answered."))
}

fn kept(ended: usize) -> String {
    let whose = if ended == 1 { "worker's" } else { "workers'" };
    format!("{ended} {whose} finished work is kept, not merged. To merge it, send: swarm, collect the finished work")
}

/// What they read when Kael no longer tries to collect the pieces.
pub(super) fn given_up(ended: usize) -> String {
    format!("Kael could not collect it: {}", kept(ended))
}

/// A message of the person's was answered: a call that came to nothing before (a limit, Esc) may
/// be made again.
pub(super) fn person_was_answered(app: &App, state_dir: Option<&Path>) {
    if let (Some(state), Some(conversation)) = (state_dir, app.conversation.as_deref()) {
        tasks::allow_again(state, conversation);
    }
}

/// The team that is done now that a turn ended, for its closing summary: that turn's own, or,
/// when its pieces outlived the turn that handed them out, the team those turns make. `None`
/// while pieces are still open, and for a turn that did not answer. The turn began at `began_ms`
/// and took `elapsed_ms`.
pub(super) fn team_done(app: &mut App, began_ms: u64, elapsed_ms: u64, answered: bool) -> Option<TeamSpan> {
    let turn = TeamSpan { began_ms, plan_ms: elapsed_ms };
    if app.open_tasks.is_some() {
        app.team.get_or_insert(turn);
        return None;
    }
    if !answered {
        app.team = None;
        return None;
    }
    Some(app.team.take().map_or(turn, |team| TeamSpan { plan_ms: team.plan_ms + elapsed_ms, ..team }))
}

/// What the person reads when a turn ends and leaves workers running, once for each batch.
pub(super) fn left_running(app: &mut App) -> Option<String> {
    let apart = |open: &&kael_orchestration::domain::open_tasks::OpenTasks| app.workers_outlive_turns && tasks::server_alive(open);
    let running = app.open_tasks.as_ref().filter(apart).map_or(0, |open| open.running);
    let said = std::mem::replace(&mut app.running_said, running);
    (running > said).then(|| {
        let (keep, done) = if running == 1 { ("keeps", "it is done") } else { ("keep", "they are done") };
        format!("{} {keep} working. Carry on here: Kael collects the work when {done}.", pieces(running))
    })
}

/// What they read when every piece ended and its planner is called back.
pub(super) fn collecting(ended: usize, cut_off: bool) -> String {
    if cut_off {
        return "Kael was closed while it collected your workers' work. It goes on with that now.".into();
    }
    format!("{} finished. Kael collects the work now.", pieces(ended))
}

/// Stop every worker of the conversation: what to tell the person, and whether it was done.
pub(super) fn stop(app: &mut App, state_dir: Option<&Path>) -> (String, bool) {
    let running = app.running_workers();
    let ended = app.open_tasks.as_ref().map_or(0, |open| open.ended);
    let asked = match (state_dir, app.conversation.as_deref()) {
        (Some(state), Some(conversation)) => tasks::stop(state, conversation).map_err(|e| e.to_string()),
        _ => Err("this conversation keeps no state".into()),
    };
    if let Err(why) = asked {
        return (format!("could not stop the workers: {why}"), false);
    }
    app.open_tasks = None;
    app.team = None;
    app.running_said = 0;
    let kept = if ended == 0 { "Nothing of theirs was merged.".into() } else { kept(ended) };
    (format!("Stopped {}. {kept}", pieces(running)), true)
}

fn pieces(n: usize) -> String {
    if n == 1 { "1 worker".into() } else { format!("{n} workers") }
}

/// What they read when they close Kael while workers run, or (`cut_off`) while it collects their
/// work.
pub(super) fn on_quit(app: &App, cut_off: bool) -> Option<String> {
    if cut_off {
        return Some("Kael had not finished collecting your workers' work. It goes on when you open this conversation again: kael -c".into());
    }
    let open = app.open_tasks.as_ref().filter(|open| app.workers_outlive_turns && tasks::server_alive(open))?;
    let (n, what) = if open.running > 0 { (open.running, "still working") } else { (open.ended, "finished") };
    Some(format!("{} {} {what}. Kael collects the work when you open this conversation again: kael -c", pieces(n), if n == 1 { "is" } else { "are" }))
}

/// What they read when the pieces have ended but cannot be collected yet.
pub(super) fn held(ended: usize, why: CallBackBlocked) -> String {
    let when = match why {
        CallBackBlocked::PlanMode => "Nothing merges in plan mode: Kael collects the work once you leave it (shift-tab).",
        CallBackBlocked::RoutingOff => "Kael collects the work once routing is on again (/provider auto).",
        CallBackBlocked::Uncensored => "Kael collects the work once your messages no longer go to an uncensored model.",
        CallBackBlocked::NoTool => "Kael cannot collect the work: kael-delegate-mcp is missing beside it. Reinstall Kael, then it does.",
    };
    format!("{} finished. {when}", pieces(ended))
}

/// What they read when the server that ran the workers is gone.
pub(super) fn lost(running: usize) -> String {
    format!("The background process of your workers ended before {} finished, so that work is lost. Ask again for what is missing.", pieces(running))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_orchestration::domain::open_tasks::OpenTasks;
    use kael_orchestration::application::ports::{Liveness as _, Records as _};
    use kael_orchestration::domain::worker::Owner;
    use kael_orchestration::infrastructure::process_liveness::ProcLiveness;
    use kael_orchestration::infrastructure::worker_file::Store;

    fn at(name: &str, running: usize, ended: usize, server: Owner) -> (App, std::path::PathBuf) {
        let state = kael_testkit::scratch_dir::unique_scratch_dir("call-back", name);
        note(&state, running, ended, 1, server);
        let mut app = crate::app::screen_state::tests_support::app_for_view();
        app.conversation = Some("c".into());
        read(&mut app, Some(&state));
        (app, state)
    }

    fn note(state: &Path, running: usize, ended: usize, noted_ms: u64, server: Owner) {
        Store { dir: state.join("workers") }.note_tasks("c", &OpenTasks { running, ended, planner: "claude:m".into(), noted_ms, server, cut_off: false });
    }

    fn call(ended: usize) -> Next {
        Next::CallBack { planner: "claude:m".into(), ended, cut_off: false }
    }

    #[test]
    fn the_planner_is_called_back_once_when_every_worker_ended() {
        let (mut app, state) = at("once", 1, 1, ProcLiveness.me());
        assert_eq!(next(&mut app, Some(&state), None), Next::Nothing, "one still runs");
        note(&state, 0, 2, 2, ProcLiveness.me());
        read(&mut app, Some(&state));
        assert_eq!(next(&mut app, Some(&state), None), call(2));
        assert_eq!(call_ended(&mut app, Some(&state), false).as_deref(), Some("The workers' finished work is kept, but not merged yet. Kael tries again after your next message is answered."));
        assert_eq!(next(&mut app, Some(&state), None), Next::Nothing, "a call that came to nothing is not repeated by itself");
        let mut last = String::new();
        for _ in 0..2 {
            person_was_answered(&app, Some(&state));
            assert_eq!(next(&mut app, Some(&state), None), call(2));
            last = call_ended(&mut app, Some(&state), true).unwrap();
        }
        assert_eq!(last, "Kael could not collect it: 2 workers' finished work is kept, not merged. To merge it, send: swarm, collect the finished work");
        person_was_answered(&app, Some(&state));
        assert_eq!(next(&mut app, Some(&state), None), Next::Nothing, "nor forever, and that was said");
        app.held_said = false;
        assert_eq!(next(&mut app, Some(&state), None), Next::GivenUp { ended: 2 }, "a conversation opened again says it once");
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_call_that_collected_them_says_nothing_more() {
        let (mut app, state) = at("collected", 0, 1, ProcLiveness.me());
        assert_eq!(next(&mut app, Some(&state), None), call(1));
        note(&state, 0, 0, 3, ProcLiveness.me());
        read(&mut app, Some(&state));
        assert_eq!(call_ended(&mut app, Some(&state), true), None);
        app.workers = vec![crate::app::screen_state::WorkerChip { state: WorkerState::Done, ..Default::default() }];
        assert_eq!(call_ended(&mut app, Some(&state), true), None, "the planner reported on what is left");
        assert!(call_ended(&mut app, Some(&state), false).unwrap().contains("1 worker's finished work is kept, not merged"), "it was stopped halfway");
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn finished_work_waits_while_it_cannot_be_collected_and_that_is_said_once() {
        let (mut app, state) = at("held", 0, 2, ProcLiveness.me());
        let plan = Some(CallBackBlocked::PlanMode);
        assert_eq!(next(&mut app, Some(&state), plan), Next::Held { ended: 2, why: CallBackBlocked::PlanMode });
        assert_eq!(next(&mut app, Some(&state), plan), Next::Nothing);
        assert_eq!(next(&mut app, Some(&state), None), call(2));
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_dead_server_loses_what_ran_and_what_finished_is_still_collected() {
        let gone = Owner { pid: u32::MAX - 7, start: Some(1) };
        let (mut app, state) = at("lost", 2, 0, gone.clone());
        assert_eq!(next(&mut app, Some(&state), None), Next::Lost { running: 2 });
        assert_eq!(next(&mut app, Some(&state), None), Next::Nothing);
        note(&state, 1, 1, 5, gone);
        read(&mut app, Some(&state));
        assert_eq!(next(&mut app, Some(&state), None), Next::Lost { running: 1 });
        assert_eq!(next(&mut app, Some(&state), None), call(1));
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn stopping_says_what_becomes_of_finished_work() {
        let (mut app, state) = at("stop", 2, 0, ProcLiveness.me());
        assert_eq!(stop(&mut app, Some(&state)), ("Stopped 2 workers. Nothing of theirs was merged.".into(), true));
        read(&mut app, Some(&state));
        assert_eq!(app.open_tasks, None);
        app.open_tasks = Some(OpenTasks { running: 1, ended: 1, planner: String::new(), noted_ms: 1, server: ProcLiveness.me(), cut_off: false });
        assert!(stop(&mut app, Some(&state)).0.starts_with("Stopped 1 worker. 1 worker's finished work is kept, not merged."));
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn the_team_is_summed_up_once_from_the_turn_that_started_it() {
        let (mut app, state) = at("since", 1, 0, ProcLiveness.me());
        assert_eq!(team_done(&mut app, 10, 5, true), None);
        assert_eq!(team_done(&mut app, 20, 7, true), None, "a turn of the person's meanwhile");
        app.open_tasks = None;
        assert_eq!(team_done(&mut app, 30, 3, true), Some(TeamSpan { began_ms: 10, plan_ms: 8 }));
        assert_eq!(team_done(&mut app, 40, 4, true), Some(TeamSpan { began_ms: 40, plan_ms: 4 }));
        assert_eq!(team_done(&mut app, 50, 5, false), None, "a stopped turn finished no team");
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn running_workers_are_mentioned_once_a_batch() {
        let (mut app, state) = at("said", 1, 0, ProcLiveness.me());
        assert_eq!(left_running(&mut app).as_deref(), Some("1 worker keeps working. Carry on here: Kael collects the work when it is done."));
        assert_eq!(left_running(&mut app), None);
        app.open_tasks.as_mut().unwrap().running = 3;
        assert!(left_running(&mut app).unwrap().starts_with("3 workers keep working"));
        app.open_tasks.as_mut().unwrap().running = 2;
        assert_eq!(left_running(&mut app), None, "one of them ended");
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn leaving_a_conversation_says_what_becomes_of_its_workers() {
        let (mut app, state) = at("left", 2, 0, ProcLiveness.me());
        assert_eq!(left_behind(&mut app, Some("c")), None, "still the same conversation");
        assert_eq!(left_behind(&mut app, None).as_deref(), Some("2 workers are still at work on the conversation you left. Kael collects the work when you /resume it."));
        app.conversation = None;
        assert_eq!(left_behind(&mut app, Some("d")), None, "said once, and nothing is open there");
        let _ = std::fs::remove_dir_all(&state);
    }
}
