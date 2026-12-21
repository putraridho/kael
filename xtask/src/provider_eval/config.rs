//! Constants shared by the provider eval: paths, providers, task map, verdict scoring.

use std::path::PathBuf;

/// The providers an eval spec may name.
pub const PROVIDERS: [&str; 5] = ["claude", "codex", "deepseek", "gemini", "grok"];
/// The model the original run graded with.
pub const DEFAULT_GRADER: &str = "claude:opus";

/// Lunagraph categories were written for a Sonnet-vs-Opus study, not for this router, so the
/// mapping to the router's task types is a judgment call. Task types with no lunagraph category
/// (frontend, docs, current_info) are not measured by this data.
pub const TASK_MAP: [(&str, &str); 14] = [
    ("security", "security"),
    ("debug", "hard_debug"),
    ("review", "review"),
    ("edit_feature", "feature"),
    ("refactor", "feature"),
    ("design", "feature"),
    ("test", "feature"),
    ("edit_small", "simple_edit"),
    ("tooling", "simple_edit"),
    ("explain", "explain"),
    ("locate", "explain"),
    ("trace", "explain"),
    ("vague", "unclear"),
    ("followup", "unclear"),
];

pub const VERDICTS: [&str; 3] = ["correct", "partial", "wrong"];
/// Provider unusable: stop, retry next run.
pub const STOP_KINDS: [&str; 3] = ["quota", "auth", "not_entitled"];
pub const SMALL_N: i64 = 10;
pub const SELF_PREF_MIN_N: usize = 5;
pub const SELF_PREF_DELTA: f64 = 0.15;
pub const BASELINE_PREFIX: &str = "baseline:";

/// The score of a verdict: correct 1, partial 0.5, wrong 0.
pub fn score(verdict: &str) -> Option<f64> {
    match verdict {
        "correct" => Some(1.0),
        "partial" => Some(0.5),
        "wrong" => Some(0.0),
        _ => None,
    }
}

/// The home directory (`HOME`), as Python's `Path.home()` reads it.
pub fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
}

pub fn data_dir() -> PathBuf {
    crate::util::state_folder(&home().join(".local/state")).join("train-lunagraph")
}

pub fn out_root() -> PathBuf {
    crate::util::state_folder(&home().join(".local/state")).join("provider-eval")
}

pub fn ask_bin() -> PathBuf {
    crate::util::root().join("target/release/ask")
}
