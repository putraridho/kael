//! What is happening now: the working row and the planner's workers above the box.

use kael_shared::domain::kbd::cap;
use std::time::{Duration, Instant};

use super::layout::spread;
use crate::app::screen_state::{App, WorkerChip, Working};
use crate::render::look::{section, Look, Role};
use crate::render::motion::{Motion, REVIEW_BLINKS};
use crate::render::status::{working_meter, working_time};
use crate::render::{display_width, truncate_to_width, Style};

/// What the model is doing, said as an action: `Bash cargo test` → `Running cargo test`.
pub fn doing(activity: Option<&str>) -> String {
    let (verb, rest) = doing_parts(activity);
    if rest.is_empty() { verb } else { format!("{verb} {rest}") }
}

/// [`doing`] in its two parts, the verb and what it acts on, so they can be weighted apart.
fn doing_parts(activity: Option<&str>) -> (String, String) {
    let Some(raw) = activity.map(str::trim).filter(|a| !a.is_empty()) else { return ("Thinking".to_string(), String::new()) };
    let a = raw.strip_prefix("⎿ ").unwrap_or(raw);
    let parsed = crate::render::roles::tool::parse_tool_call(a);
    let rest = parsed.detail;
    let tool_lc = parsed.tool.to_ascii_lowercase();
    let verb = match tool_lc.as_str() {
        "bash" | "shell" | "exec" | "run_shell_command" | "run_command" | "exec_command" => "Running",
        "read" | "read_file" | "view" | "view_file" | "read_many_files" => "Reading",
        "edit" | "multiedit" | "notebookedit" | "edit_file" | "replace_file_content" | "multi_replace_file_content" | "apply_patch" | "replace" => "Editing",
        "write" | "write_file" | "write_to_file" => "Writing",
        "grep" | "glob" | "ls" | "list" | "list_directory" | "list_dir" | "search" | "search_file_content" | "grep_search" | "find" | "find_by_name" => "Searching",
        "webfetch" | "web_fetch" | "fetch" | "websearch" | "web_search" | "google_web_search" | "search_web" => "Looking up",
        "task" | "agent" | "delegate" | "spawn_agent" | "invoke_subagent" | "subagent" => "Delegating",
        t if t.ends_with("__delegate") => "Delegating",
        t if t.starts_with("party_") => {
            let label = if rest.is_empty() { parsed.tool } else { format!("{} {rest}", parsed.tool) };
            return ("Calling".to_string(), label);
        }
        t if t.starts_with("mcp__") => {
            let name = crate::render::roles::tool::display_tool(&parsed.tool);
            let label = if rest.is_empty() { name } else { format!("{name} {rest}") };
            return ("Calling".to_string(), label);
        }
        _ => return (a.to_string(), String::new()),
    };
    (verb.to_string(), rest)
}

/// What the model is doing, for the side panel: `reading src/importer.rs`, the verb in
/// secondary and a path in it italic and underlined; `thinking` while it thinks.
pub(super) fn doing_row(activity: Option<&str>, lk: &Look) -> String {
    if thought_of(activity).is_some() {
        return lk.secondary("thinking");
    }
    let (verb, rest) = doing_parts(activity);
    if rest.is_empty() {
        return lk.secondary(&lower_first(&verb));
    }
    format!("{} {}", lk.secondary(&lower_first(&verb)), crate::render::roles::tool::ink_with_paths(&rest, lk))
}

/// The thought an activity carries (`Thinking · I should read…`), if it is one.
fn thought_of(activity: Option<&str>) -> Option<&str> {
    activity?.trim().strip_prefix("Thinking · ").map(str::trim).filter(|t| !t.is_empty())
}

/// `Running` → `running`: the working row speaks in lower case, like the design's `● planning`.
fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().chain(c).collect(),
        None => String::new(),
    }
}

/// `work.label` when it names a shell job running outside any model (`!command`, `/check`):
/// set as `running <command>` ([`crate::repl::session::turn_race::run_job`]), unlike a route
/// label (`claude`, `claude · sonnet-5-5`), which never starts with it.
fn running_job(label: &str) -> Option<&str> {
    label.strip_prefix("running ").filter(|c| !c.is_empty())
}

