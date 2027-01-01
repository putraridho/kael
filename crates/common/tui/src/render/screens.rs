//! Whole screens: `/help`, `/status` and the `doctor` report, in the jev look.

use kael_shared::domain::kbd::{text, word};
use crate::command_table::{Group, COMMANDS, usage};
use kael_shared::domain::kbd::shortcuts::KEYS;
use crate::render::look::{caps, section, Look, Role};
use crate::render::style::Style;
use crate::render::summary::{turn_summary, SummaryFacts};
use crate::render::text::{one_line, plural};
use crate::render::width::{clamp_width, display_width, pad_to_width, truncate_to_width};
use crate::render::wrap::wrap_to_width;

/// The widest the command column of `/help` grows.
const COMMAND_COL_MAX: usize = 28;

/// The `/help` screen for `width` columns: a section title, then the commands in five groups
/// under faint capital labels, then the keys. Commands are in ink, what they do in secondary.
/// A description that does not fit wraps at a word, under itself; on a narrow terminal it goes
/// on the line under its command. No row is ever wider than `width`.
pub fn help_text(style: Style, width: usize) -> String {
    help_text_in(&Look::new(style), width)
}

fn help_text_in(lk: &Look, width: usize) -> String {
    let width = width.max(crate::render::MIN_WIDTH);
    let mut lines: Vec<String> = vec![section("commands & shortcuts", &plural(COMMANDS.len(), "command", "commands"), width, lk)];
    lines.extend(crate::render::wrap_to_width(text!("Type / to pick a command from a menu; ", word::TAB, " completes, ", word::ENTER, " runs."), width).iter().map(|l| lk.faint(l)));
    lines.push(String::new());
    let command_col = (COMMANDS.iter().map(|c| display_width(&usage(c))).max().unwrap_or(0) + 2).min(COMMAND_COL_MAX);
    let key_col = KEYS.iter().map(|(k, _)| display_width(k)).max().unwrap_or(0) + 2;
    let rows = |pairs: Vec<(String, &str)>, col: usize, lines: &mut Vec<String>| {
        let side = width >= 2 + col + 30;
        let (indent, room) = if side { (2 + col, width - 2 - col) } else { (4, width - 4) };
        for (key, about) in pairs {
            let wrapped: Vec<String> = crate::render::wrap_to_width(about, room).iter().map(|l| lk.secondary(l)).collect();
            if side && display_width(&key) + 2 <= col {
                for (i, part) in wrapped.iter().enumerate() {
                    let lead = if i == 0 { format!("  {}", lk.ink(&pad_to_width(&key, col))) } else { " ".repeat(indent) };
                    lines.push(format!("{lead}{part}"));
                }
            } else {
                lines.push(truncate_to_width(&format!("  {}", lk.ink(&key)), width));
                lines.extend(wrapped.iter().map(|part| format!("{}{part}", " ".repeat(indent))));
            }
        }
    };
    for (group, title) in [(Group::Model, "Model & routing"), (Group::Session, "Session"), (Group::Context, "Context & output"), (Group::Project, "Project"), (Group::Info, "Info")] {
        lines.push(lk.faint(&caps(title)));
        rows(COMMANDS.iter().filter(|c| c.group == group).map(|c| (usage(c), c.about)).collect(), command_col, &mut lines);
        lines.push(String::new());
    }
    lines.push(lk.faint(&caps("Keys")));
    rows(KEYS.iter().map(|(k, what)| (k.to_string(), *what)).collect(), key_col, &mut lines);
    lines.join("\n")
}


