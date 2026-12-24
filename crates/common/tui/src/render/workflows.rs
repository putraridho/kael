//! `/workflows`: what orchestration is doing in this project: whether it is on, the workers
//! still open (running, or done and waiting for the planner to merge or discard them), the
//! recent delegations with who did them and how they went, and the last day's totals.

use crate::render::look::{dashed, menu_top, section, Look};
use crate::render::style::Style;
use crate::render::text::human_duration;
use crate::render::width::{clamp_width, truncate_to_width};

/// An open worker, ready to print.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenWorkerRow {
    pub id: String,
    pub provider: String,
    pub model: String,
    /// How long ago it started.
    pub age_ms: u64,
    pub running: bool,
    pub shown: usize,
    pub merged: usize,
}

/// One delegation attempt, ready to print.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelegationRow {
    /// `2h ago`.
    pub ago: String,
    pub id: String,
    pub task: String,
    pub provider: String,
    pub model: String,
    pub ok: bool,
    pub error_kind: Option<String>,
    pub wall_ms: u64,
    pub files: usize,
    pub tools: usize,
    pub attempt: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkflowFacts {
    pub orchestrate: bool,
    pub open: Vec<OpenWorkerRow>,
    pub recent: Vec<DelegationRow>,
    /// Over the last 24 hours: delegations, how many succeeded, worker time.
    pub day: (usize, usize, u64),
}

use crate::render::text::plural;