/// The working row: `● running cargo test  ●●●○○  1m 12s`. The mark and the verb in ink, what
/// it acts on in secondary (the latest thought faint italic: `● thinking · …`), then the loop meter (a steady one when the screen keeps still) and
/// how long, faint. Before a shell job ([`running_job`]) has printed anything, this names what
/// it runs instead of falling back to "thinking": a quiet command (`sleep`, a silent build)
/// otherwise reads as the model still reasoning, with no sign it is a running, stoppable
/// command. Once it has output, its latest line takes over as before.
pub fn working_line(work: &Working, elapsed: Duration, width: usize, style: Style) -> String {
    let lk = Look::new(style);
    let what = match (work.activity.as_deref(), running_job(&work.label)) {
        (None, Some(command)) => format!("{} {}", lk.ink("running"), lk.secondary(command)),
        _ => {
            let (verb, rest) = doing_parts(work.activity.as_deref());
            match thought_of(work.activity.as_deref()) {
                Some(thought) => format!("{} {}", lk.ink("thinking"), lk.faint(&format!("· {}", style.italic(thought)))),
                None if rest.is_empty() => lk.ink(&lower_first(&verb)),
                None => format!("{} {}", lk.ink(&lower_first(&verb)), lk.secondary(&rest)),
            }
        }
    };
    let tail = format!("  {}  {}", working_meter(elapsed, &lk), lk.faint(&working_time(elapsed)));
    let room = width.saturating_sub(2 + display_width(&tail));
    let mark = if work.activity.is_some() { lk.paint(Motion::for_style(style).pulse(elapsed), "●") } else { lk.ink("●") };
    truncate_to_width(&format!("{mark} {}{tail}", truncate_to_width(&what, room)), width)
}

/// The key that stops the turn, as a keycap: `[esc] stop`. While a worker is watched Esc
/// goes back to the chat, so the row offers Ctrl-C instead: one key, one meaning.
fn stop_hint(watching: bool, lk: &Look) -> String {
    format!("{} {}", lk.keycap(if watching { cap::CTRL_C } else { cap::ESC }), lk.faint("stop"))
}

/// The working row across the live area: [`working_line`] on the left; who is working and the
/// stop keycap on the right. Who goes first when the row is short: what runs and how to stop it
/// stay. A running job's command is left out here when [`working_line`] already shows it as
/// the row's main text, so it is not named twice.
pub(super) fn working_row(work: &Working, elapsed: Duration, watching: bool, w: usize, style: Style) -> String {
    let lk = Look::new(style);
    let hint = stop_hint(watching, &lk);
    let who = if work.label == "thinking" || running_job(&work.label).is_some() { String::new() } else { format!("{}   ", lk.faint(&work.label)) };
    let full = display_width(&working_line(work, elapsed, usize::MAX, style)) + 2;
    let right = if full + display_width(&who) + display_width(&hint) + 2 <= w { format!("{who}{hint}") } else { hint };
    let line = working_line(work, elapsed, w.saturating_sub(display_width(&right) + 4), style);
    spread(&format!("  {line}"), &right, w)
}

/// The most workers listed by name above the box; the rest are counted.
const WORKER_ROWS: usize = 4;

/// Where a worker stands, as its mark says it (never colour alone).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorkerMark {
    /// `▶`: running.
    Running,
    /// `◆` amber: ready for you to review.
    Review,
    /// `◌` faint: its CLI is starting.
    Starting,
    /// `✗` alert: its attempt failed.
    Failed,
    /// `■` alert: its server is gone while it ran.
    Stopped,
}

impl WorkerMark {
    fn of(chip: &WorkerChip) -> Self {
        use kael_orchestration::domain::worker_part::WorkerState;
        match chip.status() {
            WorkerState::Running => WorkerMark::Running,
            WorkerState::Done => WorkerMark::Review,
            WorkerState::Starting => WorkerMark::Starting,
            WorkerState::Failed => WorkerMark::Failed,
            WorkerState::Stopped => WorkerMark::Stopped,
        }
    }

    fn glyph(self) -> &'static str {
        match self {
            WorkerMark::Running => "▶",
            WorkerMark::Review => "◆",
            WorkerMark::Starting => "◌",
            WorkerMark::Failed => "✗",
            WorkerMark::Stopped => "■",
        }
    }

    /// The colour of the mark and the state word.
    fn role(self) -> Role {
        match self {
            WorkerMark::Running => Role::Ink,
            WorkerMark::Review => Role::Decide,
            WorkerMark::Starting => Role::Faint,
            WorkerMark::Failed | WorkerMark::Stopped => Role::Alert,
        }
    }

    /// The colour of who and what: the whole row is amber for review.
    fn body_role(self) -> Role {
        match self {
            WorkerMark::Running => Role::Secondary,
            other => other.role(),
        }
    }

    /// The word in the state column; a running worker shows its clock instead.
    fn word(self) -> &'static str {
        match self {
            WorkerMark::Running => "",
            WorkerMark::Review => "review",
            WorkerMark::Starting => "starting",
            WorkerMark::Failed => "failed",
            WorkerMark::Stopped => "stopped",
        }
    }
}

