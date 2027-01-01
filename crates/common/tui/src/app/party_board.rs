//! The board of `kael party`: every task by what needs the person first, and a look at the
//! selected one.

use kael_shared::domain::kbd::{text, word};
use std::borrow::Cow;
use std::collections::HashMap;
use std::time::Instant;

use kael_approval::domain::mode::Mode;
use kael_backend::TodoState;
use kael_turn::domain::party_event::{BoardTask, BoardWorker, hands_out, is_channel, EVERYTHING_KEY};

use super::party::{BoardTab, Drawer, OpenQuestion};
use super::party_chat;
use super::party_frame::{self as frame, Frame, ROOMY_COLS, ROOMY_ROWS};
use crate::render::look::{self, Look, Role};
use crate::render::motion::{self, Edge, Motion};
use crate::render::width::{clean, display_width, spread, truncate_to_width};
use crate::render::wrap_to_width;
use crate::views::screen_selection::Pane;

/// From this width the selected task shows beside the list, below it under the list.
pub(super) const SIDE_BY_SIDE: usize = 110;
/// Dashed divider between board panes (` ┊ ` = 3 cols, matching plain `kael`).
const SPLIT_GAP: usize = 3;
/// The fewest rows a look at the selected task is worth.
const PREVIEW_ROWS: usize = 6;

pub(super) fn status_role(status: &str) -> Role {
    match status {
        "waiting for you" => Role::Decide,
        "working" => Role::Ink,
        "ready for review" => Role::Added,
        "failed" => Role::Alert,
        "stopped" => Role::Secondary,
        _ => Role::Faint,
    }
}

pub(super) fn status_label(status: &str) -> Cow<'_, str> {
    match status {
        "waiting for you" => Cow::Borrowed("● waiting"),
        "working" => Cow::Borrowed("◌ working"),
        "ready for review" => Cow::Borrowed("✓ ready"),
        "failed" => Cow::Borrowed("✗ failed"),
        "stopped" => Cow::Borrowed("■ stopped"),
        "suggested" => Cow::Borrowed("◇ schedule"),
        "resolved" => Cow::Borrowed("resolved"),
        other => clean(other),
    }
}

pub(super) fn status_glyph(status: &str) -> &'static str {
    match status {
        "waiting for you" => "●",
        "working" => "◌",
        "ready for review" => "✓",
        "failed" => "✗",
        "stopped" => "■",
        "suggested" => "◇",
        _ => "·",
    }
}

pub(super) fn status_verb(status: &str) -> Cow<'_, str> {
    match status {
        "waiting for you" => Cow::Borrowed("Needs input"),
        "working" => Cow::Borrowed("Working"),
        "ready for review" => Cow::Borrowed("Ready"),
        "failed" => Cow::Borrowed("Failed"),
        "stopped" => Cow::Borrowed("Stopped"),
        "suggested" => Cow::Borrowed("Suggested"),
        "resolved" => Cow::Borrowed("Resolved"),
        other => clean(other),
    }
}

/// Whether a task came to need the person between two boards: it asks, it failed, or it ended after
/// it worked for a while.
pub(super) fn calls_for_person(before: &[BoardTask], now: &[BoardTask]) -> bool {
    const A_WHILE_MS: u64 = 15_000;
    now.iter().any(|task| {
        let Some(was) = before.iter().find(|b| b.task == task.task).filter(|b| b.status != task.status) else { return false };
        match task.status.as_str() {
            "waiting for you" | "failed" => true,
            "ready for review" => was.status == "working" && task.updated_ms.saturating_sub(was.updated_ms) >= A_WHILE_MS,
            _ => false,
        }
    })
}

/// How soon a task wants the person: the lower, the higher on the board.
pub(super) fn urgency(status: &str) -> u8 {
    match status {
        "waiting for you" => 0,
        "failed" => 1,
        "ready for review" => 2,
        "stopped" => 3,
        _ => 4,
    }
}

/// `Everything` first, then each channel with its tasks under it, then the other tasks. What wants the
/// person most is first in each, and so is the channel that it is in. A channel that is at work or has
/// answered stays where it is.
pub(super) fn sort_by_channel(tasks: &mut [&BoardTask]) {
    const QUIET: u8 = 3;
    let of_channel = |t: &BoardTask| if matches!(t.status.as_str(), "waiting for you" | "failed") { urgency(&t.status) } else { QUIET };
    let mut channels: HashMap<&str, (u8, &str)> = tasks.iter().filter(|t| is_channel(&t.task)).map(|t| (t.task.as_str(), (of_channel(t), t.title.as_str()))).collect();
    for task in tasks.iter() {
        if let Some((most, _)) = task.channel.as_deref().and_then(|channel| channels.get_mut(channel)) {
            *most = (*most).min(urgency(&task.status));
        }
    }
    tasks.sort_by_key(|t| {
        let key = if is_channel(&t.task) { Some(t.task.as_str()) } else { t.channel.as_deref() };
        let channel = key.and_then(|key| channels.get(key)).zip(key);
        (t.task != EVERYTHING_KEY, channel.is_none(), channel, !is_channel(&t.task), urgency(&t.status))
    });
}

/// Whether the channel that `task` is in stands above it in `tasks`, as [`sort_by_channel`] puts it.
pub(super) fn is_nested(task: &BoardTask, tasks: &[&BoardTask]) -> bool {
    let above = |t: &&BoardTask| t.group == "important" && Some(&t.task) == task.channel.as_ref();
    task.group == "important" && tasks.iter().any(above)
}

/// `4m`, `2h`, `3d` since `then`; `now` within a minute, empty when the time is not known.
pub(super) fn age(then_ms: u64, now_ms: u64) -> String {
    if then_ms == 0 {
        return String::new();
    }
    match now_ms.saturating_sub(then_ms) / 60_000 {
        0 => "now".into(),
        m @ 1..=59 => format!("{m}m"),
        m if m < 48 * 60 => format!("{}h", m / 60),
        m => format!("{}d", m / (24 * 60)),
    }
}

pub(super) fn title_of(task: &BoardTask) -> String {
    let raw = if !task.title.is_empty() {
        task.title.as_str()
    } else if task.task == EVERYTHING_KEY {
        "Everything"
    } else {
        task.task.as_str()
    };
    clean(raw).replace('\n', " ")
}

/// Display title with the marker of a chat that hands work out: `★ ` of `Everything`, `# ` of a channel.
pub(super) fn display_title(task: &BoardTask) -> String {
    let base = title_of(task);
    match task.task.as_str() {
        EVERYTHING_KEY => format!("★ {base}"),
        key if is_channel(key) => format!("# {base}"),
        _ => base,
    }
}

