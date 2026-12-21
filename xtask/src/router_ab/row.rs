//! One finished run, as `runs.jsonl` keeps it.

use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::Path;

use super::check::Verdict;
use super::task::Task;
use super::turn::Turn;

/// What one attempt used, as a run keeps it: every turn's attempts, failed ones included.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spent {
    pub provider: String,
    pub model: String,
    pub input_tokens: Option<u64>,
    pub cached_input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
}

impl Spent {
    /// Input tokens not read from a cache; `None` when the CLI did not report them.
    pub fn fresh_input(&self) -> Option<u64> {
        self.input_tokens.map(|i| i - self.cached_input_tokens.unwrap_or(0).min(i))
    }

    pub fn reported(&self) -> bool {
        self.input_tokens.is_some() && self.output_tokens.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub arm: String,
    pub task: String,
    pub kind: String,
    pub rep: u32,
    pub status: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub attempts: u32,
    pub elapsed_s: f64,
    /// Summed over every attempt of every turn that reported them; `None` when none did.
    pub input_tokens: Option<u64>,
    pub cached_input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub changed: bool,
    pub passed: bool,
    pub why: String,
    /// Messages sent (the prompt and its follow-ups); 0 in runs recorded before follow-ups.
    #[serde(default)]
    pub turns: u32,
    /// Every attempt's tokens; empty in runs recorded before it was kept, whose token
    /// fields above then hold the answering attempt only.
    #[serde(default)]
    pub spent: Vec<Spent>,
}

fn total(values: impl Iterator<Item = Option<u64>>) -> Option<u64> {
    values.flatten().reduce(|a, b| a.saturating_add(b))
}

impl Row {
    pub fn new(arm: &str, task: &Task, rep: u32, turns: &[Turn], verdict: Verdict, changed: bool) -> Self {
        let last = turns.last().map(|t| &t.report);
        let spent: Vec<Spent> = turns
            .iter()
            .flat_map(|t| t.report.spent())
            .map(|a| Spent { provider: a.provider, model: a.model, input_tokens: a.usage.input_tokens, cached_input_tokens: a.usage.cached_input_tokens, output_tokens: a.usage.output_tokens })
            .collect();
        let ms: u64 = turns.iter().map(|t| if t.report.elapsed_ms > 0 { t.report.elapsed_ms } else { t.wall_ms }).sum();
        let status = last.map(|r| r.status.clone()).unwrap_or_default();
        let why = if verdict.passed { String::new() } else if !changed { format!("changed nothing ({status})") } else { verdict.why };
        Self {
            arm: arm.to_string(),
            task: task.id.clone(),
            kind: task.kind.clone(),
            rep,
            status,
            provider: last.and_then(|r| r.provider.clone()),
            model: last.and_then(|r| r.model.clone()),
            attempts: turns.iter().map(|t| t.report.attempts).sum(),
            elapsed_s: ms as f64 / 1000.0,
            input_tokens: total(spent.iter().map(|s| s.input_tokens)),
            cached_input_tokens: total(spent.iter().map(|s| s.cached_input_tokens)),
            output_tokens: total(spent.iter().map(|s| s.output_tokens)),
            changed,
            passed: verdict.passed,
            why,
            turns: u32::try_from(turns.len()).unwrap_or(u32::MAX),
            spent,
        }
    }

    /// The run's attempts. A run recorded before attempts were kept counts as one attempt of
    /// its answering model, with the tokens it recorded.
    pub fn attempts_spent(&self) -> Vec<Spent> {
        if !self.spent.is_empty() || self.attempts == 0 {
            return self.spent.clone();
        }
        vec![Spent {
            provider: self.provider.clone().unwrap_or_else(|| "-".into()),
            model: self.model.clone().unwrap_or_else(|| "-".into()),
            input_tokens: self.input_tokens,
            cached_input_tokens: self.cached_input_tokens,
            output_tokens: self.output_tokens,
        }]
    }

    /// A model the run started did not say what it used, or was not listed at all (a Kael
    /// that reports only the answering attempt), so the run's tokens are a floor, not a total.
    pub fn missing_usage(&self) -> bool {
        if self.attempts == 0 {
            return false;
        }
        let spent = self.attempts_spent();
        self.attempts as usize > spent.len() || spent.iter().any(|s| !s.reported())
    }
}

pub fn load(out: &Path) -> Vec<Row> {
    let Ok(text) = std::fs::read_to_string(out.join("runs.jsonl")) else { return Vec::new() };
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

pub fn append(out: &Path, row: &Row) -> anyhow::Result<()> {
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(out.join("runs.jsonl"))?;
    writeln!(file, "{}", serde_json::to_string(row)?)?;
    Ok(())
}
