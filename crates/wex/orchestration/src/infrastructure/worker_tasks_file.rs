//! The open pieces of each conversation in `<state dir>/workers/tasks/<conversation>`: the
//! delegate server writes how many run and how many ended, and Kael reads it to call the
//! planner back, once, when all of them have ended.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::application::ports::Liveness;
use crate::domain::grilling::GrillMode;
use crate::domain::open_tasks::OpenTasks;
use crate::domain::worker::{Owner, Saved};
use crate::domain::leave::conversation_file_name;
use crate::infrastructure::worker_file::Store;

fn file(workers: &Path, conversation: &str, ext: &str) -> PathBuf {
    workers.join("tasks").join(format!("{}.{ext}", conversation_file_name(conversation)))
}

/// Write `tasks` down under the `workers` folder, or take the file away when there are none. A
/// server that has none says nothing of the ones that another live server still holds.
pub(crate) fn note(workers: &Path, conversation: &str, tasks: &OpenTasks) {
    let path = file(workers, conversation, "json");
    if tasks.running == 0 && tasks.ended == 0 {
        let held = std::fs::read_to_string(&path).ok().and_then(|text| parse(&text));
        if held.is_some_and(|held| !held.cut_off && held.server != tasks.server && server_alive(&held)) {
            return;
        }
        let _ = std::fs::remove_file(path);
        if !claim_of(workers, conversation).is_some_and(|c| c.calling) {
            let _ = std::fs::remove_file(file(workers, conversation, "called"));
        }
        return;
    }
    let wire = json!({
        "running": tasks.running, "ended": tasks.ended, "planner": tasks.planner, "asked": tasks.asked, "grill": tasks.grill.as_arg(), "noted_ms": tasks.noted_ms,
        "pid": tasks.server.pid, "start": tasks.server.start, "cut_off": tasks.cut_off,
    });
    let tmp = path.with_extension("tmp");
    if std::fs::create_dir_all(workers.join("tasks")).is_ok() && std::fs::write(&tmp, wire.to_string()).is_ok() && std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

fn parse(text: &str) -> Option<OpenTasks> {
    let v: Value = serde_json::from_str(text).ok()?;
    let count = |key: &str| v.get(key).and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok());
    Some(OpenTasks {
        running: count("running")?,
        ended: count("ended")?,
        planner: v.get("planner").and_then(Value::as_str).unwrap_or_default().to_string(),
        grill: GrillMode::from_arg(v.get("grill").and_then(Value::as_str).unwrap_or_default()),
        asked: v.get("asked").and_then(|a| serde_json::from_value(a.clone()).ok()).unwrap_or_default(),
        noted_ms: v.get("noted_ms").and_then(Value::as_u64).unwrap_or(0),
        server: Owner { pid: u32::try_from(v.get("pid")?.as_u64()?).ok()?, start: v.get("start").and_then(Value::as_u64) },
        cut_off: v.get("cut_off").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// The open pieces of `conversation` under `state_dir`; `None` when there are none, or when
/// the person stopped them ([`stop`]).
pub fn open_tasks(state_dir: &Path, conversation: &str) -> Option<OpenTasks> {
    if file(&state_dir.join("workers"), conversation, "stop").exists() {
        return None;
    }
    parse(&std::fs::read_to_string(file(&state_dir.join("workers"), conversation, "json")).ok()?)
}

/// Ask the delegate server to stop every piece of `conversation` that still runs and to forget
/// the ones that ended: their work stays in the worker list, to merge or discard by hand.
pub fn stop(state_dir: &Path, conversation: &str) -> std::io::Result<()> {
    let workers = state_dir.join("workers");
    std::fs::create_dir_all(workers.join("tasks"))?;
    std::fs::write(file(&workers, conversation, "stop"), "")
}

/// The server's side of [`stop`]: `true` once for each time it was asked.
pub(crate) fn take_stop(workers: &Path, conversation: &str) -> bool {
    std::fs::remove_file(file(workers, conversation, "stop")).is_ok()
}

/// Whether the server that runs `tasks` is still there; without it they are lost.
pub fn server_alive(tasks: &OpenTasks) -> bool {
    super::process_liveness::ProcLiveness.alive(&tasks.server)
}

/// The server of `conversation`'s pieces is gone: the ones that ran are lost, and the ones that
/// ended (`tasks.ended`) are still to be collected, by the next server, from the saved records.
/// So are those whose grilling it did not finish, and this says how many they are.
pub fn server_gone(state_dir: &Path, conversation: &str, tasks: &OpenTasks) -> usize {
    use crate::application::ports::Records as _;
    let workers = state_dir.join("workers");
    let of_it = |s: &Saved| s.grilling && !s.running && s.conversation.as_deref() == Some(conversation) && s.owner.as_ref() == Some(&tasks.server);
    let kept = Store { dir: workers.clone() }.load().iter().filter(|s| of_it(s)).count().min(tasks.running);
    note(&workers, conversation, &OpenTasks { running: 0, ended: tasks.ended + kept, ..tasks.clone() });
    kept
}

/// How many times Kael calls a planner back for the same pieces before it leaves them.
pub const CALL_BACK_TRIES: u32 = 3;

/// Who calls the planner back for a conversation's pieces, as `<conversation>.called` holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Claim {
    /// The count of the pieces it is for ([`OpenTasks::noted_ms`]).
    noted_ms: u64,
    pid: u32,
    start: Option<u64>,
    /// The call is being made, or was when its program ended.
    calling: bool,
    /// Who is called, without which models, and for how many pieces: what it takes to go on with a call cut off.
    planner: String,
    #[serde(default)]
    asked: Vec<String>,
    #[serde(default)]
    grill: String,
    ended: usize,
    tries: u32,
    /// The person has had an answer since: a call that came to nothing may be made again.
    again: bool,
}

fn claim_of(workers: &Path, conversation: &str) -> Option<Claim> {
    serde_json::from_str(&std::fs::read_to_string(file(workers, conversation, "called")).ok()?).ok()
}

/// Change the claim on `conversation`'s pieces, one program at a time.
fn with_claim<T>(state_dir: &Path, conversation: &str, change: impl FnOnce(Option<Claim>) -> (Option<Claim>, T)) -> Option<T> {
    let workers = state_dir.join("workers");
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(workers.join("tasks").join("call-back.lock")).ok()?;
    lock.lock().ok()?;
    let path = file(&workers, conversation, "called");
    let claim = claim_of(&workers, conversation);
    let (next, out) = change(claim);
    if let Some(next) = next {
        std::fs::write(&path, serde_json::to_string(&next).ok()?).ok()?;
    }
    Some(out)
}

/// What came of asking to call a planner back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taken {
    /// This program makes the call.
    Yes,
    /// Another one makes it, a turn of the conversation runs in another terminal, or the last
    /// call came to nothing and the person had no answer since.
    NotNow,
    /// It was made [`CALL_BACK_TRIES`] times and came to nothing.
    GivenUp,
}

/// Take it on to call the planner of `conversation` back for `tasks`, for one asker only, so two
/// terminals on one conversation never both do. A call that came to nothing is made again once
/// the person had an answer ([`allow_again`]) or opened the conversation again.
pub fn take_call_back(state_dir: &Path, conversation: &str, tasks: &OpenTasks) -> Taken {
    use super::process_liveness::ProcLiveness;
    let me = ProcLiveness.me();
    with_claim(state_dir, conversation, |claim| {
        if open_tasks(state_dir, conversation).as_ref() != Some(tasks) || turn_elsewhere(state_dir, conversation) {
            return (None, Taken::NotNow);
        }
        let owner = claim.as_ref().map(|c| Owner { pid: c.pid, start: c.start });
        let gone = owner.as_ref().is_some_and(|o| !ProcLiveness.alive(o));
        if claim.as_ref().is_some_and(|c| c.calling && !gone) {
            return (None, Taken::NotNow);
        }
        let same = claim.as_ref().filter(|c| c.noted_ms == tasks.noted_ms);
        if same.is_some_and(|c| c.tries >= CALL_BACK_TRIES) {
            return (None, Taken::GivenUp);
        }
        if same.is_some_and(|c| !c.again && !gone) {
            return (None, Taken::NotNow);
        }
        let tries = same.map_or(1, |c| c.tries + 1);
        (Some(Claim { noted_ms: tasks.noted_ms, pid: me.pid, start: me.start, calling: true, planner: tasks.planner.clone(), asked: tasks.asked.clone(), grill: tasks.grill.as_arg(), ended: tasks.ended, tries, again: false }), Taken::Yes)
    })
    .unwrap_or(Taken::NotNow)
}

/// Look whether Kael was closed in the turn that collected `conversation`'s pieces. The call is
/// over then, and when their server had already handed the results over, the pieces are noted again,
/// so their planner is called back to go on.
pub fn note_cut_off(state_dir: &Path, conversation: &str) {
    use super::process_liveness::ProcLiveness;
    call_cut_off(state_dir, conversation, |c| !ProcLiveness.alive(&Owner { pid: c.pid, start: c.start }));
}

/// The turn of this program that collected `conversation`'s pieces failed (a usage limit): as
/// [`note_cut_off`], so what it had not got to is not left behind.
pub fn call_back_failed(state_dir: &Path, conversation: &str) {
    call_cut_off(state_dir, conversation, |_| true);
}

fn call_cut_off(state_dir: &Path, conversation: &str, over: impl Fn(&Claim) -> bool) {
    let workers = state_dir.join("workers");
    if !claim_of(&workers, conversation).is_some_and(|c| c.calling) {
        return;
    }
    with_claim(state_dir, conversation, |claim| {
        let Some(c) = claim.filter(|c| c.calling && over(c)) else { return (None, ()) };
        if !file(&workers, conversation, "json").exists() {
            let server = super::process_liveness::ProcLiveness.me();
            let left = unmerged(state_dir, conversation);
            note(&workers, conversation, &OpenTasks { running: 0, ended: if left > 0 { left } else { c.ended }, planner: c.planner.clone(), noted_ms: c.noted_ms, server, asked: c.asked.clone(), grill: GrillMode::from_arg(&c.grill), cut_off: true });
        }
        (Some(Claim { calling: false, ..c }), ())
    });
}

/// Let go of pieces whose collecting was cut short: Kael will not go on with them.
/// What is not merged of them stays in the worker list, for a planner's next `wait`.
pub fn forget(state_dir: &Path, conversation: &str) {
    let workers = state_dir.join("workers");
    with_claim(state_dir, conversation, |_| {
        let _ = std::fs::remove_file(file(&workers, conversation, "json"));
        let _ = std::fs::remove_file(file(&workers, conversation, "called"));
        (None, ())
    });
}

/// The finished workers of `conversation` whose changes nobody has merged or discarded, by the
/// server that has them.
fn unmerged_by_owner(state_dir: &Path, conversation: &str) -> Vec<Option<Owner>> {
    use crate::application::ports::Records as _;
    let saved = Store { dir: state_dir.join("workers") }.load();
    saved.into_iter().filter(|s| !s.running && s.conversation.as_deref() == Some(conversation)).map(|s| s.owner).collect()
}

/// What the messages that `conversation`'s open pieces and unmerged work are for asked not to use,
/// in routing's words: it holds until the work is merged or discarded.
pub fn asked(state_dir: &Path, conversation: &str) -> Vec<String> {
    use super::process_liveness::ProcLiveness;
    use crate::application::ports::Records as _;
    let saved = Store { dir: state_dir.join("workers") }.load();
    let kept = saved.into_iter().filter(|s| s.conversation.as_deref() == Some(conversation) && (!s.running || s.owner.as_ref().is_some_and(|o| ProcLiveness.alive(o)))).flat_map(|s| s.part.asked);
    let all: std::collections::BTreeSet<String> = open_tasks(state_dir, conversation).map(|open| open.asked).unwrap_or_default().into_iter().chain(kept).collect();
    all.into_iter().collect()
}

/// How many finished workers of `conversation` have changes that nobody has merged or discarded.
pub fn unmerged(state_dir: &Path, conversation: &str) -> usize {
    unmerged_by_owner(state_dir, conversation).len()
}

/// The processes that may hold `conversation`'s open pieces or finished work, the likeliest first.
pub(crate) fn holders(state_dir: &Path, conversation: &str) -> Vec<u32> {
    let mut pids: Vec<u32> = open_tasks(state_dir, conversation).map(|open| open.server.pid).into_iter().collect();
    for owner in unmerged_by_owner(state_dir, conversation).into_iter().flatten() {
        if !pids.contains(&owner.pid) {
            pids.push(owner.pid);
        }
    }
    pids
}

/// How many times Kael has called the planner of `conversation`'s open pieces back.
pub fn tries(state_dir: &Path, conversation: &str) -> u32 {
    claim_of(&state_dir.join("workers"), conversation).map_or(0, |c| c.tries)
}

/// Whether Kael has stopped calling the planner back for `tasks` ([`Taken::GivenUp`]).
pub fn given_up(state_dir: &Path, conversation: &str, tasks: &OpenTasks) -> bool {
    with_claim(state_dir, conversation, |claim| {
        let given_up = claim.as_ref().is_some_and(|c| c.noted_ms == tasks.noted_ms && c.tries >= CALL_BACK_TRIES);
        (None, given_up)
    })
    .unwrap_or(false)
}

/// Whether `tasks` is still eligible for an automatic callback (not given up, not actively
/// being called by a live process, and either never tried for this batch, marked `again`,
/// or its prior caller process is gone).
pub fn call_back_eligible(state_dir: &Path, conversation: &str, tasks: &OpenTasks) -> bool {
    use super::process_liveness::ProcLiveness;
    with_claim(state_dir, conversation, |claim| {
        let gone = claim.as_ref().is_some_and(|c| !ProcLiveness.alive(&Owner { pid: c.pid, start: c.start }));
        if claim.as_ref().is_some_and(|c| c.calling && !gone) {
            return (None, false);
        }
        let eligible = match claim {
            Some(c) if c.noted_ms == tasks.noted_ms => c.tries < CALL_BACK_TRIES && (c.again || gone),
            _ => true,
        };
        (None, eligible)
    })
    .unwrap_or(false)
}

/// Where this program says that a turn of `conversation` runs in it.
fn turn_file(state_dir: &Path, conversation: &str) -> PathBuf {
    file(&state_dir.join("workers"), conversation, &format!("turn-{}", std::process::id()))
}

/// A turn of `conversation` runs here from now on: no other terminal calls its planner back
/// until [`turn_ended`], for it may still be handing pieces out.
pub fn turn_began(state_dir: &Path, conversation: &str) {
    turn_elsewhere(state_dir, conversation);
    let path = turn_file(state_dir, conversation);
    let start = super::process_liveness::ProcLiveness.me().start.map_or(String::new(), |s| s.to_string());
    let _ = std::fs::create_dir_all(state_dir.join("workers").join("tasks")).and_then(|()| std::fs::write(path, start));
}

pub fn turn_ended(state_dir: &Path, conversation: &str) {
    let _ = std::fs::remove_file(turn_file(state_dir, conversation));
}

/// Whether a turn of `conversation` runs in another terminal. What killed ones left goes, for
/// every conversation.
pub fn turn_elsewhere(state_dir: &Path, conversation: &str) -> bool {
    let Ok(files) = std::fs::read_dir(state_dir.join("workers").join("tasks")) else { return false };
    let mine = conversation_file_name(conversation);
    let mut elsewhere = false;
    for f in files.flatten() {
        let name = f.file_name();
        let Some((of, pid)) = name.to_str().and_then(|n| n.rsplit_once(".turn-")).and_then(|(of, pid)| Some((of, pid.parse().ok()?))) else { continue };
        let start = std::fs::read_to_string(f.path()).ok().and_then(|s| s.parse().ok());
        if !super::process_liveness::ProcLiveness.alive(&Owner { pid, start }) {
            let _ = std::fs::remove_file(f.path());
        } else if of == mine && pid != std::process::id() {
            elsewhere = true;
        }
    }
    elsewhere
}

/// The call this program made is over. How many were made for the same pieces, when they are
/// still not collected; `None` too when the planner has handed out new ones since.
pub fn call_back_ended(state_dir: &Path, conversation: &str) -> Option<u32> {
    let made = with_claim(state_dir, conversation, |claim| {
        let ended = claim.map(|c| Claim { calling: false, ..c });
        let made = ended.as_ref().map(|c| (c.noted_ms, c.tries));
        (ended, made)
    })
    .flatten();
    if let Some(open) = open_tasks(state_dir, conversation) {
        return made.filter(|(noted_ms, _)| *noted_ms == open.noted_ms).map(|(_, tries)| tries);
    }
    let _ = std::fs::remove_file(file(&state_dir.join("workers"), conversation, "called"));
    None
}

/// Let the planner of `conversation` be called back again for pieces that are still not
/// collected: the person had an answer since the call that came to nothing.
pub fn allow_again(state_dir: &Path, conversation: &str) {
    with_claim(state_dir, conversation, |claim| (claim.filter(|c| !c.calling).map(|c| Claim { again: true, ..c }), ()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_testkit::scratch_dir::unique_scratch_dir;

    fn tasks(running: usize, ended: usize, noted_ms: u64) -> OpenTasks {
        OpenTasks { running, ended, planner: "claude:claude-opus-5-5".into(), noted_ms, server: super::super::process_liveness::ProcLiveness.me(), asked: Vec::new(), grill: GrillMode::Off, cut_off: false }
    }

    #[test]
    fn open_pieces_are_read_back_per_conversation_and_gone_once_collected() {
        let state = unique_scratch_dir("tasks", "read");
        let workers = state.join("workers");
        note(&workers, "a", &tasks(2, 1, 5));
        assert_eq!(open_tasks(&state, "a"), Some(tasks(2, 1, 5)));
        assert_eq!(open_tasks(&state, "b"), None);
        assert!(server_alive(&tasks(1, 0, 5)));
        note(&workers, "a", &tasks(0, 0, 9));
        assert_eq!(open_tasks(&state, "a"), None);
        note(&workers, "../../x", &tasks(1, 0, 5));
        assert!(!state.join("x.json").exists() && open_tasks(&state, "../../x").is_some());
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn stopped_pieces_are_no_longer_open_and_the_server_hears_it_once() {
        let state = unique_scratch_dir("tasks", "stop");
        let workers = state.join("workers");
        note(&workers, "a", &tasks(2, 0, 5));
        stop(&state, "a").unwrap();
        assert_eq!(open_tasks(&state, "a"), None);
        assert!(!take_stop(&workers, "b") && take_stop(&workers, "a") && !take_stop(&workers, "a"));
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn the_planner_is_called_back_once_for_the_same_pieces_until_the_person_had_an_answer() {
        let state = unique_scratch_dir("tasks", "once");
        let put = |ended, noted_ms| {
            note(&state.join("workers"), "a", &tasks(0, ended, noted_ms));
            tasks(0, ended, noted_ms)
        };
        let two = put(2, 5);
        assert_eq!(take_call_back(&state, "a", &two), Taken::Yes);
        allow_again(&state, "a");
        assert_eq!(take_call_back(&state, "a", &two), Taken::NotNow, "not while the call is being made");
        assert_eq!(call_back_ended(&state, "a"), Some(1));
        assert_eq!(take_call_back(&state, "a", &two), Taken::NotNow, "a call that came to nothing is not repeated on its own");
        for tries in 2..=CALL_BACK_TRIES {
            assert!(!given_up(&state, "a", &two));
            allow_again(&state, "a");
            assert_eq!(take_call_back(&state, "a", &two), Taken::Yes);
            assert_eq!(call_back_ended(&state, "a"), Some(tries));
        }
        allow_again(&state, "a");
        assert_eq!(take_call_back(&state, "a", &two), Taken::GivenUp, "a planner that never collects is not asked forever");
        assert!(given_up(&state, "a", &two));
        let three = put(3, 8);
        assert_eq!(take_call_back(&state, "a", &three), Taken::Yes, "more ended since");
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_terminal_that_read_the_pieces_before_they_were_collected_calls_nobody() {
        let state = unique_scratch_dir("tasks", "late");
        let seen = tasks(0, 2, 5);
        note(&state.join("workers"), "a", &seen);
        assert_eq!(take_call_back(&state, "a", &seen), Taken::Yes);
        note(&state.join("workers"), "a", &tasks(0, 0, 9));
        call_back_ended(&state, "a");
        assert_eq!(take_call_back(&state, "a", &seen), Taken::NotNow);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_turn_in_another_terminal_holds_the_call_back_and_a_killed_one_does_not() {
        let state = unique_scratch_dir("tasks", "turn");
        let two = tasks(0, 2, 5);
        note(&state.join("workers"), "a", &two);
        turn_began(&state, "a");
        assert!(!turn_elsewhere(&state, "a"), "its own turn is over when it asks");
        let mut other = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let theirs = file(&state.join("workers"), "a", &format!("turn-{}", other.id()));
        std::fs::write(&theirs, "").unwrap();
        assert_eq!(take_call_back(&state, "a", &two), Taken::NotNow);
        other.kill().unwrap();
        other.wait().unwrap();
        assert_eq!(take_call_back(&state, "a", &two), Taken::Yes);
        assert!(!theirs.exists());
        turn_ended(&state, "a");
        assert!(!turn_file(&state, "a").exists());
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_reopened_conversation_is_called_back_again() {
        let state = unique_scratch_dir("tasks", "reopened");
        let two = tasks(0, 2, 5);
        note(&state.join("workers"), "a", &two);
        let before = Claim { noted_ms: 5, pid: u32::MAX - 7, start: Some(1), calling: false, planner: String::new(), asked: Vec::new(), grill: String::new(), ended: 2, tries: 1, again: false };
        with_claim(&state, "a", |_| (Some(before), ()));
        assert_eq!(take_call_back(&state, "a", &two), Taken::Yes);
        assert_eq!(call_back_ended(&state, "a"), Some(2));
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_collecting_turn_that_kael_was_closed_in_goes_on_when_it_is_open_again() {
        let state = unique_scratch_dir("tasks", "cut-off");
        let workers = state.join("workers");
        note(&workers, "a", &tasks(0, 2, 5));
        assert_eq!(take_call_back(&state, "a", &tasks(0, 2, 5)), Taken::Yes);
        note(&workers, "a", &tasks(0, 0, 9));
        note_cut_off(&state, "a");
        assert_eq!(open_tasks(&state, "a"), None, "the call is still being made");
        with_claim(&state, "a", |claim| (claim.map(|c| Claim { pid: u32::MAX - 7, start: Some(1), ..c }), ()));
        note_cut_off(&state, "a");
        let again = open_tasks(&state, "a").unwrap();
        assert!(again.cut_off && again.ready() && again.planner == "claude:claude-opus-5-5" && again.ended == 2);
        assert_eq!(take_call_back(&state, "a", &again), Taken::Yes);
        note(&workers, "a", &tasks(0, 0, 9));
        assert_eq!(call_back_ended(&state, "a"), None);
        note_cut_off(&state, "a");
        assert_eq!(open_tasks(&state, "a"), None, "it is done");
        assert_eq!(take_call_back(&state, "a", &tasks(0, 2, 5)), Taken::NotNow);
        note(&workers, "a", &tasks(0, 2, 5));
        assert_eq!(take_call_back(&state, "a", &tasks(0, 2, 5)), Taken::Yes);
        with_claim(&state, "a", |claim| (claim.map(|c| Claim { pid: u32::MAX - 7, start: Some(1), ..c }), ()));
        note_cut_off(&state, "a");
        note(&workers, "a", &tasks(0, 0, 9));
        note_cut_off(&state, "a");
        assert_eq!(open_tasks(&state, "a"), None, "a turn of the person's collected them meanwhile");
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn what_a_request_ruled_out_is_kept_with_its_pieces_through_a_call_cut_off() {
        let state = unique_scratch_dir("tasks", "avoid");
        let open = OpenTasks { asked: vec!["codex".into()], ..tasks(0, 2, 5) };
        note(&state.join("workers"), "a", &open);
        assert_eq!(open_tasks(&state, "a").as_ref(), Some(&open));
        assert_eq!(take_call_back(&state, "a", &open), Taken::Yes);
        note(&state.join("workers"), "a", &tasks(0, 0, 9));
        with_claim(&state, "a", |claim| (claim.map(|c| Claim { pid: u32::MAX - 7, start: Some(1), ..c }), ()));
        note_cut_off(&state, "a");
        assert_eq!(open_tasks(&state, "a").unwrap().asked, open.asked);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn of_many_terminals_that_look_at_once_one_calls() {
        let state = unique_scratch_dir("tasks", "race");
        for round in 0..20 {
            let two = tasks(0, 2, round);
            note(&state.join("workers"), "a", &two);
            let taken = std::thread::scope(|s| {
                let all: Vec<_> = (0..8).map(|_| s.spawn(|| take_call_back(&state, "a", &two))).collect();
                all.into_iter().map(|t| t.join().unwrap()).filter(|t| *t == Taken::Yes).count()
            });
            assert_eq!(taken, 1);
            call_back_ended(&state, "a");
        }
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_dead_servers_finished_pieces_are_still_to_be_collected() {
        let state = unique_scratch_dir("tasks", "gone");
        server_gone(&state, "a", &tasks(1, 2, 5));
        assert_eq!(open_tasks(&state, "a"), Some(tasks(0, 2, 5)));
        server_gone(&state, "a", &tasks(1, 0, 5));
        assert_eq!(open_tasks(&state, "a"), None);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn call_back_eligible_recovers_after_caller_crash_and_respects_tries_and_live_claims() {
        let state = unique_scratch_dir("tasks", "eligible");
        let workers = state.join("workers");
        let two = tasks(0, 2, 5);
        note(&workers, "a", &two);
        assert!(call_back_eligible(&state, "a", &two));
        assert_eq!(take_call_back(&state, "a", &two), Taken::Yes);
        assert!(!call_back_eligible(&state, "a", &two), "active live caller holds claim");
        assert!(!call_back_eligible(&state, "a", &tasks(0, 3, 9)), "live caller blocks even newer batch until it finishes");

        assert_eq!(call_back_ended(&state, "a"), Some(1));
        assert!(!call_back_eligible(&state, "a", &two), "live process failed once without user answer");
        allow_again(&state, "a");
        assert!(call_back_eligible(&state, "a", &two), "eligible again after user answer");

        assert_eq!(take_call_back(&state, "a", &two), Taken::Yes);
        note(&workers, "a", &tasks(0, 0, 9));
        with_claim(&state, "a", |claim| (claim.map(|c| Claim { pid: u32::MAX - 7, start: Some(1), ..c }), ()));
        note_cut_off(&state, "a");
        let again = open_tasks(&state, "a").unwrap();
        assert!(again.cut_off);
        assert!(call_back_eligible(&state, "a", &again), "dead caller is eligible to recover after note_cut_off");
        assert_eq!(take_call_back(&state, "a", &again), Taken::Yes);
        assert_eq!(call_back_ended(&state, "a"), Some(CALL_BACK_TRIES));
        assert!(!call_back_eligible(&state, "a", &again), "exhausted tries is not eligible");
        with_claim(&state, "a", |claim| (claim.map(|c| Claim { pid: u32::MAX - 7, start: Some(1), ..c }), ()));
        assert!(!call_back_eligible(&state, "a", &again), "dead caller still respects CALL_BACK_TRIES cap");
        let _ = std::fs::remove_dir_all(&state);
    }
}
