//! Calling a planner back: it hands pieces to workers and ends its turn, the person goes on
//! talking to Kael, and once every piece has ended the planner gets a turn of its own to
//! collect them. The delegate server keeps count ([`worker_tasks_file`]); the loop looks here
//! between turns.

use std::path::Path;
use std::time::{Duration, Instant};

use kael_approval::domain::mode::Mode;
use kael_orchestration::domain::open_tasks::{OpenTasks, COLLECT_BY_HAND};
use kael_orchestration::domain::worker_part::WorkerState;
use kael_orchestration::infrastructure::worker_tasks_file::{self as tasks, Taken};
use kael_turn::application::engine::{CallBackBlocked, Engine};

use crate::app::screen_state::{App, TeamSpan};

/// What the loop does about the conversation's open pieces between turns.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Next {
    Nothing,
    /// Give their planner a turn to collect them, which this program has taken on.
    CallBack(OpenTasks),
    /// They ended, but cannot be collected now: say so, once.
    Held { ended: usize, why: CallBackBlocked },
    /// Kael called their planner back often enough and it was never done: say this.
    GivenUp(String),
    /// Their server is gone, and with it the ones that still ran: say so.
    Lost { running: usize, kept: usize },
}

/// Read the open pieces of the app's conversation again.
pub(super) fn read(app: &mut App, state_dir: Option<&Path>) {
    app.open_tasks = state_dir.zip(app.conversation.as_deref()).and_then(|(state, conversation)| {
        tasks::note_cut_off(state, conversation);
        tasks::open_tasks(state, conversation)
    });
    if app.open_tasks.as_ref().is_none_or(|open| open.running > 0) {
        app.held_said = None;
    }
    if app.running_workers() == 0 && app.stop_workers_asked.take().is_some() {
        app.notice = None;
    }
}

/// The session moved on to `conversation` (`/new`, `/resume`): what to tell the person about
/// pieces of the one it left, which go on and are collected when it is open again.
pub(super) fn left_behind(app: &mut App, state_dir: Option<&Path>, conversation: Option<&str>) -> Option<String> {
    if app.conversation.as_deref() == conversation {
        return None;
    }
    (app.team, app.running_said, app.held_said, app.collect_again) = (None, 0, None, None);
    app.dismissed_workers.clear();
    let open = app.open_tasks.take()?;
    if let Some((state, left)) = state_dir.zip(app.conversation.as_deref()).filter(|_| open.running == 0) {
        if tasks::given_up(state, left, &open) {
            return Some(format!("{} To merge it, /resume the conversation you left and send: {COLLECT_BY_HAND}", not_merged(open.ended)));
        }
        tasks::allow_again(state, left);
        if self::left(state, left, &open) == 0 {
            return Some("Your workers' work is merged, but not checked to the end. Kael goes on when you /resume the conversation you left.".into());
        }
    }
    let (n, state) = match (open.running, open.ended) {
        (0, ended) => (ended, "finished work for"),
        (1, _) => (1, "is still at work on"),
        (running, _) => (running, "are still at work on"),
    };
    Some(format!("{} {state} the conversation you left. Kael collects the work when you /resume it.", pieces(n)))
}

/// Why the finished pieces cannot be collected now; `None` when they can, or none are finished.
pub(super) fn blocked(engine: &Engine, app: &App) -> Option<CallBackBlocked> {
    let open = app.open_tasks.as_ref().filter(|open| open.ready())?;
    engine.call_back_blocked().or_else(|| engine.no_planner_for(&open.planner, &open.asked))
}

/// How many finished pieces wait to be merged: none when the turn that collected them had merged
/// them all before it was cut short.
fn left(state: &Path, conversation: &str, open: &OpenTasks) -> usize {
    if open.cut_off { tasks::unmerged(state, conversation) } else { open.ended }
}

/// Whether this is the first time `what` is said about these pieces.
fn first_said(app: &mut App, what: &'static str) -> bool {
    app.held_said.replace(what) != Some(what)
}

const GIVEN_UP: &str = "given up";