/// A provider that is ready, for `/status`.
#[derive(Debug, Clone, PartialEq)]
pub struct ReadyProvider {
    pub provider: String,
    pub plan: Option<String>,
    /// Fraction of its plan window used (0..1), when known.
    pub plan_used: Option<f64>,
    /// The short name of that window (`5h`, `week`), when `plan_used` is known.
    pub plan_window: Option<String>,
    /// Account credit left for a pay-per-token provider (`$12.34 left`), when known.
    pub credit: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StatusFacts {
    pub project: String,
    pub routing_on: bool,
    /// How the pin prints: `auto`, `codex`, `claude:claude-opus-5-5`.
    pub pin: String,
    pub orchestrate: bool,
    pub ready: Vec<ReadyProvider>,
    /// (provider, time left) for each provider cooling down after a limit.
    pub cooldowns: Vec<(String, String)>,
    pub last_turn: Option<SummaryFacts>,
    /// User turns in this session.
    pub turns: usize,
}

const LABEL_COLS: usize = 13;

/// The narrowest the `/status` title rule is drawn.
const STATUS_MIN_WIDTH: usize = 40;

fn status_row(label: &str, value: &str, lk: &Look) -> String {
    format!("  {}{value}", lk.faint(&pad_to_width(label, LABEL_COLS)))
}

/// `on` in ink, `off` in secondary.
fn on_off(on: bool, lk: &Look) -> String {
    if on {
        lk.ink("on")
    } else {
        lk.secondary("off")
    }
}

/// `/status`: a sheet under a `━━ STATUS ──── 4 turns` top rule, project, routing, pin, orchestration,
/// ready providers with plan use, cooldowns (`■`, the limit mark) and the last turn. Labels
/// are faint, values secondary, what is on in ink. Providers are named, never coloured.
/// `/status` for `width` columns: the rule is as wide as the longest row (never wider than
/// `width`), and every row is cut to the width.
pub fn status_text(f: &StatusFacts, style: Style, width: usize) -> String {
    status_text_in(f, &Look::new(style), width)
}

fn status_text_in(f: &StatusFacts, lk: &Look, width: usize) -> String {
    let limit = width.max(crate::render::MIN_WIDTH);
    let mut rows = vec![status_row("Project", &lk.secondary(&one_line(&f.project)), lk)];
    let routing = if f.routing_on { on_off(true, lk) } else { format!("{} {}", on_off(false, lk), lk.faint("(by tier)")) };
    rows.push(status_row("Routing", &routing, lk));
    rows.push(status_row("Model", &lk.secondary(&one_line(&f.pin)), lk));
    rows.push(status_row("Workers", &on_off(f.orchestrate, lk), lk));
    if f.ready.is_empty() {
        rows.push(status_row("Providers", &lk.decide("none ready: see /providers or `kael doctor`"), lk));
    }
    for (i, p) in f.ready.iter().enumerate() {
        let mut v = lk.ink(&format!("● {}", p.provider));
        if let Some(plan) = &p.plan {
            v.push_str(&format!("  {}", lk.faint(&one_line(plan))));
        }
        if let Some(used) = p.plan_used {
            let pct = (used.clamp(0.0, 1.0) * 100.0).round() as u32;
            let window = p.plan_window.as_deref().map(|w| format!("{w} ")).unwrap_or_default();
            let text = format!("plan {window}{pct}% used");
            v.push_str(&format!("  {}", if pct >= 80 { lk.ink(&text) } else { lk.faint(&text) }));
        }
        if let Some(credit) = &p.credit {
            v.push_str(&format!("  {}", lk.faint(&one_line(credit))));
        }
        rows.push(status_row(if i == 0 { "Providers" } else { "" }, &v, lk));
    }
    for (i, (p, left)) in f.cooldowns.iter().enumerate() {
        let v = format!("{} {} {}", lk.alert("■"), lk.secondary(p), lk.alert(&format!("for {left}")));
        rows.push(status_row(if i == 0 { "Cooling down" } else { "" }, &v, lk));
    }
    let last = f.last_turn.as_ref().map_or_else(|| lk.faint("none yet"), |t| turn_summary(t, lk.style));
    rows.push(status_row("Last turn", &last, lk));
    let turns = if f.turns == 0 { "no turns yet".to_string() } else { plural(f.turns, "turn", "turns") };
    let width = rows.iter().map(|r| display_width(&crate::render::strip_ansi(r))).max().unwrap_or(0).max(STATUS_MIN_WIDTH).min(limit);
    let mut out = vec![crate::render::look::menu_top("status", &turns, width, lk), String::new()];
    out.extend(rows.iter().map(|r| truncate_to_width(r, limit)));
    out.join("\n")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Ok,
    Info,
    Warn,
    Fail,
}

/// One finding of `kael doctor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorItem {
    pub severity: Severity,
    pub title: String,
    pub detail: String,
    /// Commands (or slash commands) that fix it.
    pub fix: Vec<String>,
}

