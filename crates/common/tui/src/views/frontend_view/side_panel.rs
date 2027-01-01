//! The side panel of the full-screen layout: 34 columns (more on a wide terminal, see
//! [`panel_width`]) to the right of the chat, behind a dashed rule, with what a glance looks
//! for: first what NEEDS YOU (a worker's question, workers that went on while you were away,
//! files two workers both changed), then THIS TURN (where the last turn went, why and what it
//! cost) or the TEAM (the planner and its workers), the PLANS each subscription has used, and
//! how full the CONTEXT is. Under [`MIN_COLS`] it folds into one-line strips: the team (and
//! what needs you) above the chat and the plans above the input.
//!
//! Only facts the app already has are shown; a section with nothing to say is left out.

use kael_shared::domain::kbd::{cap, text};
use std::time::Instant;

use crate::app::screen_state::{App, Need};
use crate::views::screen_selection::Pane;
use crate::views::team;
use crate::render::look::{caps, dots, meter, section, titled, Line, Look, Role};
use crate::render::width::pad_to_width;
use crate::render::status::working_time;
use crate::render::{display_width, human_count, human_duration, short_reason, truncate_to_width, SummaryFacts};

/// The panel's width, up to [`WIDE_FROM`] columns.
pub(super) const PANEL: usize = 34;
/// From this many columns the panel grows a column for each three more...
const WIDE_FROM: usize = 150;
/// ...up to this width, so a wide terminal gives the panel room and the chat stays readable.
const PANEL_MOST: usize = 48;
/// The narrowest terminal that gets the panel; narrower ones get the strips.
pub(super) const MIN_COLS: usize = 110;
/// The gap around the dashed rule: ` ┊ `.
pub(super) const GAP: usize = 3;
/// The label column of the THIS TURN facts (`tokens  41k in`).
const LABEL: usize = 8;
/// The narrowest and widest name column of a PLANS row (`claude  ●●●●○○○○○○  42%`): the
/// longest name and two spaces, within these.
const NAME: (usize, usize) = (8, 13);
/// The most workers listed in the panel; the rest are counted.
const WORKER_ROWS: usize = 6;
/// The most workers NEEDS YOU lists; the rest are counted.
const NEEDS_ROWS: usize = 4;

/// Whether a terminal `cols` wide has room for the panel.
pub fn has_panel(cols: usize) -> bool {
    cols >= MIN_COLS
}

/// The panel's width on a terminal `cols` wide: [`PANEL`], and on a terminal wider than
/// [`WIDE_FROM`] a column more for each three, up to [`PANEL_MOST`].
pub fn panel_width(cols: usize) -> usize {
    (PANEL + cols.saturating_sub(WIDE_FROM) / 3).min(PANEL_MOST)
}

/// The columns the chat is laid out in, full screen, for a terminal `cols` wide: one short of
/// the terminal, less the panel and its rule when there is room for them.
pub fn chat_width(cols: usize) -> usize {
    let w = cols.saturating_sub(1).max(1);
    if has_panel(cols) {
        w - panel_width(cols) - GAP
    } else {
        w
    }
}

/// `chat` rows (each already cut to `cw`) with the panel beside them, behind the dashed rule.
/// Each row is measured once and padded once; a row wider than `cw` is cut.
pub(super) fn beside(chat: Vec<String>, panel: &[String], cw: usize, lk: &Look) -> Vec<String> {
    let bar = format!(" {} ", lk.rule_ink("┊"));
    chat.into_iter()
        .enumerate()
        .map(|(i, row)| {
            let side = panel.get(i).map(String::as_str).unwrap_or_default();
            let used = display_width(&row);
            let mut row = if used > cw { pad_to_width(&truncate_to_width(&row, cw), cw) } else { row };
            row.reserve(cw.saturating_sub(used) + bar.len() + side.len());
            row.extend(std::iter::repeat_n(' ', cw.saturating_sub(used)));
            row.push_str(&bar);
            row.push_str(side);
            row
        })
        .collect()
}

/// `chat` rows (`w` columns) with the panel beside them while it folds or unfolds: only its
/// first `shown` columns, behind the dashed rule, at the right edge. The chat keeps its place
/// and is only cut where the panel covers it, so nothing shifts sideways.
pub(super) fn folding(chat: Vec<String>, panel: &[String], shown: usize, w: usize, lk: &Look) -> Vec<String> {
    let shown = shown.min(w.saturating_sub(GAP));
    let panel: Vec<String> = panel.iter().map(|r| truncate_to_width(r, shown)).collect();
    beside(chat, &panel, folding_chat_width(shown, w), lk)
}

/// The columns the chat keeps while `shown` columns of the panel show in a `w` column screen.
pub(super) fn folding_chat_width(shown: usize, w: usize) -> usize {
    w - shown.min(w.saturating_sub(GAP)) - GAP
}

/// The two panes of `height` rows from row `top` that [`beside`] lays out: the chat in its
/// first `cw` columns, and the panel after the rule.
pub(super) fn panes(top: usize, height: usize, cw: usize) -> [Pane; 2] {
    let bottom = top + height;
    [Pane { top, bottom, left: 0, right: cw }, Pane { top, bottom, left: cw + GAP, right: usize::MAX }]
}

/// The panel's rows, each at most `pw` columns and at most `height` of them. NEEDS YOU comes
/// first and is never what gives way. When the panel is taller, the TEAM gives way first (the
/// activity rows, then workers, counted in `… and N more`) so PLANS and CONTEXT stay; what
/// still does not fit ends in `…`. When a panel of yours has printed, its lines take the place of
/// the built-in panel below NEEDS YOU; when it failed or is missing, a faint note says so above
/// the built-in panel.
pub(super) fn panel_rows(app: &App, now: Instant, height: usize, pw: usize, lk: &Look) -> Vec<String> {
    if let Some(lines) = app.panel_mod.as_ref().and_then(crate::app::panel_mod::PanelMod::shown) {
        return mod_rows(app, lines, now, height, pw, lk);
    }
    let note = app.panel_mod.as_ref().and_then(crate::app::panel_mod::PanelMod::note).or_else(|| app.panel_missing.clone());
    let Some(note) = note else { return built_in_rows(app, now, height, pw, lk) };
    let mut note = crate::render::wrap_to_width(&note, pw).into_iter().take(3).map(|l| lk.faint(&l)).collect::<Vec<_>>();
    note.push(String::new());
    let mut rows = built_in_rows(app, now, height.saturating_sub(note.len()), pw, lk);
    let at = usize::from(!rows.is_empty());
    rows.splice(at..at, note);
    rows
}

