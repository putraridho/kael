//! Shell commands the model runs: which fold into the run's row (they only look), and the one
//! row a command that changes or tests something gets, `$ cargo test   ✓ exit 0 · 48s`.

use std::time::Duration;

use super::group::{tool_kind, ToolKind};
use super::tool::step_line;
use crate::render::look::{turn_width, Look};
use crate::render::text::one_line;
use crate::render::width::{clamp_width, display_width, truncate_to_width};

/// The command of a shell call's summary (`Bash cargo test` → `cargo test`); `None` for any
/// other tool.
pub fn command_of(summary: &str) -> Option<&str> {
    let trimmed = summary.trim();
    let (tool, rest) = trimmed.split_once(char::is_whitespace).unwrap_or((trimmed, ""));
    let rest = rest.trim();
    (!rest.is_empty() && tool_kind(tool) == ToolKind::Command).then_some(rest)
}

/// Programs that only look: what they do is counted in the run's row instead of a row each.
/// Each maps to how it counts: a file read, a search, a folder listed, or a command run.
const LOOKING: &[(&str, ToolKind)] = &[
    ("cat", ToolKind::File),
    ("head", ToolKind::File),
    ("tail", ToolKind::File),
    ("sed", ToolKind::File),
    ("nl", ToolKind::File),
    ("less", ToolKind::File),
    ("bat", ToolKind::File),
    ("wc", ToolKind::File),
    ("rg", ToolKind::Search),
    ("grep", ToolKind::Search),
    ("egrep", ToolKind::Search),
    ("fgrep", ToolKind::Search),
    ("kael-grep", ToolKind::Search),
    ("jev-grep", ToolKind::Search),
    ("ag", ToolKind::Search),
    ("find", ToolKind::Search),
    ("fd", ToolKind::Search),
    ("ls", ToolKind::Directory),
    ("tree", ToolKind::Directory),
    ("pwd", ToolKind::Directory),
    ("echo", ToolKind::Command),
    ("printf", ToolKind::Command),
];

/// `git` and `gh` subcommands that only look.
const GIT_LOOKING: &[&str] = &["show", "diff", "log", "status", "blame", "branch", "rev-parse", "ls-files", "grep"];
const GH_LOOKING: &[(&str, &str)] = &[("pr", "view"), ("pr", "diff"), ("pr", "list"), ("pr", "checks"), ("issue", "view"), ("issue", "list"), ("run", "view"), ("run", "list"), ("repo", "view")];

/// How one simple command (no `|`, `&&`, `;`) counts when it only looks; `None` when it may
/// change something.
fn looking_kind(simple: &str) -> Option<ToolKind> {
    let words: Vec<&str> = simple.split_whitespace().collect();
    let words: Vec<&str> = words.into_iter().skip_while(|w| w.contains('=') && !w.starts_with('-')).collect();
    let program = words.first()?.rsplit('/').next()?;
    if program == "cd" {
        return Some(ToolKind::Directory);
    }
    if simple.contains('>') && !simple.contains("2>&1") && !simple.contains(">/dev/null") && !simple.contains("> /dev/null") {
        return None;
    }
    match program {
        "sed" if words.iter().any(|w| *w == "-i" || w.starts_with("-i") || *w == "--in-place") => None,
        "find" if words.iter().any(|w| matches!(*w, "-delete" | "-exec" | "-execdir" | "-ok")) => None,
        "git" => {
            let sub = words.iter().skip(1).find(|w| !w.starts_with('-'))?;
            let branch_writes = *sub == "branch" && words.iter().any(|w| matches!(*w, "-d" | "-D" | "-m" | "-M" | "--delete" | "--move"));
            (GIT_LOOKING.contains(sub) && !branch_writes).then_some(ToolKind::Command)
        }
        "gh" => {
            let rest: Vec<&&str> = words.iter().skip(1).filter(|w| !w.starts_with('-')).collect();
            let (a, b) = (rest.first()?, rest.get(1)?);
            GH_LOOKING.iter().any(|(x, y)| x == *a && y == *b).then_some(ToolKind::Command)
        }
        p => LOOKING.iter().find(|(name, _)| *name == p).map(|(_, k)| *k),
    }
}

