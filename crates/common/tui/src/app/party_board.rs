//! Board, help overlay, and new-task composer rendering for `kael party`.

use std::borrow::Cow;

use kael_turn::domain::party_event::BoardTask;

use super::party::Drawer;
use crate::render::look::{self, Look, Role};
use crate::render::width::{clean, display_width, spread, truncate_to_width, wrap_styled};
use crate::render::{wrap_to_width, ColorDepth};

const TOO_SMALL_MSG: &str = "Terminal too small (need 40×10)\nResize window or press q to quit\n";
const MIN_COLS: usize = 40;
const MIN_ROWS: usize = 10;

pub(super) fn status_role(status: &str) -> Role {
    match status {
        "waiting for you" => Role::Decide,
        "working" => Role::Ink,
        "ready for review" => Role::Added,
        "failed" => Role::Alert,
        _ => Role::Faint,
    }
}

pub(super) fn status_label(status: &str) -> Cow<'_, str> {
    match status {
        "waiting for you" => Cow::Borrowed("● waiting"),
        "working" => Cow::Borrowed("◌ working"),
        "ready for review" => Cow::Borrowed("✓ ready"),
        "failed" => Cow::Borrowed("✗ failed"),
        "suggested" => Cow::Borrowed("◇ schedule"),
        "resolved" => Cow::Borrowed("resolved"),
        other => clean(other),
    }
}

fn render_top_bar(drawer: &Drawer, subtitle: &str, width: usize, lk: &Look) -> String {
    let left = lk.strong(&format!("KAEL PARTY · {subtitle}"));
    let waiting = drawer.board.iter().filter(|t| t.status == "waiting for you").count();
    let right = if waiting > 0 { lk.decide(&format!("● {waiting} waiting")) } else { String::new() };
    format!("{}\n{}\n", spread(&left, &right, width), lk.rule_ink(&look::rule(width)))
}

fn key_token(key: &str, label: &str, lk: &Look) -> String {
    let key_s = if lk.style.enabled && lk.depth != ColorDepth::Ansi16 {
        lk.on_raised(&lk.ink(key))
    } else {
        lk.ink(key)
    };
    if label.is_empty() {
        key_s
    } else {
        format!("{key_s} {}", lk.faint(label))
    }
}

pub(super) fn join_footer(items: &[(&str, &str)], width: usize, lk: &Look) -> String {
    let sep = lk.rule_ink(" · ");
    let row = items.iter().map(|(k, l)| key_token(k, l, lk)).collect::<Vec<_>>().join(&sep);
    truncate_to_width(&row, width)
}

fn render_board_footer(width: usize, lk: &Look) -> String {
    let line = if width < 72 {
        let narrow = [("↑↓", ""), ("↵", "open"), ("n", "new"), ("a/x", ""), ("?", "help"), ("q", "")];
        join_footer(&narrow, width, lk)
    } else {
        let head = [("↑↓", "move"), ("Enter", "open"), ("n", "new"), ("a", "accept"), ("x", "dismiss"), ("r", "resolve")];
        let tail = [("?", "help"), ("q", "quit")];
        let tail_w = display_width(&join_footer(&tail, usize::MAX, lk));
        let mut chosen = Vec::new();
        let mut used = 0usize;
        for &(k, l) in &head {
            let piece_w = display_width(&key_token(k, l, lk)) + 3;
            if used + piece_w + tail_w > width {
                break;
            }
            chosen.push((k, l));
            used += piece_w;
        }
        chosen.extend_from_slice(&tail);
        join_footer(&chosen, width, lk)
    };
    format!("{}\n{line}\n", lk.rule_ink(&look::rule(width)))
}

