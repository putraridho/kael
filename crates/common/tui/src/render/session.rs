//! The screens of the session commands: `/cost`, `/context`, `/why`, `/config` and
//! `/terminal-setup`. Plain facts in, text out.
//!
//! The report sheets (`/context`, `/cost`, `/why`, `/config`) share one shape: a bright
//! rule with the title set in it ([`look::menu_top`]), sections set into faint rules, plain
//! aligned tables with a faint header row, dot meters, and a footer under a dashed rule
//! naming the other sheets. They show no key hints themselves: on the full screen they open
//! as a box over the chat that adds its own `[esc] close`, and anywhere else (inline, pipes,
//! `-p`) they are printed, where no key closes them.

use kael_shared::domain::kbd::{text, word};
use crate::render::gauge::{fuel_gauge, line_column, score_meter, shaded_bar};
use crate::render::look::{self, Look, Role};
use crate::render::route::RouteFacts;
use crate::render::style::Style;
use crate::render::text::{human_count, human_duration, one_line};
use crate::render::width::{display_width, pad_to_width, truncate_to_width};
use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::mcp_list::{Held, Listed, Place};
use kael_backend::infrastructure::mcp_server::McpHealth;

const LABEL_COLS: usize = 12;
/// Columns between table cells.
const GAP: usize = 3;
/// The widest a window bar is drawn.
const BAR_CELLS: usize = 64;

/// The report sheets, named in each one's footer.
const SHEETS: [&str; 6] = ["/context", "/cost", "/status", "/cache", "/why", "/config"];

/// A sentence in faint, wrapped to `width`: what an empty sheet says.
fn faint_prose(text: &str, width: usize, lk: &Look) -> Vec<String> {
    crate::render::wrap_to_width(text, width.max(1)).iter().map(|l| lk.faint(l)).collect()
}

fn row(label: &str, value: &str, width: usize, lk: &Look) -> String {
    truncate_to_width(&format!("{}{value}", lk.faint(&pad_to_width(label, LABEL_COLS))), width)
}

/// A sheet's footer: a dashed rule, then `left` (already painted) cut to the width. No key
/// hint here: the full screen's sheet box adds `[esc] close`, and printed text has no key.
pub fn sheet_footer(left: &str, width: usize, lk: &Look) -> Vec<String> {
    let mut rows = vec![look::dashed(width, lk)];
    if !crate::render::strip_ansi(left).trim().is_empty() {
        rows.push(truncate_to_width(left, width));
    }
    rows
}

/// The footer naming the other report sheets: `same sheet: /status /cache …`.
fn same_sheet(current: &str, width: usize, lk: &Look) -> Vec<String> {
    let others: Vec<&str> = SHEETS.iter().copied().filter(|s| *s != current).collect();
    sheet_footer(&lk.faint(&format!("same sheet: {}", others.join(" "))), width, lk)
}

/// A plain aligned table: the header row faint, cells padded to their column, the columns
/// flagged in `right` aligned right. Cells may be painted.
pub fn table(header: &[&str], rows: &[Vec<String>], right: &[bool], width: usize, lk: &Look) -> Vec<String> {
    let mut cols: Vec<usize> = (0..header.len())
        .map(|c| rows.iter().filter_map(|r| r.get(c)).map(|s| display_width(s)).chain([display_width(header[c])]).max().unwrap_or(0))
        .collect();
    if let Some((first, rest)) = cols.split_first() {
        let others: usize = rest.iter().sum::<usize>() + GAP * rest.len();
        let room = width.saturating_sub(others).max(width * 2 / 5).max(1);
        if *first > room {
            cols[0] = room;
        }
    }
    let draw = |cells: Vec<String>| {
        let mut line = String::new();
        for (c, cell) in cells.iter().enumerate() {
            let cut;
            let cell = if c == 0 && display_width(cell) > cols[0] {
                cut = truncate_to_width(cell, cols[0]);
                &cut
            } else {
                cell
            };
            let pad = " ".repeat(cols[c].saturating_sub(display_width(cell)));
            if c > 0 {
                line.push_str(&" ".repeat(GAP));
            }
            let last = c + 1 == cells.len();
            match (right.get(c).copied().unwrap_or(false), last) {
                (true, _) => line.push_str(&format!("{pad}{cell}")),
                (false, true) => line.push_str(cell),
                (false, false) => line.push_str(&format!("{cell}{pad}")),
            }
        }
        truncate_to_width(&line, width)
    };
    let mut out = vec![draw(header.iter().map(|h| lk.faint(h)).collect())];
    out.extend(rows.iter().map(|r| draw(r.clone())));
    out
}


/// Tokens and time of one model (or of all of them) over the session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CostRow {
    pub model: String,
    pub turns: usize,
    pub in_tokens: u64,
    pub cached_tokens: u64,
    pub out_tokens: u64,
    pub elapsed_ms: u64,
    pub unreported_turns: usize,
}

/// The sections under `/cost`'s table: a title and its plain lines, wrapped, since a cut row
/// would hide the dollars.
fn cost_sections(sections: &[(String, String)], width: usize, lk: &Look) -> Vec<String> {
    let mut lines = Vec::new();
    for (title, text) in sections {
        lines.push(String::new());
        lines.push(look::section(title, "", width, lk));
        lines.extend(crate::render::wrap_to_width(text, width));
    }
    lines
}