/// The panel a panel mod draws: the built-in NEEDS YOU card on top whenever something needs
/// the person (a panel never decides whether that shows), then the panel's own lines, cut to
/// the panel's width and height.
fn mod_rows(app: &App, lines: &[crate::app::panel_mod::ink::InkLine], now: Instant, height: usize, pw: usize, lk: &Look) -> Vec<String> {
    let mut rows = vec![String::new()];
    let mut needs = needs_you(app, pw, height.saturating_sub(2), lk);
    if !needs.is_empty() {
        super::arrive::section(app, "needs you", &mut needs, pw, now, lk);
        rows.extend(needs);
        rows.push(String::new());
    }
    let mut bg = background(app, now, pw, lk);
    if !bg.is_empty() {
        super::arrive::section(app, "background", &mut bg, pw, now, lk);
        rows.extend(bg);
        rows.push(String::new());
    }
    rows.extend(lines.iter().map(|l| crate::app::panel_mod::ink::paint(l, pw, lk)));
    if rows.len() > height {
        rows.truncate(height.saturating_sub(1));
        if height > 0 {
            rows.push(lk.faint("…"));
        }
    }
    rows
}

/// The built-in panel.
fn built_in_rows(app: &App, now: Instant, height: usize, pw: usize, lk: &Look) -> Vec<String> {
    let mut below = Vec::new();
    for (name, mut block) in [("waiting", waiting_panel(app, pw, lk)), ("plans", plans(app, now, pw, lk)), ("context", context(app, pw, lk))] {
        if !block.is_empty() {
            super::arrive::section(app, name, &mut block, pw, now, lk);
            below.push(String::new());
            below.extend(block);
        }
    }
    if app.last_route.is_some() && app.workers.is_empty() {
        below.push(String::new());
        below.push(format!("{}{}", lk.strong("/why"), lk.secondary(" shows the whole decision")));
    }
    let mut rows = vec![String::new()];
    let mut needs = needs_you(app, pw, height.saturating_sub(2), lk);
    if !needs.is_empty() {
        super::arrive::section(app, "needs you", &mut needs, pw, now, lk);
        rows.extend(needs);
        rows.push(String::new());
    }
    let mut bg = background(app, now, pw, lk);
    if !bg.is_empty() {
        super::arrive::section(app, "background", &mut bg, pw, now, lk);
        rows.extend(bg);
        rows.push(String::new());
    }
    let budget = height.saturating_sub(rows.len() + below.len());
    let (name, mut block) = if !app.workers.is_empty() {
        ("team", team(app, now, budget, pw, lk))
    } else if app.sub_agents.iter().any(is_live_sub_agent) {
        ("agents", sub_agents_panel(app, pw, lk))
    } else {
        ("this turn", this_turn(app, now, budget, pw, lk))
    };
    super::arrive::section(app, name, &mut block, pw, now, lk);
    rows.extend(block);
    rows.extend(below);
    if rows.len() > height {
        rows.truncate(height.saturating_sub(1));
        if height > 0 {
            rows.push(lk.faint("…"));
        }
    }
    rows.into_iter().map(|r| truncate_to_width(&r, pw)).collect()
}

/// What a worker waiting on the person is waiting for, in a few words: `asks · Bash`,
/// `ran on while away`, `finished while away`.
fn need_words(need: &Need<'_>) -> String {
    use crate::app::screen_state::Away;
    match need {
        Need::Asks(_, q) => format!("asks · {}", q.tool),
        Need::Away(_, Away::KeptRunning) => "ran on while away".to_string(),
        Need::Away(_, Away::Finished) => "finished while away".to_string(),
    }
}

/// `no in 0:24`: how long until a question's rules answer it, while that is known and to come.
fn answers_in(need: &Need<'_>) -> Option<String> {
    match need {
        Need::Asks(_, q) => q.answers_in_ms.filter(|ms| *ms >= 1000).map(|ms| format!("no in {}", clock(ms))),
        Need::Away(..) => None,
    }
}

/// NEEDS YOU: each worker waiting on the person ([`App::needs_you`]), most pressing first,
/// and the files two finished workers both changed, in at most `budget` rows when it can:
/// fewer of what the later questions would run, then fewer needs listed (counted in `… and N
/// more`). The first need always shows, with what it runs and the key that opens it. Nothing
/// when nothing waits.
fn needs_you(app: &App, pw: usize, budget: usize, lk: &Look) -> Vec<String> {
    let needs = app.needs_you();
    let shared = team::shared_files(&app.workers);
    if needs.is_empty() && shared.is_empty() {
        return Vec::new();
    }
    let most = needs.len().min(NEEDS_ROWS);
    let tries = (1..=most.max(1)).rev().flat_map(|n| [(n, true), (n, false)]);
    let mut last = Vec::new();
    for (listed, details) in tries {
        last = needs_rows(&needs, &shared, listed, details, pw, lk);
        if last.len() <= budget {
            break;
        }
    }
    last
}

/// BACKGROUND: what turns in this session left running, one row per process group with its
/// command and how long ago its turn ended, until it exits.
fn background(app: &App, now: Instant, pw: usize, lk: &Look) -> Vec<String> {
    if app.background_pgids.is_empty() {
        return Vec::new();
    }
    let count = app.background_pgids.len();
    let mut rows = vec![titled(&lk.decide(&caps("background")), &lk.faint(&count.to_string()), Line::SECTION, pw, lk)];
    for proc in app.background_pgids.iter().take(NEEDS_ROWS) {
        let age = working_time(now.saturating_duration_since(proc.since));
        let room = pw.saturating_sub(display_width(&age) + 3);
        let command = if proc.command.is_empty() { format!("process group {}", proc.pgid) } else { short_command(&proc.command) };
        let left = format!("{} {}", lk.decide("●"), lk.ink(&truncate_to_width(&command, room)));
        rows.push(super::layout::spread(&left, &lk.faint(&age), pw));
    }
    if count > NEEDS_ROWS {
        rows.push(lk.faint(&format!("… and {} more", count - NEEDS_ROWS)));
    }
    rows
}

