//! `kael agents`: every worker still open on this machine, whatever project or
//! conversation started it, so a person can find the work that went on after its terminal
//! closed.

use std::path::Path;

use crate::render::look::{menu_top, Look};
use crate::render::style::Style;
use crate::render::text::human_duration;
use crate::render::width::{clamp_width, truncate_to_width};

/// One open worker, ready to print.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRow {
    pub id: String,
    pub provider: String,
    pub model: String,
    /// `starting`, `running`, `done` or `stopped`.
    pub state: &'static str,
    /// How long ago it started.
    pub age_ms: u64,
    pub repo: std::path::PathBuf,
    /// The part of the plan it carries.
    pub part: String,
    /// Its latest tool call, if it made one.
    pub activity: Option<String>,
}

/// `repo` with the home folder shown as `~`.
fn short_path(repo: &Path, home: Option<&Path>) -> String {
    match home.and_then(|h| repo.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => repo.display().to_string(),
    }
}

/// The list: `━━ WORKERS ── 3 open · 1 running`, a line per worker (mark, id, provider and
/// model, where it is and since when, its project) with its part and latest step under it,
/// then how to watch or steer one. Running is `▶`, done and waiting for review `◆` in amber,
/// stopped (its server is gone) `■` in rust.
pub fn agents_list_text(rows: &[AgentRow], home: Option<&Path>, style: Style, width: usize) -> String {
    let width = clamp_width(width);
    let lk = Look::new(style);
    let live = rows.iter().filter(|r| matches!(r.state, "starting" | "running")).count();
    let mut out = vec![menu_top("workers", &format!("{} open · {live} running", rows.len()), width, &lk)];
    if rows.is_empty() {
        out.push(format!("  {}", lk.faint("none: no worker is running or waiting for review on this machine")));
        return out.join("\n");
    }
    let id_w = rows.iter().map(|r| r.id.chars().count()).max().unwrap_or(0);
    let who_w = rows.iter().map(|r| r.provider.chars().count() + r.model.chars().count() + 3).max().unwrap_or(0);
    for r in rows {
        let age = human_duration(r.age_ms);
        let (mark, status) = match r.state {
            "done" => (lk.decide("◆"), lk.decide(&format!("done {age} ago, waiting for review"))),
            "stopped" => (lk.alert("■"), lk.alert("stopped: its server is gone")),
            word => (lk.ink("▶"), lk.ink(&format!("{word} {age}"))),
        };
        let who = format!("{:<who_w$}", format!("{} · {}", r.provider, r.model));
        out.push(format!("  {mark} {}  {}  {status}  {}", lk.strong(&format!("{:<id_w$}", r.id)), lk.secondary(&who), lk.faint(&short_path(&r.repo, home))));
        let detail: Vec<&str> = [Some(r.part.as_str()).filter(|p| !p.is_empty()), r.activity.as_deref()].into_iter().flatten().collect();
        if !detail.is_empty() {
            out.push(format!("    {}", lk.faint(&detail.join(" · "))));
        }
    }
    out.push(String::new());
    out.push(lk.faint("to watch or steer one, resume its conversation: kael -c in its project, then open it from the side panel"));
    out.iter().map(|l| truncate_to_width(l, width)).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::strip_ansi;
    use std::path::PathBuf;

    fn row(id: &str, state: &'static str, repo: &str) -> AgentRow {
        AgentRow { id: id.into(), provider: "codex".into(), model: "gpt-6".into(), state, age_ms: 125_000, repo: PathBuf::from(repo), part: "tests".into(), activity: Some("Bash cargo test".into()) }
    }

    #[test]
    fn every_worker_shows_where_it_is_and_whose_project_it_works_on() {
        let rows = [row("w1-0", "running", "/home/ana/src/app"), row("w1-1", "done", "/home/ana"), row("w2-0", "stopped", "/srv/other")];
        let text = strip_ansi(&agents_list_text(&rows, Some(Path::new("/home/ana")), Style::off(), 120));
        assert!(text.contains("3 open · 1 running"), "{text}");
        assert!(text.contains("▶ w1-0") && text.contains("running 2m") && text.contains("~/src/app"), "{text}");
        assert!(text.contains("◆ w1-1") && text.contains("waiting for review") && text.lines().any(|l| l.trim_end().ends_with('~')), "{text}");
        assert!(text.contains("■ w2-0") && text.contains("stopped") && text.contains("/srv/other"), "{text}");
        assert!(text.contains("tests · Bash cargo test"));
        assert!(text.contains("kael -c"));
    }

    #[test]
    fn no_workers_says_so_and_a_narrow_terminal_cuts_lines() {
        let text = strip_ansi(&agents_list_text(&[], None, Style::off(), 80));
        assert!(text.contains("0 open · 0 running") && text.contains("none"), "{text}");
        let narrow = agents_list_text(&[row("w1-0", "running", "/a/very/long/project/path/that/goes/on")], None, Style::off(), 40);
        assert!(narrow.lines().all(|l| crate::render::display_width(l) <= 40), "{narrow}");
    }
}