/// How long auto mode waits before it tries again to collect finished work, after the first try
/// and after the next. In the other modes the person's next message is what it waits for.
const TRY_AGAIN: [(Duration, &str); 2] = [(Duration::from_secs(60), "in a minute"), (Duration::from_secs(300), "in five minutes")];

/// When Kael tries again to collect the pieces after `made` tries that came to nothing: by itself
/// in auto mode, unless the person stopped the last one.
fn try_again(app: &mut App, how: Ended, made: u32) -> &'static str {
    let again = TRY_AGAIN.get(made.saturating_sub(1) as usize).filter(|_| app.mode == Mode::Auto && how != Ended::Stopped);
    app.collect_again = again.map(|(wait, _)| Instant::now() + *wait);
    again.map_or("after your next message is answered", |(_, when)| when)
}

/// The time for the next try has come. It is dropped when auto mode was left meanwhile.
fn try_is_due(app: &mut App, now: Instant) -> bool {
    app.collect_again.take_if(|at| *at <= now).is_some() && app.mode == Mode::Auto
}

/// Decide what to do about the open pieces, taking the call on when it is to be made. Called
/// between turns, with nothing queued: what the person typed goes first.
pub(super) fn next(app: &mut App, state_dir: Option<&Path>, blocked: Option<CallBackBlocked>) -> Next {
    let (Some(state), Some(conversation), Some(open)) = (state_dir, app.conversation.clone(), app.open_tasks.clone()) else { return Next::Nothing };
    if open.running > 0 {
        if tasks::server_alive(&open) {
            return Next::Nothing;
        }
        let kept = tasks::server_gone(state, &conversation, &open);
        read(app, state_dir);
        if app.open_tasks.is_none() {
            app.team = None;
        }
        return Next::Lost { running: open.running - kept, kept };
    }
    if !open.ready() {
        return Next::Nothing;
    }
    if let Some(why) = blocked.filter(|_| !tasks::given_up(state, &conversation, &open)) {
        return if first_said(app, name(&why)) { Next::Held { ended: left(state, &conversation, &open), why } } else { Next::Nothing };
    }
    if try_is_due(app, Instant::now()) {
        tasks::allow_again(state, &conversation);
    }
    match tasks::take_call_back(state, &conversation, &open) {
        Taken::Yes => Next::CallBack(open),
        Taken::NotNow => Next::Nothing,
        Taken::GivenUp if !first_said(app, GIVEN_UP) => Next::Nothing,
        Taken::GivenUp => Next::GivenUp(give_up(app, state, &conversation, open.ended, open.cut_off)),
    }
}

/// How the turn that was to collect the pieces ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ended {
    Answered,
    /// Plan mode stopped it, for nothing merges there.
    Held,
    /// The person stopped it.
    Stopped,
    Failed,
}

impl Ended {
    pub(super) fn of(answered: bool, stopped: bool, held: bool) -> Self {
        match (answered, stopped) {
            (true, _) => Self::Answered,
            (_, true) if held => Self::Held,
            (_, true) => Self::Stopped,
            _ => Self::Failed,
        }
    }
}

/// Whether a collecting turn that ended this way is to go on later from what it did, and by itself:
/// it failed, plan mode stopped it, or the person left the conversation meanwhile.
pub(super) fn goes_on_later(app: &App, how: Ended) -> bool {
    match how {
        Ended::Answered => false,
        Ended::Failed | Ended::Held => true,
        Ended::Stopped => app.leaves_conversation(),
    }
}

/// The turn that was to collect the pieces was cut short: when it had their results already, they are
/// open again, so Kael goes on with what it did not get to.
pub(super) fn failed(app: &mut App, state_dir: Option<&Path>) {
    if let Some((state, conversation)) = state_dir.zip(app.conversation.as_deref()) {
        tasks::call_back_failed(state, conversation);
        read(app, state_dir);
    }
}