/// The step a running worker is on, shortly: `Bash cargo test` → `cargo test`,
/// `Read importer.md` → `read importer.md`.
fn step_words(activity: &str) -> String {
    let a = activity.trim();
    let a = a.strip_prefix("⎿ ").unwrap_or(a);
    let parsed = crate::render::roles::tool::parse_tool_call(a);
    match parsed.tool.to_ascii_lowercase().as_str() {
        "bash" | "shell" | "exec" | "run_shell_command" | "run_command" | "exec_command" if !parsed.detail.is_empty() => parsed.detail,
        t if parsed.detail.is_empty() => t.to_string(),
        t => format!("{t} {}", parsed.detail),
    }
}

/// One worker's row and, while it runs, the step it is on under it:
/// `▶ w1 codex   tests  0:42` then `  └ cargo test importer`. `who_w` and `what_w` line the
/// columns up. A review mark blinks as it appears (`ready`).
fn worker_rows(wk: &WorkerChip, mark: WorkerMark, cols: (usize, usize), ready: Option<Duration>, w: usize, motion: Motion, lk: &Look) -> Vec<String> {
    let (who_w, what_w) = cols;
    let who = format!("{} {}", wk.short_id(), wk.provider);
    let what = wk.role();
    let pad = |s: &str, n: usize| format!("{s}{}", " ".repeat(n.saturating_sub(display_width(s))));
    let body = mark.body_role();
    let who_role = if mark == WorkerMark::Running { Role::Ink } else { body };
    let state = if mark == WorkerMark::Review && wk.collected {
        lk.added("done")
    } else {
        match mark {
            WorkerMark::Running => lk.secondary(&clock(wk.age_ms)),
            other => lk.paint(other.role(), other.word()),
        }
    };
    let calls = if mark == WorkerMark::Running && wk.tools > 0 { format!("  {}", lk.faint(&format!("{} tool calls", wk.tools))) } else { String::new() };
    let shown = (mark == WorkerMark::Review && wk.collected) || ready.is_none_or(|since| motion.blink(since, REVIEW_BLINKS));
    let glyph = if !shown {
        " ".to_string()
    } else if mark == WorkerMark::Review && wk.collected {
        lk.added("✓")
    } else {
        lk.paint(mark.role(), mark.glyph())
    };
    let mut rows = vec![format!("  {glyph} {}  {}  {state}{calls}", lk.paint(who_role, &pad(&who, who_w)), lk.paint(body, &pad(what, what_w)))];
    let doing = wk.activity.as_deref().or(wk.grilling.then_some("grilling"));
    if let Some(doing) = doing.filter(|_| mark == WorkerMark::Running) {
        rows.push(format!("    {}", lk.faint(&format!("└ {}", step_words(doing)))));
    }
    rows.into_iter().map(|r| truncate_to_width(&r, w)).collect()
}

/// What the planner's workers are doing, above the box: a section rule,
/// `TEAM ─────────── 1 LIVE · 1 TO REVIEW`, then a row each (`▶ w1 gemini  argon  0:42` with
/// `└ cargo test` under it, `◆ w2 codex  gpt  review` in amber). Nothing when no worker is open.
pub(super) fn workers_rows(app: &App, w: usize, now: Instant, style: Style) -> Vec<String> {
    if app.workers.is_empty() {
        return Vec::new();
    }
    let lk = Look::new(style);
    let motion = app.motion;
    let running = app.workers.iter().filter(|x| x.running).count();
    let grilling = app.workers.iter().filter(|x| x.running && x.grilling).count();
    let waiting = app.workers.iter().filter(|x| !x.collected && WorkerMark::of(x) == WorkerMark::Review).count();
    let mut counts = Vec::new();
    if running > 0 {
        counts.push(format!("{running} live"));
    }
    if grilling > 0 {
        counts.push(format!("{grilling} grilling"));
    } else if app.open_tasks.as_ref().is_some_and(|o| matches!(o.grill, kael_orchestration::domain::grilling::GrillMode::On)) {
        counts.push("grill on".into());
    }
    if waiting > 0 {
        counts.push(format!("{waiting} to review"));
    }
    let watch = if app.fullscreen { "click an id or /agents to watch" } else { "" };
    let watch_w = if watch.is_empty() { 0 } else { display_width(watch) + 2 };
    let title = section("team", &counts.join(" · "), w.saturating_sub(2 + watch_w).max(1), &lk);
    let watch = if watch.is_empty() { String::new() } else { format!("  {}", lk.faint(watch)) };
    let mut rows = vec![truncate_to_width(&format!("  {title}{watch}"), w)];
    let shown = &app.workers[..app.workers.len().min(WORKER_ROWS)];
    let who_w = shown.iter().map(|c| display_width(&c.short_id()) + 1 + display_width(&c.provider)).max().unwrap_or(0);
    let what_w = shown.iter().map(|c| display_width(c.role())).max().unwrap_or(0);
    for wk in shown {
        let ready = app.ready_since.get(&wk.id).filter(|_| !motion.is_still()).map(|t| now.saturating_duration_since(*t));
        rows.extend(worker_rows(wk, WorkerMark::of(wk), (who_w, what_w), ready, w, motion, &lk).iter().map(|r| super::arrive::worker_row(app, &wk.id, r, now, &lk)));
    }
    if app.workers.len() > WORKER_ROWS {
        rows.push(truncate_to_width(&format!("    {}", lk.faint(&format!("… and {} more", app.workers.len() - WORKER_ROWS))), w));
    }
    rows
}

