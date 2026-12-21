//! The turn log: one JSON row per attempt, appended to the file `JEV_CODE_LOG` names.

use std::io::{BufRead, BufReader};

use serde::Deserialize;
use serde_json::{json, Value};

use kael_backend::infrastructure::outcome_wire::turn_row;
use crate::application::ports::{AttemptRow, TurnLog};
use crate::domain::naming_model::NAMING_REASON;
use crate::domain::provider_day::LoggedAttempt;
use kael_shared::infrastructure::jsonl_log as log;

/// The fields of a row that are read back; the rest of the line is ignored.
#[derive(Deserialize)]
struct ReadRow {
    ts_ms: u64,
    provider: String,
    ok: bool,
    #[serde(default)]
    attempt: Option<u32>,
    #[serde(default)]
    error_kind: Option<String>,
    #[serde(default)]
    wall_ms: u64,
    #[serde(default)]
    reason: Option<String>,
}

fn parse_row(line: &[u8], since_ms: u64) -> Option<LoggedAttempt> {
    let row: ReadRow = serde_json::from_slice(line).ok()?;
    if row.ts_ms < since_ms || row.reason.as_deref() == Some(NAMING_REASON) {
        return None;
    }
    Some(LoggedAttempt {
        ts_ms: row.ts_ms,
        provider: row.provider.parse().ok()?,
        attempt: row.attempt.unwrap_or(1),
        ok: row.ok,
        error_kind: row.error_kind,
        wall_ms: row.wall_ms,
    })
}

/// The attempts logged at or after `since_ms` (the requests that name a session are not
/// turns and are left out), from the log at `path` and the one rotated
/// aside before it (`<path>.1`), read a line at a time. A missing file holds nothing; lines
/// that cannot be read as a row are skipped.
pub fn read_since(path: &str, since_ms: u64) -> std::io::Result<Vec<LoggedAttempt>> {
    let mut rows = Vec::new();
    for file in [format!("{path}.1"), path.to_string()] {
        let file = match std::fs::File::open(file) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        for line in BufReader::new(file).split(b'\n') {
            rows.extend(parse_row(&line?, since_ms));
        }
    }
    Ok(rows)
}

/// Append the row of one attempt to the log at `path`.
fn append_attempt(path: &str, a: &AttemptRow<'_>) {
    let mut row = turn_row(a.provider, a.model, a.session, a.reason, a.jev, a.result, a.wall_ms);
    if let Value::Object(o) = &mut row {
        o.insert("attempt".into(), json!(a.attempt));
        o.insert("conversation".into(), json!(a.conversation));
        o.insert("orchestrated".into(), json!(a.orchestrated));
        if a.cancelled {
            o.insert("error_kind".into(), json!("cancelled"));
            o.insert("cancelled".into(), json!(true));
        }
        if !a.notes.is_empty() {
            o.insert("failover_notes".into(), json!(a.notes));
        }
        insert_trial(o, a.surface, &a.trial);
    }
    log::append(path, &row);
}

/// The front end and the trial's facts, beside the attempt's own fields: each only when it says
/// something (the terminal agent, no trial and no override write nothing new).
fn insert_trial(o: &mut serde_json::Map<String, Value>, surface: kael_shared::domain::audit::Surface, t: &kael_shared::domain::trial::TrialFacts) {
    use kael_shared::domain::audit::Surface;
    use kael_shared::domain::trial::{Arm, Judge, Override};
    if surface == Surface::Acp {
        o.insert("surface".into(), json!("acp"));
    }
    match t.arm {
        Arm::Off => {}
        Arm::Control => {
            o.insert("arm".into(), json!("control"));
        }
        Arm::Treatment => {
            o.insert("arm".into(), json!("treatment"));
        }
    }
    if t.session != 0 {
        o.insert("trial_session".into(), json!(t.session));
    }
    if let Some(judge) = t.judge {
        o.insert("judge".into(), json!(match judge { Judge::Jev => "jev", Judge::Local => "local" }));
    }
    if let Some(how) = t.overridden {
        o.insert("override".into(), json!(match how { Override::Command => "command", Override::Message => "message" }));
    }
}

/// The JSON-lines turn log file as the [`TurnLog`].
pub struct FileTurnLog;

impl TurnLog for FileTurnLog {
    fn append(&self, path: &str, row: &AttemptRow<'_>) {
        append_attempt(path, row);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_naming_request_is_not_a_turn_in_the_health_summary() {
        let turn = br#"{"ts_ms":5,"provider":"claude","ok":true,"attempt":1,"reason":"task: explain"}"#;
        let naming = format!(r#"{{"ts_ms":6,"provider":"claude","ok":true,"attempt":1,"reason":"{NAMING_REASON}"}}"#);
        assert!(parse_row(turn, 0).is_some());
        assert!(parse_row(naming.as_bytes(), 0).is_none());
    }
}
