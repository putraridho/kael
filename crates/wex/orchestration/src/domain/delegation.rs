//! What the planner asks for and what comes back: the request, the result, and how a
//! finished worker's work landed.

use std::collections::HashSet;
use std::time::Duration;

use kael_backend::auto_skip::Skipped;
use kael_backend::{Effort, ProviderId};

use super::file_patch::FileStat;
use super::grilling::{GrillMode, GrillReport};

/// What the planner asks for. Kael always picks the worker's provider and model: the planner
/// names neither, so no client is treated as first-class.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DelegateRequest {
    pub brief: String,
    /// Hints about where the work is; not limits.
    pub files: Vec<String>,
    pub read_only: bool,
    /// The planner wants to review the diff itself even if the tests pass.
    pub review: bool,
    /// A short name for the piece (`tests for the empty case`), shown to the person; made
    /// from the brief when the planner gives none.
    pub part: Option<String>,
    /// The step of the plan beside the chat that this piece carries out (`s4`), when it has one.
    pub step: Option<String>,
    /// Optional reasoning effort (`low`, `medium`, `high`) for backends that support it.
    pub effort: Option<Effort>,
    /// The planner lets this worker message the planner and its peers (`send_message`,
    /// `read_messages`, `peers`). Off unless asked: messages cost tokens and turns.
    pub messaging: bool,
    /// Models that take no part in it, a retry included: what the person ruled out in the
    /// request it belongs to. The server fills it in.
    pub avoid: HashSet<(ProviderId, String)>,
    /// The same as that request put it, in routing's words. The server fills it in.
    pub asked: Vec<String>,
    /// Whether the work is grilled before it merges: Kael's choice for the planner's turn,
    /// never the planner's own.
    pub grill: GrillMode,
}

/// Why a worker's changes were not merged on their own and wait for the planner's review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewReason {
    /// The planner asked to review.
    Asked,
    /// Auto-merge is switched off (`JEV_AUTO_MERGE=0`).
    Off,
    /// The person is in ask (or plan) mode, where nothing merges without their yes.
    AskMode,
    /// The project has no test command Kael knows, so nothing proved the work.
    NoTestCommand,
    TestsFailed { command: String, output: String },
    TestsTimedOut { command: String, after: Duration },
    TestsNotRun { command: String, error: String },
    /// The tests passed but the patch does not apply cleanly to the user's tree.
    Conflict(String),
    /// It was to be grilled and was not accepted, and why.
    Grill(String),
    /// Deterministic diff check flagged slop or test-tampering patterns before merge/grill.
    SlopCheck(String),
    /// Its worker gave no answer after something auto mode left out, so nothing says it is done.
    NoReport,
}

impl ReviewReason {
    pub fn tag(&self) -> &'static str {
        match self {
            Self::Asked => "review_asked",
            Self::Off => "review_off",
            Self::AskMode => "review_ask_mode",
            Self::NoTestCommand => "review_no_tests",
            Self::TestsFailed { .. } => "review_tests_failed",
            Self::TestsTimedOut { .. } => "review_tests_timed_out",
            Self::TestsNotRun { .. } => "review_tests_not_run",
            Self::Conflict(_) => "review_conflict",
            Self::Grill(_) => "review_grill",
            Self::SlopCheck(_) => "review_slop_check",
            Self::NoReport => "review_no_report",
        }
    }
}