/// `/cost`: a table by model, the total, how full each plan window is, then the `extra`
/// sections. The CLIs run on subscriptions, so the plan windows are the real cost; tokens show
/// what used them.
pub fn cost_text(rows: &[CostRow], total: &CostRow, plans: &[(String, String, f64)], extra: &[(String, String)], width: usize, style: Style) -> String {
    let lk = Look::new(style);
    if rows.is_empty() {
        let mut lines = vec![look::menu_top("cost this session", "", width, &lk), String::new()];
        lines.extend(faint_prose("No turns in this session yet.", width, &lk));
        lines.extend(cost_sections(extra, width, &lk));
        lines.push(String::new());
        lines.extend(same_sheet("/cost", width, &lk));
        return lines.join("\n");
    }
    let count = |r: &CostRow, tokens: u64| {
        if r.unreported_turns == r.turns {
            "unknown".to_string()
        } else if r.unreported_turns > 0 {
            format!(">={}", human_count(tokens))
        } else {
            human_count(tokens)
        }
    };
    let cells = |r: &CostRow, name: String| {
        let cache = if r.unreported_turns == r.turns || r.in_tokens == 0 { "–".to_string() } else { format!("{}%", r.cached_tokens.min(r.in_tokens) * 100 / r.in_tokens) };
        vec![name, r.turns.to_string(), format!("{} / {}", count(r, r.in_tokens), count(r, r.out_tokens)), cache, human_duration(r.elapsed_ms)]
    };
    let mut body: Vec<Vec<String>> = rows.iter().map(|r| cells(r, r.model.clone())).collect();
    if rows.len() > 1 {
        body.push(cells(total, lk.strong("total")));
    }
    let turns = if total.turns == 1 { "1 turn".to_string() } else { format!("{} turns", total.turns) };
    let mut lines = vec![look::menu_top("cost this session", &format!("{turns} · {}", human_duration(total.elapsed_ms)), width, &lk), String::new()];
    lines.extend(table(&["model", "turns", "tokens in / out", "cache", "time"], &body, &[false, true, true, true, true], width, &lk));
    if !plans.is_empty() {
        lines.push(String::new());
        lines.push(look::section("plan windows", "", width, &lk));
        let col = plans.iter().map(|(p, _, _)| display_width(p)).max().unwrap_or(0) + 2;
        for (provider, window, used) in plans {
            let g = fuel_gauge(*used, 10);
            let pct = format!("{}% used", g.percent);
            let pct = match g.level {
                crate::render::gauge::FuelLevel::Ok => pct,
                crate::render::gauge::FuelLevel::Low => lk.decide(&format!("{pct} · ◆ low")),
                crate::render::gauge::FuelLevel::Critical => lk.alert(&format!("{pct} · ■ near the limit")),
            };
            lines.push(truncate_to_width(&format!("{}{}  {} {pct}", pad_to_width(provider, col), g.meter(&lk), lk.secondary(window)), width));
        }
    }
    lines.extend(cost_sections(extra, width, &lk));
    lines.push(String::new());
    lines.extend(same_sheet("/cost", width, &lk));
    lines.join("\n")
}


/// What `/context` knows about the last turn.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContextFacts {
    /// `provider · model` of the last turn.
    pub model: String,
    /// Input tokens of the last request, when the provider reports them.
    pub used: Option<u64>,
    /// The model's context window, when the catalog knows it.
    pub window: Option<u64>,
    /// Turns in this session.
    pub turns: usize,
    /// Notes waiting to go with the next message (`!command` output, a summary).
    pub carried: usize,
}

/// One source filling the window (your messages, answers…), estimated from the transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fill {
    pub label: String,
    pub tokens: u64,
}

/// Above this share of the window, `/context` suggests `/compact`.
pub const COMPACT_SUGGEST_AT: f64 = 0.7;

/// The shade of each source in the window bar and its legend, in order; the free rest is
/// drawn in the rule colour, darker than all of them.
const FILL_SHADES: [Role; 4] = [Role::Ink, Role::Secondary, Role::Faint, Role::Empty];

fn shade(i: usize) -> Role {
    FILL_SHADES[i.min(FILL_SHADES.len() - 1)]
}

/// The legend under the window bar: each source as `● label 17K` in its shade, two to a
/// row, and `side` lines (painted) in a third column.
fn legend(fills: &[Fill], side: &[String], width: usize, lk: &Look) -> Vec<String> {
    let items: Vec<(String, usize)> = fills
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let plain = format!("● {} {}", f.label, human_count(f.tokens));
            (format!("{} {}", lk.paint(shade(i), "●"), lk.secondary(&format!("{} {}", f.label, human_count(f.tokens)))), display_width(&plain))
        })
        .collect();
    let pairs: Vec<&[(String, usize)]> = items.chunks(2).collect();
    let col = |c: usize| pairs.iter().filter_map(|p| p.get(c)).map(|i| i.1).max().unwrap_or(0);
    let (c0, c1) = (col(0), col(1));
    let rows = pairs.len().max(side.len());
    (0..rows)
        .map(|r| {
            let mut line = String::new();
            let pair = pairs.get(r).copied().unwrap_or(&[]);
            for (c, w) in [c0, c1].into_iter().enumerate() {
                if w == 0 {
                    continue;
                }
                let (text, tw) = pair.get(c).map(|i| (i.0.as_str(), i.1)).unwrap_or(("", 0));
                line.push_str(text);
                line.push_str(&" ".repeat(w - tw + GAP));
            }
            if let Some(s) = side.get(r) {
                line.push_str(s);
            }
            truncate_to_width(line.trim_end(), width)
        })
        .collect()
}