/// The mark and the role of a finding's title: `✓` passed and `○` a note (secondary), `◆`
/// worth a look (decide), `✗` to fix (alert, mark and title both).
fn severity_mark(s: Severity, lk: &Look) -> (String, Role) {
    match s {
        Severity::Ok => (lk.secondary("✓"), Role::Secondary),
        Severity::Info => (lk.faint("○"), Role::Secondary),
        Severity::Warn => (lk.decide("◆"), Role::Ink),
        Severity::Fail => (lk.alert("✗"), Role::Alert),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FixKind {
    Slash,
    Shell,
    Prose,
}

fn is_shell_command(fix: &str) -> bool {
    let cmd = fix.split_whitespace().next().unwrap_or("");
    if cmd.is_empty() || cmd.starts_with('/') {
        return false;
    }
    if matches!(
        cmd,
        "claude"
            | "codex"
            | "agy"
            | "grok"
            | "dsh"
            | "kael"
            | "jev-code"
            | "npm"
            | "npx"
            | "curl"
            | "wget"
            | "mkdir"
            | "chmod"
            | "git"
            | "sudo"
            | "brew"
            | "apt"
            | "apt-get"
            | "dnf"
            | "pacman"
            | "sh"
            | "bash"
            | "zsh"
            | "irm"
            | "export"
            | "echo"
    ) {
        return true;
    }
    cmd.starts_with("./")
        || (cmd.contains('-') && cmd.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_'))
}

fn fix_kind(fix: &str) -> FixKind {
    if fix.starts_with('/') {
        FixKind::Slash
    } else if is_shell_command(fix) {
        FixKind::Shell
    } else {
        FixKind::Prose
    }
}

fn fix_lead(kind: FixKind, lk: &Look) -> String {
    match kind {
        FixKind::Slash => lk.faint("type"),
        FixKind::Shell => lk.decide("$"),
        FixKind::Prose => lk.faint("·"),
    }
}

/// A single-line fix when it fits without wrapping or truncating: `type /terminal-setup install`
/// for a slash command, `$ codex login` for a shell command, `· ...` for prose.
fn fix_inline(fix: &str, lk: &Look) -> (String, usize) {
    let fix = one_line(fix);
    let lead = fix_lead(fix_kind(&fix), lk);
    let w = 2 + display_width(&fix);
    (format!("{lead} {}", lk.secondary(&fix)), w)
}

/// A fix wrapped cleanly onto indented rows so URLs and commands are never cut off with `…`.
fn fix_wrapped(fix: &str, width: usize, lk: &Look) -> Vec<String> {
    let fix = one_line(fix);
    let lead = fix_lead(fix_kind(&fix), lk);
    let room = width.saturating_sub(4).max(1);
    wrap_to_width(&fix, room)
        .into_iter()
        .enumerate()
        .map(|(i, part)| {
            if i == 0 {
                format!("  {lead} {}", lk.secondary(&part))
            } else {
                format!("    {}", lk.secondary(&part))
            }
        })
        .collect()
}

/// The doctor's findings in the order given (callers put problems first): a mark and title
/// per item, the first fix on the same row after it when it fits (`✗ Shift-Enter sends …
/// type /terminal-setup install`), the detail faint and wrapped under it, and any other fix on
/// its own indented, wrapped rows. Nothing wider than `width`.
pub fn doctor_report(items: &[DoctorItem], style: Style, width: usize) -> String {
    doctor_report_in(items, &Look::new(style), width)
}

fn doctor_report_in(items: &[DoctorItem], lk: &Look, width: usize) -> String {
    let width = clamp_width(width);
    let mut lines: Vec<String> = Vec::new();
    for it in items {
        let (mark, role) = severity_mark(it.severity, lk);
        let title = truncate_to_width(&one_line(&it.title), width - 2);
        let mut row = format!("{mark} {}", lk.paint(role, &title));
        let used = 2 + display_width(&title);
        let mut fixes = it.fix.iter();
        let mut below = Vec::new();
        if let Some(first) = fixes.next() {
            let (text, w) = fix_inline(first, lk);
            if used + 3 + w <= width {
                row.push_str(&format!("   {text}"));
            } else {
                below.extend(fix_wrapped(first, width, lk));
            }
        }
        for f in fixes {
            below.extend(fix_wrapped(f, width, lk));
        }
        lines.push(row);
        let detail = it.detail.trim();
        if !detail.is_empty() {
            let clean = detail.lines().map(one_line).collect::<Vec<_>>().join("\n");
            lines.extend(wrap_to_width(&clean, width - 2).into_iter().map(|l| format!("  {}", lk.faint(&l))));
        }
        lines.extend(below);
    }
    lines.join("\n")
}

/// How the checks came out, for the doctor's title: `7 checks · 1 to fix`, `· 2 to look at`
/// for warnings, `all good` when nothing needs doing.
pub fn doctor_summary(items: &[DoctorItem], style: Style) -> String {
    let count = |s: Severity| items.iter().filter(|i| i.severity == s).count();
    let (fails, warns) = (count(Severity::Fail), count(Severity::Warn));
    let mut parts = vec![plural(items.len(), "check", "checks")];
    if fails > 0 {
        parts.push(format!("{fails} to fix"));
    }
    if warns > 0 {
        parts.push(format!("{warns} to look at"));
    }
    if fails + warns == 0 {
        parts.push("all good".to_string());
    }
    Look::new(style).faint(&parts.join(" · "))
}

/// The doctor's closing verdict, last so `kael doctor | tail -1` answers: `✓ All good`, or
/// the worst mark and the counts, `✗ 1 problem · 2 warnings` (rust) or `◆ 2 warnings` (amber).
pub fn doctor_verdict(items: &[DoctorItem], style: Style) -> String {
    let lk = Look::new(style);
    let count = |s: Severity| items.iter().filter(|i| i.severity == s).count();
    let (fails, warns) = (count(Severity::Fail), count(Severity::Warn));
    let mut parts = Vec::new();
    if fails > 0 {
        parts.push(plural(fails, "problem", "problems"));
    }
    if warns > 0 {
        parts.push(plural(warns, "warning", "warnings"));
    }
    let text = parts.join(" · ");
    match (fails, warns) {
        (0, 0) => format!("{} {}", lk.added("✓"), lk.ink("All good")),
        (0, _) => lk.decide(&format!("◆ {text}")),
        _ => lk.alert(&format!("✗ {text}")),
    }
}

/// The doctor's title: `DOCTOR ──────── 7 CHECKS · 1 TO FIX`.
pub fn doctor_title(items: &[DoctorItem], style: Style, width: usize) -> String {
    section("doctor", &doctor_summary(items, Style::off()), clamp_width(width), &Look::new(style))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{strip_ansi, MIN_WIDTH};
    use crate::render::test_facts::*;

    fn truecolor() -> Look {
        Look::with(ON, crate::render::ColorDepth::TrueColor, crate::render::look::DARK)
    }

    #[test]
    fn help_lists_every_command_and_key() {
        let s = help_text(OFF, 100);
        no_esc(&s);
        for c in [
            "/help", "/status", "/providers [refresh|probe|<name> on|off]", "/doctor", "/model [target]", "/provider auto|off", "/agents",
            "/diff [--all|--turn N|--review|--split|--export F] [file]", "/undo", "/rewind [turn]", "/resume", "/new", "/quit",
        ] {
            assert!(s.contains(c), "{c}\n{s}");
        }
        for k in ["Ctrl-C", "stop the running turn", "Ctrl-D", "Alt-Enter", "↑ / ↓", "Tab"] {
            assert!(s.contains(k), "{k}");
        }
        let ls = lines(&s);
        assert!(ls[0].starts_with("COMMANDS & SHORTCUTS ─") && ls[0].ends_with(&format!(" {} COMMANDS", COMMANDS.len())), "{}", ls[0]);
        let at = |h: &str| ls.iter().position(|l| *l == h).unwrap_or_else(|| panic!("{h}"));
        assert!(at("MODEL & ROUTING") < at("SESSION") && at("SESSION") < at("INFO") && at("INFO") < at("KEYS"));
        let line_of = |c: &str| ls.iter().position(|l| l.trim_start().starts_with(c)).unwrap();
        assert!(line_of("/model") > at("MODEL & ROUTING") && line_of("/model") < at("SESSION"));
        assert!(line_of("/undo") > at("SESSION") && line_of("/undo") < at("INFO"));
        assert!(line_of("/doctor") > at("INFO") && line_of("/doctor") < at("KEYS"));
        assert_eq!(strip_ansi(&help_text(ON, 100)), s);
        let lk = truecolor();
        let on = help_text_in(&lk, 100);
        assert!(on.contains(&lk.faint("KEYS")), "group labels are faint capitals");
        assert!(on.contains(&lk.ink(&pad_to_width("/undo", 28))) || on.contains(&lk.ink("/undo")), "commands in ink");
        assert!(!on.contains("\x1b[36m"), "no cyan: {on:?}");
    }

    #[test]
    fn help_fits_every_width_and_never_splits_a_word() {
        for width in [MIN_WIDTH, 50, 60, 80, 100, 200] {
            let s = help_text(OFF, width);
            for line in s.lines() {
                assert!(crate::render::display_width(line) <= width, "{line:?} at {width}");
            }
            if width >= 50 {
                assert!(s.contains("Summarise the conversation"), "{s}");
            }
            assert!(!s.contains("summa\n"), "{s}");
        }
        let narrow = help_text(OFF, 50);
        assert!(narrow.contains("  /permissions [allow|remove|dir <x>]\n    Show or change"), "under the command when narrow: {narrow}");
    }

    #[test]
    fn help_columns_align() {
        let s = help_text(OFF, 100);
        let col = s.lines().find(|l| l.trim_start().starts_with("/new")).map(|l| l.find("Start").unwrap()).unwrap();
        let col2 = s.lines().find(|l| l.trim_start().starts_with("/model [target]")).map(|l| l.find("Pin").unwrap()).unwrap();
        assert_eq!(col, col2);
    }

    #[test]
    fn status_text_layout() {
        let f = StatusFacts {
            project: "/home/me/proj".into(),
            routing_on: true,
            pin: "auto".into(),
            orchestrate: false,
            ready: vec![
                ReadyProvider { provider: "claude".into(), plan: Some("max_5x".into()), plan_used: Some(0.32), plan_window: Some("5h".into()), credit: None },
                ReadyProvider { provider: "codex".into(), plan: None, plan_used: None, plan_window: None, credit: None },
                ReadyProvider { provider: "deepseek".into(), plan: None, plan_used: None, plan_window: None, credit: Some("$4.20 left".into()) },
            ],
            cooldowns: vec![("gemini".into(), "1h 5m".into())],
            last_turn: Some(SummaryFacts { ok: true, provider: "codex".into(), model: "g".into(), elapsed_ms: 2000, ..Default::default() }),
            turns: 4,
        };
        assert_eq!(
            status_text(&f, OFF, 200),
            "━━ STATUS ─────────────────────────────── 4 turns\n\n  Project      /home/me/proj\n  Routing      on\n  Model        auto\n  Workers      off\n  Providers    ● claude  max_5x  plan 5h 32% used\n               ● codex\n               ● deepseek  $4.20 left\n  Cooling down ■ gemini for 1h 5m\n  Last turn    ✓ codex · g · 2s"
        );
        let bare = StatusFacts { project: "/p".into(), pin: "codex".into(), turns: 1, ..Default::default() };
        assert_eq!(
            status_text(&bare, OFF, 200),
            "━━ STATUS ───────────────────────────────────────── 1 turn\n\n  Project      /p\n  Routing      off (by tier)\n  Model        codex\n  Workers      off\n  Providers    none ready: see /providers or `kael doctor`\n  Last turn    none yet"
        );
        let fresh = StatusFacts { ..Default::default() };
        assert!(status_text(&fresh, OFF, 200).starts_with("━━ STATUS ─") && status_text(&fresh, OFF, 200).lines().next().unwrap().ends_with(" no turns yet"));
        assert_eq!(strip_ansi(&status_text(&f, ON, 200)), status_text(&f, OFF, 200));
        let long = StatusFacts { project: format!("/home/{}", "deep/".repeat(60)), ..f.clone() };
        for w in [20, 40, 80] {
            for l in status_text(&long, ON, w).lines() {
                assert!(display_width(&strip_ansi(l)) <= w, "{w}: {l:?}");
            }
        }
        let lk = truecolor();
        let hot = StatusFacts { ready: vec![ReadyProvider { provider: "claude".into(), plan: None, plan_used: Some(0.9), plan_window: Some("5h".into()), credit: None }], ..Default::default() };
        assert!(status_text_in(&hot, &lk, 200).contains(&lk.ink("plan 5h 90% used")));
        let on = status_text_in(&f, &lk, 200);
        assert!(on.contains(&lk.ink("● claude")) && on.contains(&lk.alert("■")), "{on:?}");
        assert!(!on.contains("\x1b[32m"), "providers are named, never coloured: {on:?}");
    }

    #[test]
    fn doctor_report_layout() {
        let items = vec![
            item(Severity::Fail, "codex is not logged in", "The probe could not see a login.", &["codex login", "/providers refresh"]),
            item(Severity::Warn, "No Jev key", "", &[]),
            item(Severity::Info, "Workers are off", "", &["/agents on"]),
            item(Severity::Ok, "claude ready", "", &[]),
        ];
        assert_eq!(
            doctor_report(&items, OFF, 80),
            "✗ codex is not logged in   $ codex login\n  The probe could not see a login.\n  type /providers refresh\n◆ No Jev key\n○ Workers are off   type /agents on\n✓ claude ready"
        );
        assert_eq!(doctor_report(&[], OFF, 80), "");
        let lk = truecolor();
        let styled = doctor_report_in(&items, &lk, 80);
        assert!(styled.contains(&lk.alert("✗")) && styled.contains(&lk.alert("codex is not logged in")), "to fix is in alert");
        assert!(styled.contains(&lk.decide("◆")) && styled.contains(&lk.faint("○")) && styled.contains(&lk.secondary("✓")));
        assert!(styled.contains(&format!("{} {}", lk.decide("$"), lk.secondary("codex login"))), "shell input's amber $");
        assert!(styled.contains(&format!("{} {}", lk.faint("type"), lk.secondary("/providers refresh"))));
        assert!(styled.contains(&lk.faint("The probe could not see a login.")));
        assert_eq!(strip_ansi(&styled), doctor_report(&items, OFF, 80));
        assert_eq!(strip_ansi(&doctor_report(&items, ON, 80)), doctor_report(&items, OFF, 80));
        let narrow = doctor_report(&items[..1], OFF, 30);
        assert_eq!(narrow, "✗ codex is not logged in\n  The probe could not see a login.\n  $ codex login\n  type /providers refresh".replace("The probe could not see a login.", "The probe could not see a\n  login."));
    }

    #[test]
    fn doctor_report_wraps_to_width() {
        let detail = "This is a long explanation of what went wrong with the setup, ".repeat(4);
        let items = vec![
            item(Severity::Fail, &"a very long title ".repeat(10), &detail, &["a-very-long-command --with --many --flags --that --do --not --fit --anywhere"]),
            item(Severity::Warn, "日本語のタイトル", "詳細な説明がここに入ります。とても長い説明です。", &[]),
        ];
        for w in [MIN_WIDTH, 30, 50, 80] {
            for style in [ON, OFF] {
                for l in doctor_report(&items, style, w).split('\n') {
                    assert!(display_width(l) <= w, "{l:?} at {w}");
                }
            }
        }
        let url_item = [item(Severity::Info, "claude is not installed", "", &["Install Claude Code: https://code.claude.com/docs/en/quickstart"])];
        let rendered = doctor_report(&url_item, OFF, 50);
        assert!(!rendered.contains("$ Install"), "prose fix must not get a $ prompt: {rendered}");
        assert!(rendered.contains("· Install Claude Code:"), "{rendered}");
        assert!(rendered.contains("https://code.claude.com/docs/en/quickstart"), "URL must wrap instead of truncating: {rendered}");
        assert!(!rendered.contains('…'), "long fix URL must not be truncated: {rendered}");
    }

    #[test]
    fn doctor_summaries() {
        let ok = item(Severity::Ok, "x", "", &[]);
        let warn = item(Severity::Warn, "x", "", &[]);
        let fail = item(Severity::Fail, "x", "", &[]);
        assert_eq!(doctor_summary(std::slice::from_ref(&ok), OFF), "1 check · all good");
        assert_eq!(doctor_summary(&[ok.clone(), warn.clone()], OFF), "2 checks · 1 to look at");
        assert_eq!(doctor_summary(&[fail.clone(), fail.clone()], OFF), "2 checks · 2 to fix");
        assert_eq!(doctor_summary(&[fail.clone(), warn.clone(), warn.clone()], OFF), "3 checks · 1 to fix · 2 to look at");
        assert_eq!(strip_ansi(&doctor_summary(&[], ON)), "0 checks · all good");
        assert_eq!(doctor_verdict(std::slice::from_ref(&ok), OFF), "✓ All good");
        assert_eq!(doctor_verdict(&[ok.clone(), warn.clone()], OFF), "◆ 1 warning");
        assert_eq!(doctor_verdict(&[fail.clone(), warn.clone(), warn.clone()], OFF), "✗ 1 problem · 2 warnings");
        assert_eq!(strip_ansi(&doctor_verdict(std::slice::from_ref(&fail), ON)), "✗ 1 problem");
        let seven: Vec<DoctorItem> = std::iter::repeat_n(ok, 6).chain([fail]).collect();
        let title = doctor_title(&seven, OFF, 60);
        assert!(title.starts_with("DOCTOR ─") && title.ends_with(" 7 CHECKS · 1 TO FIX") && display_width(&title) == 60, "{title}");
        assert_eq!(strip_ansi(&doctor_title(&seven, ON, 60)), title);
        assert!(display_width(&doctor_title(&seven, OFF, 10)) <= MIN_WIDTH.max(10));
    }
}
