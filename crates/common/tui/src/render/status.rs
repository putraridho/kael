//! The in-progress status line: the working mark, the loop meter and how long.

use kael_shared::domain::kbd::{text, word};
use std::time::Duration;

use crate::render::look::{dots, Look, Role};
use crate::render::motion::Motion;
use crate::render::style::Style;
use crate::render::text::one_line;
use crate::render::width::{display_width, truncate_to_width};

/// The working meter's dots: `●●●○○`.
pub const WORKING_DOTS: usize = 5;

/// The working meter in place of a spinner: five dots that fill in a loop, ink on the empty
/// colour; a steady meter when the screen keeps still ([`Motion`]).
pub fn working_meter(elapsed: Duration, lk: &Look) -> String {
    let filled = Motion::for_style(lk.style).loop_fill(elapsed, WORKING_DOTS);
    dots(filled, WORKING_DOTS, Role::Ink, lk)
}

/// How long a turn has run: `12s`, `1m 12s`.
pub fn working_time(elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    if secs >= 60 {
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else {
        format!("{secs}s")
    }
}

/// The in-progress line: `● codex · gpt-6-luna  ●●●○○  12s  shell cargo test`. The working
/// mark and who is working in ink, the meter (which follows `elapsed`), how long in faint, and
/// the activity (the last tool call, optional) in secondary. Cut to at most `width` columns
/// (wide characters counted as 2) with an ellipsis. The caller prints it after [`clear_line`].
pub fn status_line(model_label: &str, elapsed: Duration, activity: Option<&str>, width: usize, style: Style) -> String {
    let lk = Look::new(style);
    let model = one_line(model_label);
    let mut line = lk.ink("●");
    if !model.is_empty() {
        line.push(' ');
        line.push_str(&lk.strong(&model));
    }
    line.push_str(&format!("  {}  {}", working_meter(elapsed, &lk), lk.faint(&working_time(elapsed))));
    if let Some(a) = activity.map(one_line).filter(|a| !a.is_empty()) {
        line.push_str(&format!("  {}", lk.secondary(&a)));
    }
    truncate_to_width(&line, width)
}

/// The field under the status line while a turn runs: `› fix the tes▏` while something is
/// typed, and a hint in its place when nothing is, so it is plain that a message can be typed
/// and queued. A long draft keeps its end (where the cursor is); new lines show as `⏎`; waiting
/// messages are counted at the end. At most `width` columns.
pub fn input_row(draft: &str, queued: usize, width: usize, style: Style) -> String {
    let lk = Look::new(style);
    let draft = crate::render::clean(draft);
    let draft: &str = &draft;
    let prefix = format!("{} ", lk.ink("›"));
    let count = if queued > 0 { format!("  {}", lk.faint(&format!("{queued} queued"))) } else { String::new() };
    let body = if draft.is_empty() {
        let hint = if queued > 0 { text!(word::ENTER, " queues another · ", word::ESC, " stops the turn") } else { text!("type to queue the next message · ", word::ESC, " stops the turn") };
        format!("▏{}", lk.faint(hint))
    } else {
        let flat: String = draft.chars().map(|c| if c == '\n' { '⏎' } else { c }).collect();
        let room = width.saturating_sub(2 + 1 + display_width(&count));
        let room = if display_width(&flat) > room { room.saturating_sub(1) } else { room };
        let mut kept: Vec<char> = Vec::new();
        let mut used = 0;
        for c in flat.chars().rev() {
            let w = crate::render::width::char_width(c);
            if used + w > room {
                break;
            }
            used += w;
            kept.push(c);
        }
        kept.reverse();
        let shown: String = kept.into_iter().collect();
        let cut = if shown.chars().count() < flat.chars().count() { "…" } else { "" };
        format!("{cut}{shown}▏")
    };
    truncate_to_width(&format!("{prefix}{body}{count}"), width)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_field_shows_a_hint_then_the_draft_keeps_its_end_and_counts_the_queue() {
        let empty = input_row("", 0, 80, OFF);
        assert_eq!(empty, "› ▏type to queue the next message · Esc stops the turn");
        assert_eq!(input_row("", 2, 80, OFF), "› ▏Enter queues another · Esc stops the turn  2 queued");
        assert_eq!(input_row("fix it", 0, 40, OFF), "› fix it▏");
        assert_eq!(input_row("a\nb", 1, 40, OFF), "› a⏎b▏  1 queued");
        let long = input_row("the beginning is cut and the end stays", 0, 20, OFF);
        assert!(long.ends_with("end stays▏") && long.contains('…') && display_width(&long) <= 20, "{long}");
        for w in 0..70 {
            for draft in ["", "x", "日本語のとても長いメッセージ", "a\nb\nc"] {
                for queued in [0, 3] {
                    let row = input_row(draft, queued, w, OFF);
                    assert!(display_width(&row) <= w && !row.contains('\n'), "{row:?} at {w}");
                }
            }
        }
    }

    use super::*;
    use crate::render::display_width;
    use crate::render::test_facts::*;

    #[test]
    fn status_line_layout() {
        let s = status_line("codex · gpt-6-luna", Duration::from_secs(12), Some("shell cargo test"), 80, OFF);
        assert_eq!(s, "● codex · gpt-6-luna  ●●●○○  12s  shell cargo test");
        assert_eq!(status_line("codex", Duration::from_millis(300), None, 80, OFF), "● codex  ●●●○○  0s");
        assert_eq!(status_line("codex", Duration::from_secs(125), Some("  "), 80, OFF), "● codex  ●●●○○  2m 05s");
        assert_eq!(status_line("", Duration::from_secs(1), None, 80, OFF), "●  ●●●○○  1s");
        let styled = status_line("codex", Duration::ZERO, Some("a"), 80, ON);
        assert_eq!(crate::render::strip_ansi(&styled), "● codex  ●○○○○  0s  a");
        assert!(styled.contains("\x1b[1m") && styled.contains("codex"), "who is working is strong: {styled:?}");
    }

    #[test]
    fn the_meter_fills_in_a_loop_in_ink_on_the_empty_colour() {
        let lk = Look::with(ON, crate::render::ColorDepth::TrueColor, crate::render::look::DARK);
        let (ink, empty) = ("\x1b[38;2;242;239;232m", "\x1b[38;2;74;72;68m");
        assert_eq!(working_meter(Duration::ZERO, &lk), format!("{ink}●\x1b[0m{empty}○○○○\x1b[0m"), "one dot in ink, four hollow in the empty colour");
        let step = crate::render::motion::LOOP_STEP;
        assert_eq!(working_meter(step * 2, &lk), format!("{ink}●●●\x1b[0m{empty}○○\x1b[0m"), "the meter moves");
        assert_eq!(working_meter(step * (WORKING_DOTS as u32 - 1), &lk), format!("{ink}●●●●●\x1b[0m"), "then fills");
        assert_eq!(working_meter(Duration::ZERO, &lk), working_meter(step * (WORKING_DOTS as u32 + 1), &lk), "the loop empties, then starts again");
        assert_eq!(working_meter(step * WORKING_DOTS as u32, &lk), format!("{empty}○○○○○\x1b[0m"), "empty for a step");
        let plain = Look::with(crate::render::Style::off(), crate::render::ColorDepth::TrueColor, crate::render::look::DARK);
        for t in [Duration::ZERO, step * 2, step * 7] {
            assert_eq!(working_meter(t, &plain), "●●●○○", "with colour off the meter keeps still and reads without colour");
        }
    }

    #[test]
    fn working_time_reads_seconds_then_minutes() {
        assert_eq!(working_time(Duration::from_millis(900)), "0s");
        assert_eq!(working_time(Duration::from_secs(59)), "59s");
        assert_eq!(working_time(Duration::from_secs(72)), "1m 12s");
        assert_eq!(working_time(Duration::from_secs(3605)), "60m 05s");
    }

    #[test]
    fn status_line_fits_every_width() {
        let cases = [
            ("codex · gpt-6-luna", Some("shell cargo test --all-targets -- --nocapture")),
            ("claude · opus", Some("Edit 日本語のファイル名/とても長い/パス.rs")),
            ("grok", Some("🚀🚀🚀 thinking 🚀🚀🚀")),
            ("日本語モデル", None),
        ];
        for (label, activity) in cases {
            for w in 0..60 {
                for style in [ON, OFF] {
                    let s = status_line(label, Duration::from_secs(7), activity, w, style);
                    assert!(display_width(&s) <= w, "{s:?} at {w}");
                    if !style.enabled {
                        no_esc(&s);
                    }
                }
            }
        }
        let s = status_line("codex", Duration::from_secs(1), Some("a very long activity description"), 20, OFF);
        assert!(s.ends_with('…'));
        assert_eq!(display_width(&s), 20);
        assert!(!status_line("x", Duration::ZERO, Some("a\nb"), 80, OFF).contains('\n'));
    }

}
