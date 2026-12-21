//! `cargo xtask bench`: the audit log's quality metrics, to test whether the trust-pyramid workflow
//! helps.
//!
//! Reads the audit log (`~/.local/state/kael/audit.jsonl`, or `XDG_STATE_HOME`), one JSON event
//! per line, and reports the metrics the workflow should move: verification coverage, turns a failed
//! check caught, turns undone, rework, and tokens per turn.
//!
//! ```text
//! bench                  print the current metrics
//! bench snap [name]      save them to bench/<name-or-now>.json
//! bench diff <file>      print the change from a snapshot to now
//! bench diff <a> <b>     print the change from snapshot a to b
//! ```

use serde_json::Value;
use std::path::{Path, PathBuf};

/// The counts of the turn events in an audit log. `spent` stays a float only when the log held one.
#[derive(Debug, Default, Clone, PartialEq)]
struct Metrics {
    turns: i64,
    verified: i64,
    passed: i64,
    failed: i64,
    accepted: i64,
    rejected_check: i64,
    rejected_reverted: i64,
    unverified: i64,
    rework: i64,
    spent: f64,
    spent_is_float: bool,
    in_tokens: i64,
    out_tokens: i64,
}

fn audit_path() -> PathBuf {
    let state = std::env::var("XDG_STATE_HOME").ok().filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(|| {
        let home = std::env::var("HOME").unwrap_or_default();
        PathBuf::from(home).join(".local/state")
    });
    crate::util::state_folder(&state).join("audit.jsonl")
}

/// A JSON number as a float, `0` for anything else (`x or 0`).
fn num(v: Option<&Value>) -> f64 {
    v.and_then(Value::as_f64).unwrap_or(0.0)
}

/// Count the turn events in `path`; `None` when the log is unreadable.
fn metrics(path: &Path) -> Option<Metrics> {
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let mut m = Metrics::default();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(line) else { continue };
        if obj.get("event").and_then(Value::as_str) != Some("turn") {
            continue;
        }
        m.turns += 1;
        if let Some(verdict) = obj.get("verdict").filter(|v| !v.is_null()) {
            m.verified += 1;
            if verdict.as_str() == Some("passed") {
                m.passed += 1;
            } else {
                m.failed += 1;
            }
        }
        let empty = serde_json::Map::new();
        let q = obj.get("quality").and_then(Value::as_object).unwrap_or(&empty);
        match q.get("acceptance").and_then(Value::as_str).unwrap_or("unverified") {
            "accepted" => m.accepted += 1,
            "rejected_check_failed" => m.rejected_check += 1,
            "rejected_reverted" => m.rejected_reverted += 1,
            _ => m.unverified += 1,
        }
        if !matches!(q.get("rework"), None | Some(Value::Null)) && !matches!(q.get("rework").and_then(Value::as_str), Some("" | "none")) {
            m.rework += 1;
        }
        if let Some(spent) = q.get("spent_tokens") {
            m.spent_is_float |= spent.is_f64();
            m.spent += num(Some(spent));
        }
        m.in_tokens += num(obj.get("in_tokens")) as i64;
        m.out_tokens += num(obj.get("out_tokens")) as i64;
    }
    Some(m)
}

fn pct(count: i64, n: i64) -> String {
    format!("{:5.1}%  ({})", 100.0 * count as f64 / n as f64, count)
}

fn render(m: &Metrics) -> String {
    let n = m.turns.max(1);
    let rows = [
        ("turns", m.turns.to_string()),
        ("verification coverage", pct(m.verified, n)),
        ("  passed", pct(m.passed, n)),
        ("  failed", pct(m.failed, n)),
        ("rejected (check)", pct(m.rejected_check, n)),
        ("rejected (reverted)", pct(m.rejected_reverted, n)),
        ("rework", pct(m.rework, n)),
        ("tokens/turn", format!("{:.0} (spent)", m.spent / n as f64)),
        ("in/out tokens", format!("{} / {}", m.in_tokens, m.out_tokens)),
    ];
    let width = rows.iter().map(|(k, _)| k.chars().count()).max().unwrap_or(0);
    rows.iter().map(|(k, v)| format!("  {k:<width$}  {v}\n")).collect()
}

/// The snapshot as Python's `json.dumps(m, indent=2)` writes it.
fn to_json(m: &Metrics) -> String {
    let spent = if m.spent_is_float { format!("{:?}", m.spent) } else { format!("{}", m.spent as i64) };
    let fields: [(&str, String); 12] = [
        ("turns", m.turns.to_string()),
        ("verified", m.verified.to_string()),
        ("passed", m.passed.to_string()),
        ("failed", m.failed.to_string()),
        ("accepted", m.accepted.to_string()),
        ("rejected_check", m.rejected_check.to_string()),
        ("rejected_reverted", m.rejected_reverted.to_string()),
        ("unverified", m.unverified.to_string()),
        ("rework", m.rework.to_string()),
        ("spent", spent),
        ("in_tokens", m.in_tokens.to_string()),
        ("out_tokens", m.out_tokens.to_string()),
    ];
    let body: Vec<String> = fields.iter().map(|(k, v)| format!("  \"{k}\": {v}")).collect();
    format!("{{\n{}\n}}", body.join(",\n"))
}