/// One line per live (`Spawned` or `Running`) agent a CLI's own native multi-agent feature has
/// spawned this turn: a faint `»` (not jev's worker marks: these are not jev's tracked workers),
/// its name, its state word, and its brief when it has one. Hidden once all finish.
pub(super) fn sub_agents_rows(app: &App, w: usize, style: Style) -> Vec<String> {
    let live: Vec<_> = app
        .sub_agents
        .iter()
        .filter(|c| matches!(c.kind, kael_backend::SubAgentKind::Spawned | kael_backend::SubAgentKind::Running))
        .collect();
    if live.is_empty() {
        return Vec::new();
    }
    let lk = Look::new(style);
    let title = section("agents", &format!("{} not tracked by Kael", live.len()), w.saturating_sub(2), &lk);
    let mut rows = vec![truncate_to_width(&format!("  {title}"), w)];
    rows.extend(live.iter().take(WORKER_ROWS).map(|c| {
        let step = kael_backend::SubAgentStep { agent_id: c.agent_id.clone(), nickname: c.nickname.clone(), model: c.model.clone(), prompt: c.prompt.clone(), kind: c.kind.clone() };
        truncate_to_width(&format!("  {}", crate::render::sub_agent_row(&step, style, w.saturating_sub(2)).trim_start()), w)
    }));
    if live.len() > WORKER_ROWS {
        rows.push(truncate_to_width(&format!("    {}", lk.faint(&format!("… and {} more", live.len() - WORKER_ROWS))), w));
    }
    rows
}

