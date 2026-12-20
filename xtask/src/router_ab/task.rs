//! The task file: each task is a past commit, the description the agent gets, and the hidden tests.

use serde::Deserialize;
use std::path::Path;

/// Tests that must all pass in one package (`cargo test -p <package> --lib`).
#[derive(Debug, Clone, Deserialize)]
pub struct Check {
    pub package: String,
    pub tests: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Task {
    pub id: String,
    /// The kind of work, as the router's task types name it, for the per-kind breakdown.
    pub kind: String,
    /// The commit that made the change; the run starts from its parent.
    pub commit: String,
    /// Test files taken from `commit` after the turn, unseen by the agent.
    pub hidden: Vec<String>,
    pub checks: Vec<Check>,
    pub prompt: String,
    /// Messages sent after `prompt` in the same conversation, one turn each, so a router can
    /// switch provider mid-conversation and pay for it. The hidden tests run after the last.
    #[serde(default)]
    pub followups: Vec<String>,
}

impl Task {
    /// Every message of the task, in order.
    pub fn messages(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.prompt.as_str()).chain(self.followups.iter().map(String::as_str))
    }
}

/// The tasks in `path`, only those named in `only` when it is not empty.
pub fn load(path: &Path, only: &[String]) -> anyhow::Result<Vec<Task>> {
    let tasks: Vec<Task> = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    let unknown: Vec<&String> = only.iter().filter(|id| !tasks.iter().any(|t| &t.id == *id)).collect();
    anyhow::ensure!(unknown.is_empty(), "unknown task ids: {unknown:?}");
    Ok(tasks.into_iter().filter(|t| only.is_empty() || only.contains(&t.id)).collect())
}