/// The turn that was to collect the pieces is over: what to tell the person when they are
/// still not in (a limit, Esc, a planner that did not collect them). `app` has read them again.
/// When they cannot be collected now (`blocked`), Kael goes on once they can. What becomes of them
/// when the person leaves the conversation, [`left_behind`] says.
pub(super) fn call_ended(app: &mut App, state_dir: Option<&Path>, how: Ended, blocked: Option<CallBackBlocked>) -> Option<String> {
    let (state, conversation) = (state_dir?, app.conversation.clone()?);
    app.collect_again = None;
    let made = tasks::call_back_ended(state, &conversation);
    let Some((ended, cut_off)) = app.open_tasks.as_ref().map(|open| (if open.ready() { open.ended } else { 0 }, open.cut_off)) else {
        let unmerged = app.workers.iter().filter(|w| w.state == WorkerState::Done && w.away.is_none()).count();
        return (how != Ended::Answered && unmerged > 0).then(|| format!("Kael stopped before it had dealt with everything: {}", kept(unmerged)));
    };
    if ended == 0 {
        return None;
    }
    let made = made?;
    if made >= tasks::CALL_BACK_TRIES {
        app.held_said = Some(GIVEN_UP);
        return Some(give_up(app, state, &conversation, ended, cut_off));
    }
    if app.leaves_conversation() {
        return None;
    }
    if let Some(why) = blocked {
        tasks::allow_again(state, &conversation);
        app.held_said = Some(name(&why));
        let left = app.open_tasks.as_ref().map_or(ended, |open| left(state, &conversation, open));
        return Some(held(left, &why));
    }
    if how == Ended::Held {
        tasks::allow_again(state, &conversation);
        return None;
    }
    let when = try_again(app, how, made);
    if cut_off && tasks::unmerged(state, &conversation) == 0 {
        return Some(format!("Nothing is left to merge, but Kael has not finished checking your workers' work. It goes on {when}."));
    }
    let whose = if ended == 1 { "worker's" } else { "workers'" };
    Some(format!("The {whose} finished work is kept, but not merged yet. Kael tries again {when}."))
}

fn kept(ended: usize) -> String {
    format!("{} To merge it, send: {COLLECT_BY_HAND}", not_merged(ended))
}

fn whose(ended: usize) -> String {
    format!("{ended} {}", if ended == 1 { "worker's" } else { "workers'" })
}

fn not_merged(ended: usize) -> String {
    format!("{} finished work is kept, not merged.", whose(ended))
}

/// Kael no longer tries to collect the pieces: what they read then. Pieces whose results were
/// handed over before their turn was cut short (`cut_off`) are let go of: a worker's record says whether
/// its work is merged, and nothing else is open.
fn give_up(app: &mut App, state: &Path, conversation: &str, ended: usize, cut_off: bool) -> String {
    if !cut_off {
        return format!("Kael could not collect it: {}", kept(ended));
    }
    let unmerged = tasks::unmerged(state, conversation);
    tasks::forget(state, conversation);
    app.open_tasks = None;
    if unmerged == 0 { NOTHING_TO_MERGE.into() } else { format!("Kael could not finish collecting it: {}", kept(unmerged)) }
}

