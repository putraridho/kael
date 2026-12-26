//! The trial export file: one JSON object a line, numbers and fixed words only
//! (see [`crate::domain::trial_export`]). Written by `kael trial export`, read back by
//! `kael trial report` so exports from several machines can be compared together.

use kael_shared::domain::acceptance::{Acceptance, Rejection};
use kael_shared::domain::audit::{Outcome, Surface, Verdict};
use kael_shared::domain::trial::{Arm, Judge, Override};
use serde_json::{json, Value};

use crate::domain::trial_export::ExportRow;

/// The first line of every export: what the file is, so a reader knows before the rows.
pub const HEADER: &str = r#"{"jev_trial_export":1,"note":"numbers and fixed words only: no prompts, answers, folder names or model names"}"#;

fn acceptance_word(a: Acceptance) -> &'static str {
    match a {
        Acceptance::Accepted => "accepted",
        Acceptance::Rejected(Rejection::VerificationFailed) => "rejected_check",
        Acceptance::Rejected(Rejection::Reverted) => "rejected_reverted",
        Acceptance::Rejected(Rejection::Corrected) => "rejected_corrected",
        Acceptance::Unverified => "unverified",
    }
}

fn acceptance_from(word: &str) -> Option<Acceptance> {
    Some(match word {
        "accepted" => Acceptance::Accepted,
        "rejected_check" => Acceptance::Rejected(Rejection::VerificationFailed),
        "rejected_reverted" => Acceptance::Rejected(Rejection::Reverted),
        "rejected_corrected" => Acceptance::Rejected(Rejection::Corrected),
        "unverified" => Acceptance::Unverified,
        _ => return None,
    })
}

fn outcome_word(o: Outcome) -> &'static str {
    match o {
        Outcome::Answered => "answered",
        Outcome::NoRoute => "no_route",
        Outcome::Failed => "failed",
        Outcome::Cancelled => "cancelled",
    }
}

fn outcome_from(word: &str) -> Option<Outcome> {
    Some(match word {
        "answered" => Outcome::Answered,
        "no_route" => Outcome::NoRoute,
        "failed" => Outcome::Failed,
        "cancelled" => Outcome::Cancelled,
        _ => return None,
    })
}

/// One row as its line.
pub fn row_line(r: &ExportRow) -> String {
    json!({
        "day": r.day,
        "session": r.session,
        "repo": r.repo,
        "surface": match r.surface { Surface::Tui => "terminal", Surface::Acp => "editor", Surface::Party => "party" },
        "arm": match r.arm { Arm::Control => "control", Arm::Treatment => "treatment", Arm::Off => "off" },
        "judge": r.judge.map(|j| match j { Judge::Jev => "jev", Judge::Local => "local" }),
        "override": r.overridden.map(|o| match o { Override::Command => "command", Override::Message => "message" }),
        "switched_provider": r.switched_provider,
        "provider": r.provider.map(|p| p.as_str()),
        "outcome": outcome_word(r.outcome),
        "measured": r.measured,
        "verdict": r.verdict.map(|v| match v { Verdict::Passed => "passed", Verdict::Failed => "failed" }),
        "acceptance": acceptance_word(r.acceptance),
        "retries": r.retries,
        "elapsed_ms": r.elapsed_ms,
        "verify_ms": r.verify_ms,
        "in_tokens": r.in_tokens,
        "out_tokens": r.out_tokens,
        "cached_tokens": r.cached_tokens,
        "spent_tokens": r.spent_tokens,
        "tool_calls": r.tool_calls,
    })
    .to_string()
}

/// The whole export: the header, then one line a row.
pub fn export_text(rows: &[ExportRow]) -> String {
    let mut out = String::from(HEADER);
    out.push('\n');
    for r in rows {
        out.push_str(&row_line(r));
        out.push('\n');
    }
    out
}

fn word<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn num(v: &Value, key: &str) -> Option<u64> {
    v.get(key).and_then(Value::as_u64)
}