pub(super) fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

const GROUPS: [(&str, &str); 4] = [("important", "Important"), ("suggested", "Suggested"), ("resolved", "Resolved"), ("", "Other")];

fn group_of(task: &BoardTask) -> &str {
    if GROUPS.iter().any(|(g, _)| *g == task.group) {
        &task.group
    } else {
        ""
    }
}

/// The board without a screen: numbered rows, for `/open 2` and the like.
pub(super) fn plain_board(drawer: &Drawer, width: usize) -> String {
    let lk = Look::new(drawer.style);
    let tasks = drawer.ordered_tasks();
    if tasks.is_empty() {
        return "  No tasks yet. /new <message> starts one, or /everything opens the coordinator.\n".into();
    }
    let mut out = String::new();
    for (group, name) in GROUPS {
        let rows: Vec<_> = tasks.iter().enumerate().filter(|(_, t)| group_of(t) == group).collect();
        if rows.is_empty() {
            continue;
        }
        out.push_str(&look::section(name, "", width, &lk));
        out.push('\n');
        for (i, task) in rows {
            let status = lk.paint(status_role(&task.status), &status_label(&task.status));
            let indent = if is_nested(task, &tasks) { "  " } else { "" };
            out.push_str(&spread(&format!("{}{indent}{}. {}", look::marker(i == drawer.selected), i + 1, display_title(task)), &status, width));
            out.push('\n');
            if i == drawer.selected && task.group == "suggested" {
                for line in frame::clean_lines(task.prompt.as_deref().unwrap_or_default()) {
                    out.push_str(&format!("    {line}\n"));
                }
                out.push_str("    /accept sends the text above, /dismiss drops it\n");
            }
        }
    }
    out
}

struct Row {
    text: String,
    task: Option<usize>,
}

fn painted_glyph(drawer: &Drawer, task: &BoardTask, now: Instant, lk: &Look) -> String {
    let glyph = status_glyph(&task.status);
    let role = status_role(&task.status);
    if task.status == "working" {
        let elapsed = now.saturating_duration_since(drawer.started);
        return lk.paint(drawer.motion.pulse(elapsed), glyph);
    }
    let key = format!("task:{}", task.task);
    if matches!(task.status.as_str(), "waiting for you" | "ready for review" | "failed") {
        if let Some(since) = drawer.moved(&key, now) {
            if !drawer.moments.before(&key).is_empty() && !drawer.motion.blink(since, motion::REVIEW_BLINKS) {
                return " ".into();
            }
        }
    }
    lk.paint(role, glyph)
}

struct RowDraw {
    width: usize,
    now: u64,
    at: Instant,
    /// It stands under its channel.
    nested: bool,
}

fn card_summary(task: &BoardTask, elsewhere: bool) -> String {
    if let Some(summary) = task.summary.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return clean(summary).replace('\n', " ");
    }
    if let Some(q) = &task.question {
        let s = clean(&q.summary).replace('\n', " ");
        if !s.trim().is_empty() {
            return s;
        }
    }
    if task.group == "suggested" {
        if let Some(first) = task.prompt.as_deref().and_then(|p| p.lines().map(str::trim).find(|l| !l.is_empty())) {
            return clean(first).into_owned();
        }
    }
    if elsewhere {
        return frame::tilde(&task.dir);
    }
    String::new()
}

fn task_card_rows(drawer: &Drawer, task: &BoardTask, selected: bool, ctx: RowDraw, elsewhere: bool, lk: &Look) -> [String; 2] {
    let RowDraw { width, now, at, nested } = ctx;
    let indent = if nested { "  " } else { "" };
    let when = age(task.updated_ms, now);
    let right = if when.is_empty() { String::new() } else { lk.faint(&when) };
    let right_w = if right.is_empty() { 0 } else { display_width(&right) + 1 };
    let mut title = display_title(task);
    if elsewhere && !hands_out(&task.task) {
        let folder = task.dir.rsplit('/').find(|p| !p.is_empty()).unwrap_or_default();
        title = format!("{}: {title}", clean(folder));
    }
    let title = truncate_to_width(&title, width.saturating_sub(4 + indent.len() + right_w));
    let glyph = painted_glyph(drawer, task, at, lk);
    let line1 = spread(
        &format!("{}{indent}{} {}", look::marker(selected), glyph, if selected { lk.strong(&title) } else { lk.secondary(&title) }),
        &right,
        width,
    );

    let verb = status_verb(&task.status);
    let verb_painted = lk.paint(status_role(&task.status), &verb);
    let swarm_tag = worker_badge(task);
    let summary = card_summary(task, elsewhere);
    let mut detail = String::new();
    if let Some(tag) = &swarm_tag {
        detail.push_str(tag);
    }
    if !summary.is_empty() {
        if !detail.is_empty() {
            detail.push_str(" · ");
        }
        detail.push_str(&summary);
    }
    let line2 = if detail.is_empty() {
        format!("    {indent}{verb_painted}")
    } else {
        let room = width.saturating_sub(4 + indent.len() + display_width(&verb) + 3);
        let cut = truncate_to_width(&detail, room);
        format!("    {indent}{verb_painted} {} {}", lk.faint("·"), lk.faint(&cut))
    };

    let apply_fx = |line: String| {
        let mut row = if selected { lk.band(&line, width, lk.palette.raised) } else { line };
        let key = format!("task:{}", task.task);
        if let Some(since) = drawer.moved(&key, at) {
            if drawer.moments.before(&key).is_empty() {
                if drawer.motion.flash(since) && lk.style.enabled {
                    row = format!("\x1b[7m{row}\x1b[27m");
                } else if since < motion::ARRIVE_TIME {
                    row = drawer.motion.ink_row(&row, since.saturating_sub(motion::FLASH), lk);
                }
            }
        }
        row
    };
    [apply_fx(line1), apply_fx(line2)]
}

