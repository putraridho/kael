//! The privacy audit's JSON-lines file adapter.

use std::io::Write as _;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::application::ports::PrivacyAudit;
use crate::domain::privacy::audit::{AuditAction, AuditRecord};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ActionWire {
    Sent,
    Blocked,
}

#[derive(Serialize, Deserialize)]
struct RecordWire {
    ts_ms: u64,
    action: ActionWire,
    provider: String,
    model: String,
    prompt_bytes: usize,
    redacted: Vec<String>,
    reason: Option<String>,
}

impl From<&AuditRecord> for RecordWire {
    fn from(record: &AuditRecord) -> Self {
        Self {
            ts_ms: record.ts_ms,
            action: match record.action { AuditAction::Sent => ActionWire::Sent, AuditAction::Blocked => ActionWire::Blocked },
            provider: record.provider.clone(),
            model: record.model.clone(),
            prompt_bytes: record.prompt_bytes,
            redacted: record.redacted.clone(),
            reason: record.reason.clone(),
        }
    }
}

impl From<RecordWire> for AuditRecord {
    fn from(record: RecordWire) -> Self {
        Self {
            ts_ms: record.ts_ms,
            action: match record.action { ActionWire::Sent => AuditAction::Sent, ActionWire::Blocked => AuditAction::Blocked },
            provider: record.provider,
            model: record.model,
            prompt_bytes: record.prompt_bytes,
            redacted: record.redacted,
            reason: record.reason,
        }
    }
}

#[derive(Debug)]
pub struct FilePrivacyAudit;

impl PrivacyAudit for FilePrivacyAudit {
    fn record(&self, path: &Path, record: &AuditRecord) {
        let Ok(mut line) = serde_json::to_string(&RecordWire::from(record)) else { return };
        line.push('\n');
        let mut opts = std::fs::OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        if let Ok(mut file) = opts.open(path) {
            let _ = file.write_all(line.as_bytes());
        }
    }

    fn tail(&self, path: &Path, count: usize) -> Vec<AuditRecord> {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let mut newest: Vec<AuditRecord> = text.lines().rev().filter_map(|line| serde_json::from_str::<RecordWire>(line).ok().map(Into::into)).take(count).collect();
        newest.reverse();
        newest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(ts_ms: u64) -> AuditRecord {
        AuditRecord { ts_ms, action: AuditAction::Sent, provider: "claude".into(), model: "opus".into(), prompt_bytes: 10, redacted: vec!["named-secret".into()], reason: None }
    }

    fn log_with(name: &str, lines: usize) -> std::path::PathBuf {
        let path = kael_testkit::scratch_dir::unique_scratch_dir("privacy-audit", name).join("audit.jsonl");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        for ts in 0..lines as u64 {
            FilePrivacyAudit.record(&path, &record(ts));
            if ts % 3 == 1 {
                std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(b"not json\n\n").unwrap();
            }
        }
        path
    }

    #[test]
    fn the_tail_is_the_newest_readable_records_oldest_first() {
        let path = log_with("tail", 10);
        let ts = |count| FilePrivacyAudit.tail(&path, count).iter().map(|r| r.ts_ms).collect::<Vec<_>>();
        assert_eq!(ts(3), [7, 8, 9]);
        assert_eq!(ts(0), Vec::<u64>::new());
        assert_eq!(ts(100), (0..10).collect::<Vec<_>>());
        assert_eq!(FilePrivacyAudit.tail(&path, 1)[0], record(9));
    }

    #[test]
    #[ignore]
    fn time_tail() {
        let path = log_with("time", 50_000);
        let best = (0..10)
            .map(|_| {
                let t = std::time::Instant::now();
                std::hint::black_box(FilePrivacyAudit.tail(&path, 20));
                t.elapsed()
            })
            .min()
            .unwrap();
        let whole = (0..10)
            .map(|_| {
                let t = std::time::Instant::now();
                let text = std::fs::read_to_string(&path).unwrap();
                let all: Vec<AuditRecord> = text.lines().filter_map(|line| serde_json::from_str::<RecordWire>(line).ok().map(Into::into)).collect();
                std::hint::black_box(all.into_iter().skip(50_000 - 20).collect::<Vec<_>>());
                t.elapsed()
            })
            .min()
            .unwrap();
        println!("tail 20 of 50k: {best:?}, parsing every line: {whole:?}");
    }
}