/// A line of an export, back as its row; `None` for the header and for anything else.
pub fn row_from_line(line: &str) -> Option<ExportRow> {
    let v: Value = serde_json::from_str(line).ok()?;
    let arm = match word(&v, "arm")? {
        "control" => Arm::Control,
        "treatment" => Arm::Treatment,
        _ => return None,
    };
    Some(ExportRow {
        day: num(&v, "day")? as u32,
        session: num(&v, "session")? as u32,
        repo: num(&v, "repo")? as u32,
        surface: match word(&v, "surface")? {
            "terminal" => Surface::Tui,
            "editor" => Surface::Acp,
            "party" => Surface::Party,
            _ => return None,
        },
        arm,
        judge: match word(&v, "judge") {
            Some("jev") => Some(Judge::Jev),
            Some("local") => Some(Judge::Local),
            _ => None,
        },
        overridden: match word(&v, "override") {
            Some("command") => Some(Override::Command),
            Some("message") => Some(Override::Message),
            _ => None,
        },
        switched_provider: v.get("switched_provider").and_then(Value::as_bool).unwrap_or(false),
        provider: word(&v, "provider").and_then(|p| p.parse().ok()),
        outcome: outcome_from(word(&v, "outcome")?)?,
        measured: v.get("measured").and_then(Value::as_bool).unwrap_or(false),
        verdict: match word(&v, "verdict") {
            Some("passed") => Some(Verdict::Passed),
            Some("failed") => Some(Verdict::Failed),
            _ => None,
        },
        acceptance: acceptance_from(word(&v, "acceptance")?)?,
        retries: num(&v, "retries").unwrap_or(0) as u32,
        elapsed_ms: num(&v, "elapsed_ms").unwrap_or(0),
        verify_ms: num(&v, "verify_ms").unwrap_or(0),
        in_tokens: num(&v, "in_tokens").unwrap_or(0),
        out_tokens: num(&v, "out_tokens").unwrap_or(0),
        cached_tokens: num(&v, "cached_tokens").unwrap_or(0),
        spent_tokens: num(&v, "spent_tokens").unwrap_or(0),
        tool_calls: num(&v, "tool_calls").unwrap_or(0) as u32,
    })
}

/// Every row of an export's text; lines that are not rows are skipped.
pub fn rows_from_text(text: &str) -> Vec<ExportRow> {
    text.lines().filter_map(row_from_line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_shared::ProviderId;

    fn row() -> ExportRow {
        ExportRow {
            day: 2,
            session: 3,
            repo: 1,
            surface: Surface::Acp,
            arm: Arm::Treatment,
            judge: Some(Judge::Local),
            overridden: Some(Override::Command),
            switched_provider: true,
            provider: Some(ProviderId::Codex),
            outcome: Outcome::Failed,
            measured: true,
            verdict: Some(Verdict::Failed),
            acceptance: Acceptance::Rejected(Rejection::Reverted),
            retries: 1,
            elapsed_ms: 1234,
            verify_ms: 56,
            in_tokens: 100,
            out_tokens: 20,
            cached_tokens: 7,
            spent_tokens: 113,
            tool_calls: 4,
        }
    }

    #[test]
    fn an_export_reads_back_row_for_row() {
        let plain = ExportRow { judge: None, overridden: None, provider: None, verdict: None, acceptance: Acceptance::Unverified, surface: Surface::Tui, arm: Arm::Control, ..row() };
        let text = export_text(&[row(), plain.clone()]);
        assert!(text.starts_with(HEADER));
        assert_eq!(rows_from_text(&text), vec![row(), plain]);
    }

    #[test]
    fn a_row_line_holds_only_the_allowed_keys() {
        let v: Value = serde_json::from_str(&row_line(&row())).unwrap();
        let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        let allowed = [
            "acceptance", "arm", "cached_tokens", "day", "elapsed_ms", "in_tokens", "judge", "measured", "out_tokens", "outcome", "override", "provider", "repo", "retries", "session", "spent_tokens", "surface", "switched_provider", "tool_calls", "verdict", "verify_ms",
        ];
        assert_eq!(keys, allowed);
    }

    #[test]
    fn lines_that_are_not_rows_are_skipped() {
        let text = format!("{HEADER}\nnot json\n{{\"arm\":\"off\"}}\n{{\"arm\":\"control\"}}\n");
        assert!(rows_from_text(&text).is_empty());
    }
}
