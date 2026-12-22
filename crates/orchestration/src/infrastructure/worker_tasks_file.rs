//! The open pieces of each conversation in `<state dir>/workers/tasks/<conversation>`: the
//! delegate server writes how many run and how many ended, and Kael reads it to call the
//! planner back, once, when all of them have ended.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::application::ports::Liveness;
use crate::domain::open_tasks::OpenTasks;
use crate::domain::worker::Owner;
use crate::infrastructure::worker_file::conversation_file_name;

fn file(workers: &Path, conversation: &str, ext: &str) -> PathBuf {
    workers.join("tasks").join(format!("{}.{ext}", conversation_file_name(conversation)))
}

/// Write `tasks` down under the `workers` folder, or take the file away when there are none.
pub(crate) fn note(workers: &Path, conversation: &str, tasks: &OpenTasks) {
    let path = file(workers, conversation, "json");
    if tasks.running == 0 && tasks.ended == 0 {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(file(workers, conversation, "called"));
        return;
    }
    let wire = json!({
        "running": tasks.running, "ended": tasks.ended, "planner": tasks.planner, "noted_ms": tasks.noted_ms,
        "pid": tasks.server.pid, "start": tasks.server.start,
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
        noted_ms: v.get("noted_ms").and_then(Value::as_u64).unwrap_or(0),
        server: Owner { pid: u32::try_from(v.get("pid")?.as_u64()?).ok()?, start: v.get("start").and_then(Value::as_u64) },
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
pub fn server_gone(state_dir: &Path, conversation: &str, tasks: &OpenTasks) {
    note(&state_dir.join("workers"), conversation, &OpenTasks { running: 0, ..tasks.clone() });
}

/// Forget the open pieces of `conversation`.
#[cfg(test)]
fn forget(state_dir: &Path, conversation: &str) {
    for ext in ["json", "called"] {
        let _ = std::fs::remove_file(file(&state_dir.join("workers"), conversation, ext));
    }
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
    /// The call is being made.
    calling: bool,
    tries: u32,
    /// The person has had an answer since: a call that came to nothing may be made again.
    again: bool,
}

/// Change the claim on `conversation`'s pieces, one program at a time.
fn with_claim<T>(state_dir: &Path, conversation: &str, change: impl FnOnce(Option<Claim>) -> (Option<Claim>, T)) -> Option<T> {
    let workers = state_dir.join("workers");
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(workers.join("tasks").join("call-back.lock")).ok()?;
    lock.lock().ok()?;
    let path = file(&workers, conversation, "called");
    let claim = std::fs::read_to_string(&path).ok().and_then(|text| serde_json::from_str(&text).ok());
    let (next, out) = change(claim);
    if let Some(next) = next {
        std::fs::write(&path, serde_json::to_string(&next).ok()?).ok()?;
    }
    Some(out)
}

/// Take it on to call the planner of `conversation` back for `tasks`: `true` for one asker
/// only, so two terminals on one conversation never both do. A call that came to nothing is
/// made again once the person had an answer ([`allow_again`]), [`CALL_BACK_TRIES`] times in all.
pub fn take_call_back(state_dir: &Path, conversation: &str, tasks: &OpenTasks) -> bool {
    let me = super::process_liveness::ProcLiveness.me();
    with_claim(state_dir, conversation, |claim| {
        let same = claim.as_ref().filter(|c| c.noted_ms == tasks.noted_ms);
        let calling = claim.as_ref().is_some_and(|c| c.calling && super::process_liveness::ProcLiveness.alive(&Owner { pid: c.pid, start: c.start }));
        if calling || same.is_some_and(|c| !c.calling && (!c.again || c.tries >= CALL_BACK_TRIES)) {
            return (None, false);
        }
        let tries = same.map_or(1, |c| c.tries + 1);
        (Some(Claim { noted_ms: tasks.noted_ms, pid: me.pid, start: me.start, calling: true, tries, again: false }), true)
    })
    .unwrap_or(false)
}

/// The call this program made is over. How many were made for the same pieces, when they are
/// still not collected.
pub fn call_back_ended(state_dir: &Path, conversation: &str) -> Option<u32> {
    with_claim(state_dir, conversation, |claim| {
        let ended = claim.map(|c| Claim { calling: false, ..c });
        let tries = ended.as_ref().map(|c| c.tries);
        (ended, tries)
    })
    .flatten()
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
        OpenTasks { running, ended, planner: "claude:claude-opus-5-5".into(), noted_ms, server: super::super::process_liveness::ProcLiveness.me() }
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
        note(&state.join("workers"), "a", &tasks(0, 2, 5));
        assert!(take_call_back(&state, "a", &tasks(0, 2, 5)));
        allow_again(&state, "a");
        assert!(!take_call_back(&state, "a", &tasks(0, 3, 8)), "not while the call is being made, whatever another terminal does");
        assert_eq!(call_back_ended(&state, "a"), Some(1));
        assert!(!take_call_back(&state, "a", &tasks(0, 2, 5)), "a call that came to nothing is not repeated on its own");
        for tries in 2..=CALL_BACK_TRIES {
            allow_again(&state, "a");
            assert!(take_call_back(&state, "a", &tasks(0, 2, 5)));
            assert_eq!(call_back_ended(&state, "a"), Some(tries));
        }
        allow_again(&state, "a");
        assert!(!take_call_back(&state, "a", &tasks(0, 2, 5)), "a planner that never collects is not asked forever");
        assert!(take_call_back(&state, "a", &tasks(0, 3, 8)), "more ended since");
        forget(&state, "a");
        assert_eq!(open_tasks(&state, "a"), None);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn of_many_terminals_that_look_at_once_one_calls() {
        let state = unique_scratch_dir("tasks", "race");
        for round in 0..20 {
            note(&state.join("workers"), "a", &tasks(0, 2, round));
            let taken: usize = std::thread::scope(|s| {
                let all: Vec<_> = (0..8).map(|_| s.spawn(|| usize::from(take_call_back(&state, "a", &tasks(0, 2, round))))).collect();
                all.into_iter().map(|t| t.join().unwrap()).sum()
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
}