/// `command` with each path cut to its last part, so the narrow panel shows what runs (`bash
/// loop.sh`, `node vite --port 3000`) rather than where it lives.
fn short_command(command: &str) -> String {
    command.split(' ').map(|word| word.trim_end_matches('/').rsplit('/').next().filter(|last| !last.is_empty()).unwrap_or(word)).collect::<Vec<_>>().join(" ")
}

/// [`needs_you`] with `listed` needs, and with what each later question runs when `details`.
fn needs_rows(needs: &[Need<'_>], shared: &[crate::views::agent_workers::conflicts::Conflict], listed: usize, details: bool, pw: usize, lk: &Look) -> Vec<String> {
    let count = needs.len() + shared.len();
    let mut rows = vec![titled(&lk.decide(&caps("needs you")), &lk.faint(&count.to_string()), Line::SECTION, pw, lk)];
    let indent = |text: &str| format!("  {text}");
    for (i, need) in needs.iter().take(listed).enumerate() {
        let wk = need.worker();
        let when = answers_in(need);
        let room = pw.saturating_sub(when.as_deref().map_or(0, |t| display_width(t) + 2) + 2);
        let words = [team::who(wk), wk.short_id()].into_iter().map(|name| format!("{name} {}", need_words(need))).find(|w| display_width(w) <= room).unwrap_or_else(|| format!("{} {}", wk.short_id(), need_words(need)));
        let left = match need {
            Need::Asks(..) => format!("{} {}", lk.alert("?"), lk.ink(&words)),
            Need::Away(..) => format!("{} {}", lk.decide("◆"), lk.decide(&words)),
        };
        rows.push(match when {
            Some(when) => super::layout::spread(&left, &lk.alert(&when), pw),
            None => left,
        });
        if let (Need::Asks(_, q), true) = (need, i == 0 || details) {
            let most = if i == 0 { 2 } else { 1 };
            let mut lines = crate::render::wrap_to_width(&q.detail, pw.saturating_sub(2));
            if lines.len() > most {
                lines.truncate(most);
                if let Some(last) = lines.last_mut() {
                    *last = truncate_to_width(&format!("{}…", last.trim_end()), pw.saturating_sub(2));
                }
            }
            rows.extend(lines.iter().filter(|l| !l.trim().is_empty()).map(|l| indent(&lk.secondary(l))));
        }
        if i == 0 {
            let how = match need {
                Need::Asks(..) => text!(cap::CTRL_T, ", then y or n"),
                Need::Away(..) => text!(cap::CTRL_T, " to see it"),
            };
            rows.push(indent(&lk.faint(how)));
        }
    }
    if needs.len() > listed {
        rows.push(lk.faint(&format!("  … and {} more", needs.len() - listed)));
    }
    for c in shared {
        rows.push(lk.decide(&format!("◆ {} both changed", c.workers.join(" and "))));
        rows.push(indent(&lk.faint(&c.path)));
    }
    rows
}

use crate::render::text::elapsed_clock as clock;

/// `claude · opus-5-5` → `claude opus-5-5`: who a label names, without the dot.
fn who(label: &str) -> String {
    label.replace(" · ", " ")
}

/// The planner's name: who the running turn went to, else where the last one went.
pub(super) fn planner(app: &App) -> String {
    let running = app.working.as_ref().map(|w| w.label.as_str()).filter(|l| *l != "thinking");
    let routed = app.last_route.as_ref().map(|r| if r.model.is_empty() { r.provider.clone() } else { r.model.clone() });
    running.map(|l| l.rsplit(" · ").next().unwrap_or(l).to_string()).or(routed).unwrap_or_else(|| "planner".to_string())
}

/// The provider the planner runs on (`claude`): the running turn's, else the last one's.
fn planner_provider(app: &App) -> Option<String> {
    let running = app.working.as_ref().map(|w| w.label.as_str()).filter(|l| *l != "thinking" && !l.is_empty());
    running.map(|l| l.split(" · ").next().unwrap_or(l).to_string()).or_else(|| app.last_route.as_ref().map(|r| r.provider.clone())).filter(|p| !p.is_empty())
}

/// A fact row: `tokens  41k in · 1.2k out`.
fn fact(label: &str, value: &str, lk: &Look) -> String {
    format!("{}{}", lk.faint(&pad_to_width(label, LABEL)), lk.ink(value))
}

/// The task and how sure the router was, from its long reason: `task: hard_debug (0.91) → …`
/// gives `hard debug · 91% sure`.
fn task_line(reason: &str) -> Option<String> {
    let head = reason.trim().strip_prefix("task:")?.trim_start();
    let head = head.split("; ").next().unwrap_or(head).split(" → ").next().unwrap_or(head).trim();
    let (name, sure) = match head.split_once(" (") {
        Some((name, paren)) => (name, paren.trim_end_matches(')').trim().parse::<f64>().ok()),
        None => (head, None),
    };
    let name = name.trim().replace('_', " ");
    if name.is_empty() {
        return None;
    }
    Some(match sure {
        Some(v) => format!("{name} · {}% sure", (v.clamp(0.0, 1.0) * 100.0).round() as u32),
        None => name,
    })
}

/// Why the router chose, without the task: the clauses after the first `; `, shortened.
fn why_line(reason: &str) -> Option<String> {
    let r = reason.trim();
    let tail = if r.starts_with("task:") { r.split_once("; ").map(|(_, t)| t)? } else { r };
    Some(short_reason(tail)).filter(|s| !s.is_empty())
}

/// THIS TURN: the running turn, or where the last one went, why, and what it cost.
fn this_turn(app: &App, now: Instant, budget: usize, pw: usize, lk: &Look) -> Vec<String> {
    let badge = grill_badge(app).unwrap_or_default();
    let mut rows = vec![section("this turn", &badge, pw, lk)];
    if let Some(since) = app.turn_waits_since() {
        if let Some(work) = app.working.as_ref().filter(|w| w.label != "thinking") {
            rows.push(lk.ink(&who(&work.label)));
            rows.push(String::new());
        }
        rows.push(lk.decide(&format!("◆ waiting for you · {}", clock(now.saturating_duration_since(since).as_millis() as u64))));
        return rows;
    }
    if let Some(work) = &app.working {
        let label = if work.label == "thinking" { "thinking".to_string() } else { who(&work.label) };
        rows.push(format!("{} {}", lk.ink("●"), lk.ink(&label)));
        rows.push(super::activity::doing_row(work.activity.as_deref(), lk));
        rows.push(String::new());
        rows.push(fact("time", &working_time(now.duration_since(work.started)), lk));
        if !app.run_rows.is_empty() {
            let room = budget.saturating_sub(rows.len() + 1).min(5);
            if room > 0 {
                rows.push(String::new());
                let skip = app.run_rows.len().saturating_sub(room);
                for line in app.run_rows.iter().skip(skip) {
                    rows.push(truncate_to_width(line.trim_start(), pw));
                }
            }
        }
        return rows;
    }
    let Some(t) = &app.last_turn else {
        rows.push(lk.faint("no turn yet"));
        return rows;
    };
    let route = app.last_route.as_ref().filter(|r| r.provider == t.provider);
    let name = if t.model.is_empty() { t.provider.clone() } else { format!("{} {}", t.provider, t.model) };
    let mark = if t.cancelled {
        lk.alert("■ ")
    } else if t.ok {
        String::new()
    } else {
        lk.alert("✗ ")
    };
    if !name.is_empty() {
        rows.push(format!("{mark}{}", lk.ink(&name)));
    }
    for line in route.into_iter().flat_map(|r| [task_line(&r.reason), why_line(&r.reason)]).flatten() {
        rows.extend(wrapped_secondary(&line, pw, lk));
    }
    rows.push(String::new());
    rows.extend(costs(t, lk));
    rows
}

/// The most rows one reason takes in the panel.
const REASON_ROWS: usize = 3;

/// `text` wrapped to the panel (`pw` columns) in secondary ink, in at most [`REASON_ROWS`]
/// rows (the last ends in `…` when cut), so a long reason is read and not cut off at the edge.
fn wrapped_secondary(text: &str, pw: usize, lk: &Look) -> Vec<String> {
    let mut parts = crate::render::wrap_to_width(text, pw);
    if parts.len() > REASON_ROWS {
        parts.truncate(REASON_ROWS);
        if let Some(last) = parts.last_mut() {
            *last = truncate_to_width(&format!("{}…", last.trim_end()), pw);
        }
    }
    parts.iter().map(|p| lk.secondary(p)).collect()
}

/// The time, tokens, cache and plan rows of a finished turn; zeros are left out.
fn costs(t: &SummaryFacts, lk: &Look) -> Vec<String> {
    let mut rows = vec![fact("time", &human_duration(t.elapsed_ms), lk)];
    if t.in_tokens > 0 || t.out_tokens > 0 {
        rows.push(fact("tokens", &format!("{} in · {} out", human_count(t.in_tokens), human_count(t.out_tokens)), lk));
    }
    if t.in_tokens > 0 && t.cached_tokens > 0 {
        let pct = (t.cached_tokens.min(t.in_tokens) * 100 + t.in_tokens / 2) / t.in_tokens;
        rows.push(fact("cache", &format!("{pct}% read"), lk));
    }
    if let Some(added) = crate::render::summary::plan_added_text(t) {
        rows.push(fact("plan", &added, lk));
    } else if let Some((who, window, used)) = &t.plan {
        rows.push(fact("plan", &format!("{}% of {who} {window}", (used.clamp(0.0, 1.0) * 100.0).round() as u32), lk));
    }
    if let Some((files, added, removed)) = t.files_changed {
        if files > 0 {
            let noun = if files == 1 { "file" } else { "files" };
            rows.push(fact("files", &format!("{files} {noun} · +{added} -{removed}"), lk));
        }
    }
    rows
}

/// WAITING: queued follow-up messages and `/skipped` items when present.
fn waiting_panel(app: &App, pw: usize, lk: &Look) -> Vec<String> {
    if app.queue.is_empty() && app.skipped_count == 0 {
        return Vec::new();
    }
    let mut rows = vec![section("waiting", "", pw, lk)];
    if app.skipped_count > 0 {
        let noun = if app.skipped_count == 1 { "item" } else { "items" };
        rows.push(lk.decide(&format!("⚑ {} skipped {noun} · /skipped", app.skipped_count)));
    }
    for (i, msg) in app.queue.iter().take(3).enumerate() {
        let one = msg.split_whitespace().collect::<Vec<_>>().join(" ");
        rows.push(truncate_to_width(&lk.secondary(&format!("{}. {one}", i + 1)), pw));
    }
    if app.queue.len() > 3 {
        rows.push(lk.faint(&format!("… +{} queued", app.queue.len() - 3)));
    }
    rows
}

/// The session's title and TEAM: the planner and each worker, with what a running one is doing
/// under it, in at most `budget` rows when it can: without the activity rows, then with fewer
/// workers listed.
fn team(app: &App, now: Instant, budget: usize, pw: usize, lk: &Look) -> Vec<String> {
    let most = app.workers.len().min(WORKER_ROWS);
    let tries = std::iter::once((most, true)).chain((0..=most).rev().map(|n| (n, false)));
    tries.map(|(n, doing)| team_rows(app, now, n, doing, pw, lk)).find(|rows| rows.len() <= budget).unwrap_or_else(|| team_rows(app, now, 0, false, pw, lk))
}

/// What goes under a running worker: what it does, after its model when its role column shows
/// its part (`gpt-5 · Bash cargo test`), or the try that took a part over.
fn doing_line(wk: &crate::app::screen_state::WorkerChip) -> Option<String> {
    if let Some(t) = team::took_over_line(wk) {
        return Some(t);
    }
    let activity = wk.activity.as_deref().or(wk.grilling.then_some("grilling"));
    let model = (!wk.part.title.is_empty() && !wk.model.is_empty()).then_some(wk.model.as_str());
    match (model, activity) {
        (Some(m), Some(what)) => Some(format!("{m} · {what}")),
        (Some(m), None) => Some(m.to_string()),
        (None, what) => what.map(str::to_string),
    }
}

fn grill_badge(app: &App) -> Option<String> {
    use kael_orchestration::domain::grilling::GrillMode;
    let grilling = app.workers.iter().filter(|w| w.running && w.grilling).count();
    if grilling > 0 {
        return Some(format!("{grilling} grilling"));
    }
    if !app.desk.stuck.is_empty() {
        return Some("grill stuck".into());
    }
    if !app.desk.grills.is_empty() {
        return Some("grill asking".into());
    }
    app.open_tasks.as_ref().is_some_and(|o| matches!(o.grill, GrillMode::On)).then(|| "grill on".into())
}

fn is_live_sub_agent(c: &crate::app::screen_state::SubAgentChip) -> bool {
    matches!(c.kind, kael_backend::SubAgentKind::Spawned | kael_backend::SubAgentKind::Running)
}

fn sub_agents_panel(app: &App, pw: usize, lk: &Look) -> Vec<String> {
    let live: Vec<_> = app.sub_agents.iter().filter(|c| is_live_sub_agent(c)).collect();
    let mut header = vec![format!("{} live", live.len())];
    if let Some(grill) = grill_badge(app) {
        header.push(grill);
    }
    let mut rows = vec![section("agents", &header.join(" · "), pw, lk)];
    for c in live.iter().take(WORKER_ROWS) {
        let step = kael_backend::SubAgentStep {
            agent_id: c.agent_id.clone(),
            nickname: c.nickname.clone(),
            model: c.model.clone(),
            prompt: c.prompt.clone(),
            kind: c.kind.clone(),
        };
        let row = crate::render::sub_agent_row(&step, lk.style, pw + 7);
        rows.push(truncate_to_width(row.trim_start(), pw));
    }
    if live.len() > WORKER_ROWS {
        rows.push(lk.faint(&format!("  … and {} more", live.len() - WORKER_ROWS)));
    }
    rows
}

/// [`team`] with `listed` workers, and with their activity rows when `doing`. The panel is
/// `pw` columns; the role column takes what it has past [`PANEL`].
fn team_rows(app: &App, now: Instant, listed: usize, doing: bool, pw: usize, lk: &Look) -> Vec<String> {
    use kael_orchestration::domain::worker_part::WorkerState;
    let mut rows = Vec::new();
    let boss = planner(app);
    if let Some(name) = &app.session_name {
        rows.push(lk.strong(name));
        let n = app.workers.iter().filter(|w| w.status() != WorkerState::Failed).count();
        let noun = if app.workers.iter().any(|w| !w.part.title.is_empty()) { "part" } else { "worker" };
        rows.push(lk.faint(&format!("{boss} · {n} {noun}{}", if n == 1 { "" } else { "s" })));
        rows.push(String::new());
    }
    let live = app.workers.iter().filter(|w| w.running).count();
    let mut header_parts = Vec::new();
    if live > 0 {
        header_parts.push(format!("{live} live"));
    }
    if let Some(grill) = grill_badge(app) {
        header_parts.push(grill);
    }
    rows.push(section("team", &header_parts.join(" · "), pw, lk));
    let role_w = 10 + pw.saturating_sub(PANEL);
    let line = |mark: String, name: &str, role: &str, time: &str, paint: &dyn Fn(&str) -> String| {
        let name = pad_to_width(&truncate_to_width(name, 11), 12);
        let left = format!("{name}{}", pad_to_width(&truncate_to_width(role, role_w - 1), role_w));
        format!("{mark} {}{}", paint(&left), lk.secondary(time))
    };
    let waits = app.turn_waits_since();
    let (mark, time) = match (&app.working, waits) {
        (Some(w), Some(_)) => (lk.alert("?"), clock(now.duration_since(w.started).as_millis() as u64)),
        (Some(w), None) => (lk.ink("●"), clock(now.duration_since(w.started).as_millis() as u64)),
        (None, _) => (lk.ink("✓"), String::new()),
    };
    rows.push(line(mark, "planner", &planner_provider(app).unwrap_or_default(), &time, &|s| lk.ink(s)));
    if let Some(since) = waits {
        rows.push(format!("  {}", lk.decide(&format!("└ waits for you · {}", clock(now.saturating_duration_since(since).as_millis() as u64)))));
    }
    let under = |text: &str| format!("  {}", lk.faint(&format!("└ {text}")));
    let selected = app.team_selected();
    let focus = selected.and_then(|id| app.workers.iter().position(|w| w.id == id));
    let skip = focus.filter(|&f| listed > 0 && f >= listed).map_or(0, |f| f + 1 - listed);
    for wk in app.workers.iter().skip(skip).take(listed) {
        let first = rows.len();
        let name = team::who(wk);
        let state = wk.status();
        let picked = selected == Some(wk.id.as_str());
        let mark = if picked {
            lk.strong(team::SELECTED)
        } else if state == WorkerState::Running && wk.asks.is_some() {
            lk.alert("?")
        } else if state == WorkerState::Done && wk.collected {
            lk.added("✓")
        } else {
            team::mark(state, lk)
        };
        match state {
            WorkerState::Running => {
                rows.push(line(mark, &name, wk.role(), &clock(wk.age_ms), &|s| lk.ink(s)));
                if let Some(what) = doing_line(wk).filter(|_| doing) {
                    rows.push(under(&what));
                }
            }
            WorkerState::Starting => {
                rows.push(line(mark, &name, "starting", "", &|s| lk.faint(s)));
                if doing {
                    rows.push(under(&format!("opening {} session", wk.provider)));
                }
            }
            WorkerState::Done if wk.collected => rows.push(line(mark, &name, wk.role(), "done", &|s| lk.secondary(s))),
            WorkerState::Done => rows.push(line(mark, &name, wk.role(), "done", &|s| lk.decide(s))),
            WorkerState::Failed => {
                rows.push(line(mark, &name, "failed", &clock(wk.age_ms), &|s| lk.alert(&lk.style.strike(s))));
                if let Some(why) = wk.failure.as_deref().filter(|_| doing) {
                    rows.push(under(why));
                }
            }
            WorkerState::Stopped => {
                rows.push(line(mark, &name, wk.role(), "stopped", &|s| lk.alert(s)));
                if wk.away.is_some() {
                    rows.push(under("stopped while you were away"));
                }
            }
        }
        for row in &mut rows[first..] {
            *row = super::arrive::worker_row(app, &wk.id, row, now, lk);
        }
        rows[first] = super::arrive::blink_mark(&rows[first], 0, state != WorkerState::Done || wk.collected || super::arrive::review_mark_shown(app, &wk.id, now));
        if picked {
            rows[first] = lk.band(&rows[first], pw, lk.palette.raised);
        }
    }
    if app.workers.len() > listed {
        rows.push(lk.faint(&format!("  … and {} more", app.workers.len() - listed)));
    }
    rows
}

/// What a subscription has left, as a meter and a percentage, the time left on a cooldown, or
/// its credit; `None` when nothing is known. A plan percentage names its window (`42% 5h`).
fn plan_value(p: &crate::app::screen_state::ProviderChip, name_w: usize, shown: usize, pw: usize, lk: &Look) -> Option<String> {
    match (&p.cooling, p.used, &p.credit) {
        (Some(left), _, _) => {
            let meter = dots(10, 10, Role::Alert, lk);
            let room = pw - name_w - 11;
            let says = [format!("cools in {left}"), format!("cools {left}")].into_iter().find(|t| display_width(t) <= room).unwrap_or_else(|| format!("cools {left}"));
            Some(format!("{meter} {}", lk.alert(&says)))
        }
        (None, Some(u), _) => {
            let window = p.window.as_deref().map(|w| format!(" {w}")).unwrap_or_default();
            Some(format!("{} {}{}", dots(shown, 10, Role::Ink, lk), lk.secondary(&format!("{:>4}", format!("{u}%"))), lk.secondary(&window)))
        }
        (None, None, Some(c)) => Some(lk.secondary(c)),
        _ => None,
    }
}

/// PLANS: each subscription's plan window as a dot meter, `claude ●●●●○○○○○○  42% 5h`, and
/// the second window on its own row when the CLI reported one, then `shared with ChatGPT` when
/// another product draws from the same allowance. A plan that just hit its
/// limit blinks it three times; a meter that moved fills a dot at a time.
/// A credit too long for the rest of the row (`$-0.26 left (unavailable)`) goes on a row under
/// the name, indented, instead of being cut off at the edge.
fn plans(app: &App, now: Instant, pw: usize, lk: &Look) -> Vec<String> {
    let longest = app.providers.iter().map(|p| display_width(&p.name)).max().unwrap_or(0);
    let name_w = (longest + 2).clamp(NAME.0, NAME.1);
    let mut known: Vec<String> = Vec::new();
    for p in &app.providers {
        let shown = super::arrive::plan_dots(app, &p.name, p.used.map_or(0, crate::render::look::meter_dots), now);
        let Some(value) = plan_value(p, name_w, shown, pw, lk) else { continue };
        if let (None, None, Some(credit)) = (&p.cooling, p.used, &p.credit) {
            if display_width(credit) > pw - name_w {
                known.push(lk.ink(&truncate_to_width(&p.name, pw)));
                known.push(format!("  {}", lk.secondary(&truncate_to_width(credit, pw - 2))));
                continue;
            }
        }
        let value = if super::arrive::limit_shown(app, &p.name, now) { value } else { " ".repeat(display_width(&value)) };
        known.push(format!("{}{value}", lk.ink(&pad_to_width(&truncate_to_width(&p.name, name_w - 1), name_w))));
        if let Some((used, window)) = &p.other {
            let meter = dots(crate::render::look::meter_dots(*used), 10, Role::Ink, lk);
            known.push(format!("{}{} {}{}", " ".repeat(name_w), meter, lk.secondary(&format!("{:>4}", format!("{used}%"))), lk.secondary(&format!(" {window}"))));
        }
        if let (Some(with), None) = (p.shared, &p.cooling) {
            known.push(format!("{}{}", " ".repeat(name_w), lk.faint(&truncate_to_width(&format!("shared with {with}"), PANEL - name_w))));
        }
    }
    if known.is_empty() {
        return Vec::new();
    }
    let mut rows = vec![section("plans", "", pw, lk)];
    rows.extend(known);
    rows
}

/// CONTEXT: how full the model's window is, how many tokens that is, and, as it fills, what
/// happens next ([`compact_line`]).
fn context(app: &App, pw: usize, lk: &Look) -> Vec<String> {
    let Some(pct) = app.context else { return Vec::new() };
    let mut rows = vec![section("context", &format!("{pct}%"), pw, lk)];
    match app.context_tokens {
        Some(n) => rows.push(lk.ink(&format!("{} tokens", crate::render::grouped(n)))),
        None => rows.push(meter(pct, lk)),
    }
    if let Some(line) = compact_line(app, pct) {
        rows.push(lk.faint(&line));
    }
    rows
}

/// What happens as the context window fills, said by the panel and by the header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Compaction {
    /// It compacts itself before the next message.
    Next,
    /// It will compact itself at this percent.
    At(u8),
    /// Nothing will: `/compact` makes room.
    ByHand,
}