/// `/context`: how much of the window the last turn used, as a dot bar shaded by what
/// fills it (`fills`, estimated), then the counts, the `notes` (painted) and the footer.
pub fn context_text(f: Option<&ContextFacts>, fills: &[Fill], notes: &[String], width: usize, style: Style) -> String {
    let lk = Look::new(style);
    let Some(f) = f else {
        let mut lines = vec![look::menu_top("context", "", width, &lk), String::new()];
        lines.extend(faint_prose("No turn has run yet, so nothing is in context.", width, &lk));
        if !fills.is_empty() {
            lines.push(String::new());
            lines.extend(legend(fills, &[], width, &lk));
        }
        return finish_context(lines, notes, width, &lk);
    };
    let turns = if f.turns == 1 { "1 turn".to_string() } else { format!("{} turns", f.turns) };
    let waiting = (f.carried > 0).then(|| format!("{} note(s) go with your next message", f.carried));
    let mut lines;
    match (f.used, f.window) {
        (Some(used), Some(window)) if window > 0 => {
            let share = used as f64 / window as f64;
            let pct = format!("{:.0}% used", share * 100.0);
            lines = vec![look::menu_top("context", &format!("{} · {} window · {pct}", f.model, human_count(window)), width, &lk), String::new()];
            let cells = width.min(BAR_CELLS);
            let estimated: u64 = fills.iter().map(|x| x.tokens).sum();
            let parts: Vec<(u64, Role)> = if estimated == 0 {
                vec![(used, Role::Ink)]
            } else {
                fills.iter().enumerate().map(|(i, x)| ((used as u128 * x.tokens as u128 / estimated as u128) as u64, shade(i))).collect()
            };
            lines.push(shaded_bar(&parts, window, cells, &lk));
            let free = lk.secondary(&format!("{} free", human_count(window.saturating_sub(used))));
            if fills.is_empty() {
                lines.push(format!("{} {}{}{free}", lk.ink("●"), lk.secondary(&format!("used {}", human_count(used))), " ".repeat(GAP)));
            } else {
                lines.extend(legend(fills, &[free], width, &lk));
            }
            lines.push(String::new());
            let mut counts = vec![format!("{} of {} tokens", human_count(used), human_count(window)), turns];
            counts.extend(waiting);
            lines.push(truncate_to_width(&lk.faint(&counts.join(" · ")), width));
            if share >= COMPACT_SUGGEST_AT {
                lines.push(truncate_to_width(&lk.decide("Getting full: /compact summarises the conversation and starts fresh."), width));
            }
        }
        (Some(used), _) => {
            lines = vec![look::menu_top("context", &format!("{} · window size unknown", f.model), width, &lk), String::new()];
            if !fills.is_empty() {
                lines.extend(legend(fills, &[], width, &lk));
                lines.push(String::new());
            }
            let mut counts = vec![format!("{} tokens", human_count(used)), turns];
            counts.extend(waiting);
            lines.push(truncate_to_width(&lk.faint(&counts.join(" · ")), width));
        }
        (None, window) => {
            lines = vec![look::menu_top("context", &f.model, width, &lk), String::new()];
            lines.push(row("used", "unknown (provider did not report context occupancy)", width, &lk));
            if let Some(window) = window.filter(|window| *window > 0) {
                lines.push(row("window", &format!("{} tokens", human_count(window)), width, &lk));
            }
            lines.push(row("turns", &f.turns.to_string(), width, &lk));
            if let Some(w) = waiting {
                lines.push(row("waiting", &w, width, &lk));
            }
            if !fills.is_empty() {
                lines.push(String::new());
                lines.extend(legend(fills, &[], width, &lk));
            }
        }
    }
    finish_context(lines, notes, width, &lk)
}

fn finish_context(mut lines: Vec<String>, notes: &[String], width: usize, lk: &Look) -> String {
    lines.extend(notes.iter().map(|n| truncate_to_width(n, width)));
    lines.push(String::new());
    lines.extend(same_sheet("/context", width, lk));
    lines.join("\n")
}


/// Below this confidence the router's task guess counts as unsure (the line `route.rs`
/// tags `(unsure)`); `/why` draws the score against it.
pub const UNSURE_BELOW: f64 = 0.5;
/// Dots in `/why`'s score meter.
const SCORE_CELLS: usize = 10;

/// The task and its confidence from the engine's reason: `task: feature (0.9) → …` gives
/// `("feature", 0.9)`.
fn task_score(reason: &str) -> Option<(String, f64)> {
    let head = reason.split(" → ").next()?.trim();
    let head = head.strip_prefix("task:").unwrap_or(head).trim();
    let (name, paren) = head.split_once(" (")?;
    let score = paren.trim_end_matches(')').trim().parse::<f64>().ok()?;
    Some((name.trim().to_string(), score.clamp(0.0, 1.0)))
}