fn render_row(idx: usize, task: &BoardTask, selected: bool, width: usize, lk: &Look) -> String {
    let marker = if selected { "▸ " } else { "  " };
    let title = if task.title.is_empty() { task.task.as_str() } else { task.title.as_str() };
    let status_raw = status_label(&task.status);
    let status_fit = truncate_to_width(&status_raw, (width / 3).max(12));
    let status_painted = lk.paint(status_role(&task.status), &status_fit);
    let prefix = format!("{marker}{}. ", idx + 1);
    let title_budget = width.saturating_sub(display_width(&prefix) + 2 + display_width(&status_fit));
    let title_fit = truncate_to_width(&clean(title), title_budget);
    let left_plain = format!("{prefix}{title_fit}");
    let left_painted = if selected { lk.strong(&left_plain) } else { lk.secondary(&left_plain) };
    spread(&left_painted, &status_painted, width)
}

fn render_preview_lines(task: &BoardTask, width: usize, lk: &Look) -> Vec<String> {
    let mut lines = Vec::new();
    let body_w = width.saturating_sub(6).max(10);
    let bar = lk.decide("│");
    let dir_text = truncate_to_width(&format!("in {}", clean(&task.dir)), body_w);
    lines.push(format!("    {bar} {}", lk.faint(&dir_text)));
    let prompt = task.prompt.as_deref().unwrap_or("");
    for raw_line in clean(prompt).lines() {
        if raw_line.is_empty() {
            lines.push(format!("    {bar}"));
            continue;
        }
        for wrapped in wrap_to_width(raw_line, body_w) {
            lines.push(format!("    {bar} {}", lk.secondary(&wrapped)));
        }
    }
    for wrapped in wrap_to_width("a accept (sends the text above) · x dismiss", body_w) {
        lines.push(format!("    {bar} {}", lk.strong(&wrapped)));
    }
    lines
}

fn collect_board_body(drawer: &Drawer, width: usize, lk: &Look) -> (Vec<String>, Option<(usize, usize)>) {
    let groups: [(&str, Vec<&BoardTask>); 4] = [
        ("Important", drawer.board.iter().filter(|t| t.group == "important").collect()),
        ("Suggested", drawer.board.iter().filter(|t| t.group == "suggested").collect()),
        ("Resolved", drawer.board.iter().filter(|t| t.group == "resolved").collect()),
        ("Other", drawer.board.iter().filter(|t| !matches!(t.group.as_str(), "important" | "suggested" | "resolved")).collect()),
    ];
    let mut lines = Vec::new();
    let mut idx = 0usize;
    let mut sel_span = None;
    for (label, items) in groups {
        if items.is_empty() {
            continue;
        }
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(look::section(label, "", width, lk));
        for task in items {
            let is_selected = idx == drawer.selected;
            let row_start = lines.len();
            lines.push(render_row(idx, task, is_selected, width, lk));
            if is_selected && task.group == "suggested" {
                lines.extend(render_preview_lines(task, width, lk));
            }
            if is_selected {
                sel_span = Some((row_start, lines.len()));
            }
            idx += 1;
        }
    }
    (lines, sel_span)
}

fn window_body(lines: Vec<String>, sel_span: Option<(usize, usize)>, budget: usize, lk: &Look) -> Vec<String> {
    if lines.len() <= budget || budget == 0 {
        return lines;
    }
    let (sel_start, sel_end) = sel_span.unwrap_or((0, 0));
    let mut start = if sel_end <= budget {
        0
    } else if sel_end - sel_start >= budget {
        sel_start
    } else {
        sel_end.saturating_sub(budget)
    };
    start = start.min(lines.len().saturating_sub(budget));
    let end = (start + budget).min(lines.len());
    let mut out = lines[start..end].to_vec();
    if start > 0 && !out.is_empty() {
        out[0] = lk.faint(&format!("  ↑ {start} more"));
    }
    if end < lines.len() && out.len() > 1 {
        let last = out.len() - 1;
        out[last] = lk.faint(&format!("  ↓ {} more", lines.len() - end));
    }
    out
}