impl std::fmt::Display for ReviewReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Asked => f.write_str("you asked to review it"),
            Self::Off => f.write_str("auto-merge is off (JEV_AUTO_MERGE=0)"),
            Self::AskMode => f.write_str("its tests passed, but the user's mode asks before every change: call `merge` for it once you have seen its diff, and the user is shown the changes and answers"),
            Self::NoTestCommand => f.write_str("this project has no test command Kael knows (Cargo, npm, Python or Go), so nothing proved the work"),
            Self::TestsFailed { command, output } => write!(f, "`{command}` failed in the worker's worktree. The end of its output:\n{output}"),
            Self::TestsTimedOut { command, after } => write!(f, "`{command}` ran longer than {} minutes in the worker's worktree and was stopped", after.as_secs() / 60),
            Self::TestsNotRun { command, error } => write!(f, "`{command}` could not be run: {error}"),
            Self::Conflict(why) => write!(f, "the changes were ready to merge, but they do not apply cleanly to your working tree: {why}"),
            Self::Grill(why) => f.write_str(why),
            Self::SlopCheck(findings) => write!(f, "pre-merge slop check blocked auto-merge:\n{findings}"),
            Self::NoReport => f.write_str("the worker ended without a report after something auto mode left out, so the work may not be finished and its tests were not run"),
        }
    }
}

/// How a successful worker's work reached the planner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Landing {
    /// A read-only worker: a report and nothing to merge. `discarded` lists files it changed
    /// anyway in its throwaway worktree (empty when it ran in place or kept its word).
    Report { discarded: Vec<String> },
    /// It finished without changing any file.
    NoChanges,
    /// Its changes are in the user's working tree; `undo` reverses them. `command` is the one
    /// whose tests passed, or `None` when the person said to merge it as it was.
    AutoMerged { command: Option<String> },
    /// Its worktree is kept for the planner to review, then merge or discard.
    Review(ReviewReason),
}

impl Landing {
    pub fn tag(&self) -> &'static str {
        match self {
            Self::Report { .. } => "report",
            Self::NoChanges => "no_changes",
            Self::AutoMerged { .. } => "auto_merged",
            Self::Review(r) => r.tag(),
        }
    }
}

/// How many skipped calls the planner reads, and how much of each.
const SKIPPED_SHOWN: usize = 12;
const SKIPPED_CHARS: usize = 200;

/// What comes back to the planner.
#[derive(Debug, Clone)]
pub struct DelegateResult {
    pub worker_id: String,
    pub provider: Option<ProviderId>,
    pub model: Option<String>,
    /// The worker's final text, truncated.
    pub summary: String,
    /// EVERY file the worker changed, with its +/- counts, never cut short.
    pub stats: Vec<FileStat>,
    /// The diffs of the files in `shown`, whole files only, up to [`MAX_DIFF_CHARS`](super::file_patch::MAX_DIFF_CHARS).
    pub diff: String,
    /// The files whose full diff is in `diff`. The rest need `show_diff` before a merge.
    pub shown: Vec<String>,
    pub ok: bool,
    pub error: Option<String>,
    /// What happened to earlier attempts (a limit hit, a refused model).
    pub retries: Vec<String>,
    /// The worker this one took the part over from, on a retry.
    pub took_over: Option<super::worker_part::TakeOver>,
    /// What another worker's grilling of the work came to; `None` when it was not grilled.
    pub grilled: Option<GrillReport>,
    /// The calls of its workers that auto mode skipped, those of failed attempts included.
    pub skipped: Vec<Skipped>,
    /// Where the work went. Only meaningful when `ok`.
    pub landing: Landing,
}

impl DelegateResult {
    pub fn failed(error: String, retries: Vec<String>) -> Self {
        Self {
            worker_id: String::new(),
            provider: None,
            model: None,
            summary: String::new(),
            stats: vec![],
            diff: String::new(),
            shown: vec![],
            ok: false,
            error: Some(error),
            retries,
            took_over: None,
            grilled: None,
            skipped: vec![],
            landing: Landing::NoChanges,
        }
    }

    /// What auto mode skipped, for the planner: one line each.
    fn skipped_lines(&self) -> Vec<String> {
        let cut = |text: &str| if text.chars().count() > SKIPPED_CHARS { format!("{}\u{2026}", text.chars().take(SKIPPED_CHARS).collect::<String>()) } else { text.to_string() };
        let mut lines: Vec<String> = self.skipped.iter().take(SKIPPED_SHOWN).map(|s| format!("Skipped in auto: `{}` (it {})", cut(&s.summary), s.what)).collect();
        if self.skipped.len() > SKIPPED_SHOWN {
            lines.push(format!("Skipped in auto: {} more calls", self.skipped.len() - SKIPPED_SHOWN));
        }
        if !lines.is_empty() {
            lines.push("Nobody is asked in auto mode. What still matters of these: do it in a way that is allowed, or tell the user that it was left out.".into());
        }
        lines
    }

