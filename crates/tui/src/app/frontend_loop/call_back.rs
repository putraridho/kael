//! Calling a planner back: it hands pieces to workers and ends its turn, the person goes on
//! talking to Kael, and once every piece has ended the planner gets a turn of its own to
//! collect them. The delegate server keeps count ([`worker_tasks_file`]); the loop looks here
//! between turns.

use std::path::Path;

use kael_orchestration::infrastructure::worker_tasks_file as tasks;

use crate::app::screen_state::{App, TeamSpan};

/// What the loop does about the conversation's open pieces between turns.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Next {
    Nothing,
    /// Give this planner (`provider:model`) a turn to collect them.
    CallBack { planner: String, ended: usize },
    /// They ended, but nothing may merge now (plan mode, routing off): say so, once.
    Held(usize),
    /// Their server is gone, and with it what still ran: say so, once. The work of the
    /// `ended` ones is kept.
    Lost { ended: usize },
}

/// Read the open pieces of the app's conversation again.
pub(super) fn read(app: &mut App, state_dir: Option<&Path>) {
    app.open_tasks = state_dir.zip(app.conversation.as_deref()).and_then(|(state, conversation)| tasks::open_tasks(state, conversation));
    if app.open_tasks.is_none() {
        app.held_said = false;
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
pub(super) fn next(app: &mut App, state_dir: Option<&Path>, can_call_back: bool) -> Next {
    let (Some(state), Some(conversation), Some(open)) = (state_dir, app.conversation.clone(), app.open_tasks.clone()) else { return Next::Nothing };
    if !tasks::server_alive(&open) {
        tasks::forget(state, &conversation);
        app.open_tasks = None;
        app.team = None;
        return Next::Lost { ended: open.ended };
    }
    if !open.ready() {
        return Next::Nothing;
    }
    if !can_call_back {
        return if std::mem::replace(&mut app.held_said, true) { Next::Nothing } else { Next::Held(open.ended) };
    }
    if tasks::take_call_back(state, &conversation, &open) { Next::CallBack { planner: open.planner, ended: open.ended } } else { Next::Nothing }
}

/// A turn of the person's ended: a call that came to nothing before (a limit, Esc) may be made
/// again.
pub(super) fn person_had_a_turn(app: &App, state_dir: Option<&Path>) {
    if let (Some(state), Some(conversation)) = (state_dir, app.conversation.as_deref()) {
        tasks::allow_again(state, conversation);
    }
}

/// The team that is done now that a turn ended, for its closing summary: that turn's own, or,
/// when its pieces outlived the turn that handed them out, the team those turns make. `None`
/// while pieces are still open. The turn began at `began_ms` and took `elapsed_ms`.
pub(super) fn team_done(app: &mut App, began_ms: u64, elapsed_ms: u64) -> Option<TeamSpan> {
    let turn = TeamSpan { began_ms, plan_ms: elapsed_ms };
    if app.open_tasks.is_some() {
        app.team.get_or_insert(turn);
        return None;
    }
    Some(app.team.take().map_or(turn, |team| TeamSpan { plan_ms: team.plan_ms + elapsed_ms, ..team }))
}

/// What the person reads when a turn ends and leaves workers running, once for each batch.
pub(super) fn left_running(app: &mut App) -> Option<String> {
    let running = app.open_tasks.as_ref().map_or(0, |open| open.running);
    let said = std::mem::replace(&mut app.running_said, running);
    (running > said).then(|| {
        let (keep, done) = if running == 1 { ("keeps", "it is done") } else { ("keep", "they are done") };
        format!("{} {keep} working. Carry on here: Kael collects the work when {done}.", pieces(running))
    })
}

/// What they read when every piece ended and its planner is called back.
pub(super) fn collecting(ended: usize) -> String {
    format!("{} finished. Kael collects the work now.", pieces(ended))
}

/// Stop every worker of the conversation: what to tell the person, and whether it was done.
pub(super) fn stop(app: &mut App, state_dir: Option<&Path>) -> (String, bool) {
    let running = app.running_workers();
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
    (format!("Stopped {}. Nothing of theirs was merged.", pieces(running)), true)
}

fn pieces(n: usize) -> String {
    if n == 1 { "1 worker".into() } else { format!("{n} workers") }
}

/// What they read when the pieces have ended but cannot be collected yet.
pub(super) fn held(ended: usize, plan_mode: bool) -> String {
    let done = pieces(ended);
    if plan_mode {
        format!("{done} finished. Nothing merges in plan mode: Kael collects the work once you leave it (shift-tab).")
    } else {
        format!("{done} finished. Kael collects the work once routing is on again.")
    }
}

/// What they read when the server that ran the workers is gone.
pub(super) fn lost(ended: usize) -> String {
    let gone = "the workers' background process is gone";
    if ended == 0 {
        format!("{gone}, so they stopped before they finished. Ask again to go on.")
    } else {
        format!("{gone} before their work was collected. What {} finished is kept: ask Kael to merge it, or see /agents.", pieces(ended))
    }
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
        Store { dir: state.join("workers") }.note_tasks("c", &OpenTasks { running, ended, planner: "claude:m".into(), noted_ms, server });
    }

    #[test]
    fn the_planner_is_called_back_once_when_every_worker_ended() {
        let (mut app, state) = at("once", 1, 1, ProcLiveness.me());
        assert_eq!(next(&mut app, Some(&state), true), Next::Nothing, "one still runs");
        note(&state, 0, 2, 2, ProcLiveness.me());
        read(&mut app, Some(&state));
        assert_eq!(next(&mut app, Some(&state), true), Next::CallBack { planner: "claude:m".into(), ended: 2 });
        assert_eq!(next(&mut app, Some(&state), true), Next::Nothing, "a call that came to nothing is not repeated by itself");
        person_had_a_turn(&app, Some(&state));
        assert_eq!(next(&mut app, Some(&state), true), Next::CallBack { planner: "claude:m".into(), ended: 2 });
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn finished_work_waits_while_nothing_may_merge_and_that_is_said_once() {
        let (mut app, state) = at("held", 0, 2, ProcLiveness.me());
        assert_eq!(next(&mut app, Some(&state), false), Next::Held(2));
        assert_eq!(next(&mut app, Some(&state), false), Next::Nothing);
        assert_eq!(next(&mut app, Some(&state), true), Next::CallBack { planner: "claude:m".into(), ended: 2 });
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn workers_whose_server_is_gone_are_said_to_be_lost_once() {
        let (mut app, state) = at("lost", 2, 0, Owner { pid: u32::MAX - 7, start: Some(1) });
        assert_eq!(next(&mut app, Some(&state), true), Next::Lost { ended: 0 });
        read(&mut app, Some(&state));
        assert_eq!(next(&mut app, Some(&state), true), Next::Nothing);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn the_team_is_summed_up_once_from_the_turn_that_started_it() {
        let (mut app, state) = at("since", 1, 0, ProcLiveness.me());
        assert_eq!(team_done(&mut app, 10, 5), None);
        assert_eq!(team_done(&mut app, 20, 7), None, "a turn of the person's meanwhile");
        app.open_tasks = None;
        assert_eq!(team_done(&mut app, 30, 3), Some(TeamSpan { began_ms: 10, plan_ms: 8 }));
        assert_eq!(team_done(&mut app, 40, 4), Some(TeamSpan { began_ms: 40, plan_ms: 4 }));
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