fn tab_rows(drawer: &Drawer, width: usize, lk: &Look) -> Vec<String> {
    let active_n = drawer.board.iter().filter(|t| t.group != "resolved").count();
    let sug_n = drawer.board.iter().filter(|t| t.group == "suggested").count();
    let sched_n = drawer.schedules.len();
    let res_n = drawer.board.iter().filter(|t| t.group == "resolved").count();
    let tab = |which: BoardTab, name: &str, count: usize| {
        let label = if count > 0 { format!("{name} ({count})") } else { name.to_string() };
        if drawer.board_tab == which {
            format!("● {}", lk.strong(&label))
        } else {
            lk.faint(&label)
        }
    };
    let parts = [
        tab(BoardTab::Active, "Active", active_n),
        tab(BoardTab::Suggested, "Suggested", sug_n),
        tab(BoardTab::Scheduled, "Scheduled", sched_n),
        tab(BoardTab::Resolved, "Resolved", res_n),
    ];
    let wide_bar = parts.join(&lk.rule_ink(" │ "));
    let bar = if display_width(&wide_bar) <= width {
        wide_bar
    } else {
        parts.join(&lk.rule_ink("│"))
    };
    let mut rows = vec![truncate_to_width(&bar, width)];
    if drawer.filtering || !drawer.board_filter.is_empty() {
        let cursor = if drawer.filtering { "▎" } else { "" };
        let f = format!("{} {}{cursor}", lk.decide("/"), lk.ink(&clean(&drawer.board_filter)));
        rows.push(truncate_to_width(&f, width));
    }
    rows.push(lk.rule_ink(&look::rule(width)));
    rows
}

fn schedule_list_rows(drawer: &Drawer, width: usize, lk: &Look) -> Vec<Row> {
    let schedules = drawer.visible_schedules();
    if schedules.is_empty() {
        let msg = if drawer.schedules.is_empty() {
            "No recurring schedules configured."
        } else {
            "No schedules match the filter."
        };
        return vec![Row { text: lk.faint(&format!("  {msg}")), task: None }];
    }
    let mut rows = Vec::with_capacity(schedules.len() * 2);
    for (i, s) in schedules.into_iter().enumerate() {
        let selected = i == drawer.selected_schedule;
        let every = lk.faint(&clean(&s.every));
        let title_raw = clean(if s.title.is_empty() { &s.id } else { &s.title }).replace('\n', " ");
        let title = truncate_to_width(&title_raw, width.saturating_sub(4 + display_width(&every) + 1));
        let line1 = spread(
            &format!("{}{} {}", look::marker(selected), lk.faint("◇"), if selected { lk.strong(&title) } else { lk.secondary(&title) }),
            &every,
            width,
        );
        let sub = format!("{} · {}", clean(&s.id), frame::tilde(&s.dir));
        let line2 = format!("    {}", lk.faint(&truncate_to_width(&sub, width.saturating_sub(4))));
        let band = |l: String| if selected { lk.band(&l, width, lk.palette.raised) } else { l };
        rows.push(Row { text: band(line1), task: Some(i) });
        rows.push(Row { text: band(line2), task: Some(i) });
    }
    rows
}

fn list_rows(drawer: &Drawer, width: usize, airy: bool, at: Instant, lk: &Look) -> Vec<Row> {
    if drawer.board_tab == BoardTab::Scheduled {
        return schedule_list_rows(drawer, width, lk);
    }
    let (tasks, now) = (drawer.visible_tasks(), super::party::now_ms());
    if tasks.is_empty() {
        let msg = if !drawer.board_filter.trim().is_empty() {
            "No tasks match the filter."
        } else {
            match drawer.board_tab {
                BoardTab::Suggested => "No suggested tasks waiting.",
                BoardTab::Resolved => "No resolved tasks.",
                BoardTab::Active if drawer.board.is_empty() => "No tasks yet.",
                BoardTab::Active => "No active tasks.",
                BoardTab::Scheduled => "No recurring schedules configured.",
            }
        };
        return vec![Row { text: lk.faint(&format!("  {msg}")), task: None }];
    }
    let mut rows: Vec<Row> = Vec::new();
    for (group, name) in GROUPS {
        let of: Vec<_> = tasks.iter().enumerate().filter(|(_, t)| group_of(t) == group).collect();
        if of.is_empty() {
            continue;
        }
        if airy && !rows.is_empty() {
            rows.push(Row { text: String::new(), task: None });
        }
        rows.push(Row { text: look::section(name, &of.len().to_string(), width, lk), task: None });
        if airy {
            rows.push(Row { text: String::new(), task: None });
        }
        for (i, t) in of {
            let nested = is_nested(t, &tasks);
            let elsewhere = !nested && !drawer.home_dir.is_empty() && t.dir != drawer.home_dir;
            let [l1, l2] = task_card_rows(drawer, t, i == drawer.selected, RowDraw { width, now, at, nested }, elsewhere, lk);
            rows.push(Row { text: l1, task: Some(i) });
            rows.push(Row { text: l2, task: Some(i) });
        }
    }
    rows
}

/// `most` of `rows` around the selected task, with how many tasks are above and below.
fn window(rows: Vec<Row>, selected: usize, most: usize, lk: &Look) -> Vec<String> {
    if rows.len() <= most {
        return rows.into_iter().map(|r| r.text).collect();
    }
    let room = most.saturating_sub(2).max(1);
    let at = rows.iter().position(|r| r.task == Some(selected)).unwrap_or(0);
    let mut from = at.saturating_sub(room / 2).min(rows.len() - room);
    if room >= 2 && at + 1 < rows.len() && rows[at + 1].task == Some(selected) && at + 1 >= from + room {
        from = (at + 2 - room).min(rows.len() - room);
    }
    if from > 0 && rows[from].task.is_some() && rows[from - 1].task == rows[from].task && from + 1 + room <= rows.len() {
        from += 1;
    }
    let mut end = from + room;
    if end < rows.len() && end > from && rows[end - 1].task.is_some() && rows[end].task == rows[end - 1].task {
        end -= 1;
    }
    let count_cards = |part: &[Row]| {
        let mut last = None;
        let mut n = 0usize;
        for r in part {
            if let Some(t) = r.task {
                if last != Some(t) {
                    n += 1;
                    last = Some(t);
                }
            }
        }
        n
    };
    let more = |n: usize, arrow: &str| if n == 0 { String::new() } else { lk.faint(&format!("  {arrow} {n} more")) };
    let mut out = vec![more(count_cards(&rows[..from]), "↑")];
    out.extend(rows[from..end].iter().map(|r| r.text.clone()));
    if end < from + room {
        out.extend(std::iter::repeat_n(String::new(), (from + room) - end));
    }
    out.push(more(count_cards(&rows[end..]), "↓"));
    out
}

