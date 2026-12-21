//! One `kael -p --output-format json` turn, and the report it prints.

use serde::Deserialize;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use crate::baseline::run_timed;

const TURN_TIMEOUT: Duration = Duration::from_secs(45 * 60);

/// Every arm may use every tool in its scratch copy. Headless Kael has no one to ask, so
/// without this Claude denies script-like shell commands at random; a pin that is denied enough
/// fails over to automatic routing, and the arms stop measuring what they are named for.
const ALLOWED_TOOLS: &str = "Bash Edit Write Read Glob Grep";

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub cached_input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

/// One attempt of a turn: the model and what it used. Kael lists every attempt, failed ones
/// included, under `attempts_usage`.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct Attempt {
    pub provider: String,
    pub model: String,
    #[serde(flatten)]
    pub usage: Usage,
}

/// The fields of Kael's `--output-format json` object this test reads.
#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
pub struct Report {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub message: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default)]
    pub elapsed_ms: u64,
    pub usage: Option<Usage>,
    /// Every attempt's tokens; empty from a Kael too old to report them.
    #[serde(default)]
    pub attempts_usage: Vec<Attempt>,
}

impl Report {
    /// What the turn used, attempt by attempt. A Kael that reports only the answering attempt
    /// gives that one, so its failed attempts go uncounted, as they did before.
    pub fn spent(&self) -> Vec<Attempt> {
        if !self.attempts_usage.is_empty() {
            return self.attempts_usage.clone();
        }
        match (&self.usage, &self.provider, &self.model) {
            (Some(usage), Some(provider), Some(model)) => vec![Attempt { provider: provider.clone(), model: model.clone(), usage: usage.clone() }],
            _ => Vec::new(),
        }
    }
}

/// What the turn came to, and its wall time when Kael did not report one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    pub report: Report,
    pub wall_ms: u64,
    /// Kael's progress lines (routes, failovers and why), kept beside the run's diff.
    pub progress: String,
}

/// The last JSON object `stdout` holds, or a report saying why there is none.
pub fn parse(stdout: &str) -> Report {
    match stdout.lines().rfind(|l| l.trim_start().starts_with('{')) {
        Some(line) => serde_json::from_str(line).unwrap_or_else(|e| Report { status: "harness_error".into(), message: e.to_string(), ..Report::default() }),
        None => Report { status: "no_report".into(), ..Report::default() },
    }
}

/// Run `prompt` in `dir` on `arm` (`auto` is the router), building into `target`. `resume`
/// continues the folder's last conversation (`-c`), for a task's follow-up messages.
pub fn run(binary: &str, arm: &str, prompt: &str, dir: &Path, target: &Path, resume: bool) -> Turn {
    let mut command = Command::new(binary);
    if arm != "auto" {
        command.args(["-m", arm]);
    }
    if resume {
        command.arg("-c");
    }
    command.args(["--mode", "auto", "--output-format", "json", "-p", prompt]).env("CARGO_TARGET_DIR", target).env("CODE_ALLOWED_TOOLS", ALLOWED_TOOLS);
    let started = Instant::now();
    let (report, progress) = match run_timed(&mut command, dir, TURN_TIMEOUT) {
        Ok(Some(done)) => (parse(&done.stdout), done.stderr),
        Ok(None) => (Report { status: "timeout".into(), ..Report::default() }, String::new()),
        Err(e) => (Report { status: "harness_error".into(), message: e.to_string(), ..Report::default() }, String::new()),
    };
    Turn { report, wall_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX), progress }
}
