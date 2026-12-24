//! How a `!command` looks in the transcript once it has ended: a head with how it ended flush
//! right (`$ git status --short ┄┄┄ ✓ exit 0 · 0.1s`, or `$ cargo test ─── ✗ exit 101 · 48s`
//! with the status in alert), its output in secondary (failure words in alert, `⋮ 4,912 lines
//! above` when only the tail is kept), then what goes with the next message. A long output
//! names the file it is kept in, the path in ink. Plain text with colour off; every row the
//! code builds is cut to the width (the command's own output lines are left whole).

use crate::render::grouped;
use crate::render::roles::shell::paint_status;
use super::ShellRun;
use crate::render::look::{rule, Look};
use crate::render::wrap::wrap_to_width;
use crate::render::{display_width, truncate_to_width};

/// The output's indent under the head.
const INDENT: &str = "  ";

/// Words in a command's output that mean it failed, shown in alert.
const FAILURE_WORDS: [&str; 4] = ["FAILED", "FAIL", "ERROR", "PANICKED"];

/// The whole block of a finished run: the head, the output it kept, what goes with the next
/// message.
pub fn block(run: &ShellRun, width: usize, lk: &Look) -> Vec<String> {
    let mut rows = vec![head(run, width, lk)];
    if let Some(above) = lines_above(run) {
        rows.push(truncate_to_width(&format!("{INDENT}{}", lk.faint(&above)), width));
    }
    rows.extend(run.output.lines().map(|l| output_line(l, lk)));
    rows.extend(goes_with_next(run, width, lk));
    rows
}

/// `⋮ 4,912 lines above` when only the tail of the output is shown.
fn lines_above(run: &ShellRun) -> Option<String> {
    if !run.truncated {
        return None;
    }
    let kept = run.output.lines().count();
    Some(match run.full.as_ref().map(|f| f.lines.saturating_sub(kept)) {
        Some(n) if n > 0 => format!("⋮ {} {} above", grouped(n as u64), if n == 1 { "line" } else { "lines" }),
        _ => "⋮ earlier lines left out".to_string(),
    })
}

/// The block's head on the raised band: a faint `$`, the command in ink, then
/// `┄┄┄┄ ✓ exit 0 · 0.1s` (dashed, the exit in added) on success; a solid rule and
/// `✗ exit 101 · 48s` in bold alert when it failed, `■ stopped · 3.0s`
/// when the person stopped it, `✗ could not start: …` when it never ran.
pub fn head(run: &ShellRun, width: usize, lk: &Look) -> String {
    let took = took_label(run.took);
    let (status, ok) = match (&run.failed, run.code) {
        (Some(why), _) => (format!("✗ could not start: {}", crate::render::clean(why)), false),
        (None, _) if run.stopped => (format!("■ stopped · {took}"), false),
        (None, Some(0)) => (format!("✓ exit 0 · {took}"), true),
        (None, Some(code)) => (format!("✗ exit {code} · {took}"), false),
        (None, None) => (format!("✗ stopped by a signal · {took}"), false),
    };
    let status = truncate_to_width(&status, width.saturating_sub(4).max(1));
    let command = truncate_to_width(&crate::render::clean(&run.command), width.saturating_sub(display_width(&status) + 5).max(1));
    let fill = width.saturating_sub(display_width(&command) + 2 + display_width(&status) + 2).max(1);
    let edge = if ok { lk.rule_ink(&"┄".repeat(fill)) } else { lk.rule_ink(&rule(fill)) };
    let row = format!("{} {} {edge} {}", lk.faint("$"), lk.ink(&command), paint_status(&status, ok, lk));
    lk.band(&row, width, lk.palette.raised)
}

/// One line of the command's output: indented, secondary, its failure words in alert.
pub fn output_line(line: &str, lk: &Look) -> String {
    let line = crate::render::clean(line);
    let line: &str = &line;
    let mut out = String::from(INDENT);
    let mut plain = String::new();
    for word in split_words(line) {
        if FAILURE_WORDS.contains(&word) {
            out.push_str(&lk.secondary(&std::mem::take(&mut plain)));
            out.push_str(&lk.alert(word));
        } else {
            plain.push_str(word);
        }
    }
    out.push_str(&lk.secondary(&plain));
    out
}

/// `line` cut into runs of letters and digits and the runs between them.
fn split_words(line: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut word = None;
    for (i, c) in line.char_indices() {
        let w = c.is_alphanumeric();
        if word.is_some_and(|was| was != w) {
            parts.push(&line[start..i]);
            start = i;
        }
        word = Some(w);
    }
    if start < line.len() {
        parts.push(&line[start..]);
    }
    parts
}

/// What the next message carries. A short output: one faint row. A long one: `All 5,031 lines
/// are in .jev/outputs/….log` (the path in ink), then what the message carries of it.
pub fn goes_with_next(run: &ShellRun, width: usize, lk: &Look) -> Vec<String> {
    let Some(full) = &run.full else {
        if run.failed.is_some() {
            return Vec::new();
        }
        return vec![truncate_to_width(&lk.faint("the output goes with your next message"), width)];
    };
    let capped = if full.capped { " (cut at 50 MB)" } else { "" };
    let mut rows = vec![truncate_to_width(&format!("{}{}{}", lk.secondary(&format!("All {} lines are in ", grouped(full.lines as u64))), lk.link(&full.path), lk.faint(capped)), width)];
    let kept = run.output.lines().count();
    let errors = match full.notable_total {
        0 => String::new(),
        1 => ", the 1 line that looks like an error from anywhere in it".to_string(),
        n => format!(", the {} lines that look like errors from anywhere in it", grouped(n as u64)),
    };
    let carries = format!("Your next message carries the last {} lines{errors}, and that file, so the model can read the rest.", grouped(kept as u64));
    rows.extend(wrap_to_width(&carries, width).iter().map(|r| truncate_to_width(&lk.secondary(r), width)));
    rows
}