/// It compacts before the next message, or where it will compact itself (from 80%, or 10
/// points before a lower `JEV_AUTOCOMPACT`), or, when nothing will, from 80% that `/compact`
/// makes room. The same `AutoCompact` that decides it set `compact_at` and `compacts_next`.
pub(super) fn compaction(app: &App, pct: u8) -> Option<Compaction> {
    match app.compact_at {
        Some(_) if app.compacts_next => Some(Compaction::Next),
        Some(at) if pct < at && pct >= at.saturating_sub(10).min(80) => Some(Compaction::At(at)),
        _ if pct >= 80 => Some(Compaction::ByHand),
        _ => None,
    }
}

/// The panel's words for [`compaction`].
fn compact_line(app: &App, pct: u8) -> Option<String> {
    compaction(app, pct).map(|c| match c {
        Compaction::Next => "compacts before your next message".to_string(),
        Compaction::At(at) => format!("compacts itself at {at}%"),
        Compaction::ByHand => "/compact to make room".to_string(),
    })
}

/// The team strip above the chat on a narrow terminal, `● opus 1:12   ▶ w1 0:42   ◆ w0`,
/// over a dashed rule. When a worker waits on the person, a second row says what the first
/// one waits for, how long until its rules answer, and the key that opens it. Nothing when no
/// worker is open.
pub(super) fn team_strip(app: &App, now: Instant, w: usize, lk: &Look) -> Vec<String> {
    if app.workers.is_empty() {
        return Vec::new();
    }
    let mut parts = Vec::new();
    if let Some(work) = &app.working {
        parts.push(format!("{} {}", lk.ink("●"), lk.strong(&format!("{} {}", planner(app), clock(now.duration_since(work.started).as_millis() as u64)))));
    }
    for wk in &app.workers {
        use kael_orchestration::domain::worker_part::WorkerState;
        let state = wk.status();
        let id = wk.short_id();
        let mark = if state == WorkerState::Done && wk.collected { lk.added("✓") } else { team::mark(state, lk) };
        let mark = super::arrive::blink_mark(&mark, 0, state != WorkerState::Done || wk.collected || super::arrive::review_mark_shown(app, &wk.id, now));
        let part = match state {
            WorkerState::Running if wk.asks.is_some() => format!("{mark} {} {}", lk.secondary(&id), lk.alert("asks you")),
            WorkerState::Running => format!("{mark} {}", lk.secondary(&format!("{id} {}", clock(wk.age_ms)))),
            WorkerState::Starting => format!("{mark} {}", lk.faint(&id)),
            WorkerState::Done if wk.collected => format!("{mark} {}", lk.secondary(&id)),
            WorkerState::Done => format!("{mark} {}", lk.decide(&id)),
            WorkerState::Failed => format!("{mark} {}", lk.alert(&lk.style.strike(&id))),
            WorkerState::Stopped => format!("{mark} {}", lk.alert(&id)),
        };
        let part = if wk.away.is_some() && wk.asks.is_none() { format!("{part} {}", lk.decide("away")) } else { part };
        let part = if app.team_selected() == Some(wk.id.as_str()) { format!("{} {}", lk.strong(team::SELECTED), lk.on_raised(&lk.strong(&id))) } else { part };
        parts.push(super::arrive::worker_row(app, &wk.id, &part, now, lk));
    }
    let needs = app.needs_you();
    let first = needs.first().map(|need| {
        let (mark, does, detail) = match need {
            Need::Asks(_, q) => (lk.alert("?"), "answer", format!(" {}", q.detail)),
            Need::Away(..) => (lk.decide("◆"), "see", String::new()),
        };
        let words = format!("{}: {}{detail}", need.worker().short_id(), need_words(need));
        (format!("{mark} {}", lk.ink(&words)), does, answers_in(need))
    });
    let keyed = |does: &str, when: Option<&str>, left: &dyn Fn(usize) -> String| {
        let cap = if when.is_none() && first.is_none() { cap::LEFT } else { cap::CTRL_T };
        let key = crate::render::look::keys(&[(cap, does)], w, lk);
        let right = match when {
            Some(t) => format!("{} {key}", lk.alert(t)),
            None => key,
        };
        let room = w.saturating_sub(display_width(&right) + 3);
        if room >= 20 {
            super::layout::spread(&left(room), &right, w)
        } else {
            left(w)
        }
    };
    let mut rows = match &first {
        Some((need, does, when)) => vec![strip(&parts, w), keyed(does, when.as_deref(), &|room| truncate_to_width(need, room))],
        None => vec![keyed("workers", None, &|room| strip(&parts, room))],
    };
    rows.push(crate::render::look::dashed(w, lk));
    if let Some(since) = app.moved("section:team", now) {
        rows = rows.iter().map(|r| app.motion.ink_row(r, since, lk)).collect();
    }
    rows
}