/// The `/workflows` sheet: `━━ ORCHESTRATION ──── on`, then OPEN WORKERS and RECENT
/// DELEGATIONS as sections, and the last day's totals below a dashed rule. Providers are
/// named, never coloured; a running worker is `▶`, one waiting for review `◆` in amber, a
/// delegation that passed `✓` in green and one that failed `✗` in rust.
pub fn workflows_text(f: &WorkflowFacts, style: Style, width: usize) -> String {
    let width = clamp_width(width);
    let lk = Look::new(style);
    let who = |p: &str, m: &str| lk.secondary(&format!("{p} · {m}"));
    let (state, about) = if f.orchestrate {
        ("on", "a planner may hand independent pieces to cheaper workers · /orchestrate off")
    } else {
        ("off", "every turn runs on one model · /orchestrate on")
    };
    let mut out = vec![menu_top("orchestration", state, width, &lk), lk.faint(about), String::new()];

    out.push(section("open workers", &f.open.len().to_string(), width, &lk));
    if f.open.is_empty() {
        out.push(format!("  {}", lk.faint("none: nothing is running or waiting for review")));
    }
    for w in &f.open {
        let (mark, status) = if w.running {
            (lk.ink("▶"), lk.ink(&format!("running {}", human_duration(w.age_ms))))
        } else {
            let seen = lk.faint(&format!(" · {} seen, {} merged", plural(w.shown, "file", "files"), w.merged));
            (lk.decide("◆"), format!("{}{seen}", lk.decide("waiting for the planner to review")))
        };
        out.push(format!("  {mark} {}  {}   {status}", lk.strong(&w.id), who(&w.provider, &w.model)));
    }
    out.push(String::new());

    out.push(section("recent delegations", &f.recent.len().to_string(), width, &lk));
    if f.recent.is_empty() {
        out.push(format!("  {}", lk.faint("none in this project yet; with orchestration on, a big task is split across workers")));
    }
    let task_w = f.recent.iter().map(|r| r.task.chars().count()).max().unwrap_or(0);
    for r in f.recent.iter().rev() {
        let outcome = if r.ok {
            let facts = lk.faint(&format!(" · {} · {}", plural(r.files, "file", "files"), plural(r.tools, "tool call", "tool calls")));
            format!("{} {}{facts}", lk.added("✓"), lk.secondary(&human_duration(r.wall_ms)))
        } else {
            let why = r.error_kind.clone().unwrap_or_else(|| "failed".into());
            let retry = if r.attempt > 1 { format!(" (attempt {})", r.attempt) } else { String::new() };
            format!("{} {}", lk.alert("✗"), lk.alert(&format!("{why}{retry}")))
        };
        let task = format!("{:<task_w$}", r.task);
        out.push(format!("  {}  {}  {}  {}   {outcome}", lk.faint(&format!("{:>8}", r.ago)), lk.ink(&r.id), lk.ink(&task), who(&r.provider, &r.model)));
    }
    let (n, ok, ms) = f.day;
    if n > 0 {
        out.push(dashed(width, &lk));
        out.push(lk.faint(&format!("last 24 hours: {} · {ok} done · {} failed · {} of worker time", plural(n, "delegation", "delegations"), n - ok, human_duration(ms))));
    }
    out.iter().map(|l| truncate_to_width(l, width)).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::test_facts::*;
    use crate::render::{display_width, strip_ansi};

    fn facts() -> WorkflowFacts {
        WorkflowFacts {
            orchestrate: true,
            open: vec![
                OpenWorkerRow { id: "w1".into(), provider: "codex".into(), model: "gpt-6.1-sol".into(), age_ms: 130_000, running: true, shown: 0, merged: 0 },
                OpenWorkerRow { id: "w2".into(), provider: "gemini".into(), model: "gemini-4-argon".into(), age_ms: 9_000, running: false, shown: 2, merged: 0 },
            ],
            recent: vec![
                DelegationRow { ago: "2h ago".into(), id: "w0".into(), task: "tests".into(), provider: "codex".into(), model: "gpt-6".into(), ok: false, error_kind: Some("quota".into()), wall_ms: 4000, files: 0, tools: 0, attempt: 1 },
                DelegationRow { ago: "5m ago".into(), id: "w1".into(), task: "feature".into(), provider: "claude".into(), model: "claude-sonnet-5-5".into(), ok: true, error_kind: None, wall_ms: 72_000, files: 2, tools: 18, attempt: 2 },
            ],
            day: (2, 1, 76_000),
        }
    }

    #[test]
    fn workflows_show_the_state_open_workers_recent_delegations_and_the_day() {
        let s = workflows_text(&facts(), OFF, 120);
        let first: Vec<&str> = s.lines().take(4).collect();
        assert!(first[0].starts_with("━━ ORCHESTRATION ─") && first[0].ends_with(" on"), "{s}");
        assert!(first[1].starts_with("a planner may hand independent pieces"), "{s}");
        assert!(first[3].starts_with("OPEN WORKERS ─") && first[3].ends_with(" 2"), "{s}");
        assert!(s.contains("\n  ▶ w1  codex · gpt-6.1-sol   running 2m10s\n"), "{s}");
        assert!(s.contains("\n  ◆ w2  gemini · gemini-4-argon   waiting for the planner to review · 2 files seen, 0 merged\n"), "{s}");
        assert!(s.contains("\nRECENT DELEGATIONS ─"), "{s}");
        let newest = s.find("w1  feature").unwrap_or(usize::MAX);
        let older = s.find("w0  tests").unwrap_or(0);
        assert!(newest < older, "newest first: {s}");
        assert!(s.contains("claude · claude-sonnet-5-5   ✓ 1m12s · 2 files · 18 tool calls"), "{s}");
        assert!(s.contains("✗ quota"), "{s}");
        assert!(s.ends_with("┄\nlast 24 hours: 2 delegations · 1 done · 1 failed · 1m16s of worker time"), "{s}");
        assert_eq!(strip_ansi(&workflows_text(&facts(), ON, 120)), s);
        for line in workflows_text(&facts(), OFF, 40).lines() {
            assert!(display_width(line) <= 40, "{line}");
        }
    }

    #[test]
    fn an_empty_project_says_what_orchestration_would_do() {
        let s = workflows_text(&WorkflowFacts::default(), OFF, 100);
        assert!(s.starts_with("━━ ORCHESTRATION ─") && s.lines().next().unwrap().ends_with(" off"), "{s}");
        assert!(s.contains("\nevery turn runs on one model · /orchestrate on\n"), "{s}");
        assert!(!s.contains('┄'), "no day totals without delegations: {s}");
        assert!(s.contains("none: nothing is running or waiting for review"));
        assert!(s.contains("none in this project yet"));
        no_esc(&s);
    }
}