/// What they read when no finished work waits any more and Kael never got to the end of the turn
/// that collected it.
const NOTHING_TO_MERGE: &str = "Nothing of your workers' is left to merge, but Kael was stopped before it had checked it all. Look at the changes before you rely on them.";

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
/// and took `elapsed_ms`; `collecting` when it was the planner's, called back.
pub(super) fn team_done(app: &mut App, began_ms: u64, elapsed_ms: u64, answered: bool, collecting: bool) -> Option<TeamSpan> {
    let turn = TeamSpan { began_ms, plan_ms: elapsed_ms, more_rounds: false };
    if app.open_tasks.is_some() {
        match &mut app.team {
            Some(team) if collecting => (team.plan_ms, team.more_rounds) = (team.plan_ms + elapsed_ms, true),
            Some(_) => {}
            None => app.team = Some(turn),
        }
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
    let apart = |open: &&OpenTasks| app.workers_outlive_turns && tasks::server_alive(open);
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
        return "Kael was cut short while it collected your workers' work. It goes on with that now.".into();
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
    app.stop_workers_asked = None;
    app.notice = None;
    let kept = if ended == 0 { "Nothing of theirs was merged.".into() } else { kept(ended) };
    (format!("Stopped {}. {kept}", pieces(running)), true)
}

fn pieces(n: usize) -> String {
    if n == 1 { "1 worker".into() } else { format!("{n} workers") }
}

/// What they read when they close Kael while workers run, when finished work waits, or
/// (`cut_off`) while it collects their work.
pub(super) fn on_quit(app: &App, state_dir: Option<&Path>, cut_off: bool) -> Option<String> {
    let (state, conversation) = (state_dir?, app.conversation.as_deref()?);
    let spent = match &app.open_tasks {
        Some(open) => tasks::given_up(state, conversation, open),
        None => tasks::tries(state, conversation) >= tasks::CALL_BACK_TRIES,
    };
    if cut_off && !spent {
        return Some("Kael had not finished collecting your workers' work. It goes on when you open this conversation again: kael -c".into());
    }
    let open = app.open_tasks.as_ref();
    let ended = if cut_off || open.is_some_and(|open| open.cut_off) { tasks::unmerged(state, conversation) } else { open.map_or(0, |open| open.ended) };
    if cut_off || open.is_some_and(|open| open.running == 0) {
        return Some(match (spent, ended) {
            (true, 0) => NOTHING_TO_MERGE.into(),
            (true, _) => format!("{} To merge it, open this conversation again (kael -c) and send: {COLLECT_BY_HAND}", not_merged(ended)),
            (false, 0) => "Your workers' work is merged, but not checked to the end. Kael goes on when you open this conversation again: kael -c".into(),
            (false, _) => format!("{} finished. Kael collects the work when you open this conversation again: kael -c", pieces(ended)),
        });
    }
    let running = app.open_tasks.as_ref().filter(|open| app.workers_outlive_turns && tasks::server_alive(open))?.running;
    let are = if running == 1 { "is" } else { "are" };
    Some(format!("{} {are} still working. Kael collects the work when you open this conversation again: kael -c", pieces(running)))
}

/// A short name for each reason, to tell one from another.
fn name(why: &CallBackBlocked) -> &'static str {
    match why {
        CallBackBlocked::PlanMode => "plan mode",
        CallBackBlocked::RoutingOff => "routing off",
        CallBackBlocked::Uncensored => "uncensored",
        CallBackBlocked::NoTool => "no tool",
        CallBackBlocked::NoPlanner { .. } => "no planner",
    }
}

/// What they read when the pieces have ended but cannot be collected yet (`ended` of them, none
/// when all are merged and only the check is left).
pub(super) fn held(ended: usize, why: &CallBackBlocked) -> String {
    let when = match why {
        CallBackBlocked::NoPlanner { why, asked, pinned } => {
            let mut text = match ended {
                0 => "Your workers' work is merged, but no model can check it to the end now.".to_string(),
                _ => format!("{} finished work is kept, but no model can collect it now.", whose(ended)),
            };
            if let Some(why) = why {
                text.push_str(&format!(" {why}."));
            }
            if let Some(asked) = asked {
                text.push_str(&format!(" {}{} (/model asks clear drops that).", asked[..1].to_uppercase(), &asked[1..]));
            }
            if *pinned {
                text.push_str(" Your /model pin keeps the others from it (/model auto drops that).");
            }
            return format!("{text} Kael goes on by itself once a model can.");
        }
        CallBackBlocked::PlanMode => "Nothing merges in plan mode: Kael collects the work once you leave it (shift-tab).",
        CallBackBlocked::RoutingOff => "Kael collects the work once routing is on again (/provider auto).",
        CallBackBlocked::Uncensored => "Kael collects the work once your messages no longer go to an uncensored model.",
        CallBackBlocked::NoTool => "Kael cannot collect the work: kael-delegate-mcp is missing beside it. Reinstall Kael, then it does.",
    };
    match ended {
        0 => format!("Your workers' work is merged, but not checked to the end. {when}"),
        _ => format!("{} finished. {when}", pieces(ended)),
    }
}