/// The plans strip above the input on a narrow terminal, `claude 42%   codex 18%   agy 7%`,
/// under a dashed rule. Nothing when no plan is known.
pub(super) fn plans_strip(app: &App, now: Instant, w: usize, lk: &Look) -> Vec<String> {
    let parts: Vec<String> = app
        .providers
        .iter()
        .filter_map(|p| {
            let v = match (&p.cooling, p.used, &p.credit) {
                (Some(left), _, _) if !super::arrive::limit_shown(app, &p.name, now) => " ".repeat(display_width(&format!("■ cools in {left}"))),
                (Some(left), _, _) => lk.alert(&format!("■ cools in {left}")),
                (None, Some(u), _) => {
                    let window = p.window.as_deref().map(|w| format!(" {w}")).unwrap_or_default();
                    let other = p.other.as_ref().map(|(o, ow)| format!(" {o}% {ow}")).unwrap_or_default();
                    lk.secondary(&format!("{u}%{window}{other}"))
                }
                (None, None, Some(c)) => lk.secondary(c),
                _ => return None,
            };
            Some(format!("{} {v}", lk.secondary(&p.name)))
        })
        .collect();
    if parts.is_empty() {
        return Vec::new();
    }
    vec![crate::render::look::dashed(w, lk), strip(&parts, w)]
}