fn render_empty_body(width: usize, lk: &Look) -> Vec<String> {
    let mut lines = vec![
        String::new(),
        truncate_to_width(&lk.secondary("  No tasks yet — press n to start one"), width),
    ];
    let tip = lk.faint("  Tip: schedule tasks in ~/.config/kael/party-schedules.json");
    lines.extend(wrap_styled(&tip, width));
    lines
}

fn help_section_rows(title: &str, pairs: &[(&str, &str)], width: usize, lk: &Look) -> Vec<String> {
    let mut lines = vec![look::section(title, "", width, lk)];
    let key_col = if width < 48 { 11 } else { 13 };
    for &(key, desc) in pairs {
        let k = format!("{key:<w$}", w = key_col);
        let row = format!("  {} {}", lk.ink(&k), lk.secondary(desc));
        lines.push(truncate_to_width(&row, width));
    }
    lines
}

fn render_help_overlay(drawer: &Drawer, width: usize, height: usize, lk: &Look) -> String {
    let mut body = Vec::new();
    body.extend(help_section_rows(
        "Board keys",
        &[
            ("↑↓ / j k", "Move selection"),
            ("Enter", "Open selected task"),
            ("n", "Start a new task"),
            ("a / x", "Accept / dismiss suggestion"),
            ("r", "Resolve or reopen task"),
            ("Ctrl-B", "Switch to live task chat"),
            ("?", "Toggle this help"),
            ("q", "Quit party"),
        ],
        width,
        lk,
    ));
    body.push(String::new());
    body.extend(help_section_rows(
        "Live task keys",
        &[
            ("1..9", "Answer open question"),
            ("Esc", "Stop active turn"),
            ("Ctrl-B", "Return to board"),
            ("/open <n>", "Open task by number"),
            ("/new <text>", "Start task from chat"),
            ("/stop /quit", "Stop turn or leave"),
        ],
        width,
        lk,
    ));
    let budget = height.saturating_sub(4);
    if body.len() > budget {
        body.truncate(budget);
    }
    let footer = join_footer(&[("Esc / ? / q", "close")], width, lk);
    let mut out = render_top_bar(drawer, "Help", width, lk);
    for line in body {
        out.push_str(&line);
        out.push('\n');
    }
    out.push_str(&lk.rule_ink(&look::rule(width)));
    out.push('\n');
    out.push_str(&footer);
    out.push('\n');
    out
}

pub(super) fn render_board_at(drawer: &Drawer, width: usize, height: usize) -> String {
    if width < MIN_COLS || height < MIN_ROWS {
        return TOO_SMALL_MSG.to_string();
    }
    let lk = Look::new(drawer.style);
    if drawer.show_help {
        return render_help_overlay(drawer, width, height, &lk);
    }
    let mut out = render_top_bar(drawer, "Board", width, &lk);
    let budget = height.saturating_sub(4);
    let body = if drawer.board.is_empty() {
        render_empty_body(width, &lk)
    } else {
        let (lines, span) = collect_board_body(drawer, width, &lk);
        window_body(lines, span, budget, &lk)
    };
    for line in body {
        out.push_str(&line);
        out.push('\n');
    }
    out.push_str(&render_board_footer(width, &lk));
    out
}

pub(super) fn render_new_task_composer(dir: &str, buf: &str, width: usize, lk: &Look) -> String {
    let mut out = String::new();
    out.push('\n');
    out.push_str(&look::section("New task", "", width, lk));
    out.push('\n');
    let dir_line = truncate_to_width(&format!("  in {}", clean(dir)), width);
    out.push_str(&lk.faint(&dir_line));
    out.push('\n');
    let cleaned_buf = clean(buf);
    let (visible, _) = look::in_view(&cleaned_buf, &cleaned_buf, width.saturating_sub(2).max(10));
    out.push_str(&format!("  {} {visible}\n", lk.ink("›")));
    out.push_str(&lk.faint(&truncate_to_width("  Enter start · Esc cancel", width)));
    out.push('\n');
    out.push_str(&lk.rule_ink(&look::rule(width)));
    out.push('\n');
    out
}
