//! `✓ TEAM DONE`: what a team did in one turn, set under the planner's answer. One row per
//! part (who did it and how long it took, a retry marked, a failed attempt struck through),
//! then the turn's time and the files it changed.
//!
//! Costs are not shown: a worker's spend is not recorded per attempt yet, so neither the cost
//! column nor the savings line against one model alone can be filled honestly.

use crate::render::look::{caps, dashed, titled, Line, Look};
use crate::render::text::elapsed_clock as clock;
use crate::render::width::pad_to_width;
use crate::render::{display_width, human_duration, Style};
use crate::views::agent_render::{body_width, clamp_width, fit, under_gutter};

/// One row of the table: a part and the worker that carried it (or the planner's own).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoneRow {
    pub part: String,
    /// `w1 codex`, or the planner's name.
    pub who: String,
    pub ms: u64,
    /// A later try at its part (after another worker failed it).
    pub retry: bool,
    pub failed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamDone {
    /// The planner's row first, then each worker attempt in the order they started.
    pub rows: Vec<DoneRow>,
    /// The whole turn.
    pub elapsed_ms: u64,
    /// (files, lines added, lines removed) the turn changed.
    pub files: Option<(usize, u32, u32)>,
}

/// The `✓ TEAM DONE` block.
pub fn team_done_view(t: &TeamDone, width: usize, style: Style) -> String {
    let width = clamp_width(width);
    let lk = Look::new(style);
    let room = body_width(width);
    let failed = t.rows.iter().filter(|r| r.failed).count();
    let right = if failed > 0 { lk.faint(&format!("{failed} failed and replaced")) } else { String::new() };
    let mut out = vec![titled(&lk.added(&caps("✓ team done")), &right, Line::SECTION, room, &lk), String::new()];
    let part_w = t.rows.iter().map(|r| display_width(&r.part)).chain([4]).max().unwrap_or(4).min(room / 3) + 3;
    let who_w = t.rows.iter().map(|r| display_width(&r.who) + if r.retry { 8 } else { 0 }).chain([3]).max().unwrap_or(3).min(room / 3) + 3;
    out.push(lk.faint(&format!("{}{}time", pad_to_width("part", part_w), pad_to_width("who", who_w))));
    for r in &t.rows {
        let part = pad_to_width(&fit(&r.part, part_w - 3), part_w);
        let who = if r.retry { format!("{} {}", r.who, lk.faint("(retry)")) } else { r.who.clone() };
        let who = pad_to_width(&who, who_w);
        let row = format!("{part}{who}{}", clock(r.ms));
        out.push(if r.failed { lk.faint(&lk.style.strike(&crate::render::strip_ansi(&row))) } else { lk.ink(&row) });
    }
    out.push(dashed(room, &lk));
    let mut tail = vec![lk.ink(&human_duration(t.elapsed_ms))];
    if let Some((n, add, del)) = t.files.filter(|f| f.0 > 0) {
        tail.push(format!("{} {} {}", lk.ink(&format!("{n} {}", if n == 1 { "file" } else { "files" })), lk.added(&format!("+{add}")), lk.alert(&format!("-{del}"))));
    }
    out.push(tail.join(&lk.faint(" · ")));
    out.push(lk.faint("/diff to see the changes · /undo to take them back"));
    under_gutter(&out, width, &lk)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::strip_ansi;

    fn done() -> TeamDone {
        let row = |part: &str, who: &str, ms: u64, retry: bool, failed: bool| DoneRow { part: part.into(), who: who.into(), ms, retry, failed };
        TeamDone {
            rows: vec![row("plan", "opus", 72_000, false, false), row("tests", "w1 codex", 128_000, false, false), row("docs", "w2 gemini", 38_000, false, true), row("docs", "w3 claude", 52_000, true, false)],
            elapsed_ms: 252_000,
            files: Some((3, 54, 13)),
        }
    }

    #[test]
    fn team_done_lists_each_part_who_did_it_and_how_long() {
        let text = team_done_view(&done(), 90, Style::off());
        let rows: Vec<&str> = text.lines().collect();
        assert!(rows[0].trim_start().starts_with("✓ TEAM DONE ─") && rows[0].ends_with("1 failed and replaced"), "{text}");
        assert_eq!(rows[2].trim(), "part    who                 time");
        assert_eq!(rows[3].trim(), "plan    opus                1:12");
        assert_eq!(rows[4].trim(), "tests   w1 codex            2:08");
        assert_eq!(rows[6].trim(), "docs    w3 claude (retry)   0:52");
        assert!(rows[8].contains("4m12s · 3 files +54 -13"), "{text}");
        assert!(!text.contains('$'), "no cost is made up");
        let on = team_done_view(&done(), 90, Style::on());
        assert_eq!(strip_ansi(&on), text);
        assert!(on.contains("\x1b[9m"), "the failed attempt is struck through");
    }
}
