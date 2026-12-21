//! The workers a planner hands parts of a turn to, as the workers panel lists them.

use crate::domain::transcript::step_words;

/// Where a worker is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerState {
    /// Started, no tool call yet.
    Starting,
    /// Working.
    Running,
    /// Finished; its work is merged, or waits for the planner to merge it.
    Done,
    /// Its attempt failed.
    Failed,
    /// It stopped when the turn did.
    Stopped,
}

/// One worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worker {
    pub id: String,
    /// The part of the plan it carries, else its model.
    pub role: String,
    pub provider: String,
    pub state: WorkerState,
    /// What it's doing or how it ended, in plain words.
    pub doing: String,
    /// How long it has run.
    pub age_ms: u64,
    /// The worker it took the part over from, when it's a retry.
    pub took_over_from: Option<String>,
    /// The files a finished worker changed.
    pub files: Vec<String>,
}

/// "Running cargo test" for the engine's "Bash cargo test".
pub fn activity_words(label: &str) -> String {
    let (verb, arg) = step_words(label);
    let ing = match verb.as_str() {
        "Run" => "Running",
        "Read" => "Reading",
        "Edit" => "Editing",
        "Write" => "Writing",
        "Search for" => "Searching for",
        "Look in" => "Looking in",
        "Fetch" => "Fetching",
        "Search the web for" => "Searching the web for",
        "Hand off" => "Handing off",
        "Use" => "Using",
        "Update the plan" => return "Updating the plan".into(),
        _ => return label.to_owned(),
    };
    if arg.is_empty() {
        ing.to_owned()
    } else {
        format!("{ing} {arg}")
    }
}

/// "1 done · 2 running · 1 replaced": a failed worker another took over from counts as
/// replaced.
pub fn summary(workers: &[Worker]) -> String {
    let count = |f: &dyn Fn(&Worker) -> bool| workers.iter().filter(|w| f(w)).count();
    let replaced = |w: &Worker| {
        w.state == WorkerState::Failed
            && workers
                .iter()
                .any(|o| o.took_over_from.as_deref() == Some(w.id.as_str()))
    };
    let parts = [
        (count(&|w| w.state == WorkerState::Done), "done"),
        (
            count(&|w| matches!(w.state, WorkerState::Running | WorkerState::Starting)),
            "running",
        ),
        (count(&|w| replaced(w)), "replaced"),
        (
            count(&|w| w.state == WorkerState::Failed && !replaced(w)),
            "failed",
        ),
        (count(&|w| w.state == WorkerState::Stopped), "stopped"),
    ];
    parts
        .iter()
        .filter(|(n, _)| *n > 0)
        .map(|(n, word)| format!("{n} {word}"))
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The open workers, oldest first, with the failed attempts set in: each failed one just
/// before the worker that took its part over, the rest after. A failed attempt whose worker
/// is still open is left out, since the open record is newer.
pub fn with_failures(open: Vec<Worker>, failed: Vec<Worker>) -> Vec<Worker> {
    let mut failed: Vec<Worker> = failed
        .into_iter()
        .filter(|f| !open.iter().any(|o| o.id == f.id))
        .collect();
    let mut out = Vec::with_capacity(open.len() + failed.len());
    for o in open {
        if let Some(from) = o.took_over_from.clone() {
            if let Some(at) = failed.iter().position(|f| f.id == from) {
                out.push(failed.remove(at));
            }
        }
        out.push(o);
    }
    out.extend(failed);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(id: &str, state: WorkerState, from: Option<&str>) -> Worker {
        Worker {
            id: id.into(),
            role: id.into(),
            provider: "codex".into(),
            state,
            doing: String::new(),
            age_ms: 0,
            took_over_from: from.map(Into::into),
            files: vec![],
        }
    }

    #[test]
    fn activities_read_as_what_it_is_doing() {
        assert_eq!(
            activity_words("Bash cargo test -p parser"),
            "Running cargo test -p parser"
        );
        assert_eq!(activity_words("Edit src/main.rs"), "Editing src/main.rs");
        assert_eq!(activity_words("thinking"), "thinking");
    }

    #[test]
    fn a_failure_sits_before_the_worker_that_replaced_it() {
        let open = vec![
            w("lexer", WorkerState::Done, None),
            w("cli2", WorkerState::Running, Some("cli1")),
        ];
        let failed = vec![w("cli1", WorkerState::Failed, None)];
        let team = with_failures(open, failed);
        let ids: Vec<&str> = team.iter().map(|w| w.id.as_str()).collect();
        assert_eq!(ids, ["lexer", "cli1", "cli2"]);
        assert_eq!(summary(&team), "1 done · 1 running · 1 replaced");
    }
}
