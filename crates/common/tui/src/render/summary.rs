//! The quiet faint row after a turn.

use crate::render::look::{Look, GUTTER};
use crate::render::style::Style;
use crate::render::text::{human_count, human_duration, plural};

/// What a finished turn looked like, for the one-line summary.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SummaryFacts {
    pub ok: bool,
    pub cancelled: bool,
    pub provider: String,
    pub model: String,
    /// The model that was asked for, when the provider served a different one (`model`).
    pub requested_model: Option<String>,
    pub elapsed_ms: u64,
    pub in_tokens: u64,
    pub cached_tokens: u64,
    pub out_tokens: u64,
    /// (provider, its busiest plan window's short name, fraction used 0..1)
    pub plan: Option<(String, String, f64)>,
    /// How much of that window this turn used (0..1), when a reading from before the turn
    /// exists, and the window's short name (`5h`, `week`).
    pub plan_added: Option<(f64, String)>,
    /// (files, lines added, lines removed)
    pub files_changed: Option<(usize, u32, u32)>,
    /// The model's thoughts this turn that the chat left out (`/thinking` is off);
    /// 0 when there were none or they were shown in full.
    pub thoughts: usize,
    /// Tool calls folded in minimal mode (`/tools` is minimal); 0 when none were folded
    /// or `/tools detail` is active.
    pub folded_tools: usize,
}

/// The turn's mark: `✓` answered in added (done); `✗` failed and `■` stopped in alert. The
/// marks are the only colour a summary carries.
fn outcome_mark(f: &SummaryFacts, lk: &Look) -> String {
    if f.cancelled {
        lk.alert("■")
    } else if f.ok {
        lk.added("✓")
    } else {
        lk.alert("✗")
    }
}

/// The plan window's text, brought up to secondary once it is 80% used or more.
fn plan_part(provider: &str, window: &str, pct: u32, lk: &Look) -> String {
    let text = plan_text(provider, window, pct);
    if pct >= 80 {
        lk.secondary(&text)
    } else {
        lk.faint(&text)
    }
}

/// The quiet faint row after a turn: `✓ codex · gpt-6-luna · 14s · in 45K (cached 40K) ·
/// out 189 · claude 5h 32% · 3 files +12 −4`; `■ stopped · 3s` when cancelled; `✗`
/// when it failed. A plan window at 80% or more steps up to secondary. Providers are named,
/// never coloured.
pub fn turn_summary(f: &SummaryFacts, style: Style) -> String {
    turn_summary_in(f, &Look::new(style))
}

fn turn_summary_in(f: &SummaryFacts, lk: &Look) -> String {
    let time = human_duration(f.elapsed_ms);
    let mark = outcome_mark(f, lk);
    if f.cancelled {
        return format!("{mark} {}", lk.faint(&format!("stopped · {time}")));
    }
    let mut parts: Vec<String> = Vec::new();
    if f.provider.is_empty() {
        if !f.ok {
            parts.push(lk.faint("failed"));
        }
    } else if f.model.is_empty() {
        parts.push(lk.faint(&f.provider));
    } else if let Some(requested) = &f.requested_model {
        parts.push(lk.faint(&format!("{} · {} (requested {requested})", f.provider, f.model)));
    } else {
        parts.push(lk.faint(&format!("{} · {}", f.provider, f.model)));
    }
    parts.push(lk.faint(&time));
    if f.in_tokens > 0 || f.out_tokens > 0 {
        let cached = if f.cached_tokens > 0 { format!(" (cached {})", human_count(f.cached_tokens)) } else { String::new() };
        parts.push(lk.faint(&format!("in {}{cached}", human_count(f.in_tokens))));
        parts.push(lk.faint(&format!("out {}", human_count(f.out_tokens))));
    }
    if let Some((p, w, pct)) = plan_pct(f) {
        parts.push(plan_part(p, w, pct, lk));
    }
    if let Some(files) = files_text(f) {
        parts.push(lk.faint(&files));
    }
    format!("{mark} {}", parts.join(&lk.faint(" · ")))
}

/// The turn's closing row on the interactive screen: one quiet faint row with only what a
/// person looks for, so the next prompt stands out: `  Worked for 14s · ✓ codex · 3 files
/// +12 −4 · 8 thoughts hidden by /thinking off`; `  ■ Stopped after 3s` when cancelled. The model is on the route row that led the
/// turn; token counts live in `/cost`; the plan window shows only once it is 80% used or more.
pub fn turn_closing(f: &SummaryFacts, style: Style) -> String {
    turn_closing_in(f, &Look::new(style))
}