/// `/why`: the routing decision of the last turn. The task's confidence as a dot meter
/// against the unsure line, what counted for and against, the outcome with the router's
/// reason in full, and how the choice is set.
pub fn why_text(route: Option<&RouteFacts>, pin: &str, routing_on: bool, width: usize, style: Style) -> String {
    let lk = Look::new(style);
    let top = look::menu_top("why", "last turn · /why", width, &lk);
    let Some(r) = route else {
        let mut lines = vec![top, String::new()];
        lines.extend(faint_prose("No turn has been routed yet.", width, &lk));
        lines.push(String::new());
        lines.extend(sheet_footer("", width, &lk));
        return lines.join("\n");
    };
    let model = if r.model.is_empty() { r.provider.clone() } else { format!("{} · {}", r.provider, r.model) };
    let reason = if r.reason.is_empty() { r.task.clone() } else { r.reason.clone() };
    let mut lines = vec![top, String::new()];
    if let Some((task, score)) = task_score(&reason) {
        let label = pad_to_width(&task, LABEL_COLS);
        let cmp = if score < UNSURE_BELOW { "<" } else if score > UNSURE_BELOW { ">" } else { "=" };
        let meter = score_meter(score, UNSURE_BELOW, SCORE_CELLS, &lk);
        lines.push(truncate_to_width(&format!("{}{meter}  {} {}", lk.ink(&label), lk.ink(&format!("{score:.2}")), lk.faint(&format!("{cmp} {UNSURE_BELOW:.2}"))), width));
        let under = " ".repeat(LABEL_COLS + line_column(UNSURE_BELOW, SCORE_CELLS));
        lines.push(truncate_to_width(&format!("{under}{}", lk.decide(&format!("└ the unsure line, {UNSURE_BELOW:.2}"))), width));
        lines.push(String::new());
    }
    if let Some(t) = &r.team {
        lines.extend(team_score_rows(t, width, &lk));
    }
    let mut factors: Vec<(char, String)> = reason.split("; ").skip(1).filter(|f| !f.trim().is_empty()).map(|f| ('+', f.trim().to_string())).collect();
    if r.switched_provider {
        factors.push(('+', "switched provider (it was caught up on what the others did)".into()));
    }
    if r.dropped_tier {
        factors.push(('−', "a lower tier than the task asked for (the stronger ones were busy or out of quota)".into()));
    }
    if !factors.is_empty() {
        lines.push(look::section("what counted", "", width, &lk));
        for (mark, text) in &factors {
            let mark = if *mark == '+' { lk.added("+") } else { lk.alert("−") };
            lines.push(truncate_to_width(&format!("{mark} {}", lk.secondary(text)), width));
        }
        lines.push(String::new());
    }
    lines.push(look::section("outcome", "", width, &lk));
    lines.push(truncate_to_width(&lk.ink(&format!("ran on {model}")), width));
    if !reason.is_empty() {
        lines.push(truncate_to_width(&lk.secondary(&reason), width));
    }
    let setting = match (pin, routing_on) {
        ("auto", true) => format!("{} {}", lk.faint("auto: the router picks per turn"), lk.faint("(/model to pin one)")),
        ("auto", false) => format!("{} {}", lk.faint("routing off: by tier"), lk.faint("(/provider auto to route)")),
        (p, _) => format!("{} {}", lk.faint(&format!("pinned to {p}")), lk.faint("(/model auto to let the router choose)")),
    };
    lines.push(String::new());
    lines.extend(sheet_footer(&setting, width, &lk));
    lines.join("\n")
}

/// `/why`'s team score: the gate's `multi_part` score as a dot meter against the orchestration
/// line, then what was decided and why.
fn team_score_rows(t: &kael_orchestration::domain::orchestration_gate::TeamScore, width: usize, lk: &Look) -> Vec<String> {
    use crate::views::agent_orch::decision::Decision;
    let score = t.multi_part.clamp(0.0, 1.0);
    let cmp = if score >= t.cutoff { "≥" } else { "<" };
    let meter = score_meter(score, t.cutoff, SCORE_CELLS, lk);
    let label = pad_to_width("team score", LABEL_COLS);
    let under = " ".repeat(LABEL_COLS + line_column(t.cutoff, SCORE_CELLS));
    let decision = Decision::from(t.verdict);
    let verdict = if matches!(decision, Decision::Orchestrated | Decision::Asked) { "a team: " } else { "solo: " };
    vec![
        truncate_to_width(&format!("{}{meter}  {} {}", lk.ink(&label), lk.ink(&format!("{score:.2}")), lk.faint(&format!("{cmp} {:.2}", t.cutoff))), width),
        truncate_to_width(&format!("{under}{}", lk.decide(&format!("└ the line, {:.2}", t.cutoff))), width),
        truncate_to_width(&format!("{}{}", " ".repeat(LABEL_COLS), lk.secondary(&format!("{verdict}{}", decision.reason()))), width),
        String::new(),
    ]
}


/// One setting for `/config`: its name, its value as shown, and how to change it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigRow {
    pub name: String,
    pub value: String,
    pub change: String,
}

/// `/config`: the session's settings, then the environment ones, then where they live.
pub fn config_text(session: &[ConfigRow], env: &[ConfigRow], files: &[(String, String)], width: usize, style: Style) -> String {
    let lk = Look::new(style);
    let name_col = session.iter().chain(env).map(|r| display_width(&r.name)).max().unwrap_or(0) + 2;
    let value_col = session.iter().chain(env).map(|r| display_width(&r.value)).max().unwrap_or(0).min(36) + 2;
    let draw = |r: &ConfigRow| {
        let value = if r.change.is_empty() { lk.ink(&r.value) } else { format!("{}{}", lk.ink(&pad_to_width(&r.value, value_col)), lk.faint(&r.change)) };
        truncate_to_width(&format!("{}{value}", lk.secondary(&pad_to_width(&r.name, name_col))), width)
    };
    let mut lines = vec![look::menu_top("config", "", width, &lk), String::new(), look::section("this session", "", width, &lk)];
    lines.extend(session.iter().map(draw));
    lines.push(String::new());
    lines.push(look::section("environment", "", width, &lk));
    lines.push(truncate_to_width(&lk.faint("from the environment or the settings file below"), width));
    lines.extend(env.iter().map(draw));
    lines.push(String::new());
    lines.push(look::section("files", "", width, &lk));
    let file_col = files.iter().map(|(n, _)| display_width(n)).max().unwrap_or(0) + 2;
    for (name, path) in files {
        lines.push(truncate_to_width(&format!("{}{}", lk.secondary(&pad_to_width(name, file_col)), lk.ink(path)), width));
    }
    lines.push(String::new());
    lines.extend(same_sheet("/config", width, &lk));
    lines.join("\n")
}