fn what_next(task: &BoardTask) -> &'static str {
    match task.status.as_str() {
        "ready for review" if hands_out(&task.task) => text!("Say what you need. ", word::ENTER, " opens it, i writes from here."),
        "waiting for you" => text!("Needs your answer. Press 1..N or ", word::ENTER, " to open."),
        "working" => text!("Working in background. ", word::ENTER, " opens live view."),
        "ready for review" => text!("Ready for review. ", word::ENTER, " opens it, i replies."),
        "failed" => text!("Last turn failed. ", word::ENTER, " opens it, i replies."),
        "stopped" => text!("Stopped. ", word::ENTER, " opens it, i replies."),
        "resolved" => "Marked done. r reopens it, x x deletes it.",
        _ => text!(word::ENTER, " opens it."),
    }
}

pub(super) fn render_todos_block(todos: &[kael_backend::Todo], width: usize, room: usize, lk: &Look) -> Vec<String> {
    if todos.is_empty() || room < 2 {
        return Vec::new();
    }
    let done = todos.iter().filter(|t| t.state == TodoState::Done).count();
    let mut out = vec![look::section("Plan", &format!("{done}/{}", todos.len()), width, lk)];
    let avail = room.saturating_sub(1);
    let show = if todos.len() > avail { avail.saturating_sub(1) } else { todos.len() };
    for todo in todos.iter().take(show) {
        let (glyph, role) = match todo.state {
            TodoState::Done => ("✓", Role::Added),
            TodoState::Doing => ("●", Role::Ink),
            TodoState::Open => ("○", Role::Secondary),
        };
        let text_role = match todo.state {
            TodoState::Done => Role::Faint,
            TodoState::Doing => Role::Ink,
            TodoState::Open => Role::Secondary,
        };
        let text = truncate_to_width(&clean(&todo.text).replace('\n', " "), width.saturating_sub(2));
        out.push(format!("{} {}", lk.paint(role, glyph), lk.paint(text_role, &text)));
    }
    if todos.len() > show {
        out.push(lk.faint(&format!("  … {} more", todos.len() - show)));
    }
    out
}

