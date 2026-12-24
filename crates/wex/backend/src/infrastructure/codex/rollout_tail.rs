//! The last line of a rollout that says something, read from the end of the file.
//!
//! A rollout grows by a line per event for the whole life of a thread (tens of MB on a
//! long one), while what Kael wants from it (the latest `token_count`) sits near the
//! end. Reading backwards in chunks costs the tail, not the file.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// The first chunk read from the end; a line longer than the bytes read so far doubles it.
const CHUNK: usize = 64 * 1024;

/// The value `pick` finds on the last line that gives one, scanning lines from the end.
/// Lines are split as `BufRead::lines` splits them (`\n`, with a trailing `\r` dropped).
/// A line that is not UTF-8 is skipped, and an I/O error ends the scan with what was found.
pub(super) fn last_line_with<T>(mut file: File, mut pick: impl FnMut(&str) -> Option<T>) -> Option<T> {
    let mut pos = file.seek(SeekFrom::End(0)).ok()?;
    let mut carry: Vec<u8> = Vec::new();
    let mut ask = |bytes: &[u8]| {
        let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
        std::str::from_utf8(bytes).ok().and_then(&mut pick)
    };
    while pos > 0 {
        let want = CHUNK.max(carry.len());
        let size = usize::try_from(pos).map_or(want, |p| p.min(want));
        pos -= size as u64;
        let mut buf = vec![0; size + carry.len()];
        file.seek(SeekFrom::Start(pos)).ok()?;
        file.read_exact(&mut buf[..size]).ok()?;
        buf[size..].copy_from_slice(&carry);
        let Some(first_newline) = buf.iter().position(|b| *b == b'\n') else {
            carry = buf;
            continue;
        };
        for line in buf[first_newline + 1..].rsplit(|b| *b == b'\n') {
            if let Some(found) = ask(line) {
                return Some(found);
            }
        }
        buf.truncate(first_newline);
        carry = buf;
    }
    ask(&carry)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};

    /// What the forward reading this replaces finds: the last line `pick` accepts.
    fn forward<T>(path: &std::path::Path, mut pick: impl FnMut(&str) -> Option<T>) -> Option<T> {
        BufReader::new(File::open(path).unwrap()).lines().map_while(Result::ok).filter_map(|l| pick(&l)).last()
    }

    #[test]
    fn finds_what_a_forward_read_finds() {
        let dir = kael_testkit::scratch_dir::unique_scratch_dir("rollout-tail", "t");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("r.jsonl");
        let long = "x".repeat(CHUNK * 3 + 17);
        let cases: Vec<String> = vec![
            String::new(),
            "\n".into(),
            "hit 1".into(),
            "hit 1\n".into(),
            "hit 1\r\nmiss\r\n".into(),
            "miss\nhit 2\nmiss".into(),
            format!("hit 1\n{long}\nmiss\n"),
            format!("hit 1\nhit {long}\n"),
            format!("hit {long}"),
            format!("{long}\nhit 9\n{long}"),
            (0..20_000).map(|i| if i % 997 == 0 { format!("hit {i}\n") } else { format!("line {i} {}\n", "y".repeat(i % 300)) }).collect(),
            (0..5_000).map(|i| format!("miss {i}\n")).collect(),
        ];
        let pick = |l: &str| l.strip_prefix("hit ").map(|rest| rest.len().to_string() + &rest[..rest.len().min(8)]);
        for (i, content) in cases.iter().enumerate() {
            std::fs::write(&path, content).unwrap();
            assert_eq!(last_line_with(File::open(&path).unwrap(), pick), forward(&path, pick), "case {i}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A long thread's rollout of about `bytes`: big response items, with a `token_count`
    /// (usage and plan limits) after every few of them, as Codex writes it.
    fn long_rollout(bytes: usize) -> String {
        let mut out = String::with_capacity(bytes + 4096);
        let mut i = 0u64;
        while out.len() < bytes {
            i += 1;
            if i % 8 == 7 {
                out += &format!(r#"{{"timestamp":"2026-11-21T00:12:09.000Z","type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":{t},"cached_input_tokens":1,"output_tokens":9}},"last_token_usage":{{"input_tokens":{i},"cached_input_tokens":1}},"model_context_window":475000}},"rate_limits":{{"limit_id":"codex","primary":{{"used_percent":15.0,"window_minutes":300,"resets_at":1795124089}},"secondary":{{"used_percent":21.0,"window_minutes":10080,"resets_at":1795508228}}}}}}}}"#, t = i * 40);
            } else {
                let output = "compiling crate foo v0.1.0 (/p/foo)\\n".repeat(60);
                out += &format!(r#"{{"timestamp":"2026-11-21T00:12:09.000Z","type":"response_item","payload":{{"type":"function_call_output","call_id":"call_{i}","output":"{output}"}}}}"#);
            }
            out.push('\n');
        }
        out
    }

    #[test]
    #[ignore = "timing; run with --release -- --ignored --nocapture"]
    fn time_reading_a_long_rollout() {
        const ID: &str = "01a1f9f1-a69b-73e0-8fb5-b2ed1db076c2";
        let root = kael_testkit::scratch_dir::unique_scratch_dir("rollout-tail-time", "t");
        let day = root.join("2026/11/21");
        std::fs::create_dir_all(&day).unwrap();
        let content = long_rollout(20 << 20);
        std::fs::write(day.join(format!("rollout-2026-11-21T00-12-09-{ID}.jsonl")), &content).unwrap();
        let best = |f: &dyn Fn()| (0..7).map(|_| { let s = std::time::Instant::now(); f(); s.elapsed() }).min().unwrap();
        let context = best(&|| { super::super::codex_context::latest_request(&root, ID).unwrap(); });
        let plan = best(&|| { super::super::codex_plan::latest_plan_in(&root).unwrap(); });
        eprintln!("{} MB rollout, best of 7: turn's context + window {context:?}, latest plan {plan:?}", content.len() >> 20);
        std::fs::remove_dir_all(root).unwrap();
    }
}