use crate::render::text::elapsed_clock as clock;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::strip_ansi;
    use crate::render::ColorDepth;

    fn chip(id: &str, running: bool, age_ms: u64) -> WorkerChip {
        WorkerChip { id: id.into(), provider: "codex".into(), model: "tests".into(), running, age_ms, tools: 0, activity: None, ..Default::default() }
    }

    fn plain() -> Look {
        Look::with(Style::off(), ColorDepth::TrueColor, crate::render::look::DARK)
    }

    #[test]
    fn every_mark_has_its_glyph_and_its_one_colour() {
        let lk = Look::with(Style::on(), ColorDepth::TrueColor, crate::render::look::DARK);
        let row = |mark| worker_rows(&chip("w1", true, 42_000), mark, (8, 5), None, 80, Motion::STILL, &lk)[0].clone();
        assert_eq!(strip_ansi(&row(WorkerMark::Running)), "  ▶ w1 codex  tests  0:42");
        assert_eq!(strip_ansi(&row(WorkerMark::Review)), "  ◆ w1 codex  tests  review");
        assert!(row(WorkerMark::Review).contains(&lk.decide("◆")), "review is amber");
        assert!(row(WorkerMark::Running).contains(&lk.ink("▶")));
    }

    #[test]
    fn a_running_worker_shows_its_step_faint_under_it() {
        let mut wk = chip("w1", true, 42_000);
        wk.activity = Some("Bash cargo test importer".into());
        let rows = worker_rows(&wk, WorkerMark::Running, (8, 5), None, 80, Motion::STILL, &plain());
        assert_eq!(rows, ["  ▶ w1 codex  tests  0:42", "    └ cargo test importer"]);
        assert_eq!(step_words("Read importer.md"), "read importer.md");
        assert_eq!(step_words("⎿ Bash"), "bash");
        let lk = Look::with(Style::on(), ColorDepth::TrueColor, crate::render::look::DARK);
        assert!(worker_rows(&wk, WorkerMark::Running, (8, 5), None, 80, Motion::STILL, &lk)[1].contains(&lk.faint("└ cargo test importer")));
    }

    #[test]
    fn a_review_mark_blinks_twice() {
        let lk = Look::with(Style::on(), ColorDepth::TrueColor, crate::render::look::DARK);
        let blink = |ms: u64| worker_rows(&chip("w2", false, 9000), WorkerMark::Review, (8, 5), Some(Duration::from_millis(ms)), 80, Motion::MOVING, &lk)[0].clone();
        let seen: Vec<bool> = [0, 120, 230, 340, 450].iter().map(|t| strip_ansi(&blink(*t)).contains('◆')).collect();
        assert_eq!(seen, [false, true, false, true, true]);
        let still = worker_rows(&chip("w2", false, 0), WorkerMark::Review, (8, 5), Some(Duration::ZERO), 80, Motion::STILL, &lk);
        assert!(strip_ansi(&still[0]).contains('◆'), "a still screen shows the mark at once");
    }

    #[test]
    fn a_worker_blinks_once_when_it_becomes_ready_not_on_every_frame() {
        let mut app = App::new(std::path::PathBuf::from("/p"), crate::input::history::History::from_entries(&[]), kael_approval::domain::mode::Mode::Edit, "auto".into(), Vec::new());
        let t0 = Instant::now();
        app.set_workers(vec![chip("w1", false, 0), chip("w2", true, 0)], t0);
        assert_eq!(app.ready_since.get("w1"), Some(&t0));
        assert!(!app.ready_since.contains_key("w2"));
        app.set_workers(vec![chip("w1", false, 0)], t0 + Duration::from_secs(1));
        assert_eq!(app.ready_since.get("w1"), Some(&t0), "still the first sighting");
        app.set_workers(vec![chip("w1", true, 0)], t0 + Duration::from_secs(2));
        app.set_workers(vec![chip("w1", false, 0)], t0 + Duration::from_secs(3));
        assert_eq!(app.ready_since.get("w1"), Some(&(t0 + Duration::from_secs(3))), "running again, then ready: it blinks again");
    }

    fn sub_chip(agent_id: &str, nickname: Option<&str>, kind: kael_backend::SubAgentKind) -> crate::app::screen_state::SubAgentChip {
        crate::app::screen_state::SubAgentChip { agent_id: agent_id.into(), nickname: nickname.map(String::from), model: None, prompt: None, kind }
    }

    #[test]
    fn sub_agents_rows_are_apart_from_the_team_and_say_they_are_not_jev_tracked() {
        let mut app = App::new(std::path::PathBuf::from("/p"), crate::input::history::History::from_entries(&[]), kael_approval::domain::mode::Mode::Edit, "auto".into(), Vec::new());
        assert!(sub_agents_rows(&app, 80, Style::off()).is_empty(), "nothing spawned, nothing shown");
        app.sub_agents.push(sub_chip("sub1", Some("Jason"), kael_backend::SubAgentKind::Running));
        let rows = sub_agents_rows(&app, 80, Style::off());
        assert!(strip_ansi(&rows[0]).contains("AGENTS") && strip_ansi(&rows[0]).contains("NOT TRACKED BY KAEL"), "{:?}", rows[0]);
        assert!(rows[1].contains('»') && rows[1].contains("Jason") && rows[1].contains("running"), "{:?}", rows[1]);
    }

    #[test]
    fn a_second_step_of_the_same_agent_updates_its_row_instead_of_adding_one() {
        let mut app = App::new(std::path::PathBuf::from("/p"), crate::input::history::History::from_entries(&[]), kael_approval::domain::mode::Mode::Edit, "auto".into(), Vec::new());
        app.on_front(crate::console::front::FrontMsg::SubAgent(sub_chip("sub1", None, kael_backend::SubAgentKind::Spawned)));
        app.on_front(crate::console::front::FrontMsg::SubAgent(sub_chip("sub1", Some("Jason"), kael_backend::SubAgentKind::Running)));
        assert_eq!(app.sub_agents.len(), 1, "one row per agent, not per call");
        assert_eq!(app.sub_agents[0].nickname.as_deref(), Some("Jason"));
        app.on_front(crate::console::front::FrontMsg::TurnEnded);
        assert!(app.sub_agents.is_empty(), "a finished turn's own agents do not leak into the next");
    }
}