/// What they read when the server that ran the workers is gone: `running` had not finished, and
/// `kept` had, but were still being grilled or waited for the person's answer.
pub(super) fn lost(running: usize, kept: usize) -> String {
    let not_grilled = format!("The finished work of {} is kept, but its grilling did not finish: Kael checks it itself.", pieces(kept));
    match (running, kept) {
        (0, _) => format!("The background process of your workers ended. {not_grilled}"),
        (_, 0) => format!("The background process of your workers ended before {} finished, so that work is lost. Ask again for what is missing.", pieces(running)),
        _ => format!("The background process of your workers ended before {} finished, so that work is lost. {not_grilled} Ask again for what is missing.", pieces(running)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        Store { dir: state.join("workers") }.note_tasks("c", &OpenTasks { running, ended, planner: "claude:m".into(), noted_ms, server, grill: Default::default(), asked: Vec::new(), cut_off: false });
    }

    fn call(app: &App, ended: usize) -> Next {
        let open = app.open_tasks.clone().unwrap();
        assert_eq!((open.planner.as_str(), open.ended), ("claude:m", ended));
        Next::CallBack(open)
    }

    #[test]
    fn the_planner_is_called_back_once_when_every_worker_ended() {
        let (mut app, state) = at("once", 1, 1, ProcLiveness.me());
        assert_eq!(next(&mut app, Some(&state), None), Next::Nothing, "one still runs");
        note(&state, 0, 2, 2, ProcLiveness.me());
        read(&mut app, Some(&state));
        assert_eq!(next(&mut app, Some(&state), None), call(&app, 2));
        assert_eq!(call_ended(&mut app, Some(&state), Ended::Stopped, None).as_deref(), Some("The workers' finished work is kept, but not merged yet. Kael tries again after your next message is answered."));
        assert_eq!(next(&mut app, Some(&state), None), Next::Nothing, "a call that came to nothing is not repeated by itself");
        let mut last = String::new();
        for _ in 0..2 {
            person_was_answered(&app, Some(&state));
            assert_eq!(next(&mut app, Some(&state), None), call(&app, 2));
            last = call_ended(&mut app, Some(&state), Ended::Answered, None).unwrap();
        }
        assert_eq!(last, "Kael could not collect it: 2 workers' finished work is kept, not merged. To merge it, send: swarm, collect the finished work");
        person_was_answered(&app, Some(&state));
        assert_eq!(next(&mut app, Some(&state), None), Next::Nothing, "nor forever, and that was said");
        app.held_said = None;
        assert_eq!(next(&mut app, Some(&state), None), Next::GivenUp(last.clone()), "a conversation opened again says it once");
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn auto_mode_tries_again_by_itself_and_not_forever() {
        let (mut app, state) = at("auto-again", 0, 1, ProcLiveness.me());
        app.mode = Mode::Auto;
        assert_eq!(next(&mut app, Some(&state), None), call(&app, 1));
        for when in ["in a minute", "in five minutes"] {
            let said = call_ended(&mut app, Some(&state), Ended::Failed, None).unwrap();
            assert!(said.ends_with(&format!("Kael tries again {when}.")), "{said}");
            assert_eq!(next(&mut app, Some(&state), None), Next::Nothing, "not at once");
            app.collect_again = Some(Instant::now());
            assert_eq!(next(&mut app, Some(&state), None), call(&app, 1));
        }
        assert!(call_ended(&mut app, Some(&state), Ended::Failed, None).unwrap().starts_with("Kael could not collect it"));
        assert_eq!((app.collect_again, next(&mut app, Some(&state), None)), (None, Next::Nothing));
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_collecting_turn_the_person_stopped_or_another_mode_waits_for_their_message() {
        let (mut app, state) = at("not-again", 0, 1, ProcLiveness.me());
        app.mode = Mode::Auto;
        assert_eq!(next(&mut app, Some(&state), None), call(&app, 1));
        assert!(call_ended(&mut app, Some(&state), Ended::Stopped, None).unwrap().ends_with("after your next message is answered."));
        assert_eq!(app.collect_again, None);
        app.collect_again = Some(Instant::now());
        app.mode = Mode::Ask;
        assert_eq!(next(&mut app, Some(&state), None), Next::Nothing, "auto mode was left");
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn pieces_handed_out_while_collecting_are_new_ones() {
        let (mut app, state) = at("new-ones", 0, 1, ProcLiveness.me());
        assert_eq!(next(&mut app, Some(&state), None), call(&app, 1));
        note(&state, 0, 1, 7, ProcLiveness.me());
        read(&mut app, Some(&state));
        assert_eq!(call_ended(&mut app, Some(&state), Ended::Answered, None), None, "nothing failed");
        assert_eq!(next(&mut app, Some(&state), None), call(&app, 1));
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_call_that_collected_them_says_nothing_more() {
        let (mut app, state) = at("collected", 0, 1, ProcLiveness.me());
        assert_eq!(next(&mut app, Some(&state), None), call(&app, 1));
        note(&state, 0, 0, 3, ProcLiveness.me());
        read(&mut app, Some(&state));
        assert_eq!(call_ended(&mut app, Some(&state), Ended::Answered, None), None);
        app.workers = vec![crate::app::screen_state::WorkerChip { state: WorkerState::Done, ..Default::default() }];
        assert_eq!(call_ended(&mut app, Some(&state), Ended::Answered, None), None, "the planner reported on what is left");
        assert!(call_ended(&mut app, Some(&state), Ended::Stopped, None).unwrap().contains("1 worker's finished work is kept, not merged"), "it was stopped halfway");
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn finished_work_waits_while_it_cannot_be_collected_and_that_is_said_once() {
        let (mut app, state) = at("held", 0, 2, ProcLiveness.me());
        let plan = Some(CallBackBlocked::PlanMode);
        assert_eq!(next(&mut app, Some(&state), plan.clone()), Next::Held { ended: 2, why: CallBackBlocked::PlanMode });
        assert_eq!(next(&mut app, Some(&state), plan), Next::Nothing);
        assert_eq!(next(&mut app, Some(&state), None), call(&app, 2));
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn work_no_model_can_take_now_is_said_once_and_collected_when_one_can() {
        let (mut app, state) = at("no-planner", 0, 2, ProcLiveness.me());
        let none = |why: &str| Some(CallBackBlocked::NoPlanner { why: Some(why.into()), asked: Some("you asked not to use codex".into()), pinned: false });
        assert_eq!(next(&mut app, Some(&state), None), call(&app, 2));
        let said = call_ended(&mut app, Some(&state), Ended::Stopped, none("claude: hit its usage limit (cooling down for 23h)")).unwrap();
        assert_eq!(said, "2 workers' finished work is kept, but no model can collect it now. claude: hit its usage limit (cooling down for 23h). You asked not to use codex (/model asks clear drops that). Kael goes on by itself once a model can.");
        for _ in 0..5 {
            assert_eq!(next(&mut app, Some(&state), none("22h")), Next::Nothing, "it was said, and waiting costs no try");
            person_was_answered(&app, Some(&state));
        }
        assert!(matches!(next(&mut app, Some(&state), Some(CallBackBlocked::PlanMode)), Next::Held { .. }), "another reason is said");
        assert_eq!(next(&mut app, Some(&state), None), call(&app, 2), "with no message from them");
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_dead_server_loses_what_ran_and_what_finished_is_still_collected() {
        let gone = Owner { pid: u32::MAX - 7, start: Some(1) };
        let (mut app, state) = at("lost", 2, 0, gone.clone());
        assert_eq!(next(&mut app, Some(&state), None), Next::Lost { running: 2, kept: 0 });
        assert_eq!(next(&mut app, Some(&state), None), Next::Nothing);
        note(&state, 1, 1, 5, gone);
        read(&mut app, Some(&state));
        assert_eq!(next(&mut app, Some(&state), None), Next::Lost { running: 1, kept: 0 });
        assert_eq!(next(&mut app, Some(&state), None), call(&app, 1));
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn what_a_dead_server_was_still_grilling_is_kept_and_collected() {
        let gone = Owner { pid: u32::MAX - 7, start: Some(1) };
        let (mut app, state) = at("lost-grilling", 2, 0, gone.clone());
        let saved = |id: &str, grilling: bool| kael_orchestration::domain::worker::Saved {
            worker_id: id.into(), path: state.join(id), repo: state.clone(), provider: "claude".into(), model: "m".into(), created_ms: 1, running: true, grilling,
            shown: Default::default(), covered: Default::default(), merged: Default::default(), owner: Some(gone.clone()), conversation: app.conversation.clone(), part: Default::default(),
        };
        let store = kael_orchestration::infrastructure::worker_file::Store { dir: state.join("workers") };
        store.save(&saved("w1-1", true));
        store.save(&saved("w1-2", false));
        assert_eq!(next(&mut app, Some(&state), None), Next::Lost { running: 1, kept: 1 });
        assert_eq!(next(&mut app, Some(&state), None), call(&app, 1), "collected like any finished piece");
        assert!(lost(1, 1).contains("before 1 worker finished, so that work is lost. The finished work of 1 worker is kept"));
        assert!(!lost(0, 2).contains("lost") && lost(0, 2).contains("2 workers is kept, but its grilling did not finish"));
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn work_cut_off_for_the_last_time_is_let_go_of_with_what_is_true_of_it() {
        let (mut app, state) = at("cut-off", 0, 0, ProcLiveness.me());
        let cut_off = |app: &mut App| {
            Store { dir: state.join("workers") }.note_tasks("c", &OpenTasks { running: 0, ended: 2, planner: "claude:m".into(), noted_ms: 1, server: ProcLiveness.me(), grill: Default::default(), asked: Vec::new(), cut_off: true });
            read(app, Some(&state));
        };
        cut_off(&mut app);
        for _ in 0..2 {
            assert_eq!(next(&mut app, Some(&state), None), call(&app, 2));
            assert!(call_ended(&mut app, Some(&state), Ended::Stopped, None).unwrap().starts_with("Nothing is left to merge, but"));
            person_was_answered(&app, Some(&state));
        }
        assert!(on_quit(&app, Some(&state), false).unwrap().contains("not checked to the end. Kael goes on when you open"));
        assert!(matches!(next(&mut app, Some(&state), None), Next::CallBack(_)));
        assert_eq!(on_quit(&app, Some(&state), true).as_deref(), Some(NOTHING_TO_MERGE), "nothing goes on after the last try");
        assert_eq!(call_ended(&mut app, Some(&state), Ended::Stopped, None).as_deref(), Some(NOTHING_TO_MERGE));
        read(&mut app, Some(&state));
        assert_eq!((app.open_tasks.clone(), next(&mut app, Some(&state), None)), (None, Next::Nothing), "and it is said once");
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn what_kael_gave_up_on_is_not_promised_when_they_quit() {
        let (mut app, state) = at("quit", 0, 2, ProcLiveness.me());
        assert_eq!(on_quit(&app, Some(&state), false).as_deref(), Some("2 workers finished. Kael collects the work when you open this conversation again: kael -c"));
        for _ in 0..tasks::CALL_BACK_TRIES {
            assert_eq!(next(&mut app, Some(&state), None), call(&app, 2));
            call_ended(&mut app, Some(&state), Ended::Stopped, None);
            person_was_answered(&app, Some(&state));
        }
        let text = on_quit(&app, Some(&state), false).unwrap();
        assert_eq!(text, "2 workers' finished work is kept, not merged. To merge it, open this conversation again (kael -c) and send: swarm, collect the finished work");
        note(&state, 1, 1, 8, ProcLiveness.me());
        read(&mut app, Some(&state));
        note(&state, 0, 2, 9, ProcLiveness.me());
        read(&mut app, Some(&state));
        assert_eq!(next(&mut app, Some(&state), Some(CallBackBlocked::PlanMode)), Next::Held { ended: 2, why: CallBackBlocked::PlanMode }, "a new batch is told of again");
        assert!(on_quit(&app, Some(&state), false).unwrap().starts_with("2 workers finished. Kael collects"), "and Kael collects it");
        note(&state, 0, 0, 10, ProcLiveness.me());
        read(&mut app, Some(&state));
        assert_eq!(on_quit(&app, Some(&state), false), None);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn stopping_says_what_becomes_of_finished_work() {
        let (mut app, state) = at("stop", 2, 0, ProcLiveness.me());
        assert_eq!(stop(&mut app, Some(&state)), ("Stopped 2 workers. Nothing of theirs was merged.".into(), true));
        read(&mut app, Some(&state));
        assert_eq!(app.open_tasks, None);
        app.open_tasks = Some(OpenTasks { running: 1, ended: 1, planner: String::new(), noted_ms: 1, server: ProcLiveness.me(), grill: Default::default(), asked: Vec::new(), cut_off: false });
        assert!(stop(&mut app, Some(&state)).0.starts_with("Stopped 1 worker. 1 worker's finished work is kept, not merged."));
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn the_team_is_summed_up_once_from_the_turn_that_started_it() {
        let (mut app, state) = at("since", 1, 0, ProcLiveness.me());
        assert_eq!(team_done(&mut app, 10, 5, true, false), None);
        assert_eq!(team_done(&mut app, 20, 7, true, false), None, "a turn of the person's meanwhile");
        app.open_tasks = None;
        assert_eq!(team_done(&mut app, 30, 3, true, true), Some(TeamSpan { began_ms: 10, plan_ms: 8, more_rounds: false }));
        assert_eq!(team_done(&mut app, 40, 4, true, false), Some(TeamSpan { began_ms: 40, plan_ms: 4, more_rounds: false }));
        assert_eq!(team_done(&mut app, 50, 5, false, false), None, "a stopped turn finished no team");
        read(&mut app, Some(&state));
        assert_eq!(team_done(&mut app, 60, 6, true, false), None);
        assert_eq!(team_done(&mut app, 70, 7, true, true), None, "it handed out one more");
        app.open_tasks = None;
        assert_eq!(team_done(&mut app, 80, 8, true, true), Some(TeamSpan { began_ms: 60, plan_ms: 21, more_rounds: true }));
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
        let at_work = Some(&*state);
        assert_eq!(left_behind(&mut app, at_work, Some("c")), None, "still the same conversation");
        assert_eq!(left_behind(&mut app, at_work, None).as_deref(), Some("2 workers are still at work on the conversation you left. Kael collects the work when you /resume it."));
        app.conversation = None;
        assert_eq!(left_behind(&mut app, at_work, Some("d")), None, "said once, and nothing is open there");
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_collecting_turn_that_plan_mode_stopped_goes_on_once_the_person_leaves_it() {
        let (mut app, state) = at("plan-meanwhile", 0, 2, ProcLiveness.me());
        let plan = Some(CallBackBlocked::PlanMode);
        assert_eq!(next(&mut app, Some(&state), None), call(&app, 2));
        assert!(goes_on_later(&app, Ended::Held) && !goes_on_later(&app, Ended::Stopped), "Esc is the person's word");
        let said = call_ended(&mut app, Some(&state), Ended::Held, plan.clone());
        assert_eq!(said.as_deref(), Some("2 workers finished. Nothing merges in plan mode: Kael collects the work once you leave it (shift-tab)."));
        assert_eq!(next(&mut app, Some(&state), plan), Next::Nothing, "it was said");
        assert_eq!(next(&mut app, Some(&state), None), call(&app, 2));
        assert_eq!(call_ended(&mut app, Some(&state), Ended::Held, None), None, "they had left plan mode before the turn stopped");
        assert_eq!(next(&mut app, Some(&state), None), call(&app, 2), "so it goes on at once");
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_conversation_left_while_kael_collects_goes_on_when_it_is_open_again() {
        let (mut app, state) = at("left-meanwhile", 0, 2, ProcLiveness.me());
        for _ in 1..tasks::CALL_BACK_TRIES {
            assert_eq!(next(&mut app, Some(&state), None), call(&app, 2));
            app.after_stop.push_back("/new".into());
            assert!(goes_on_later(&app, Ended::Stopped));
            assert_eq!(call_ended(&mut app, Some(&state), Ended::Stopped, None), None, "the line about the conversation they left says it");
            app.after_stop.clear();
            assert_eq!(left_behind(&mut app, Some(&state), None).as_deref(), Some("2 workers finished work for the conversation you left. Kael collects the work when you /resume it."));
            read(&mut app, Some(&state));
        }
        assert_eq!(next(&mut app, Some(&state), None), call(&app, 2));
        call_ended(&mut app, Some(&state), Ended::Stopped, None);
        let said = left_behind(&mut app, Some(&state), None).unwrap();
        assert_eq!(said, "2 workers' finished work is kept, not merged. To merge it, /resume the conversation you left and send: swarm, collect the finished work");
        let _ = std::fs::remove_dir_all(&state);
    }
}