pub use crate::render::took_label;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::host::shell::full_output::FullOutput;
    use crate::render::{strip_ansi, ColorDepth, Style};
    use std::time::Duration;

    fn plain() -> Look {
        Look::with(Style::off(), ColorDepth::TrueColor, crate::render::look::DARK)
    }

    fn colour() -> Look {
        Look::with(Style::on(), ColorDepth::TrueColor, crate::render::look::DARK)
    }

    fn run(code: Option<i32>, took_ms: u64) -> ShellRun {
        ShellRun { command: "git status --short".into(), output: " M src/importer.rs".into(), truncated: false, code, failed: None, stopped: false, full: None, took: Duration::from_millis(took_ms) }
    }

    #[test]
    fn a_passing_run_reads_as_a_dashed_head_with_its_exit_on_the_right() {
        let lk = plain();
        let r = run(Some(0), 120);
        assert_eq!(head(&r, 40, &lk), "$ git status --short ┄┄┄ ✓ exit 0 · 0.1s");
        assert_eq!(output_line(" M src/importer.rs", &lk), "   M src/importer.rs");
        assert_eq!(block(&r, 40, &lk), ["$ git status --short ┄┄┄ ✓ exit 0 · 0.1s", "   M src/importer.rs", "the output goes with your next message"]);
    }

    #[test]
    fn a_failing_run_ends_its_head_in_alert_with_its_failure_words() {
        let lk = plain();
        let cmd = |r: ShellRun| ShellRun { command: "x".into(), ..r };
        assert_eq!(head(&cmd(run(Some(101), 48_000)), 30, &lk), "$ x ───────── ✗ exit 101 · 48s");
        assert_eq!(head(&cmd(run(None, 3_000)), 40, &lk), "$ x ─────── ✗ stopped by a signal · 3.0s");
        let stopped = ShellRun { stopped: true, ..cmd(run(None, 3_000)) };
        assert_eq!(head(&stopped, 24, &lk), "$ x ─── ■ stopped · 3.0s");
        let never = ShellRun { failed: Some("no such shell".into()), output: String::new(), ..cmd(run(None, 0)) };
        assert_eq!(block(&never, 40, &lk), ["$ x ─── ✗ could not start: no such shell"]);

        let lk = colour();
        let alert = lk.alert("x").replace("x\x1b[0m", "");
        let secondary = lk.secondary("x").replace("x\x1b[0m", "");
        let failed = head(&run(Some(101), 48_000), 40, &lk);
        assert!(failed.contains(&lk.strong_alert("✗ exit 101 · 48s")) && !failed.contains(&secondary), "{failed:?}");
        let ok = head(&run(Some(0), 100), 40, &lk);
        assert!(!ok.contains(&alert) && ok.contains(&lk.added("✓ exit 0 · 0.1s")) && ok.contains(&lk.faint("$")), "{ok:?}");
        assert!(ok.contains("\x1b[48;2;38;37;41m") && strip_ansi(&ok).chars().count() == 40, "on the raised band across the width: {ok:?}");
        let line = output_line("test result: FAILED. 213 passed; 1 failed", &lk);
        assert!(line.contains(&lk.alert("FAILED")), "{line:?}");
        assert!(!line.contains(&lk.alert("failed")), "only the shouted word: {line:?}");
        assert_eq!(strip_ansi(&line), "  test result: FAILED. 213 passed; 1 failed");
    }

    #[test]
    fn a_long_output_names_its_file_with_the_path_as_a_link() {
        let full = FullOutput { path: ".jev/outputs/1795952-cargo-test-workspace.log".into(), lines: 5031, bytes: 1, capped: false, notable: vec!["e".into(); 3], notable_total: 3, head: Vec::new() };
        let r = ShellRun { output: (0..200).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n"), truncated: true, full: Some(full), ..run(Some(101), 48_000) };
        let rows = goes_with_next(&r, 80, &plain());
        assert_eq!(
            rows,
            [
                "All 5,031 lines are in .jev/outputs/1795952-cargo-test-workspace.log",
                "Your next message carries the last 200 lines, the 3 lines that look like errors",
                "from anywhere in it, and that file, so the model can read the rest.",
            ]
        );
        assert_eq!(block(&r, 80, &plain())[1], "  ⋮ 4,831 lines above", "only the tail shows");
        let lk = colour();
        assert!(goes_with_next(&r, 80, &lk)[0].contains(&lk.link(".jev/outputs/1795952-cargo-test-workspace.log")));
        assert!(goes_with_next(&r, 20, &lk).iter().all(|row| display_width(row) <= 20));
    }

    #[test]
    fn every_row_fits_the_width() {
        let lk = colour();
        let long = "x".repeat(200);
        assert!(display_width(&head(&ShellRun { command: long.clone(), ..run(Some(0), 1) }, 30, &lk)) <= 30);
        let never = ShellRun { failed: Some(long), ..run(None, 0) };
        assert!(block(&never, 30, &lk).iter().all(|row| display_width(row) <= 30));
    }

    #[test]
    fn counts_and_times_read_easily() {
        assert_eq!((grouped(0), grouped(999), grouped(4912), grouped(1_234_567)), ("0".into(), "999".into(), "4,912".into(), "1,234,567".into()));
        assert_eq!(took_label(Duration::from_millis(48)), "0.0s");
        assert_eq!(took_label(Duration::from_millis(9_940)), "9.9s");
        assert_eq!(took_label(Duration::from_secs(125)), "2m05s");
    }
}
