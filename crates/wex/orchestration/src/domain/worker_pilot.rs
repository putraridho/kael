//! Piloting a running worker from Kael: what the person can send it (a message, a stop, a
//! restart, the answer to a question it asked) and the question a worker puts to the person.
//!
//! The words here are the pure part. Kael writes [`PilotMessage`]s to the worker's inbox
//! and the delegate server reads them while the worker runs; a question goes the other way
//! ([`crate::infrastructure::worker_pilot_file`] keeps both in files).

use kael_backend::auto_skip::Skipped;

use crate::domain::worker_step::WorkerStep;

/// The longest message the person can send a worker, in bytes: well inside what one look at
/// its inbox reads, however much the text grows when it is written down.
pub const MAX_MESSAGE_BYTES: usize = 32 * 1024;

/// How long a worker's question stands once nobody watches it; then its rules answer.
pub const UNWATCHED_GRACE: std::time::Duration = std::time::Duration::from_secs(30);

/// Something the person sent a running worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PilotMessage {
    /// A message for the worker's running turn.
    Say(String),
    /// Stop the worker: its run ends and nothing of it is kept.
    Stop,
    /// Stop its run and start it again from its brief, keeping what it already changed.
    Restart,
    /// The answer to question `question` the worker asked.
    Answer { question: u64, allow: bool },
}

/// A tool call a worker wants and the rules would deny, put to the person watching it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PilotQuestion {
    /// Counts up from 1 within one worker; the answer names it.
    pub number: u64,
    /// The tool (`Bash`, `Edit`, `WebFetch`).
    pub tool: String,
    /// What it would do: the command, the file, the address.
    pub detail: String,
}

impl PilotQuestion {
    /// `Bash cargo build --release`, for a step and the card.
    #[must_use]
    pub fn summary(&self) -> String {
        if self.detail.is_empty() { self.tool.clone() } else { format!("{} {}", self.tool, self.detail) }
    }
}

/// How many of the worker's last steps a restarted run is told about.
const RECAP_STEPS: usize = 12;
/// The most characters of one step in that recap.
const RECAP_STEP_CHARS: usize = 300;

/// The prompt of a worker's next run when its CLI cannot take a message mid-turn (or the person
/// asked for a restart): its brief, what it did before it was stopped, and the person's message.
/// Its edits are still in its folder, so it is told to check them rather than start over.
#[must_use]
pub fn restart_prompt(brief_prompt: &str, steps: &[WorkerStep], message: Option<&str>) -> String {
    let mut out = recap_prompt(brief_prompt, steps, "were stopped part way", "before the stop");
    match message {
        Some(m) => {
            out.push_str("\n\nThe person watching you sent this message, which is why you were stopped. Follow it:\n");
            out.push_str(m.trim());
        }
        None => out.push_str("\n\nThe person watching you asked for a fresh start of your run."),
    }
    out
}

/// The prompt of a worker's next run when auto mode came on while it ran: its brief and what it did.
#[must_use]
pub fn into_auto_prompt(brief_prompt: &str, steps: &[WorkerStep]) -> String {
    let mut out = recap_prompt(brief_prompt, steps, "were stopped part way", "before the stop");
    out.push_str("\n\nYou were stopped only because auto mode was turned on. Go on from there.");
    out
}

/// The prompt of a worker's next run when the person's message came as it finished, too late
/// for the run to read: its brief, what it did, and the message to carry on with.
#[must_use]
pub fn continue_prompt(brief_prompt: &str, steps: &[WorkerStep], message: &str) -> String {
    let mut out = recap_prompt(brief_prompt, steps, "finished a pass at it", "in that pass");
    out.push_str("\n\nThe person watching you sent this message as you finished, so you did not see it. Follow it, then finish again:\n");
    out.push_str(message.trim());
    out
}

/// The prompt of a worker's single follow-up pass when a denied tool call caused its CLI to end
/// without an answer (e.g. Antigravity ending empty on `reject_once`): keeps its brief and
/// recaps its last steps so it preserves any edits already in the worktree and finishes
/// without retrying or working around the denied call. `refused` is what auto mode refused it in that
/// run, with the reasons: a CLI that ends on a refusal may not have passed them on.
#[must_use]
pub fn tool_denied_recovery_prompt(brief_prompt: &str, steps: &[WorkerStep], refused: &[Skipped]) -> String {
    let mut out = recap_prompt(brief_prompt, steps, "stopped without an answer after a tool call was denied", "before that denial");
    if !refused.is_empty() {
        let lines: Vec<String> = refused.iter().rev().take(RECAP_STEPS).rev().map(|s| format!("- {}: it {}", s.summary, s.what)).map(cut).collect();
        out.push_str(&format!("\nWhat was denied, and why:\n{}", lines.join("\n")));
    }
    out.push_str(
        "\n\nThat command or tool call is not allowed in this worker sandbox. Do not retry it or work around it with another script or command. \
         Finish the task without it, or if your edits are already done, summarize what you changed and note which checks could not run."
    );
    out
}