    pub fn files_changed(&self) -> Vec<String> {
        self.stats.iter().map(|s| s.path.clone()).collect()
    }

    /// The text the planner reads.
    pub fn render(&self) -> String {
        let who = match (&self.provider, &self.model) {
            (Some(p), Some(m)) => format!("{p} {m}"),
            _ => "no worker".to_string(),
        };
        let status = match (self.ok, &self.landing) {
            (false, _) => "FAILED",
            (true, Landing::Report { .. }) => "done (read-only)",
            (true, Landing::AutoMerged { .. }) => "done, auto-merged",
            (true, Landing::NoChanges) => "done, no changes",
            (true, Landing::Review(_)) => "done, waiting for your review",
        };
        let mut out = vec![format!("worker {} ({who}): {status}", self.worker_id)];
        if let Some(t) = &self.took_over {
            out.push(format!("took over from: {} {}", t.worker_id, t.provider));
        }
        out.extend(self.retries.iter().map(|r| format!("retry: {r}")));
        if let Some(e) = &self.error {
            out.push(format!("error: {e}"));
        }
        out.extend(self.skipped_lines());
        if !self.ok {
            return out.join("\n");
        }
        out.extend(self.grilled.as_ref().map(GrillReport::render));
        let id = &self.worker_id;
        let reason = match &self.landing {
            Landing::Report { discarded } => {
                out.push(format!("worker report:\n{}", self.summary));
                if !discarded.is_empty() {
                    out.push(format!("It changed files although the piece was read-only; they were thrown away: {}.", discarded.join(", ")));
                }
                return out.join("\n");
            }
            Landing::NoChanges => {
                out.push("files changed: none".into());
                out.push(format!("worker report:\n{}", self.summary));
                return out.join("\n");
            }
            Landing::AutoMerged { command } => {
                self.push_files_and_report(&mut out);
                let why = match command {
                    Some(command) => format!("`{command}` passed in the worker's worktree"),
                    None => "the person said to merge it as it is".into(),
                };
                out.push(format!("Auto-merged into your working tree: {why} and the changes applied cleanly. undo({id}) takes exactly these changes back out."));
                return out.join("\n");
            }
            Landing::Review(reason) => reason,
        };
        self.push_files_and_report(&mut out);
        out.push(format!("Not auto-merged: {reason}"));
        let shown = if self.shown.is_empty() { "no file".to_string() } else { self.shown.join(", ") };
        out.push(format!("diff (full diffs of: {shown}):\n{}", if self.diff.is_empty() { "(empty)" } else { &self.diff }));
        let unseen: Vec<&str> = self.stats.iter().map(|s| s.path.as_str()).filter(|p| !self.shown.iter().any(|s| s == p)).collect();
        if !unseen.is_empty() {
            out.push(format!(
                "NOT SHOWN here (too long): {}. Call show_diff({id}, file) for each to read it; merge refuses files you have not seen in full.",
                unseen.join(", ")
            ));
        }
        out.push(format!("Review the diff, then merge({id}) to apply it (or merge({id}, files) for some files) or discard({id}) to drop it."));
        out.join("\n")
    }

    fn push_files_and_report(&self, out: &mut Vec<String>) {
        out.push(format!("files changed ({}):", self.stats.len()));
        out.extend(self.stats.iter().map(|s| format!("  {}", s.render())));
        out.push(format!("worker report:\n{}", self.summary));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_result_text_names_the_worker_and_failure() {
        let failed = DelegateResult::failed("boom".into(), vec!["claude hit its limit".into()]);
        let text = failed.render();
        assert!(text.contains("FAILED") && text.contains("error: boom") && text.contains("retry: claude hit its limit"));
    }

}