fn worker_badge(task: &BoardTask) -> Option<String> {
    let total = task.workers.len();
    let live = task.workers.iter().filter(|w| matches!(w.state.as_str(), "running" | "grilling")).count();
    let mut parts = Vec::new();
    if total > 0 {
        if live > 0 {
            parts.push(format!("{live}/{total} workers"));
        } else {
            parts.push(plural(total, "worker"));
        }
    }
    if let Some(grill) = task.grill.as_deref().filter(|g| !g.is_empty()) {
        parts.push(clean(grill).replace('\n', " "));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

pub(super) fn render_workers_block(workers: &[BoardWorker], grill: Option<&str>, width: usize, room: usize, lk: &Look) -> Vec<String> {
    render_workers_block_with_ids(workers, grill, width, room, lk).into_iter().map(|(line, _)| line).collect()
}

pub(super) fn render_workers_block_with_ids(
    workers: &[BoardWorker],
    grill: Option<&str>,
    width: usize,
    room: usize,
    lk: &Look,
) -> Vec<(String, Option<String>)> {
    if (workers.is_empty() && grill.is_none()) || room < 2 {
        return Vec::new();
    }
    let live = workers.iter().filter(|w| matches!(w.state.as_str(), "running" | "grilling")).count();
    let mut tag_parts = Vec::new();
    if live > 0 {
        tag_parts.push(format!("{live} live"));
    } else if !workers.is_empty() {
        tag_parts.push(plural(workers.len(), "done"));
    }
    if let Some(g) = grill.filter(|g| !g.is_empty()) {
        tag_parts.push(clean(g).replace('\n', " "));
    }
    let mut out = vec![(look::section("Workers", &tag_parts.join(" · "), width, lk), None)];
    let now_ms = super::party::now_ms();
    let avail = room.saturating_sub(1);
    let mut shown = 0usize;
    for w in workers.iter() {
        if out.len() > avail {
            break;
        }
        shown += 1;
        let (glyph, role) = match w.state.as_str() {
            "grilling" => ("●", Role::Decide),
            "running" => ("●", Role::Ink),
            "merged" | "done" => ("✓", Role::Added),
            "failed" => ("✗", Role::Alert),
            _ => ("■", Role::Faint),
        };
        let elapsed = if matches!(w.state.as_str(), "running" | "grilling") && w.started_ms > 0 {
            let s = now_ms.saturating_sub(w.started_ms) / 1000;
            if s >= 60 { format!("{}m{:02}s", s / 60, s % 60) } else { format!("{s}s") }
        } else {
            clean(&w.state).replace('\n', " ")
        };
        let model = clean(w.model.split('/').next_back().unwrap_or(&w.model)).replace('\n', " ");
        let right_text = if model.is_empty() { elapsed } else { format!("{model} · {elapsed}") };
        let right = lk.faint(&truncate_to_width(&right_text, width / 2));
        let title_w = width.saturating_sub(3 + display_width(&right));
        let title = truncate_to_width(&clean(&w.title).replace('\n', " "), title_w);
        let left = format!("{} {}", lk.paint(role, glyph), if matches!(w.state.as_str(), "running" | "grilling") { lk.ink(&title) } else { lk.secondary(&title) });
        out.push((spread(&left, &right, width), Some(w.id.clone())));
        if matches!(w.state.as_str(), "running" | "grilling") && out.len() <= avail {
            if let Some(act) = w.activity.as_deref().filter(|a| !a.trim().is_empty()) {
                let line = format!("  └ {}", clean(act).replace('\n', " "));
                out.push((lk.faint(&truncate_to_width(&line, width)), Some(w.id.clone())));
            }
        }
    }
    if shown < workers.len() && out.len() >= 2 {
        let hidden = workers.len() - shown + 1;
        if let Some(last) = out.last_mut() {
            *last = (lk.faint(&truncate_to_width(&format!("  … +{hidden} more"), width)), None);
        }
    }
    if out.len() > room {
        out.truncate(room);
    }
    out
}

/// A look at the selected task or schedule, at most `most` rows, plus optional cursor when replying.
fn preview(drawer: &Drawer, width: usize, most: usize, lk: &Look) -> (Vec<String>, Option<(usize, usize)>) {
    if drawer.board_tab == BoardTab::Scheduled {
        let Some(sched) = drawer.selected_schedule() else {
            return (vec![lk.faint("No schedule selected.")], None);
        };
        let mut rows: Vec<String> = wrap_to_width(&clean(&sched.title), width).iter().take(2).map(|l| lk.strong(l)).collect();
        let meta = format!("{} · every {} · {}", clean(&sched.id), clean(&sched.every), frame::tilde(&sched.dir));
        rows.push(lk.faint(&truncate_to_width(&meta, width)));
        rows.push(String::new());
        rows.push(look::section("Prompt", "", width, lk));
        let room = most.saturating_sub(rows.len()).max(1);
        let prompt_lines: Vec<String> = frame::clean_lines(&sched.prompt).iter().flat_map(|l| wrap_to_width(l, width)).collect();
        if prompt_lines.len() > room {
            rows.extend(prompt_lines.iter().take(room.saturating_sub(1)).map(|l| lk.ink(l)));
            rows.push(lk.faint(&format!("… {} more lines not shown", prompt_lines.len() + 1 - room)));
        } else {
            rows.extend(prompt_lines.iter().map(|l| lk.ink(l)));
        }
        return (rows, None);
    }

    let Some(task) = drawer.selected_task() else { return (Vec::new(), None) };
    let mut rows: Vec<String> = wrap_to_width(&display_title(task), width).iter().take(2).map(|l| lk.strong(l)).collect();
    let when = age(task.updated_ms, super::party::now_ms());
    let verb = status_verb(&task.status).into_owned();
    let facts = [verb, frame::tilde(&task.dir), when].into_iter().filter(|f| !f.is_empty()).collect::<Vec<_>>().join(" · ");
    rows.push(lk.faint(&truncate_to_width(&facts, width)));
    let wrapped = |text: &str| wrap_to_width(text, width);
    if task.group == "suggested" {
        let run = format!("a sends this text and starts in {} mode. x drops it.", drawer.board_mode);
        let end: Vec<String> = wrapped(&run).iter().map(|l| lk.decide(l)).collect();
        let text: Vec<String> = frame::clean_lines(task.prompt.as_deref().unwrap_or_default()).iter().flat_map(|l| wrap_to_width(l, width)).collect();
        let room = most.saturating_sub(rows.len() + end.len() + 2).max(1);
        rows.push(String::new());
        if text.len() > room {
            rows.extend(text.iter().take(room.saturating_sub(1)).map(|l| lk.ink(l)));
            rows.push(lk.decide(&format!("… {} more lines not shown", text.len() + 1 - room)));
        } else {
            rows.extend(text.iter().map(|l| lk.ink(l)));
        }
        rows.push(String::new());
        rows.extend(end);
        return (rows, None);
    }

    let reply_block = if drawer.replying {
        let (shown, (cr, cc)) = frame::field(&drawer.reply_input, width.saturating_sub(2).max(1), 2);
        let mut block = vec![look::section("Reply to task", text!(word::ENTER, " send · ", word::ESC, " cancel"), width, lk)];
        let field_offset = block.len();
        for (i, line) in shown.iter().enumerate() {
            let lead = if i == 0 { lk.decide("›") } else { " ".into() };
            block.push(format!("{lead} {}", lk.ink(line)));
        }
        Some((block, (field_offset + cr, 2 + cc)))
    } else {
        None
    };
    let reply_h = reply_block.as_ref().map_or(0, |(b, _)| b.len() + 1);
    let avail = most.saturating_sub(reply_h);

    let open_here = drawer.current_task.as_deref() == Some(task.task.as_str());
    let board_q: Option<OpenQuestion> = task
        .question
        .as_ref()
        .map(|q| OpenQuestion { id: q.id.clone(), ask: q.ask.clone(), summary: q.summary.clone(), choices: q.choices.clone() })
        .or_else(|| if open_here { drawer.open_questions.first().cloned() } else { None });

    rows.push(String::new());
    if let Some(q) = board_q {
        let room = avail.saturating_sub(rows.len()).max(4);
        rows.extend(frame::question_card(&q, 1, true, width, room, lk));
    } else if let Some(summary) = task.summary.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        rows.push(look::section("Latest", "", width, lk));
        for line in wrap_to_width(&clean(summary), width).into_iter().take(3) {
            rows.push(lk.ink(&line));
        }
    } else if task.todos.is_empty() && (!open_here || drawer.chat_entries.is_empty()) {
        rows.extend(wrapped(what_next(task)).iter().map(|l| lk.secondary(l)));
    }

    if !task.workers.is_empty() || task.grill.is_some() {
        let left = avail.saturating_sub(rows.len() + 1);
        if left >= 2 {
            rows.push(String::new());
            rows.extend(render_workers_block(&task.workers, task.grill.as_deref(), width, left.min(8), lk));
        }
    }

    if !task.todos.is_empty() {
        let left = avail.saturating_sub(rows.len() + 1);
        if left >= 2 {
            rows.push(String::new());
            rows.extend(render_todos_block(&task.todos, width, left, lk));
        }
    }

    let left = avail.saturating_sub(rows.len() + 2);
    if open_here && left >= 3 && !drawer.chat_entries.is_empty() && !drawer.replying {
        rows.push(String::new());
        rows.push(look::section("Transcript", "", width, lk));
        rows.extend(party_chat::tail(&drawer.chat_entries, width, left, lk).0);
    }

    let mut cursor = None;
    if let Some((block, (cr, cc))) = reply_block {
        if rows.len() >= avail {
            rows.truncate(avail.saturating_sub(1));
        }
        rows.push(String::new());
        let base = rows.len();
        rows.extend(block);
        cursor = Some((base + cr, cc));
    }
    (rows, cursor)
}

fn empty_board(drawer: &Drawer, width: usize, height: usize, lk: &Look) -> Vec<String> {
    let wide = width.saturating_sub(4).clamp(16, 64);
    let mut said = vec![lk.strong("No tasks yet")];
    if height >= 11 {
        said.push(String::new());
        let about = "Tasks run in the background. Closing this terminal stops nothing, and other terminals can follow along.";
        said.extend(wrap_to_width(about, wide).iter().map(|l| lk.secondary(l)));
        said.push(String::new());
    }
    let mode = format!("mode (now {})", drawer.board_mode);
    for (key, does) in [("e", "Everything chat"), ("n", "start a task"), (word::SHIFT_TAB, mode.as_str()), ("w", "watch in a browser")] {
        said.push(truncate_to_width(&format!("{} {}", lk.strong(&format!("{key:<10}")), lk.faint(does)), wide));
    }
    if height > said.len() + 4 {
        said.push(String::new());
        said.extend(wrap_to_width("Tasks on a schedule: ~/.config/kael/party-schedules.json", wide).iter().map(|l| lk.faint(l)));
    }
    let left = " ".repeat(width.saturating_sub(wide) / 2);
    let mut rows = vec![String::new(); height.saturating_sub(said.len()) / 2];
    rows.extend(said.iter().map(|l| truncate_to_width(&format!("{left}{l}"), width)));
    rows.truncate(height);
    rows
}

/// Whether the board's preview pane (which displays the selected task's question card and `1..N`
/// choices) is rendered at `(width, height)`, matching [`board_frame`].
pub(super) fn preview_visible(drawer: &Drawer, width: usize, height: usize) -> bool {
    if width == 0 || height == 0 {
        return true;
    }
    let w = width.saturating_sub(1).max(1);
    let tight = height < ROOMY_ROWS || width < ROOMY_COLS;
    if tight || is_board_empty(drawer) {
        return false;
    }
    if w >= SIDE_BY_SIDE {
        return true;
    }
    let bottom_h = 2 + usize::from(drawer.notice.is_some()) + 1;
    let body = height.saturating_sub(2 + bottom_h);
    let tab_h = 2 + usize::from(drawer.filtering || !drawer.board_filter.is_empty());
    body.saturating_sub(tab_h) >= 12
}

fn header(drawer: &Drawer, width: usize, _now: Instant, lk: &Look) -> String {
    let count = |status: &str| drawer.board.iter().filter(|t| t.status == status).count();
    let mut right = Vec::new();
    for (status, role) in [("waiting for you", Role::Decide), ("failed", Role::Alert)] {
        if count(status) > 0 {
            let label = status_label(status);
            let (mark, word) = label.split_once(' ').unwrap_or(("", &label));
            right.push(lk.paint(role, &format!("{mark} {} {word}", count(status))));
        }
    }
    if right.is_empty() || width >= 72 {
        right.push(lk.faint(&plural(drawer.board.len(), "task")));
    }
    let dir = truncate_to_width(&frame::tilde(&drawer.home_dir), width / 2);
    let right_str = right.join(&lk.faint(" · "));
    let parts: Vec<&str> = [dir.as_str()].into_iter().filter(|s| !s.is_empty()).collect();
    look::header("kael party", &parts, &right_str, width, lk)
}

/// Formats `keys` with `last` (the way out) always kept on the right, dropping lower-priority
/// entries from the end of `keys` when `room` is narrow.
pub(super) fn fit_keys(keys: &[(&str, &str)], last: (&str, &str), room: usize, lk: &Look) -> String {
    let mut kept = keys.to_vec();
    loop {
        let mut all = kept.clone();
        all.push(last);
        let built = look::keys(&all, usize::MAX / 2, lk);
        if display_width(&built) <= room {
            return built;
        }
        if kept.pop().is_none() {
            return look::keys(&[last], room, lk);
        }
    }
}

fn board_footer(drawer: &Drawer, width: usize, now: Instant, lk: &Look) -> String {
    let mode_raw = drawer.board_mode.as_str();
    let word = look::mode_word(mode_raw, lk);
    let word = match drawer.moved("mode", now) {
        Some(since) => {
            let shown = mode_raw.to_uppercase();
            word.replace(&shown, &drawer.motion.swap(drawer.moments.before("mode"), &shown, since))
        }
        None => word,
    };
    let keys: Vec<(&str, &str)> = if drawer.board_tab == BoardTab::Scheduled {
        vec![("h/l", "tabs"), ("/", "filter"), ("n", "new"), ("?", "keys"), ("e", "everything"), (word::SHIFT_TAB, "mode"), ("w", "web")]
    } else {
        match drawer.selected_task() {
            None => vec![("n", "new task"), ("?", "keys"), ("e", "everything"), ("h/l", "tabs"), ("/", "filter"), (word::SHIFT_TAB, "mode"), ("w", "web")],
            Some(task) if task.group == "suggested" => {
                vec![("a", "accept"), ("x", "dismiss"), ("n", "new"), ("?", "keys"), ("e", "everything"), ("h/l", "tabs"), (word::SHIFT_TAB, "mode")]
            }
            Some(task) => {
                let resolve = if task.status == "resolved" { "reopen" } else { "resolve" };
                let mut k = Vec::new();
                if task.question.is_some() {
                    k.push(("1-9", "answer"));
                }
                k.extend([(word::ENTER, "open"), ("i", "reply"), ("n", "new"), ("?", "keys"), ("e", "everything"), ("h/l", "tabs"), ("/", "filter"), ("r", resolve)]);
                if task.group == "resolved" {
                    k.push(("x", "delete"));
                }
                k.extend([(word::SHIFT_TAB, "mode"), ("w", "web")]);
                k
            }
        }
    };
    let left_w = display_width(&word);
    let right = fit_keys(&keys, ("q", "leave"), width.saturating_sub(left_w + 3), lk);
    spread(&word, &right, width)
}

fn active_selection(drawer: &Drawer) -> usize {
    if drawer.board_tab == BoardTab::Scheduled {
        drawer.selected_schedule
    } else {
        drawer.selected
    }
}

fn is_board_empty(drawer: &Drawer) -> bool {
    drawer.board.is_empty()
        && drawer.schedules.is_empty()
        && drawer.board_tab == BoardTab::Active
        && !drawer.filtering
        && drawer.board_filter.is_empty()
}

/// If `(row, col)` clicks on a task row in the board list, returns its index in `visible_tasks()` (or `visible_schedules()`).
pub(super) fn board_task_at(drawer: &Drawer, width: usize, height: usize, row: usize, col: usize) -> Option<usize> {
    if is_board_empty(drawer) {
        return None;
    }
    let w = width.saturating_sub(1).max(1);
    let tight = height < ROOMY_ROWS || width < ROOMY_COLS;
    let body_start = 1 + usize::from(!tight);
    let bottom_h = usize::from(!tight) * 2 + usize::from(drawer.notice.is_some()) + 1;
    let body = height.saturating_sub(body_start + bottom_h);
    let at = row.checked_sub(body_start)?;
    let lk = Look::new(drawer.style);
    let now = Instant::now();
    let sel = active_selection(drawer);
    let (rows, list_w, most, tab_h) = if tight {
        let th = usize::from(drawer.filtering || !drawer.board_filter.is_empty() || drawer.board_tab != BoardTab::Active);
        let list_body = body.saturating_sub(th);
        let list_h = if drawer.replying && list_body >= 3 { list_body.saturating_sub(2) } else { list_body };
        let rows: Vec<Row> = if drawer.board_tab == BoardTab::Scheduled {
            drawer.visible_schedules().iter().enumerate().map(|(i, _)| Row { text: String::new(), task: Some(i) }).collect()
        } else {
            drawer.visible_tasks().iter().enumerate().map(|(i, _)| Row { text: String::new(), task: Some(i) }).collect()
        };
        (rows, w, list_h, th)
    } else if w >= SIDE_BY_SIDE {
        let full_list = (w * 48 / 100).clamp(44, 76);
        let tabs = tab_rows(drawer, full_list, &lk);
        let th = tabs.len();
        (list_rows(drawer, full_list, true, now, &lk), full_list, body.saturating_sub(th), th)
    } else {
        let tabs = tab_rows(drawer, w, &lk);
        let th = tabs.len();
        let list_body = body.saturating_sub(th);
        let airy = list_rows(drawer, w, true, now, &lk);
        let spare = list_body.saturating_sub(airy.len() + 1);
        let below = if list_body >= 12 { spare.max(list_body / 3).max(PREVIEW_ROWS) } else { 0 };
        let list = list_body.saturating_sub(below + usize::from(below > 0));
        let chosen = if airy.len() > list { list_rows(drawer, w, false, now, &lk) } else { airy };
        (chosen, w, list, th)
    };
    let at = at.checked_sub(tab_h)?;
    if col >= list_w || at >= most {
        return None;
    }
    if rows.len() <= most {
        return rows.get(at)?.task;
    }
    let room = most.saturating_sub(2).max(1);
    if at == 0 || at > room {
        return None;
    }
    let sel_at = rows.iter().position(|r| r.task == Some(sel)).unwrap_or(0);
    let mut from = sel_at.saturating_sub(room / 2).min(rows.len() - room);
    if room >= 2 && sel_at + 1 < rows.len() && rows[sel_at + 1].task == Some(sel) && sel_at + 1 >= from + room {
        from = (sel_at + 2 - room).min(rows.len() - room);
    }
    if from > 0 && rows[from].task.is_some() && rows[from - 1].task == rows[from].task && from + 1 + room <= rows.len() {
        from += 1;
    }
    let mut end = from + room;
    if end < rows.len() && end > from && rows[end - 1].task.is_some() && rows[end].task == rows[end - 1].task {
        end -= 1;
    }
    let idx = from + at - 1;
    (idx < end).then(|| rows.get(idx)?.task).flatten()
}

pub(super) fn board_panes(drawer: &Drawer, width: usize, height: usize) -> Vec<Pane> {
    let w = width.saturating_sub(1).max(1);
    let tight = height < ROOMY_ROWS || width < ROOMY_COLS;
    let top = 1 + usize::from(!tight);
    let bottom = height.saturating_sub(2);
    if !tight && w >= SIDE_BY_SIDE && !is_board_empty(drawer) {
        let full_list = (w * 48 / 100).clamp(44, 76);
        return vec![
            Pane { top, bottom, left: 0, right: full_list },
            Pane { top, bottom, left: full_list + SPLIT_GAP, right: w },
        ];
    }
    vec![Pane { top, bottom, left: 0, right: w }]
}

/// The bottom rows of a screen: what must be read now, then the keys.
pub(super) fn notice_row(drawer: &Drawer, width: usize, now: Instant, lk: &Look) -> Option<String> {
    let (role, text) = drawer.notice.as_ref()?;
    let role = match drawer.moved("notice", now) {
        Some(since) => drawer.motion.ink_in(since, *role),
        None => *role,
    };
    Some(lk.band(&lk.paint(role, &truncate_to_width(&format!(" {text}"), width)), width, lk.palette.raised))
}

/// The smallest board: tasks and nothing else, each led by its status mark.
fn compact(drawer: &Drawer, width: usize, height: usize, lk: &Look) -> Vec<String> {
    if drawer.board_tab == BoardTab::Scheduled {
        let rows: Vec<Row> = drawer
            .visible_schedules()
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let selected = i == drawer.selected_schedule;
                let raw = clean(if s.title.is_empty() { &s.id } else { &s.title }).replace('\n', " ");
                let title = truncate_to_width(&raw, width.saturating_sub(5));
                let title = if selected { lk.strong(&title) } else { lk.secondary(&title) };
                let row = format!("{}{} {title}", look::marker(selected), lk.faint("◇"));
                Row { text: if selected { lk.band(&row, width, lk.palette.raised) } else { row }, task: Some(i) }
            })
            .collect();
        return window(rows, drawer.selected_schedule, height, lk);
    }
    let visible = drawer.visible_tasks();
    if visible.is_empty() {
        let msg = if !drawer.board_filter.trim().is_empty() {
            "No tasks match the filter."
        } else {
            match drawer.board_tab {
                BoardTab::Suggested => "No suggested tasks waiting.",
                BoardTab::Resolved => "No resolved tasks.",
                BoardTab::Active if drawer.board.is_empty() => "No tasks yet.",
                BoardTab::Active => "No active tasks.",
                BoardTab::Scheduled => "No recurring schedules configured.",
            }
        };
        return vec![lk.faint(&truncate_to_width(&format!("  {msg}"), width))];
    }
    let rows: Vec<Row> = visible
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let label = status_label(&t.status);
            let mark = if t.status == "resolved" { "·" } else { label.split(' ').next().unwrap_or("·") };
            let indent = if is_nested(t, &visible) { "  " } else { "" };
            let title = truncate_to_width(&display_title(t), width.saturating_sub(5 + indent.len()));
            let title = if i == drawer.selected { lk.strong(&title) } else { lk.secondary(&title) };
            let row = format!("{}{indent}{} {title}", look::marker(i == drawer.selected), lk.paint(status_role(&t.status), mark));
            Row { text: if i == drawer.selected { lk.band(&row, width, lk.palette.raised) } else { row }, task: Some(i) }
        })
        .collect();
    window(rows, drawer.selected, height, lk)
}