fn from_json(text: &str) -> anyhow::Result<Metrics> {
    let v: Value = serde_json::from_str(text)?;
    let int = |k: &str| num(v.get(k)) as i64;
    Ok(Metrics {
        turns: int("turns"),
        verified: int("verified"),
        passed: int("passed"),
        failed: int("failed"),
        accepted: int("accepted"),
        rejected_check: int("rejected_check"),
        rejected_reverted: int("rejected_reverted"),
        unverified: int("unverified"),
        rework: int("rework"),
        spent: num(v.get("spent")),
        spent_is_float: v.get("spent").is_some_and(Value::is_f64),
        in_tokens: int("in_tokens"),
        out_tokens: int("out_tokens"),
    })
}

/// The local time as `%Y-%m-%d-%H%M%S`, the default snapshot name.
fn now_name() -> String {
    let mut buf = [0u8; 32];
    let fmt = c"%Y-%m-%d-%H%M%S";
    // SAFETY: `time` and `localtime_r` get valid pointers; `strftime` writes at most `buf.len()` bytes.
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        let n = libc::strftime(buf.as_mut_ptr().cast(), buf.len(), fmt.as_ptr(), &tm);
        String::from_utf8_lossy(&buf[..n]).into_owned()
    }
}

fn no_log() -> i32 {
    eprintln!("no audit log at {}", audit_path().display());
    1
}

fn snap(name: Option<&str>) -> anyhow::Result<i32> {
    let Some(m) = metrics(&audit_path()) else { return Ok(no_log()) };
    let out = crate::util::root().join("bench");
    std::fs::create_dir_all(&out)?;
    let name = name.map(str::to_string).unwrap_or_else(now_name);
    let path = out.join(if name.ends_with(".json") { name } else { format!("{name}.json") });
    std::fs::write(&path, to_json(&m))?;
    println!("wrote {}", path.display());
    print!("{}", render(&m));
    Ok(0)
}

fn delta(base: &Metrics, now: &Metrics) -> String {
    let (nb, nn) = (base.turns.max(1), now.turns.max(1));
    let mut out = format!("  {:<22} {:>12} {:>12}\n", "metric", "before", "after");
    let mut row = |k: &str, b: String, a: String| out.push_str(&format!("  {k:<22} {b:>12} {a:>12}\n"));
    row("turns", base.turns.to_string(), now.turns.to_string());
    row("verified", pct(base.verified, nb), pct(now.verified, nn));
    row("rejected_check", pct(base.rejected_check, nb), pct(now.rejected_check, nn));
    row("rejected_reverted", pct(base.rejected_reverted, nb), pct(now.rejected_reverted, nn));
    row("rework", pct(base.rework, nb), pct(now.rework, nn));
    row("spent", format!("{:.0}", base.spent / nb as f64), format!("{:.0}", now.spent / nn as f64));
    out
}

pub fn main(args: &[String]) -> anyhow::Result<i32> {
    let Some(first) = args.first() else {
        let Some(m) = metrics(&audit_path()) else { return Ok(no_log()) };
        print!("{}", render(&m));
        return Ok(0);
    };
    match first.as_str() {
        "snap" => snap(args.get(1).map(String::as_str)),
        "diff" if args.len() == 2 || args.len() == 3 => {
            let base = from_json(&std::fs::read_to_string(&args[1])?)?;
            let now = if args.len() == 2 {
                let Some(now) = metrics(&audit_path()) else { return Ok(1) };
                now
            } else {
                from_json(&std::fs::read_to_string(&args[2])?)?
            };
            print!("{}", delta(&base, &now));
            Ok(0)
        }
        "diff" => {
            eprintln!("usage: cargo xtask bench diff <snapshot> [<snapshot>]");
            Ok(2)
        }
        _ => {
            eprintln!("usage: cargo xtask bench [snap [name] | diff <a> [<b>]]");
            Ok(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_turn_events_and_skips_the_rest() {
        let dir = std::env::temp_dir().join(format!("xtask-bench-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("audit.jsonl");
        let lines = [
            r#"{"event": "turn", "verdict": "passed", "quality": {"acceptance": "accepted", "spent_tokens": 100}}"#,
            r#"{"event": "turn", "verdict": "failed", "quality": {"acceptance": "rejected_check_failed", "rework": "after_failed_check", "spent_tokens": 200}}"#,
            r#"{"event": "turn", "quality": {"acceptance": "unverified"}}"#,
            r#"{"event": "turn", "quality": {"acceptance": "rejected_reverted", "rework": "after_revert"}}"#,
            r#"{"event": "export", "path": "/x"}"#,
            r#""not json""#,
        ];
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        let m = metrics(&path).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(m.turns, 4, "{m:?}");
        assert!(m.verified == 2 && m.passed == 1 && m.failed == 1, "{m:?}");
        assert!(m.accepted == 1 && m.rejected_check == 1 && m.rejected_reverted == 1 && m.unverified == 1, "{m:?}");
        assert_eq!(m.rework, 2, "{m:?}");
        assert_eq!(m.spent, 300.0, "{m:?}");
    }

    #[test]
    fn a_snapshot_round_trips_in_pythons_layout() {
        let m = Metrics { turns: 2, spent: 300.0, ..Metrics::default() };
        let text = to_json(&m);
        assert!(text.starts_with("{\n  \"turns\": 2,\n  \"verified\": 0,"), "{text}");
        assert!(text.contains("\"spent\": 300,"), "{text}");
        assert_eq!(from_json(&text).unwrap(), m);
    }
}
