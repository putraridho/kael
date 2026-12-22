//! The open pieces of each conversation in `<state dir>/workers/tasks/<conversation>`: the
//! delegate server writes how many run and how many ended, and Kael reads it to call the
//! planner back, once, when all of them have ended.

use std::path::{Path, PathBuf};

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

/// Forget the open pieces of `conversation`: their server is gone.
pub fn forget(state_dir: &Path, conversation: &str) {
    for ext in ["json", "called"] {
        let _ = std::fs::remove_file(file(&state_dir.join("workers"), conversation, ext));
    }
}

/// Take it on to call the planner of `conversation` back for `tasks`: `true` for the first to
/// ask, so two terminals on one conversation never both do, and a call that came to nothing is
/// not repeated on its own ([`allow_again`]).
pub fn take_call_back(state_dir: &Path, conversation: &str, tasks: &OpenTasks) -> bool {
    let path = file(&state_dir.join("workers"), conversation, "called");
    let mark = tasks.noted_ms.to_string();
    if std::fs::read_to_string(&path).is_ok_and(|called| called == mark) {
        return false;
    }
    let _ = std::fs::remove_file(&path);
    let Ok(mut f) = std::fs::OpenOptions::new().write(true).create_new(true).open(&path) else { return false };
    std::io::Write::write_all(&mut f, mark.as_bytes()).is_ok()
}

/// Let the planner of `conversation` be called back again for pieces that are still not
/// collected: the person has had a turn since the call that came to nothing.
pub fn allow_again(state_dir: &Path, conversation: &str) {
    let _ = std::fs::remove_file(file(&state_dir.join("workers"), conversation, "called"));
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
    fn the_planner_is_called_back_once_for_the_same_pieces() {
        let state = unique_scratch_dir("tasks", "once");
        let workers = state.join("workers");
        note(&workers, "a", &tasks(0, 2, 5));
        assert!(take_call_back(&state, "a", &tasks(0, 2, 5)));
        assert!(!take_call_back(&state, "a", &tasks(0, 2, 5)), "not in another terminal, and not again on its own");
        assert!(take_call_back(&state, "a", &tasks(0, 3, 8)), "more ended since");
        allow_again(&state, "a");
        assert!(take_call_back(&state, "a", &tasks(0, 3, 8)), "after the person's next turn");
        forget(&state, "a");
        assert_eq!(open_tasks(&state, "a"), None);
        let _ = std::fs::remove_dir_all(&state);
    }
}