fn turn_closing_in(f: &SummaryFacts, lk: &Look) -> String {
    let time = human_duration(f.elapsed_ms);
    let mark = outcome_mark(f, lk);
    if f.cancelled {
        return format!("{}{mark} {}", " ".repeat(GUTTER), lk.faint(&format!("Stopped after {time}")));
    }
    let mut parts = vec![lk.faint(&format!("Worked for {time}"))];
    if !f.provider.is_empty() {
        parts.push(format!("{mark} {}", lk.faint(&f.provider)));
    } else if !f.ok {
        parts.push(format!("{mark} {}", lk.faint("failed")));
    }
    if let Some(added) = plan_added_text(f) {
        parts.push(lk.faint(&added));
    }
    if let Some((p, w, pct)) = plan_pct(f).filter(|(_, _, pct)| *pct >= 80) {
        parts.push(plan_part(p, w, pct, lk));
    }
    if let Some(files) = files_text(f) {
        parts.push(lk.faint(&files));
    }
    if f.thoughts > 0 {
        parts.push(lk.faint(&format!("{} hidden by /thinking off", plural(f.thoughts, "thought", "thoughts"))));
    }
    if f.folded_tools > 0 {
        parts.push(lk.faint(&format!("{} folded (/tools show)", plural(f.folded_tools, "tool call", "tool calls"))));
    }
    format!("{}{}", " ".repeat(GUTTER), parts.join(&lk.faint(" · ")))
}

/// The turn's share of its plan window, `+2% of codex 5h` (`+<1%` under half a percent),
/// when a reading from before the turn exists.
pub fn plan_added_text(f: &SummaryFacts) -> Option<String> {
    let (p, _, _) = f.plan.as_ref()?;
    let (added, window) = f.plan_added.as_ref()?;
    let pct = (added.clamp(0.0, 1.0) * 100.0).round() as u32;
    let share = if pct == 0 { "<1".to_string() } else { pct.to_string() };
    Some(format!("+{share}% of {p} {window}").trim_end().to_string())
}

/// The plan window's provider, its short window name, and how full it is, in whole percent
/// (at most 100).
fn plan_pct(f: &SummaryFacts) -> Option<(&str, &str, u32)> {
    f.plan.as_ref().map(|(p, w, used)| (p.as_str(), w.as_str(), (used.clamp(0.0, 1.0) * 100.0).round() as u32))
}

fn plan_text(provider: &str, window: &str, pct: u32) -> String {
    format!("{provider} {window} {pct}%")
}

/// A plan window's short name: `five_hour` → `5h`, `seven_day` → `week`, whole-day minute
/// windows like `43200m` → `30d`.
pub fn window_name(window: &str) -> String {
    match window {
        "five_hour" => "5h".to_string(),
        "seven_day" => "week".to_string(),
        w => {
            if let Some(mins) = w.strip_suffix('m').and_then(|n| n.parse::<u64>().ok()) {
                if mins >= 1440 && mins % 1440 == 0 {
                    return format!("{}d", mins / 1440);
                }
            }
            w.replace('_', " ")
        }
    }
}

