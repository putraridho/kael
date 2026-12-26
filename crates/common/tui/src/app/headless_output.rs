//! `kael -p --output-format json`: the result of one turn as a single JSON object on
//! stdout, for scripts, CI and other programs to read. Progress still goes to stderr.
//!
//! The object is a typed struct ([`JsonResult`]); nothing here builds untyped JSON.

use std::str::FromStr;

use serde::Serialize;

use kael_approval::domain::auto_skip::Skipped;
use kael_changes::domain::file_change::FileChange;
use kael_turn::application::turn_report::{AttemptUsage, TurnReport};
use kael_session::domain::turn_status::TurnStatus;
use crate::views::status_facts as views;

/// How `-p` prints its result.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OutputFormat {
    /// Only the answer (the default).
    #[default]
    Text,
    /// One JSON object: status, answer, model, usage, files.
    Json,
}

impl FromStr for OutputFormat {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "text" => Ok(Self::Text),
            "json" => Ok(Self::Json),
            other => Err(format!("unknown output format `{other}` (text or json)")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Answered,
    NoRoute,
    Failed,
    Cancelled,
}

impl From<TurnStatus> for Status {
    fn from(s: TurnStatus) -> Self {
        match s {
            TurnStatus::Answered => Self::Answered,
            TurnStatus::NoRoute => Self::NoRoute,
            TurnStatus::Failed => Self::Failed,
            TurnStatus::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct UsageOut {
    input_tokens: Option<u64>,
    cached_input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    measurement: Option<&'static str>,
}

impl From<kael_shared::Usage> for UsageOut {
    fn from(usage: kael_shared::Usage) -> Self {
        let reported = usage.measurement == kael_shared::Measurement::Reported;
        Self {
            input_tokens: reported.then_some(usage.input_tokens),
            cached_input_tokens: reported.then_some(usage.cached_input_tokens),
            output_tokens: reported.then_some(usage.output_tokens),
            measurement: (!reported).then_some("unavailable"),
        }
    }
}

/// One attempt's tokens: the model and what it used. A turn that failed over lists every
/// attempt, so a script can add up what the whole turn cost and not only its last model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct AttemptOut {
    provider: String,
    model: String,
    #[serde(flatten)]
    usage: UsageOut,
}

impl From<&AttemptUsage> for AttemptOut {
    fn from(a: &AttemptUsage) -> Self {
        Self { provider: a.provider.as_str().to_string(), model: a.model.clone(), usage: a.usage.into() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct FileOut {
    path: String,
    added: u32,
    removed: u32,
}

impl From<&FileChange> for FileOut {
    fn from(f: &FileChange) -> Self {
        Self { path: f.path.clone(), added: f.added, removed: f.removed }
    }
}

/// A call that auto mode skipped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct SkippedOut {
    tool: String,
    /// The command, the file or the request, in one line.
    summary: String,
    /// All of the call that a yes would cover: every line, and the folder it runs in.
    call: String,
    reason: String,
    /// The worker that wanted it.
    #[serde(skip_serializing_if = "Option::is_none")]
    worker: Option<String>,
}

impl From<&Skipped> for SkippedOut {
    fn from(s: &Skipped) -> Self {
        Self { tool: s.tool.clone(), summary: s.summary.clone(), call: s.shown().join("\n"), reason: s.what.clone(), worker: s.worker.clone() }
    }
}

/// What `--output-format json` prints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct JsonResult {
    status: Status,
    exit_code: i32,
    /// The answer, as the text output prints it ([`TurnReport::deliverable`]); empty unless
    /// the turn answered.
    answer: String,
    /// Why the turn did not answer; empty when it did.
    message: String,
    provider: Option<String>,
    model: Option<String>,
    attempts: u32,
    elapsed_ms: u64,
    usage: Option<UsageOut>,
    /// Every attempt's tokens, failed ones included; left out when the turn started no model.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    attempts_usage: Vec<AttemptOut>,
    files: Vec<FileOut>,
    /// What auto mode skipped because nobody was there to allow it; left out when nothing was.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    skipped: Vec<SkippedOut>,
}

impl JsonResult {
    pub fn of(report: &TurnReport, elapsed_ms: u64) -> Self {
        Self {
            status: report.status.into(),
            exit_code: views::turns::exit_code(report.status),
            answer: report.deliverable().trim_end().to_string(),
            message: report.message.clone(),
            provider: report.provider.map(|p| p.as_str().to_string()),
            model: report.model.clone(),
            attempts: report.attempts,
            elapsed_ms,
            usage: report.usage.map(UsageOut::from),
            attempts_usage: report.attempt_usage.iter().map(AttemptOut::from).collect(),
            files: report.changes.as_ref().map(|c| c.files.iter().map(FileOut::from).collect()).unwrap_or_default(),
            skipped: report.skipped.iter().map(SkippedOut::from).collect(),
        }
    }

    /// One line of JSON.
    pub fn line(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{\"status\":\"failed\",\"exit_code\":1}".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_backend::{ProviderId, Usage};

    fn report(status: TurnStatus, text: &str) -> TurnReport {
        TurnReport {
            skipped: Vec::new(),
            last_piece: None,
            status,
            text: text.to_string(),
            message: String::new(),
            provider: Some(ProviderId::Claude),
            model: Some("claude-sonnet-5-5".into()),
            requested_model: None,
            usage: Some(Usage { input_tokens: 10, cached_input_tokens: 4, output_tokens: 2, context_tokens: None, ..Usage::default() }),
            attempt_usage: Vec::new(),
            attempts: 1,
            tool_calls: 0,
            changes: None,
            verification: None,
            quality: Default::default(),
            route: None,
        }
    }

    #[test]
    fn formats_parse_or_say_what_is_accepted() {
        assert_eq!("json".parse(), Ok(OutputFormat::Json));
        assert_eq!("text".parse(), Ok(OutputFormat::Text));
        assert_eq!("xml".parse::<OutputFormat>(), Err("unknown output format `xml` (text or json)".to_string()));
    }

    #[test]
    fn an_answer_is_one_line_with_status_model_and_usage() {
        let line = JsonResult::of(&report(TurnStatus::Answered, "done\n"), 1500).line();
        assert_eq!(
            line,
            "{\"status\":\"answered\",\"exit_code\":0,\"answer\":\"done\",\"message\":\"\",\"provider\":\"claude\",\"model\":\"claude-sonnet-5-5\",\"attempts\":1,\"elapsed_ms\":1500,\"usage\":{\"input_tokens\":10,\"cached_input_tokens\":4,\"output_tokens\":2},\"files\":[]}"
        );
    }

    #[test]
    fn what_auto_mode_skipped_is_listed() {
        let mut r = report(TurnStatus::Answered, "done");
        r.skipped = vec![Skipped::request("linear", "Sign in\nplease"), Skipped::request("db", "Password").by_worker("Migrate")];
        let line = JsonResult::of(&r, 5).line();
        assert!(line.ends_with(r#""files":[],"skipped":[{"tool":"linear","summary":"Sign in please","call":"Sign in please","reason":"needs an answer from you"},{"tool":"db","summary":"Password","call":"Password","reason":"needs an answer from you","worker":"Migrate"}]}"#), "{line}");
    }

    #[test]
    fn an_answer_written_in_pieces_is_its_last_piece() {
        let mut r = report(TurnStatus::Answered, "I'll check the news first.\n\nThe digest.\n\nThe digest is sent.");
        r.last_piece = Some("The digest is sent.".into());
        assert!(JsonResult::of(&r, 5).line().contains("\"answer\":\"The digest is sent.\""));
    }

    #[test]
    fn a_failure_carries_its_message_and_exit_code() {
        let mut r = report(TurnStatus::Failed, "");
        r.message = "usage limit \"hit\"".into();
        let line = JsonResult::of(&r, 5).line();
        assert!(line.contains("\"status\":\"failed\",\"exit_code\":1") && line.contains("usage limit \\\"hit\\\""), "{line}");
    }

    #[test]
    fn unreported_consumption_is_null_instead_of_zero() {
        let mut report = report(TurnStatus::Answered, "done");
        report.usage = Some(kael_shared::Usage { measurement: kael_shared::Measurement::Unavailable, context_tokens: Some(50000), ..kael_shared::Usage::default() });
        let line = JsonResult::of(&report, 5).line();
        assert!(line.contains("\"input_tokens\":null") && line.contains("\"output_tokens\":null"), "{line}");
        assert!(line.contains("\"measurement\":\"unavailable\""), "{line}");
    }

    #[test]
    fn a_turn_that_failed_over_lists_every_attempts_tokens() {
        let mut r = report(TurnStatus::Answered, "done");
        let used = |input, output| Usage { input_tokens: input, output_tokens: output, ..Usage::default() };
        r.attempt_usage = vec![
            AttemptUsage { provider: ProviderId::Claude, model: "claude-opus-5-5".into(), usage: used(900, 40) },
            AttemptUsage { provider: ProviderId::Codex, model: "gpt-6-astra".into(), usage: used(1000, 60) },
        ];
        let line = JsonResult::of(&r, 5).line();
        assert!(
            line.contains("\"attempts_usage\":[{\"provider\":\"claude\",\"model\":\"claude-opus-5-5\",\"input_tokens\":900,\"cached_input_tokens\":0,\"output_tokens\":40},{\"provider\":\"codex\",\"model\":\"gpt-6-astra\",\"input_tokens\":1000,\"cached_input_tokens\":0,\"output_tokens\":60}]"),
            "{line}"
        );
    }
}
