//! What a turn came to.

use kael_backend::{ProviderId, Usage};
use kael_session::domain::session_log::TurnRecord;
use kael_session::domain::turn_status::TurnStatus;
use kael_changes::domain::change_set::ChangeSummary;
use kael_shared::domain::acceptance::Quality;
use crate::domain::verification::Verification;
/// The tokens one attempt of a turn used, and the model that used them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttemptUsage {
    pub provider: ProviderId,
    pub model: String,
    pub usage: Usage,
}

#[derive(Debug, Clone)]
pub struct TurnReport {
    pub status: TurnStatus,
    /// The answer; empty unless `status` is [`TurnStatus::Answered`]. When the model wrote
    /// it in pieces, with tool calls between them, every piece, each as its own paragraph.
    pub text: String,
    /// The last of those pieces, what the model wrote after its last tool call; `None` when
    /// the answer is one piece. `kael -p` prints this alone, as a deliverable: the
    /// earlier pieces narrate the work ("I'll check the news first") and only the person
    /// who watched them being written needs them.
    pub last_piece: Option<String>,
    /// What the user was told when the turn did not end in an answer.
    pub message: String,
    /// The provider and model that answered, or that failed last.
    pub provider: Option<ProviderId>,
    pub model: Option<String>,
    /// The model Kael asked for, when the provider served a different one (`model`).
    pub requested_model: Option<String>,
    pub usage: Option<Usage>,
    /// What every attempt of the turn used, in order, failed and retried ones included
    /// (`usage` is only the one that ended it). Empty when no model was started.
    pub attempt_usage: Vec<AttemptUsage>,
    /// Models started for this turn.
    pub attempts: u32,
    /// Tool calls the model made in the attempt that ended the turn.
    pub tool_calls: u32,
    /// What the turn changed in the working tree. `None` when the folder is not a git
    /// repository, git is missing or failed, no model was started, or the turn changed
    /// nothing (a summary kept here always lists at least one file).
    pub changes: Option<ChangeSummary>,
    /// What the project's tests said about this turn's changes. `None` unless verification
    /// is on and the turn answered and changed files.
    pub verification: Option<Verification>,
    /// Whether the work was accepted, and what it took (see [`Quality`]).
    pub quality: Quality,
    /// Why the last attempt went to its model and the quota it was chosen against; `None` when
    /// no model was started.
    pub route: Option<kael_shared::domain::route_note::RouteNote>,
    /// What auto mode skipped because nobody was there to say yes, each once, whichever attempt
    /// wanted it.
    pub skipped: Vec<kael_approval::domain::auto_skip::Skipped>,
}

impl TurnReport {
    /// What a script or a scheduled run gets as the answer (`kael -p`): the last piece the
    /// model wrote when it wrote several, else the whole answer.
    pub fn deliverable(&self) -> &str {
        self.last_piece.as_deref().unwrap_or(&self.text)
    }

    /// This turn as the session log keeps it: `prompt` as typed, `elapsed_ms` of wall time,
    /// ended at `ended_ms` (ms since 1970). The one place a report becomes a log record, so
    /// every front end records a turn the same way.
    pub fn log_record(&self, prompt: &str, elapsed_ms: u64, ended_ms: u64) -> TurnRecord {
        let route = self.provider.zip(self.model.clone());
        let model = route.as_ref().map(|(p, m)| format!("{p} · {m}")).unwrap_or_default();
        TurnRecord {
            prompt: prompt.to_string(),
            answer: self.text.clone(),
            status: self.status,
            model,
            route,
            usage: self.usage,
            elapsed_ms,
            ended_ms,
            tool_calls: self.tool_calls,
            verdict: self.verification.as_ref().and_then(Verification::verdict),
        }
    }

    pub(super) fn ended(status: TurnStatus, message: String, attempts: u32) -> Self {
        Self { status, text: String::new(), last_piece: None, message, provider: None, model: None, requested_model: None, usage: None, attempt_usage: Vec::new(), attempts, tool_calls: 0, changes: None, verification: None, quality: Quality::default(), route: None, skipped: Vec::new() }
    }
}