/// `3 files +12 −4`, or `None` when no file changed.
fn files_text(f: &SummaryFacts) -> Option<String> {
    let (n, added, removed) = f.files_changed.filter(|(n, _, _)| *n > 0)?;
    let lines = if added == 0 && removed == 0 { String::new() } else { format!(" +{added} −{removed}") };
    Some(format!("{}{lines}", plural(n, "file", "files")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::strip_ansi;
    use crate::render::test_facts::*;

    #[test]
    fn turn_summaries() {
        assert_eq!(
            turn_summary(&facts(), OFF),
            "✓ codex · gpt-6-luna · 14s · in 45K (cached 40K) · out 189 · claude 5h 32%"
        );
        let mut f = facts();
        f.files_changed = Some((3, 12, 4));
        assert_eq!(
            turn_summary(&f, OFF),
            "✓ codex · gpt-6-luna · 14s · in 45K (cached 40K) · out 189 · claude 5h 32% · 3 files +12 −4"
        );
        f.files_changed = Some((1, 0, 0));
        f.plan = None;
        f.cached_tokens = 0;
        assert_eq!(turn_summary(&f, OFF), "✓ codex · gpt-6-luna · 14s · in 45K · out 189 · 1 file");
        f.files_changed = Some((0, 0, 0));
        f.in_tokens = 0;
        f.out_tokens = 0;
        assert_eq!(turn_summary(&f, OFF), "✓ codex · gpt-6-luna · 14s");
        let cancelled = SummaryFacts { cancelled: true, elapsed_ms: 3_000, ..facts() };
        assert_eq!(turn_summary(&cancelled, OFF), "■ stopped · 3s");
        let failed = SummaryFacts { ok: false, elapsed_ms: 850, in_tokens: 0, out_tokens: 0, plan: None, ..facts() };
        assert_eq!(turn_summary(&failed, OFF), "✗ codex · gpt-6-luna · 850ms");
        let nothing = SummaryFacts { ok: false, elapsed_ms: 2_000, ..Default::default() };
        assert_eq!(turn_summary(&nothing, OFF), "✗ failed · 2s");
        let no_model = SummaryFacts { model: String::new(), ..facts() };
        assert!(turn_summary(&no_model, OFF).starts_with("✓ codex · 14s"));
    }

    #[test]
    fn a_served_model_notes_what_was_requested() {
        let f = SummaryFacts { requested_model: Some("gpt-6.1-sol".into()), ..facts() };
        assert_eq!(
            turn_summary(&f, OFF),
            "✓ codex · gpt-6-luna (requested gpt-6.1-sol) · 14s · in 45K (cached 40K) · out 189 · claude 5h 32%"
        );
    }

    #[test]
    fn the_closing_row_says_how_long_it_worked_and_who() {
        assert_eq!(turn_closing(&facts(), OFF), "       Worked for 14s · ✓ codex");
        assert_eq!(turn_closing(&SummaryFacts { thoughts: 8, ..facts() }, OFF), "       Worked for 14s · ✓ codex · 8 thoughts hidden by /thinking off");
        assert_eq!(turn_closing(&SummaryFacts { thoughts: 1, ..facts() }, OFF), "       Worked for 14s · ✓ codex · 1 thought hidden by /thinking off");
        let busy = SummaryFacts { plan: Some(("claude".into(), "5h".into(), 0.91)), files_changed: Some((2, 5, 1)), ..facts() };
        assert_eq!(turn_closing(&busy, OFF), "       Worked for 14s · ✓ codex · claude 5h 91% · 2 files +5 −1");
        let share = SummaryFacts { plan: Some(("codex".into(), "5h".into(), 0.2)), plan_added: Some((0.02, "5h".into())), ..facts() };
        assert_eq!(turn_closing(&share, OFF), "       Worked for 14s · ✓ codex · +2% of codex 5h", "the turn's share of its plan window");
        let tiny = SummaryFacts { plan_added: Some((0.001, "week".into())), ..share };
        assert_eq!(plan_added_text(&tiny).as_deref(), Some("+<1% of codex week"));
        let failed = SummaryFacts { ok: false, elapsed_ms: 850, ..facts() };
        assert_eq!(turn_closing(&failed, OFF), "       Worked for 850ms · ✗ codex");
        assert_eq!(turn_closing(&SummaryFacts { ok: false, elapsed_ms: 2_000, ..Default::default() }, OFF), "       Worked for 2s · ✗ failed");
        assert_eq!(turn_closing(&SummaryFacts { cancelled: true, elapsed_ms: 3_000, ..facts() }, OFF), "       ■ Stopped after 3s");
        let lk = truecolor();
        let on = turn_closing_in(&facts(), &lk);
        assert!(on.contains(&lk.faint("Worked for 14s")) && on.contains(&lk.added("✓")), "{on:?}");
        assert_eq!(strip_ansi(&turn_closing(&busy, ON)), turn_closing(&busy, OFF));
        let hot = turn_closing_in(&busy, &lk);
        assert!(hot.contains(&lk.secondary("claude 5h 91%")), "{hot:?}");
        assert!(turn_closing_in(&failed, &lk).contains(&lk.alert("✗")));
    }

    fn truecolor() -> Look {
        Look::with(ON, crate::render::ColorDepth::TrueColor, crate::render::look::DARK)
    }

    #[test]
    fn turn_summary_colours() {
        let lk = truecolor();
        let s = turn_summary_in(&facts(), &lk);
        assert!(s.starts_with(&format!("{} ", lk.added("✓"))), "a quiet row, the mark says done: {s:?}");
        assert!(s.contains(&lk.faint("codex · gpt-6-luna")), "providers are named, never coloured: {s:?}");
        assert!(!s.contains("\x1b[32m") && !s.contains("38;5;"), "{s:?}");
        assert_eq!(strip_ansi(&s), turn_summary(&facts(), OFF));
        assert_eq!(strip_ansi(&turn_summary(&facts(), ON)), turn_summary(&facts(), OFF));
        let hot = SummaryFacts { plan: Some(("claude".into(), "5h".into(), 0.93)), ..facts() };
        assert!(turn_summary_in(&hot, &lk).contains(&lk.secondary("claude 5h 93%")));
        assert!(turn_summary(&hot, OFF).ends_with("claude 5h 93%"));
        let over = SummaryFacts { plan: Some(("claude".into(), "5h".into(), 7.0)), ..facts() };
        assert!(turn_summary(&over, OFF).ends_with("claude 5h 100%"));
        let stopped = SummaryFacts { cancelled: true, ..facts() };
        assert!(turn_summary_in(&stopped, &lk).starts_with(&lk.alert("■")));
        let bad = SummaryFacts { ok: false, ..facts() };
        assert!(turn_summary_in(&bad, &lk).starts_with(&lk.alert("✗")));
    }

    #[test]
    fn window_name_shortens_whole_day_minute_windows() {
        assert_eq!(window_name("five_hour"), "5h");
        assert_eq!(window_name("seven_day"), "week");
        assert_eq!(window_name("43200m"), "30d");
        assert_eq!(window_name("42m"), "42m");
    }
}