/// Pieces on one row, three spaces apart. Those that do not fit are left off whole and counted
/// at the end, `+2`; a first piece wider than the row is cut instead.
fn strip(parts: &[String], w: usize) -> String {
    const SEP: usize = 3;
    let widths: Vec<usize> = parts.iter().map(|p| display_width(p)).collect();
    let more = |shown: usize| if shown < parts.len() { format!("+{}", parts.len() - shown) } else { String::new() };
    let mut shown = 0;
    let mut used = 0;
    while shown < parts.len() {
        let next = used + if shown == 0 { 0 } else { SEP } + widths[shown];
        let tail = more(shown + 1);
        if next + if tail.is_empty() { 0 } else { SEP + tail.len() } > w {
            break;
        }
        used = next;
        shown += 1;
    }
    if shown == 0 {
        let Some(first) = parts.first() else { return String::new() };
        let tail = more(1);
        let room = if tail.is_empty() { w } else { w.saturating_sub(SEP + tail.len()) };
        return if tail.is_empty() || room == 0 { truncate_to_width(first, w) } else { format!("{}   {tail}", truncate_to_width(first, room)) };
    }
    let mut row = parts[..shown].join("   ");
    let tail = more(shown);
    if !tail.is_empty() {
        row.push_str("   ");
        row.push_str(&tail);
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_background_command_shows_what_runs_not_where_it_lives() {
        assert_eq!(short_command("bash /tmp/review-loop/loop.sh"), "bash loop.sh");
        assert_eq!(short_command("/usr/local/bin/node ./node_modules/.bin/vite --port 3000"), "node vite --port 3000");
        assert_eq!(short_command("sleep 30"), "sleep 30");
        assert_eq!(short_command("ls dist/"), "ls dist");
        assert_eq!(short_command("cd / && x"), "cd / && x");
    }

    #[test]
    fn a_long_reason_wraps_in_the_panel_up_to_three_rows() {
        let lk = Look::new(crate::render::Style::off());
        let rows = wrapped_secondary("claude-sonnet-5-5 takes this at full effort: its 281K token cache is warm, and it moves up if the check fails or you correct it", PANEL, &lk);
        assert_eq!(rows.len(), 3, "{rows:?}");
        assert!(rows.iter().all(|r| display_width(r) <= PANEL) && rows[2].ends_with('…'), "{rows:?}");
        let rows = wrapped_secondary("explain · first turn", PANEL, &lk);
        assert_eq!(rows, vec!["explain · first turn".to_string()]);
    }

    #[test]
    fn the_task_line_says_how_sure_the_router_was() {
        assert_eq!(task_line("task: hard_debug (0.91) → codex gpt; first turn").as_deref(), Some("hard debug · 91% sure"));
        assert_eq!(task_line("task: explain → claude").as_deref(), Some("explain"));
        assert_eq!(task_line("pinned provider codex"), None);
        assert_eq!(why_line("task: explain (0.9) → claude sonnet; first turn").as_deref(), Some("first turn"));
        assert_eq!(why_line("task: explain (0.9) → claude sonnet"), None);
    }

    #[test]
    fn thousands_are_grouped() {
        assert_eq!(crate::render::grouped(41_203), "41,203");
        assert_eq!(crate::render::grouped(999), "999");
        assert_eq!(crate::render::grouped(1_000_000), "1,000,000");
    }

    #[test]
    fn the_chat_gives_way_to_the_panel_only_when_there_is_room() {
        assert_eq!(chat_width(140), 139 - PANEL - GAP);
        assert_eq!(chat_width(109), 108);
        assert!(has_panel(110) && !has_panel(109));
    }

    #[test]
    fn a_plan_percentage_names_its_window() {
        use crate::app::screen_state::ProviderChip;
        use crate::render::look::Look;
        use crate::render::Style;
        let lk = Look::new(Style::off());
        let p = ProviderChip { shared: None, name: "codex".into(), used: Some(71), window: Some("5h".into()), other: Some((35, "week".into())), cooling: None, via: None, credit: None };
        let v = plan_value(&p, 10, 7, PANEL, &lk).unwrap();
        assert!(v.contains("71%") && v.contains("5h"), "{v:?}");
    }

    #[test]
    fn a_pay_per_token_host_has_a_row_in_plans() {
        use crate::app::screen_state::ProviderChip;
        use crate::render::look::Look;
        use crate::render::Style;
        let lk = Look::new(Style::off());
        for name in ["oathbreaker", "nanogpt"] {
            let p = ProviderChip { shared: None, name: name.into(), used: None, window: None, other: None, cooling: None, via: None, credit: Some("pay per token".into()) };
            let v = plan_value(&p, 14, 0, PANEL, &lk).unwrap();
            assert!(v.contains("pay per token"), "{name}: {v:?}");
        }
    }

    #[test]
    fn grill_badge_shows_on_this_turn_and_agents_without_workers() {
        use std::path::PathBuf;
        use crate::app::screen_state::SubAgentChip;
        use crate::input::history::History;
        use crate::render::look::Look;
        use crate::render::Style;
        use kael_approval::domain::mode::Mode;
        use kael_backend::{SubAgentKind, SubAgentStep};
        use kael_orchestration::domain::grilling::GrillMode;
        use kael_orchestration::domain::open_tasks::OpenTasks;
        use kael_orchestration::domain::worker::Owner;

        let lk = Look::new(Style::off());
        let mut app = App::new(PathBuf::from("/p"), History::default(), Mode::Auto, "auto".into(), Vec::new());
        app.open_tasks = Some(OpenTasks {
            running: 1,
            ended: 0,
            planner: "claude:opus".into(),
            asked: Vec::new(),
            grill: GrillMode::On,
            noted_ms: 0,
            server: Owner { pid: 1, start: None },
            cut_off: false,
        });

        let turn_rows = this_turn(&app, Instant::now(), 20, PANEL, &lk);
        assert!(turn_rows[0].contains("GRILL ON"), "{turn_rows:#?}");

        app.sub_agents.push(SubAgentChip::from_step(&SubAgentStep {
            agent_id: "d0".into(),
            nickname: Some("Old Finished".into()),
            model: None,
            prompt: None,
            kind: SubAgentKind::Done { message: "finished".into() },
        }));
        app.sub_agents.push(SubAgentChip::from_step(&SubAgentStep {
            agent_id: "d4".into(),
            nickname: Some("Griller".into()),
            model: None,
            prompt: Some("audit".into()),
            kind: SubAgentKind::Running,
        }));
        let agent_rows = sub_agents_panel(&app, PANEL, &lk);
        assert!(agent_rows[0].contains("1 LIVE") && agent_rows[0].contains("GRILL ON"), "{agent_rows:#?}");
        assert!(agent_rows.iter().all(|r| !r.contains("Old Finished")), "finished sub-agents must not clog the live AGENTS panel: {agent_rows:#?}");

        app.sub_agents.retain(|c| c.agent_id != "d4");
        let built = built_in_rows(&app, Instant::now(), 24, PANEL, &lk);
        assert!(built.iter().all(|r| !r.contains("Old Finished") && !r.contains("AGENTS")), "panel hides AGENTS once all sub-agents finish: {built:#?}");
    }

    #[test]
    fn side_panel_shows_recent_steps_diff_and_waiting_queue() {
        let mut app = App::new(
            std::path::PathBuf::from("."),
            crate::input::history::History::load(None),
            kael_approval::domain::mode::Mode::Edit,
            String::new(),
            Vec::new(),
        );
        let lk = Look::new(crate::render::Style::off());
        app.working = Some(crate::app::screen_state::Working { label: "codex".into(), activity: None, started: Instant::now() });
        app.run_rows = vec!["✓ read a.rs".into(), "● cargo test".into()];
        let turn_rows = this_turn(&app, Instant::now(), 20, PANEL, &lk);
        assert!(turn_rows.iter().any(|r| r.contains("✓ read a.rs")), "{turn_rows:#?}");
        assert!(turn_rows.iter().any(|r| r.contains("● cargo test")), "{turn_rows:#?}");
        let tight = this_turn(&app, Instant::now(), 5, PANEL, &lk);
        assert!(!tight.iter().any(|r| r.contains("✓ read a.rs")), "short panel skips extra run rows: {tight:#?}");

        app.skipped_count = 2;
        app.queue.push_back("fix clippy".into());
        let waiting = waiting_panel(&app, PANEL, &lk);
        assert!(waiting.iter().any(|r| r.contains("⚑ 2 skipped items · /skipped")), "{waiting:#?}");
        assert!(waiting.iter().any(|r| r.contains("1. fix clippy")), "{waiting:#?}");
    }
}