/// What `/terminal-setup` found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSetupFacts {
    /// The terminal's name; `None` when it could not be told.
    pub terminal: Option<String>,
    pub file: String,
    pub snippet: String,
    pub reload: String,
    pub can_install: bool,
}

/// `/terminal-setup`: what to add where, and how to let Kael do it.
pub fn terminal_setup_text(f: &TerminalSetupFacts, style: Style) -> String {
    let mut lines = vec![style.bold(text!(word::SHIFT_ENTER, " for a new line"))];
    lines.push(format!(
        "  {}",
        style.dim(text!("Most terminals send the same key for ", word::SHIFT_ENTER, " as for ", word::ENTER, ". Make ", word::SHIFT_ENTER, " send ", word::ESC, "+", word::ENTER, ", which Kael reads as a new line."))
    ));
    lines.push(format!("  {}", style.dim(text!(word::ALT_ENTER, ", and \\ then ", word::ENTER, ", work already in every terminal."))));
    lines.push(String::new());
    let Some(name) = &f.terminal else {
        lines.push("  This terminal could not be told from its environment.".to_string());
        lines.push(format!("  {}", style.dim(text!("kitty, Ghostty, Alacritty, foot, WezTerm and VS Code are known; map ", word::SHIFT_ENTER, " to send \\x1b\\r in yours."))));
        return lines.join("\n");
    };
    lines.push(format!("  {} {}", style.bold(name), style.dim(&format!("· add to {}", f.file))));
    lines.push(String::new());
    let lk = Look::new(style);
    for l in f.snippet.lines() {
        lines.push(format!("    {}", lk.ink(l)));
    }
    lines.push(String::new());
    if f.can_install {
        lines.push(format!("  {} {}", style.dim("Let Kael add it (with a backup):"), lk.ink("/terminal-setup install")));
    }
    lines.push(format!("  {}", style.dim(&format!("Then: {}.", f.reload))));
    lines.join("\n")
}