pub(super) fn board_frame(drawer: &Drawer, width: usize, height: usize, now: Instant) -> Frame {
    if let Some(small) = frame::too_small(width, height) {
        return small;
    }
    let lk = Look::new(drawer.style);
    let w = width.saturating_sub(1).max(1);
    let tight = height < ROOMY_ROWS || width < ROOMY_COLS;
    let mut bottom: Vec<String> = Vec::new();
    if !tight {
        bottom.push(String::new());
        bottom.push(lk.empty(&look::rule(w)));
    }
    bottom.extend(notice_row(drawer, w, now, &lk));
    bottom.push(board_footer(drawer, w, now, &lk));
    let mut rows = vec![header(drawer, w, now, &lk)];
    if !tight {
        rows.push(String::new());
    }
    let body_start = rows.len();
    let body = height.saturating_sub(body_start + bottom.len());
    let sel = active_selection(drawer);
    let mut cursor: Option<(usize, usize)> = None;
    if is_board_empty(drawer) {
        rows.extend(empty_board(drawer, w, body, &lk));
    } else if tight {
        let mut tight_body = body;
        if drawer.filtering || !drawer.board_filter.is_empty() {
            let cur = if drawer.filtering { "▎" } else { "" };
            rows.push(truncate_to_width(&format!("{} {}{cur}", lk.decide("/"), lk.ink(&clean(&drawer.board_filter))), w));
            tight_body = tight_body.saturating_sub(1);
        } else if drawer.board_tab != BoardTab::Active {
            let tab_name = match drawer.board_tab {
                BoardTab::Active => "Active",
                BoardTab::Suggested => "Suggested",
                BoardTab::Scheduled => "Scheduled",
                BoardTab::Resolved => "Resolved",
            };
            rows.push(lk.strong(&format!("● {tab_name}")));
            tight_body = tight_body.saturating_sub(1);
        }
        if drawer.replying && tight_body >= 3 {
            let list_h = tight_body.saturating_sub(2);
            rows.extend(compact(drawer, w, list_h, &lk));
            let (shown, (cr, cc)) = frame::field(&drawer.reply_input, w.saturating_sub(2).max(1), 1);
            rows.push(look::section("Reply", text!(word::ENTER, " · ", word::ESC), w, &lk));
            let base = rows.len();
            rows.push(format!("{} {}", lk.decide("›"), lk.ink(shown.first().map_or("", String::as_str))));
            cursor = Some((base + cr, 2 + cc));
        } else {
            rows.extend(compact(drawer, w, tight_body, &lk));
        }
    } else if w >= SIDE_BY_SIDE {
        let full_list = (w * 48 / 100).clamp(44, 76);
        let full_beside = w - full_list - SPLIT_GAP;
        let beside = match drawer.moved("board_wide", now).filter(|s| *s < motion::FOLD_TIME) {
            Some(since) => drawer.motion.fold_cols(since, full_beside, false),
            None => full_beside,
        };
        let bar = format!(" {} ", lk.rule_ink("┊"));
        if beside < 8 {
            let mut left = tab_rows(drawer, w, &lk);
            let list_h = body.saturating_sub(left.len());
            left.extend(window(list_rows(drawer, w, true, now, &lk), sel, list_h, &lk));
            rows.extend(left);
        } else {
            let list = w - beside - SPLIT_GAP;
            let mut left = tab_rows(drawer, list, &lk);
            let list_h = body.saturating_sub(left.len());
            left.extend(window(list_rows(drawer, list, true, now, &lk), sel, list_h, &lk));
            let (right, p_cursor) = preview(drawer, beside, body, &lk);
            if let Some((cr, cc)) = p_cursor {
                cursor = Some((body_start + cr, list + SPLIT_GAP + cc));
            }
            rows.extend((0..body).map(|i| {
                let l = left.get(i).map_or("", String::as_str);
                format!("{l}{}{bar}{}", " ".repeat(list.saturating_sub(display_width(l))), right.get(i).map_or("", String::as_str))
            }));
        }
    } else {
        let tabs = tab_rows(drawer, w, &lk);
        let tab_h = tabs.len();
        rows.extend(tabs);
        let list_body = body.saturating_sub(tab_h);
        let airy = list_rows(drawer, w, true, now, &lk);
        let spare = list_body.saturating_sub(airy.len() + 1);
        let below = if list_body >= 12 { spare.max(list_body / 3).max(PREVIEW_ROWS) } else { 0 };
        let list = list_body.saturating_sub(below + usize::from(below > 0));
        rows.extend(window(if airy.len() > list { list_rows(drawer, w, false, now, &lk) } else { airy }, sel, list, &lk));
        if below > 0 {
            rows.resize(height.saturating_sub(bottom.len() + below + 1), String::new());
            let mut rule = lk.rule_ink(&look::rule(w));
            if let Some(since) = drawer.moved("screen", now).filter(|s| *s < motion::RULE_DRAW) {
                rule = drawer.motion.draw_rule(&rule, w, since, Edge::Left);
            }
            rows.push(rule);
            let preview_start = rows.len();
            let (p_rows, p_cursor) = preview(drawer, w, below, &lk);
            if let Some((cr, cc)) = p_cursor {
                cursor = Some((preview_start + cr, cc));
            }
            rows.extend(p_rows);
        } else if drawer.replying {
            rows.resize(height.saturating_sub(bottom.len() + 3), String::new());
            let (shown, (cr, cc)) = frame::field(&drawer.reply_input, w.saturating_sub(2).max(1), 1);
            rows.push(look::section("Reply to task", text!(word::ENTER, " send · ", word::ESC, " cancel"), w, &lk));
            let base = rows.len();
            let line = shown.first().map_or("", String::as_str);
            rows.push(format!("{} {}", lk.decide("›"), lk.ink(line)));
            cursor = Some((base + cr, 2 + cc));
        }
    }
    if let Some(since) = drawer.moved("screen", now).filter(|s| *s < motion::BLOCK_TIME) {
        for (i, row) in rows[body_start..].iter_mut().enumerate() {
            if !row.is_empty() {
                *row = match since.checked_sub(Motion::stagger(i)) {
                    Some(t) => drawer.motion.ink_row(row, t, &lk),
                    None => String::new(),
                };
            }
        }
    }
    rows.resize(height.saturating_sub(bottom.len()), String::new());
    rows.extend(bottom);
    let under = Frame { rows, cursor }.fit(height);
    dialogs(drawer, under, width, height, now, &lk)
}

/// The dialog that is open, if any, over `under`.
pub(super) fn dialogs(drawer: &Drawer, under: Frame, width: usize, height: usize, now: Instant, lk: &Look) -> Frame {
    let open = drawer.reveal_sheet(now);
    if drawer.show_help {
        let on_board = drawer.screen == super::party::Screen::Board;
        return frame::over(under, &frame::help_dialog(on_board, width, height, lk), None, width, &open, lk);
    }
    if drawer.show_agents {
        return frame::over(under, &frame::agents_dialog(drawer, width, height, lk), None, width, &open, lk);
    }
    if drawer.writing_new {
        let (dialog, cursor) = frame::new_task_dialog(&drawer.new_task, drawer.new_task_dir(), &drawer.board_mode, width, height, lk);
        return frame::over(under, &dialog, Some(cursor), width, &open, lk);
    }
    under
}

/// `auto mode: accepts edits and tool requests without asking`
pub(super) fn mode_words(name: &str) -> String {
    match name.parse::<Mode>() {
        Ok(mode) => format!("{mode} mode: {}", mode.about()),
        Err(_) => format!("{name} mode"),
    }
}