/// The simple commands of a command line: split at `|`, `||`, `&&`, `;` and line breaks that
/// are outside quotes (`rg 'a|b' src` is one).
fn simple_commands(command: &str) -> Vec<String> {
    let (mut parts, mut cur, mut quote) = (Vec::new(), String::new(), None::<char>);
    let mut chars = command.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), _) if c == q => {
                quote = None;
                cur.push(c);
            }
            (Some(_), _) => cur.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                cur.push(c);
            }
            (None, '\\') => {
                cur.push(c);
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            (None, '|' | ';' | '\n') => {
                parts.push(std::mem::take(&mut cur));
                if chars.peek() == Some(&'|') {
                    chars.next();
                }
            }
            (None, '&') if chars.peek() == Some(&'&') => {
                chars.next();
                parts.push(std::mem::take(&mut cur));
            }
            _ => cur.push(c),
        }
    }
    parts.push(cur);
    parts
}

/// How a shell command counts in the run's row when every part of it only looks (`sed -n
/// '1,80p' a.rs`, `rg foo | head`, `git status && gh pr view 12`): what its first real part
/// does. `None` for a command that may change or test something: it gets a row of its own.
pub fn looking_command(command: &str) -> Option<ToolKind> {
    let mut first = None;
    let mut only_cd = None;
    for part in simple_commands(command) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let kind = looking_kind(part)?;
        if part.split_whitespace().next() == Some("cd") {
            only_cd = Some(kind);
        } else if first.is_none() {
            first = Some(kind);
        }
    }
    first.or(only_cd)
}

/// How a call counts in the run's row (`Read a.rs` is a file read, `Bash rg foo` a search),
/// or `None` for a shell command that gets a row of its own.
pub fn folded_kind(summary: &str) -> Option<ToolKind> {
    match command_of(summary) {
        Some(command) => looking_command(command),
        None => Some(tool_kind(super::tool::tool_name(summary))),
    }
}

/// How long it ran: `0.1s` under ten seconds, then `48s`, `2m 05s`.
pub fn took_label(took: Duration) -> String {
    let ms = u64::try_from(took.as_millis()).unwrap_or(u64::MAX);
    if ms < 10_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        kael_shared::domain::wording::human_duration(ms)
    }
}

/// How a command ended, as its row says it on the right: `✓ exit 0 · 0.1s`, `✗ exit 101 ·
/// 2.3s`, `✗ failed · 2.3s` when no code is known. `true` when it went well.
pub fn exit_status(ok: bool, code: Option<i32>, took: Duration) -> (String, bool) {
    let took = took_label(took);
    match (ok, code) {
        (true, None | Some(0)) => (format!("✓ exit 0 · {took}"), true),
        (_, Some(code)) if code != 0 => (format!("✗ exit {code} · {took}"), false),
        _ => (format!("✗ failed · {took}"), false),
    }
}

/// The status painted: added when it went well, bold alert when it failed.
pub fn paint_status(status: &str, ok: bool, lk: &Look) -> String {
    if ok {
        lk.added(status)
    } else {
        lk.strong_alert(status)
    }
}

/// `left` and `right` (both painted) on one row of at most `width` columns, `right` flush
/// right where a turn's rows end ([`turn_width`]), or further right when the left needs the
/// room; the left gives way first once the row is full.
pub(crate) fn spread_to(left: &str, right: &str, width: usize) -> String {
    if right.is_empty() {
        return truncate_to_width(left, width);
    }
    let rw = display_width(right);
    let right_at = turn_width(width).max(display_width(left) + 2 + rw).min(width);
    let left = truncate_to_width(left, right_at.saturating_sub(rw + 2).max(1));
    let fill = right_at.saturating_sub(display_width(&left) + rw).max(2);
    format!("{left}{}{right}", " ".repeat(fill))
}

/// A command the model ran that changes or tests something, as one row on the raised band
/// across `width`: `       $ cargo test -p watch   ✗ exit 101 · 2.3s`. The `$` is faint, the
/// command in ink cut to fit, the status flush right where a turn's rows end (added on success,
/// bold alert on failure). Its output goes to the model and to `/diff`'s log, not here.
pub fn shell_row(command: &str, ok: bool, code: Option<i32>, took: Duration, width: usize, lk: &Look) -> String {
    let width = clamp_width(width);
    let (status, good) = exit_status(ok, code, took);
    let left = step_line(&lk.faint("$"), &lk.ink(&one_line(command)), usize::MAX / 2);
    let row = spread_to(&left, &paint_status(&status, good, lk), width);
    lk.band(&row, width, lk.palette.raised)
}

/// [`shell_row`] for a command whose result never came back (the turn ended or was stopped
/// first): the command alone on the band, with no status to claim.
pub fn shell_row_unfinished(command: &str, width: usize, lk: &Look) -> String {
    let width = clamp_width(width);
    let left = step_line(&lk.faint("$"), &lk.ink(&one_line(command)), width);
    lk.band(&left, width, lk.palette.raised)
}