/// A line of a recap, kept short.
fn cut(line: String) -> String {
    if line.chars().count() > RECAP_STEP_CHARS { format!("{}…", line.chars().take(RECAP_STEP_CHARS).collect::<String>()) } else { line }
}

/// The brief, what happened to the run, and its last steps.
pub(super) fn recap_prompt(brief_prompt: &str, steps: &[WorkerStep], what_happened: &str, when: &str) -> String {
    let recap: Vec<String> = steps
        .iter()
        .filter_map(|s| match s {
            WorkerStep::Tool(t) => Some(format!("- ran {t}")),
            WorkerStep::Said(t) => Some(format!("- said: {t}")),
            WorkerStep::You(t) => Some(format!("- the person wrote: {t}")),
            WorkerStep::Result { .. } | WorkerStep::Thought(_) | WorkerStep::Note(_) => None,
        })
        .map(cut)
        .collect();
    let start = recap.len().saturating_sub(RECAP_STEPS);
    let mut out = String::from(brief_prompt.trim_end());
    out.push_str(&format!("\n\n---\nYou already worked on this task and {what_happened}. Your changes so far are still in this folder: check them with git status and git diff, and carry on from there instead of starting over."));
    if !recap.is_empty() {
        out.push_str(&format!("\nYour last steps {when}:\n"));
        out.push_str(&recap[start..].join("\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_reads_as_its_tool_and_what_it_would_do() {
        let q = PilotQuestion { number: 2, tool: "Bash".into(), detail: "cargo build --release".into() };
        assert_eq!(q.summary(), "Bash cargo build --release");
        assert_eq!(PilotQuestion { detail: String::new(), ..q }.summary(), "Bash");
    }

    #[test]
    fn a_restart_keeps_the_brief_recaps_the_last_steps_and_ends_on_the_message() {
        let mut steps: Vec<WorkerStep> = (0..20).map(|i| WorkerStep::Tool(format!("Read f{i}.rs"))).collect();
        steps.push(WorkerStep::Thought("hidden".into()));
        steps.push(WorkerStep::Result { ok: true, text: "hidden too".into() });
        let p = restart_prompt("Fix the importer.", &steps, Some("use the old parser"));
        assert!(p.starts_with("Fix the importer.\n\n---\n"), "{p}");
        assert!(p.contains("- ran Read f19.rs") && p.contains("- ran Read f8.rs") && !p.contains("f7.rs"), "only the last steps: {p}");
        assert!(!p.contains("hidden"), "{p}");
        assert!(p.contains("git status") && p.trim_end().ends_with("use the old parser"), "{p}");
        let fresh = restart_prompt("Fix it.", &[], None);
        assert!(!fresh.contains("last steps") && fresh.ends_with("fresh start of your run."), "{fresh}");
    }

    #[test]
    fn a_message_that_came_as_it_finished_carries_the_run_on() {
        let p = continue_prompt("Fix the importer.", &[WorkerStep::Tool("Edit a.rs".into())], "  also update the docs ");
        assert!(p.starts_with("Fix the importer.\n\n---\n") && p.contains("finished a pass at it") && p.contains("- ran Edit a.rs"), "{p}");
        assert!(!p.contains("stopped"), "{p}");
        assert!(p.ends_with("finish again:\nalso update the docs"), "{p}");
    }

    #[test]
    fn a_tool_denied_recovery_keeps_the_brief_recaps_steps_and_forbids_workarounds() {
        let p = tool_denied_recovery_prompt("Polish the panel.", &[WorkerStep::Tool("Edit panel.tsx".into())], &[]);
        assert!(!p.contains("What was denied"), "{p}");
        let mut push = Skipped::request("Bash", "git push --force");
        push.what = "force-pushes".into();
        let why = tool_denied_recovery_prompt("Polish the panel.", &[], &[push]);
        assert!(why.contains("What was denied, and why:\n- git push --force: it force-pushes\n"), "{why}");
        assert!(p.starts_with("Polish the panel.\n\n---\n"), "{p}");
        assert!(p.contains("after a tool call was denied") && p.contains("- ran Edit panel.tsx"), "{p}");
        assert!(p.contains("Do not retry it or work around it") && p.contains("note which checks could not run"), "{p}");
    }
}