/// `/mcp list`: every MCP server, where it works and which providers have it. On a screen each
/// row is cut to `width`; elsewhere it is whole. Names come from config files, so each cell is
/// one plain line, and the name column is capped so one long name cannot push the others off.
pub fn mcp_text(list: &[Listed], style: Style, width: usize, on_a_screen: bool) -> String {
    let lk = Look::new(style);
    let width = width.max(crate::render::MIN_WIDTH);
    let fit = |row: String| if on_a_screen { truncate_to_width(&row, width) } else { row };
    let none = list.iter().all(|listed| listed.place == Place::Kael);
    let count = if none { "none yet".into() } else { crate::render::text::plural(list.len(), "server", "servers") };
    let mut lines = vec![look::menu_top("mcp servers", &count, width, &lk)];
    if none {
        let none = "No servers yet. A server gives your agents more tools: a database, an issue tracker.";
        lines.extend(crate::render::wrap_to_width(none, width).iter().map(|l| lk.faint(l)));
        let add = "/mcp add adds one: paste a URL, a command, or the JSON from its README";
        lines.extend(crate::render::wrap_to_width(add, width).iter().map(|l| lk.secondary(l)));
        return lines.join("\n");
    }
    let place = |place: Place| match place {
        Place::Everywhere => "all projects",
        Place::Project => "this project",
        Place::Plugin => "a plugin",
        Place::ClaudeAi => "claude.ai",
        Place::Kael => "built in",
    };
    let said = |held: &Held| match (&held.health, held.hidden) {
        (_, Some(_)) => format!("{} (not used)", held.provider.name()),
        (McpHealth::Disabled, _) => format!("{} (off)", held.provider.name()),
        (McpHealth::NeedsApproval, _) => format!("{} (needs your yes)", held.provider.name()),
        _ => held.provider.name().to_string(),
    };
    let cells: Vec<[String; 4]> = list
        .iter()
        .map(|s| [visible(&one_line(&s.name)), place(s.place).into(), s.held.iter().map(said).collect::<Vec<_>>().join(", "), visible(&one_line(s.target()))])
        .collect();
    let cap = if on_a_screen { (width * 2 / 5).max(8) } else { usize::MAX };
    let col = |i: usize| cells.iter().map(|c| display_width(&c[i])).max().unwrap_or(0).min(cap) + 3;
    let widths = [col(0), col(1), col(2)];
    let cell = |s: &str, w: usize| pad_to_width(&truncate_to_width(s, w - 3), w);
    let targets = !on_a_screen || width >= widths.iter().sum::<usize>() + 12;
    for c in &cells {
        let row = format!("{}{}{}{}", lk.ink(&cell(&c[0], widths[0])), lk.faint(&cell(&c[1], widths[1])), lk.secondary(&cell(&c[2], widths[2])), lk.secondary(if targets { &c[3] } else { "" }));
        lines.push(fit(row).trim_end().to_string());
    }
    lines.push(look::dashed(width, &lk));
    let hints = [("/mcp add", "adds a server"), ("/mcp login <server>", "signs in"), ("/mcp remove <server>", "removes one")];
    let long: usize = hints.iter().map(|(command, does)| display_width(command) + display_width(does) + 4).sum();
    let hints: Vec<String> = hints.iter().map(|(command, does)| format!("{} {}", lk.ink(command), lk.faint(does))).collect();
    if on_a_screen && long > width { lines.extend(hints.into_iter().map(fit)) } else { lines.push(hints.join("   ")) }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_backend::infrastructure::mcp_list::Provider;
    use crate::render::test_facts::*;

    fn cost_row(model: &str, turns: usize) -> CostRow {
        CostRow { model: model.into(), turns, in_tokens: 45_000, cached_tokens: 40_000, out_tokens: 189, elapsed_ms: 14_000, unreported_turns: 0 }
    }

    fn fits(text: &str, width: usize) {
        for l in text.lines() {
            assert!(display_width(l) <= width, "{l:?} is wider than {width}");
        }
    }

    #[test]
    fn a_long_first_cell_is_cut_so_the_other_columns_stay_and_the_cache_never_passes_100() {
        let lk = Look::new(Style::off());
        let rows = vec![vec!["m".repeat(500), "1".into(), "33%".into()]];
        let out = table(&["model", "turns", "cache"], &rows, &[false, true, true], 60, &lk);
        assert!(out.iter().all(|l| display_width(l) <= 60), "{out:?}");
        assert!(out[1].contains('…') && out[1].ends_with("33%"), "the numbers stay: {:?}", out[1]);
        assert!(out[0].ends_with("cache"), "{:?}", out[0]);
        let row = CostRow { model: "claude".into(), turns: 1, in_tokens: 41_000, cached_tokens: 50_000, out_tokens: 3, elapsed_ms: 10, unreported_turns: 0 };
        let text = cost_text(std::slice::from_ref(&row), &row, &[], &[], 80, Style::off());
        assert!(text.contains("100%") && !text.contains("121%"), "{text}");
    }

    #[test]
    fn cost_is_a_sheet_with_a_table_plan_meters_and_a_footer() {
        let rows = [cost_row("claude · sonnet", 2), cost_row("codex · luna", 1)];
        let text = cost_text(&rows, &cost_row("total", 3), &[("claude".into(), "5h".into(), 0.42), ("codex".into(), "week".into(), 0.85)], &[], 72, OFF);
        let l = lines(&text);
        assert!(l[0].starts_with("━━ COST THIS SESSION ─") && l[0].ends_with(" 3 turns · 14s"), "{text}");
        assert_eq!(l[2], "model             turns   tokens in / out   cache   time");
        assert_eq!(l[3], "claude · sonnet       2         45K / 189     88%    14s");
        assert_eq!(l[5], "total                 3         45K / 189     88%    14s", "the total row lines up with the table: {text}");
        assert!(text.contains("PLAN WINDOWS ─") && text.contains("claude  ●●●●○○○○○○  5h 42% used") && text.contains("codex   ●●●●●●●●●○  week 85% used"), "{text}");
        assert!(text.contains("same sheet: /context /status /cache /why /config") && !text.contains("[esc]"), "{text}");
        no_esc(&text);
        fits(&text, 72);
        assert!(cost_text(&rows[..1], &rows[0], &[], &[], 72, OFF).lines().all(|l| !l.starts_with("total")));
        let resumed = cost_text(&[], &CostRow::default(), &[], &[("this conversation's finished workers".into(), "  codex  plan".into())], 72, OFF);
        assert!(resumed.contains("No turns") && resumed.contains("FINISHED WORKERS ─") && resumed.contains("\n  codex  plan\n"), "a resumed conversation still shows its workers: {resumed}");
        let painted = cost_text(&rows, &rows[0], &[("codex".into(), "week".into(), 0.85)], &[], 72, ON);
        let decide = crate::render::look_tests::sgr::DECIDE;
        assert!(painted.contains(&format!("{decide}85% used · ◆ low\x1b[0m")) && !painted.contains("85% used\n"), "the high plan is amber and says so: {painted:?}");
    }

    #[test]
    fn cost_never_cuts_the_dollars_or_what_is_missing_from_them() {
        use kael_backend::{Measurement, ProviderId, Usage};
        use kael_turn::domain::spend::{meter_text, Meter, PriceTable};
        let prices = PriceTable::parse("deepseek-v4-pro 1 0.1 4").0;
        let used = Usage { input_tokens: 1_234_567, cached_input_tokens: 345_678, output_tokens: 98_765, ..Usage::default() };
        let mut meter = Meter::default();
        meter.record(ProviderId::DeepSeek, "deepseek-v4-pro", &used, &prices);
        meter.record(ProviderId::DeepSeek, "deepseek-flash", &used, &prices);
        meter.record(ProviderId::Claude, "claude-fable-5-2", &Usage { measurement: Measurement::Unavailable, ..Usage::default() }, &prices);
        for width in [110, 72, 40] {
            let text = cost_text(&[cost_row("deepseek · v4", 2)], &cost_row("total", 2), &[], &[("model attempts".into(), meter_text(&meter))], width, OFF);
            fits(&text, width);
            assert!(!text.contains('…') || width == 40, "{text}");
            let words = text.split_whitespace().collect::<Vec<_>>().join(" ");
            for said in ["deepseek-v4-pro $1.3185", "deepseek-flash no price set", "claude-fable-5-2 cost unknown", "out 98.8k", "tokens unknown", "Paid use so far: $1.3185+, 2.7m tokens.", "no price in prices.txt are not in the dollars", "Paid totals are incomplete"] {
                assert!(words.contains(said), "{said} at {width}:\n{text}");
            }
        }
    }

    #[test]
    fn cost_adds_extra_sections_before_the_footer() {
        let rows = [cost_row("claude", 1)];
        let text = cost_text(&rows, &rows[0], &[], &[("cache by provider".into(), "claude 88%".into())], 60, OFF);
        let l = lines(&text);
        let at = l.iter().position(|l| l.starts_with("CACHE BY PROVIDER ─")).unwrap();
        assert_eq!(l[at + 1], "claude 88%");
        assert!(l[at + 2..].iter().any(|l| l.starts_with("┄")), "{text}");
    }

    #[test]
    fn cost_marks_unreported_consumption_and_mixed_totals() {
        let unknown = CostRow { unreported_turns: 1, ..cost_row("gemini", 1) };
        let text = cost_text(std::slice::from_ref(&unknown), &unknown, &[], &[], 72, OFF);
        assert!(text.contains("unknown / unknown") && !text.contains("45K"), "{text}");
        let mixed = CostRow { turns: 2, ..unknown };
        let text = cost_text(std::slice::from_ref(&mixed), &mixed, &[], &[], 72, OFF);
        assert!(text.contains(">=45K / >=189"), "{text}");
        no_esc(&text);
    }

    fn fills() -> Vec<Fill> {
        vec![Fill { label: "your messages".into(), tokens: 30_000 }, Fill { label: "answers".into(), tokens: 10_000 }, Fill { label: "memory".into(), tokens: 2_000 }]
    }

    #[test]
    fn context_is_a_dot_bar_shaded_by_what_fills_it() {
        let f = ContextFacts { model: "claude · s".into(), used: Some(150_000), window: Some(200_000), turns: 9, carried: 1 };
        let text = context_text(Some(&f), &fills(), &["note".into()], 80, OFF);
        let l = lines(&text);
        assert!(l[0].starts_with("━━ CONTEXT ─") && l[0].ends_with(" claude · s · 200K window · 75% used"), "{text}");
        assert_eq!(l[2], format!("{}{}", "●".repeat(48), "○".repeat(16)));
        assert_eq!(l[3], "● your messages 30K   ● answers 10K   50K free");
        assert_eq!(l[4], "● memory 2K");
        assert!(text.contains("150K of 200K tokens · 9 turns · 1 note(s) go with your next message"), "{text}");
        assert!(text.contains("/compact") && text.contains("\nnote\n"), "{text}");
        assert!(text.contains("same sheet: /cost /status") && !text.contains("[esc]"), "{text}");
        fits(&text, 80);
        fits(&context_text(Some(&f), &fills(), &[], 30, OFF), 30);
        let small = ContextFacts { used: Some(20_000), carried: 0, ..f.clone() };
        assert!(!context_text(Some(&small), &[], &[], 80, OFF).contains("/compact"));
        let unknown = ContextFacts { window: None, ..f };
        assert!(context_text(Some(&unknown), &fills(), &[], 80, OFF).contains("window size unknown"));
        assert!(context_text(None, &[], &[], 80, OFF).contains("No turn"));
        let lk = Look::with(ON, crate::render::ColorDepth::TrueColor, crate::render::look::DARK);
        assert!(shaded_bar(&[(1, Role::Secondary)], 2, 2, &lk).contains("38;2;179;172;160"), "the second source takes the secondary shade");
    }

    #[test]
    fn context_with_unknown_occupancy_has_no_share_or_compact_suggestion() {
        for window in [Some(200_000), None, Some(0)] {
            let facts = ContextFacts { model: "claude · s".into(), used: None, window, turns: 9, carried: 0 };
            let text = context_text(Some(&facts), &[], &[], 80, OFF);
            assert!(text.contains("unknown (provider did not report context occupancy)"), "{text}");
            assert!(text.contains("claude · s") && text.contains("9"), "{text}");
            assert!(!text.contains('%') && !text.contains('●') && !text.contains("/compact"), "{text}");
            assert_eq!(text.contains("200K tokens"), window == Some(200_000), "{text}");
            no_esc(&text);
        }
    }

    #[test]
    fn why_draws_the_score_against_its_line_and_what_counted() {
        let r = RouteFacts {
            provider: "codex".into(),
            model: "gpt-6-luna".into(),
            reason: "task: feature (0.9) → codex luna; warm session".into(),
            switched_provider: true,
            dropped_tier: true,
            ..Default::default()
        };
        let text = why_text(Some(&r), "auto", true, 72, OFF);
        let l = lines(&text);
        assert!(l[0].starts_with("━━ WHY ─") && l[0].ends_with(" last turn · /why"), "{text}");
        assert_eq!(l[2], "feature     ●●●●●│●●●●○  0.90 > 0.50");
        assert_eq!(l[3], "                 └ the unsure line, 0.50");
        assert!(text.contains("WHAT COUNTED ─") && text.contains("\n+ warm session\n+ switched provider"), "{text}");
        assert!(text.contains("\n− a lower tier"), "{text}");
        assert!(text.contains("OUTCOME ─") && text.contains("ran on codex · gpt-6-luna\ntask: feature (0.9) → codex luna; warm session"), "{text}");
        assert!(text.contains("the router picks per turn") && !text.contains("[esc]"), "{text}");
        fits(&text, 72);
        assert!(why_text(Some(&r), "claude:claude-opus-5-5", true, 120, OFF).contains("pinned to claude:claude-opus-5-5"));
        assert!(why_text(None, "auto", true, 72, OFF).contains("No turn"));
        let plain = RouteFacts { reason: "pinned".into(), ..r };
        assert!(!why_text(Some(&plain), "auto", true, 72, OFF).contains('│'), "no meter without a score");
    }

    #[test]
    fn why_draws_the_team_score_against_the_orchestration_line() {
        use kael_orchestration::domain::orchestration_gate::{TeamScore, TeamVerdict};
        let r = RouteFacts {
            provider: "codex".into(),
            model: "gpt-6.1-sol".into(),
            reason: "task: hard_debug (0.91) → codex sol".into(),
            team: Some(TeamScore { multi_part: 0.42, cutoff: 0.6, verdict: TeamVerdict::BelowCutoff, planner_moved: false, swarm: false }),
            ..Default::default()
        };
        let text = why_text(Some(&r), "auto", true, 90, OFF);
        let l = lines(&text);
        let at = l.iter().position(|x| x.starts_with("team score")).expect(&text);
        assert_eq!(l[at], "team score  ●●●●○○│○○○○  0.42 < 0.60");
        assert_eq!(l[at + 1], "                  └ the line, 0.60");
        assert!(l[at + 2].trim_start().starts_with("solo: it does not look like separate pieces"), "{text}");
        let team = RouteFacts { team: Some(TeamScore { multi_part: 0.78, cutoff: 0.6, verdict: TeamVerdict::Team, planner_moved: false, swarm: false }), ..r };
        let text = why_text(Some(&team), "auto", true, 90, OFF);
        assert!(text.contains("0.78 ≥ 0.60") && text.contains("a team: it splits into independent pieces"), "{text}");
        fits(&text, 90);
    }

    #[test]
    fn config_lines_up_names_values_and_how_to_change_them() {
        let session = [ConfigRow { name: "mode".into(), value: "edit".into(), change: "/mode, Shift-Tab".into() }];
        let env = [ConfigRow { name: "JEV_API_KEY".into(), value: "set".into(), change: String::new() }];
        let text = config_text(&session, &env, &[("history".into(), "/s/history".into())], 72, OFF);
        assert!(text.starts_with("━━ CONFIG ─") && text.contains("THIS SESSION ─") && text.contains("ENVIRONMENT ─") && text.contains("FILES ─"), "{text}");
        assert!(text.contains("\nmode         edit  /mode, Shift-Tab\n"), "{text}");
        assert!(text.contains("\nJEV_API_KEY  set\n"), "{text}");
        assert!(text.contains("\nhistory  /s/history\n"), "{text}");
        assert!(text.ends_with("same sheet: /context /cost /status /cache /why"), "{text}");
        fits(&text, 72);
    }

    #[test]
    fn terminal_setup_shows_the_snippet_and_how_to_install() {
        let f = TerminalSetupFacts { terminal: Some("kitty".into()), file: "~/.config/kitty/kitty.conf".into(), snippet: "map a b".into(), reload: "reload".into(), can_install: true };
        let text = terminal_setup_text(&f, OFF);
        assert!(text.contains("kitty · add to ~/.config/kitty/kitty.conf") && text.contains("    map a b") && text.contains("/terminal-setup install"), "{text}");
        let unknown = TerminalSetupFacts { terminal: None, ..f };
        assert!(terminal_setup_text(&unknown, OFF).contains("could not be told"));
    }

    #[test]
    fn mcp_text_renders_empty_and_populated_tables() {
        let mcp_text = |list: &[Listed], style, width| super::mcp_text(list, style, width, true);
        let kaels = Listed { name: "kael".into(), place: Place::Kael, held: Vec::new(), brought: None };
        let empty = mcp_text(&[kaels], OFF, 80);
        assert!(empty.contains("none yet") && empty.contains("No servers yet") && empty.contains("/mcp add"), "{empty}");
        assert!(empty.lines().all(|l| display_width(l) <= 80), "{empty}");

        let held = |provider, health| Held { provider, file: None, values: Vec::new(), target: "https://example.com/mcp".into(), remote: true, health, hidden: None };
        let server = Listed { name: "test-server".into(), place: Place::Project, held: vec![held(Provider::Claude, McpHealth::NeedsApproval), held(Provider::Grok, McpHealth::Unknown)], brought: None };
        let populated = mcp_text(std::slice::from_ref(&server), OFF, 100);
        assert!(populated.contains("test-server   this project   claude (needs your yes), grok   https://example.com/mcp"), "{populated}");
        assert!(populated.contains("/mcp login"), "{populated}");
        assert_eq!(crate::render::strip_ansi(&mcp_text(std::slice::from_ref(&server), ON, 100)), populated);

        let off = Held { hidden: Some("another"), ..held(Provider::Codex, McpHealth::Unknown) };
        let others = Listed { held: vec![held(Provider::Claude, McpHealth::Disabled), off], ..server.clone() };
        assert!(mcp_text(&[others], OFF, 100).contains("claude (off), codex (not used)"));
        assert!(!mcp_text(std::slice::from_ref(&server), OFF, 60).contains("https"), "no room for an address that can be read");

        let wild = [Listed { name: format!("a\tb\rc{}", "n".repeat(300)), ..server }];
        for w in [20, 40, 80] {
            let text = mcp_text(&wild, ON, w);
            for l in text.lines() {
                assert!(display_width(&crate::render::strip_ansi(l)) <= w, "{w}: {l:?}");
                assert!(!crate::render::strip_ansi(l).contains(['\t', '\r']), "{l:?}");
                assert!(!l.contains('\x1b') || l.ends_with("\x1b[0m"), "each row closes its colour: {l:?}");
            }
        }
        assert!(super::mcp_text(&wild, OFF, 40, false).contains(&"n".repeat(300)), "a pipe gets it whole");
    }
}
