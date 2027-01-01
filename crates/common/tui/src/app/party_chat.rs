//! One task's chat in `kael party`: what was said, what it asks, and the box to write in.

use kael_shared::domain::kbd::{cap, text, word};
use std::path::Path;
use std::time::{Duration, Instant};

use kael_turn::domain::party_event::{is_channel, PartyEvent, EVERYTHING_KEY};

use super::party::{Drawer, SubAgentEntry};
use super::party_board::{self, mode_words, status_label, status_role};
use super::party_frame::{self as frame, Frame, ROOMY_COLS, ROOMY_ROWS};
use crate::render::look::{self, Look, Role};
use crate::render::markdown;
use crate::render::motion::{self, Edge, Motion};
use crate::render::roles::{edit as role_edit, group as role_group, prose as role_prose, sent as role_sent, shell as role_shell, tool as role_tool};
use crate::render::width::{clean, display_width, truncate_to_width};
use crate::render::wrap_to_width;
use crate::views::screen_selection::Pane;

/// Dots in the working loop meter (matches normal `kael`).
const WORKING_DOTS: usize = 5;

/// The speaker column, from [`GUTTER_FROM`] columns on (matches `look::GUTTER`).
const GUTTER: usize = look::GUTTER;
const GUTTER_FROM: usize = 60;

/// From this width, the chat screen shows the left-hand side panel (`THIS TASK` + `TASKS`),
/// keeping the task/navigation list on the left in both Board and Chat views.
pub(super) const CHAT_PANEL_FROM: usize = 120;
pub(super) const CHAT_PANEL_W: usize = 34;
/// Dashed divider between left panel and chat (` ┊ ` = 3 cols, matching `side_panel::beside`).
const PANEL_GAP: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ShellDone {
    ok: bool,
    exit: Option<i32>,
    took: Option<Duration>,
    error: Option<String>,
}

/// One item of the transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ChatEntry {
    User { text: String, at_ms: u64 },
    Answer { id: u64, speaker: String, text: String },
    Route(String),
    /// A folded run of read/search/list/looking-shell/other calls rendered as one summary row,
    /// keeping concise target previews (queries/paths) so search/list calls stay legible.
    ToolRun { group: role_group::ToolGroup, hints: Vec<String> },
    /// A mutating/build/test shell command rendered on a `raised` band with its exit status.
    Shell {
        call: Option<String>,
        command: String,
        started_ms: Option<u64>,
        done: Option<ShellDone>,
    },
    /// A non-folded tool call (`delegate`, `party_*`, `edit_file` without diff).
    Tool { call: Option<String>, text: String },
    /// A failed non-folded tool result rendered in alert colour under its step.
    ToolError(String),
    Edit { path: String, removed: Vec<String>, added: Vec<String> },
    /// A verification check note (`[verify] ...`), painted cleanly.
    Verify { text: String, ok: Option<bool> },
    /// A failing tool result, sub-agent step, or background job.
    Step(String),
    Meta(String),
    Warn(String),
    Error(String),
}

fn is_party_tool_call(text: &str) -> bool {
    let name = role_tool::tool_name(text);
    let bare = name
        .strip_prefix("mcp__kael__")
        .or_else(|| name.strip_prefix("mcp__jev__"))
        .or_else(|| name.strip_prefix("kael__"))
        .or_else(|| name.strip_prefix("jev__"))
        .unwrap_or(name);
    if matches!(
        bare,
        "party_list" | "party_read" | "party_start" | "party_send" | "party_wait" | "party_stop" | "party_resolve"
    ) {
        return true;
    }
    if name == "call_mcp_tool" {
        let mut parts = text.split_whitespace();
        let _ = parts.next();
        if matches!(parts.next(), Some("kael" | "jev")) {
            return parts.next().is_some_and(|t| t.starts_with("party_"));
        }
    }
    false
}

fn short_speaker(model: Option<&str>, provider: Option<&str>) -> String {
    let p = provider.unwrap_or("").trim();
    let m = model.unwrap_or("").trim();
    if p.is_empty() && m.is_empty() {
        return "kael".into();
    }
    let name = role_prose::speaker_name(p, m);
    if name.is_empty() { "kael".into() } else { name }
}

fn route_label(text: &str, provider: Option<&str>, model: Option<&str>) -> String {
    match (provider.filter(|s| !s.is_empty()), model.filter(|s| !s.is_empty())) {
        (Some(p), Some(m)) => format!("{} · {m}", role_prose::speaker_name(p, m)),
        (None, Some(m)) => m.to_string(),
        (Some(p), None) => p.to_string(),
        (None, None) => text.to_string(),
    }
}

fn step(drawer: &mut Drawer, text: String) {
    drawer.chat_entries.push(ChatEntry::Step(text));
}

fn answer(drawer: &mut Drawer, id: u64, more: &str, whole: bool) {
    if let Some(ChatEntry::Answer { text, .. }) = drawer.chat_entries.iter_mut().rev().find(|e| matches!(e, ChatEntry::Answer { id: at, .. } if *at == id)) {
        if whole {
            text.clear();
        }
        text.push_str(more);
        return;
    }
    let speaker = drawer.last_speaker.clone();
    drawer.chat_entries.push(ChatEntry::Answer { id, speaker, text: more.to_string() });
}

/// Adds a cleaned event to the transcript and to what the header shows.
pub(super) fn record_event(drawer: &mut Drawer, event: &PartyEvent, at_ms: u64) {
    match event {
        PartyEvent::User { text } => {
            drawer.chat_scroll = 0;
            drawer.live_thought = None;
            drawer.unstarted_users = drawer.unstarted_users.saturating_add(1);
            drawer.task_sub_agents.retain(|a| matches!(a.state.as_str(), "spawned" | "running"));
            let total_agents = drawer.all_agents().len();
            if total_agents == 0 {
                drawer.show_agents = false;
                drawer.selected_agent = 0;
            } else if drawer.selected_agent >= total_agents {
                drawer.selected_agent = total_agents - 1;
            }
            drawer.sending.retain(|sent| sent != text);
            drawer.chat_entries.push(ChatEntry::User { text: text.clone(), at_ms });
        }
        PartyEvent::Route { text, provider, model } => {
            drawer.last_speaker = short_speaker(model.as_deref(), provider.as_deref());
            let next = (provider.clone(), model.clone());
            let repeated = (provider.is_some() || model.is_some()) && drawer.last_route.as_ref() == Some(&next);
            if !repeated {
                drawer.last_route = Some(next);
                drawer.chat_entries.push(ChatEntry::Route(route_label(text, provider.as_deref(), model.as_deref())));
            }
        }
        PartyEvent::TextDelta { answer: id, text } => {
            drawer.live_thought = None;
            answer(drawer, *id, text, false);
        }
        PartyEvent::Text { answer: id, text } => {
            drawer.live_thought = None;
            answer(drawer, *id, text, true);
        }
        PartyEvent::Status { status } => drawer.task_status = status.clone(),
        PartyEvent::Terminals { count } => drawer.task_terminals = *count,
        PartyEvent::Mode { mode } => {
            drawer.task_mode = mode.clone();
            drawer.chat_entries.push(ChatEntry::Meta(format!("now in {}", mode_words(mode))));
        }
        PartyEvent::Question { .. } => {}
        PartyEvent::TurnStarted { .. } => {
            drawer.turn_active = true;
            drawer.unstarted_users = drawer.unstarted_users.saturating_sub(1);
        }
        PartyEvent::Todos { items } => drawer.task_todos = items.clone(),
        PartyEvent::Answered { choice, by, .. } => {
            let what = drawer.answering.take().map(|q| format!(" · {q}")).unwrap_or_default();
            let who = if by == "terminal" { String::new() } else { format!(" ({by})") };
            drawer.chat_entries.push(ChatEntry::Meta(format!("you answered: {choice}{what}{who}")));
        }
        PartyEvent::QuestionWithdrawn { .. } => drawer.chat_entries.push(ChatEntry::Meta("the question is no longer needed".into())),
        PartyEvent::Thinking { text } => {
            if let Some(first) = text.lines().map(str::trim).find(|l| !l.is_empty()) {
                drawer.live_thought = Some(first.to_string());
            }
        }
        PartyEvent::Tool { call, text } => {
            if let Some(cmd) = role_shell::command_of(text) {
                if let Some(kind) = role_shell::looking_command(cmd) {
                    push_tool_run(drawer, kind, tool_hint(cmd));
                } else {
                    drawer.chat_entries.push(ChatEntry::Shell {
                        call: call.clone(),
                        command: cmd.to_string(),
                        started_ms: (at_ms > 0).then_some(at_ms),
                        done: None,
                    });
                }
            } else {
                let name = role_tool::tool_name(text);
                let kind = role_group::tool_kind(name);
                let is_delegate = role_tool::is_delegate_call(text);
                if !is_delegate && !is_party_tool_call(text) && kind != role_group::ToolKind::Edit {
                    push_tool_run(drawer, kind, tool_hint(text));
                } else {
                    drawer.chat_entries.push(ChatEntry::Tool { call: call.clone(), text: text.clone() });
                }
            }
        }
        PartyEvent::Edit { path, removed, added, .. } => {
            if removed.is_empty() && added.is_empty() {
                return;
            }
            if matches!(drawer.chat_entries.last(), Some(ChatEntry::Tool { text: t, .. }) if role_group::tool_kind(role_tool::tool_name(t)) == role_group::ToolKind::Edit) {
                drawer.chat_entries.pop();
            }
            drawer.chat_entries.push(ChatEntry::Edit { path: path.clone(), removed: removed.clone(), added: added.clone() });
        }
        PartyEvent::ToolResult { call, ok, text, exit } => {
            if let Some(ChatEntry::Shell { started_ms, done, .. }) = drawer.chat_entries.iter_mut().rev().find(|e| match e {
                ChatEntry::Shell { call: c, done, .. } => done.is_none() && (call.is_none() || c == call),
                _ => false,
            }) {
                let took = started_ms.filter(|_| at_ms > 0).map(|s| Duration::from_millis(at_ms.saturating_sub(s)));
                let error = (!ok).then(|| text.lines().map(str::trim).find(|l| !l.is_empty()).map(str::to_string)).flatten();
                *done = Some(ShellDone { ok: *ok, exit: *exit, took, error });
                return;
            }
            if !ok {
                let matches_tool = call.is_some()
                    && drawer.chat_entries.iter().rev().any(|e| matches!(e, ChatEntry::Tool { call: c, .. } if c == call));
                if !matches_tool {
                    if let Some(ChatEntry::ToolRun { group, .. }) = drawer.chat_entries.last_mut() {
                        group.failed();
                        return;
                    }
                }
                let first = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("it failed");
                drawer.chat_entries.push(ChatEntry::ToolError(format!("✗ {first}")));
            }
        }
        PartyEvent::Hint { text } | PartyEvent::Note { text } => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                return;
            }
            if matches!(event, PartyEvent::Hint { .. })
                && (trimmed.starts_with("✓ auto-allowed ") || trimmed.starts_with("✓ allowed (remembered) "))
            {
                return;
            }
            if let Some(rest) = trimmed.strip_prefix("[verify] ") {
                let lower = rest.to_ascii_lowercase();
                let ok = if lower.contains("passed") {
                    Some(true)
                } else if lower.contains("failed") || lower.contains("error") {
                    Some(false)
                } else {
                    None
                };
                if matches!(drawer.chat_entries.last(), Some(ChatEntry::Verify { ok: None, .. })) && ok.is_some() {
                    drawer.chat_entries.pop();
                }
                drawer.chat_entries.push(ChatEntry::Verify { text: rest.to_string(), ok });
                return;
            }
            drawer.chat_entries.push(ChatEntry::Meta(text.clone()));
        }
        PartyEvent::Failover { text, answer: Some(gone), .. } => {
            drawer.chat_entries.retain(|e| !matches!(e, ChatEntry::Answer { id, .. } if id >= gone));
            drawer.chat_entries.push(ChatEntry::Warn(format!("{text} (what it had written is taken back)")));
        }
        PartyEvent::Failover { text, .. } => drawer.chat_entries.push(ChatEntry::Warn(text.clone())),
        PartyEvent::Moved { text, .. } => drawer.chat_entries.push(ChatEntry::Warn(format!("→ {text}"))),
        PartyEvent::SubAgent { agent_id, nickname, model, prompt, state, message } => {
            let name = nickname.as_deref().filter(|s| !s.is_empty()).unwrap_or(agent_id).to_string();
            if let Some(existing) = drawer.task_sub_agents.iter_mut().find(|a| a.id == *agent_id) {
                existing.name = name.clone();
                if model.is_some() {
                    existing.model = model.clone();
                }
                if prompt.as_deref().is_some_and(|p| !p.trim().is_empty()) {
                    existing.prompt = prompt.clone();
                }
                if message.as_deref().is_some_and(|m| !m.trim().is_empty()) {
                    existing.message = message.clone();
                }
                existing.state = state.clone();
                if at_ms > 0 {
                    existing.updated_ms = at_ms;
                }
            } else {
                drawer.task_sub_agents.push(SubAgentEntry {
                    id: agent_id.clone(),
                    name: name.clone(),
                    model: model.clone(),
                    prompt: prompt.clone(),
                    state: state.clone(),
                    message: message.clone(),
                    updated_ms: at_ms,
                    is_worker: false,
                });
            }
            step(drawer, format!("· agent {name} {state}"));
        }
        PartyEvent::BackgroundGroup { command, .. } => step(drawer, format!("· left running: {command}")),
        PartyEvent::Steered { text } => {
            drawer.unstarted_users = drawer.unstarted_users.saturating_sub(1);
            drawer.chat_entries.push(ChatEntry::Meta(format!("added to the turn: {text}")));
        }
        PartyEvent::TurnEnded { status, .. } if status == "answered" => {
            drawer.live_thought = None;
            drawer.turn_active = false;
            for a in &mut drawer.task_sub_agents {
                if matches!(a.state.as_str(), "spawned" | "running") {
                    a.state = "done".into();
                }
            }
        }
        PartyEvent::TurnEnded { status, text, .. } => {
            drawer.live_thought = None;
            drawer.turn_active = false;
            if status == "cancelled" {
                drawer.unstarted_users = 0;
            }
            for a in &mut drawer.task_sub_agents {
                if matches!(a.state.as_str(), "spawned" | "running") {
                    a.state = "stopped".into();
                }
            }
            let failed = matches!(status.as_str(), "failed" | "no_route");
            let head = if failed { "✗ The turn failed" } else { "■ Stopped" };
            let said = text.trim();
            let repeated = matches!(drawer.chat_entries.last(), Some(ChatEntry::Meta(m)) if m.trim() == said);
            let line = if said.is_empty() || repeated { head.to_string() } else { format!("{head}: {said}") };
            drawer.chat_entries.push(if failed { ChatEntry::Error(line) } else { ChatEntry::Meta(line) });
        }
    }
}

fn tool_hint(raw: &str) -> Option<String> {
    let mut parts = raw.split_whitespace();
    let _cmd = parts.next()?;
    for tok in parts {
        let t = tok.trim_matches(|c| matches!(c, '"' | '\'' | ',' | '(' | ')'));
        if t.is_empty() || t.starts_with('-') {
            continue;
        }
        let short = t.rsplit('/').find(|s| !s.is_empty()).unwrap_or(t);
        if !short.is_empty() {
            return Some(truncate_to_width(&clean(short), 24));
        }
    }
    None
}

fn push_tool_run(drawer: &mut Drawer, kind: role_group::ToolKind, hint: Option<String>) {
    if let Some(ChatEntry::ToolRun { group, hints }) = drawer.chat_entries.last_mut() {
        group.count(kind);
        if let Some(h) = hint {
            if hints.len() < 3 && !hints.iter().any(|old| old == &h) {
                hints.push(h);
            }
        }
    } else {
        let mut group = role_group::ToolGroup::default();
        group.count(kind);
        drawer.chat_entries.push(ChatEntry::ToolRun { group, hints: hint.into_iter().collect() });
    }
}

fn task_title(drawer: &Drawer) -> String {
    let Some(key) = drawer.current_task.as_deref() else {
        return if drawer.opening { "Opening…" } else { "New task" }.into();
    };
    let unnamed = if key == EVERYTHING_KEY { "★ Everything" } else { "Task" };
    drawer.board.iter().find(|t| t.task == key).map_or_else(|| unnamed.into(), party_board::display_title)
}

pub(super) fn status_now(drawer: &Drawer) -> &str {
    if !drawer.open_questions.is_empty() {
        return "waiting for you";
    }
    if !drawer.task_status.is_empty() {
        return &drawer.task_status;
    }
    let row = drawer.current_task.as_deref().and_then(|key| drawer.board.iter().find(|t| t.task == key));
    row.map_or("", |t| &t.status)
}

/// The mode the next message runs in: the open task's, or the one new tasks start in.
pub(super) fn mode_here(drawer: &Drawer) -> &str {
    if drawer.current_task.is_some() {
        &drawer.task_mode
    } else {
        &drawer.board_mode
    }
}

fn header(drawer: &Drawer, width: usize, _now: Instant, lk: &Look) -> String {
    let mut right = Vec::new();
    let elsewhere = drawer.board.iter().filter(|t| t.status == "waiting for you" && Some(&t.task) != drawer.current_task.as_ref()).count();
    if elsewhere > 0 && width >= 72 {
        right.push(lk.decide(&format!("{tab}: {elsewhere} other waiting", tab = word::TAB)));
    }
    let status = status_now(drawer);
    if !status.is_empty() && status != "working" {
        let label = status_label(status);
        right.push(lk.paint(status_role(status), &label));
    }
    if drawer.task_terminals > 1 && width >= 72 {
        right.push(lk.faint(&party_board::plural(drawer.task_terminals, "terminal")));
    }
    let right_str = right.join(&lk.faint(" · "));
    let title = task_title(drawer);
    let brand = if width < 72 { "party" } else { "kael party" };
    let max_title = width.saturating_sub(brand.len() + display_width(&right_str) + 12).max(8);
    let title = truncate_to_width(&title, max_title);
    look::header(brand, &[&title], &right_str, width, lk)
}

/// `rows` behind the speaker column, `speaker` in bold ink on the first of them (exact `GUTTER` alignment).
fn spoken(speaker: &str, rows: Vec<String>, width: usize, lk: &Look) -> Vec<String> {
    if width < GUTTER_FROM {
        let head = (!speaker.is_empty()).then(|| lk.strong(speaker));
        return head.into_iter().chain(rows.into_iter().map(|r| format!("  {r}"))).collect();
    }
    let label = truncate_to_width(speaker, GUTTER.saturating_sub(1));
    let pad = " ".repeat(GUTTER.saturating_sub(display_width(&label)));
    let side = |i: usize| {
        if i == 0 && !label.is_empty() {
            format!("{}{pad}", lk.strong(&label))
        } else {
            " ".repeat(GUTTER)
        }
    };
    rows.into_iter().enumerate().map(|(i, r)| format!("{}{r}", side(i))).collect()
}

fn wrapped(text: &str, width: usize) -> Vec<String> {
    text.lines().flat_map(|l| if l.is_empty() { vec![String::new()] } else { wrap_to_width(l, width) }).collect()
}

fn answer_rows(text: &str, width: usize, lk: &Look) -> Vec<String> {
    if !lk.style.enabled {
        return wrapped(text.trim_end(), width);
    }
    markdown::answer_text(text.trim_end(), lk.style, width).lines().map(|l| truncate_to_width(l, width)).collect()
}

fn speaker_of(entry: &ChatEntry) -> Option<&str> {
    match entry {
        ChatEntry::User { .. } => Some("you"),
        ChatEntry::Answer { speaker, .. } => Some(speaker),
        _ => None,
    }
}

fn is_step_like(entry: &ChatEntry) -> bool {
    matches!(
        entry,
        ChatEntry::Route(_)
            | ChatEntry::ToolRun { .. }
            | ChatEntry::Shell { .. }
            | ChatEntry::Tool { .. }
            | ChatEntry::ToolError(_)
            | ChatEntry::Edit { .. }
            | ChatEntry::Verify { .. }
            | ChatEntry::Step(_)
    )
}

fn shell_row_no_time(command: &str, ok: bool, exit: Option<i32>, width: usize, lk: &Look) -> String {
    let status = match (ok, exit) {
        (true, None | Some(0)) => "✓ exit 0".to_string(),
        (_, Some(code)) if code != 0 => format!("✗ exit {code}"),
        _ => "✗ failed".to_string(),
    };
    let good = ok && exit.is_none_or(|c| c == 0);
    let left = role_tool::step_line(&lk.faint("$"), &lk.ink(&kael_shared::domain::text::one_line(command)), usize::MAX / 2);
    let row = role_shell::spread_to(&left, &role_shell::paint_status(&status, good, lk), width);
    lk.band(&row, width, lk.palette.raised)
}

/// The rows of entry `at`: its speaker is named only when another one spoke before.
fn entry_rows(entries: &[ChatEntry], at: usize, task_dir: &Path, width: usize, lk: &Look) -> Vec<String> {
    let entry = &entries[at];
    let before = at.checked_sub(1).map(|i| &entries[i]);
    let chat_w = look::turn_width(width);
    let body = chat_w.saturating_sub(if width >= GUTTER_FROM { GUTTER } else { 2 }).max(1);
    let last_spoke = entries[..at].iter().rev().find_map(speaker_of);
    let named = speaker_of(entry).filter(|s| last_spoke != Some(s) || matches!(entry, ChatEntry::User { .. })).unwrap_or("");
    let paint = |rows: Vec<String>, role: Role| -> Vec<String> { rows.iter().map(|r| lk.paint(role, r)).collect() };
    let fit_step = |rendered: String| {
        if width >= GUTTER_FROM {
            rendered
        } else {
            format!("  {}", truncate_to_width(rendered.trim_start(), width.saturating_sub(2)))
        }
    };
    let rows = match entry {
        ChatEntry::User { text, at_ms } => {
            let stamp = if lk.style.enabled && *at_ms > 0 { party_board::age(*at_ms, super::party::now_ms()) } else { String::new() };
            let right_w = if stamp.is_empty() { 0 } else { display_width(&stamp) + 2 };
            let avail = body.saturating_sub(right_w).max(1);
            let mut wrapped_lines: Vec<String> = Vec::new();
            for line in wrapped(text, avail) {
                let mut painted = role_tool::ink_with_paths(&line, lk);
                if wrapped_lines.is_empty() && !stamp.is_empty() {
                    let fill = body.saturating_sub(display_width(&line) + display_width(&stamp)).max(2);
                    painted = format!("{painted}{}{}", " ".repeat(fill), lk.faint(&stamp));
                }
                wrapped_lines.push(painted);
            }
            let raw = spoken(named, wrapped_lines, width, lk);
            raw.into_iter().map(|r| lk.band(r.trim_end(), chat_w, lk.palette.panel)).collect()
        }
        ChatEntry::Answer { text, .. } => spoken(named, answer_rows(text, body, lk), width, lk),
        ChatEntry::Route(label) => {
            let line = role_tool::step_line(&lk.faint("→"), &role_tool::step_body(role_sent::ROUTE, &clean(label).replace('\n', " "), lk), chat_w);
            vec![fit_step(line)]
        }
        ChatEntry::ToolRun { group, hints } => {
            let mut line = role_group::tool_group_row_in(group, None, lk, chat_w);
            if line.is_empty() {
                Vec::new()
            } else {
                if !hints.is_empty() {
                    let preview = format!(" ({})", hints.join(", "));
                    let room = chat_w.saturating_sub(display_width(&line));
                    if room >= 6 {
                        line.push_str(&lk.faint(&truncate_to_width(&preview, room)));
                    }
                }
                vec![fit_step(line)]
            }
        }
        ChatEntry::Shell { command, done, .. } => {
            let mut out = match done {
                Some(ShellDone { ok, exit, took: Some(took), .. }) => vec![fit_step(role_shell::shell_row(command, *ok, *exit, *took, chat_w, lk))],
                Some(ShellDone { ok, exit, took: None, .. }) => vec![fit_step(shell_row_no_time(command, *ok, *exit, chat_w, lk))],
                None => vec![fit_step(role_shell::shell_row_unfinished(command, chat_w, lk))],
            };
            if let Some(ShellDone { ok: false, error: Some(err), .. }) = done {
                out.push(fit_step(role_tool::under_detail(&lk.alert(&clean(err)), chat_w)));
            }
            out
        }
        ChatEntry::Tool { text, .. } => vec![fit_step(role_tool::tool_row_in(text, task_dir, lk, chat_w))],
        ChatEntry::ToolError(text) => vec![fit_step(role_tool::under_detail(&lk.alert(&clean(text).replace('\n', " ")), chat_w))],
        ChatEntry::Edit { path, removed, added } => {
            let mut out = vec![fit_step(role_tool::tool_row_in(&format!("edit {path}"), task_dir, lk, chat_w))];
            out.extend(role_edit::edit_preview_in(removed, added, None, lk, chat_w).lines().map(|l| fit_step(l.to_string())));
            out
        }
        ChatEntry::Verify { text, ok } => {
            let clean_text = clean(text).replace('\n', " ");
            let (mark, detail) = match ok {
                Some(true) => (lk.added("✓"), lk.added(&clean_text)),
                Some(false) => (lk.alert("✗"), lk.alert(&clean_text)),
                None => (lk.faint("→"), role_tool::step_body("verify", &clean_text, lk)),
            };
            vec![fit_step(role_tool::step_line(&mark, &detail, chat_w))]
        }
        ChatEntry::Step(text) => spoken("", vec![lk.faint(&truncate_to_width(&clean(text).replace('\n', " "), body))], width, lk),
        ChatEntry::Meta(text) => spoken("", paint(wrapped(text, body), Role::Faint), width, lk),
        ChatEntry::Warn(text) => spoken("", paint(wrapped(text, body), Role::Decide), width, lk),
        ChatEntry::Error(text) => spoken("", paint(wrapped(text, body), Role::Alert), width, lk),
    };
    let alike = match (before, entry) {
        (Some(ChatEntry::Edit { .. }), _) | (_, ChatEntry::Edit { .. }) => false,
        (Some(ChatEntry::Shell { .. }), _) | (_, ChatEntry::Shell { .. }) => false,
        (Some(b), e) if is_step_like(b) && is_step_like(e) => true,
        (Some(ChatEntry::Meta(_)), ChatEntry::Meta(_)) => true,
        _ => false,
    };
    if before.is_some() && !alike {
        let gap = if matches!(entry, ChatEntry::User { .. }) { 2 } else { 1 };
        std::iter::repeat_n(String::new(), gap).chain(rows).collect()
    } else {
        rows
    }
}

/// The last `most` rows of the transcript, and whether there are more above them.
pub(super) fn tail(entries: &[ChatEntry], width: usize, most: usize, lk: &Look) -> (Vec<String>, bool) {
    tail_animated(entries, &[], Path::new(""), (Motion::STILL, Instant::now()), width, most, lk)
}

fn tail_animated(entries: &[ChatEntry], arrived: &[Option<Instant>], task_dir: &Path, (motion, now): (Motion, Instant), width: usize, most: usize, lk: &Look) -> (Vec<String>, bool) {
    let mut blocks = Vec::new();
    let (mut rows, mut at) = (0, entries.len());
    while at > 0 && rows <= most {
        at -= 1;
        let mut block = entry_rows(entries, at, task_dir, width, lk);
        if !motion.is_still() {
            if let Some(since) = arrived.get(at).and_then(|t| *t).map(|t| now.saturating_duration_since(t)).filter(|s| *s < motion::BLOCK_TIME) {
                for (i, row) in block.iter_mut().enumerate() {
                    if !row.is_empty() {
                        *row = match since.checked_sub(Motion::stagger(i)) {
                            Some(t) => motion.ink_row(row, t, lk),
                            None => String::new(),
                        };
                    }
                }
            }
        }
        rows += block.len();
        blocks.push(block);
    }
    let mut out: Vec<String> = blocks.into_iter().rev().flatten().collect();
    let cut = out.len().saturating_sub(most);
    (out.split_off(cut), cut > 0 || at > 0)
}

fn working_line(drawer: &Drawer, width: usize, now: Instant, lk: &Look) -> String {
    let elapsed = now.saturating_duration_since(drawer.working_since.unwrap_or(drawer.started));
    let mark = lk.paint(drawer.motion.pulse(elapsed), "●");
    let meter = look::dots(drawer.motion.loop_fill(elapsed, WORKING_DOTS), WORKING_DOTS, Role::Ink, lk);
    let secs = elapsed.as_secs();
    let clock = if secs >= 60 {
        format!("  {}m {:02}s", secs / 60, secs % 60)
    } else if secs >= 1 {
        format!("  {secs}s")
    } else {
        String::new()
    };
    let current_board = drawer.current_task.as_deref().and_then(|k| drawer.board.iter().find(|t| t.task == k));
    let swarm_note = current_board.and_then(|t| {
        let running = t.workers.iter().filter(|w| w.state == "running").count();
        let grilling = t.workers.iter().filter(|w| w.state == "grilling").count();
        match (running, grilling, t.grill.as_deref()) {
            (0, 0, Some(g)) => Some(format!(" · {}", clean(g).replace('\n', " "))),
            (r, 0, _) if r > 0 => Some(format!(" · {r} worker{}", if r == 1 { "" } else { "s" })),
            (r, g, _) if r > 0 || g > 0 => Some(format!(" · {} live ({g} grilling)", r + g)),
            _ => None,
        }
    });
    let queued_note = (drawer.turn_active && drawer.unstarted_users > 0).then(|| {
        format!(" · {} queued", drawer.unstarted_users)
    });
    let indent = if width >= GUTTER_FROM { " ".repeat(GUTTER) } else { "  ".into() };
    let head = format!(
        "{mark} {}  {meter}{}{}{}",
        lk.secondary("working"),
        lk.faint(&clock),
        queued_note.as_deref().map_or(String::new(), |s| lk.decide(s)),
        swarm_note.as_deref().map_or(String::new(), |s| lk.faint(s))
    );
    let live_worker_act = current_board.and_then(|t| {
        t.workers
            .iter()
            .find(|w| matches!(w.state.as_str(), "running" | "grilling"))
            .and_then(|w| w.activity.as_deref())
    });
    let line = match drawer.live_thought.as_deref().or(live_worker_act) {
        Some(thought) => {
            let room = width.saturating_sub(indent.len() + display_width(&head) + 3);
            if room >= 12 {
                format!("{head}   {}", lk.faint(&truncate_to_width(&clean(thought), room)))
            } else {
                head
            }
        }
        None => head,
    };
    truncate_to_width(&format!("{indent}{line}"), width)
}

/// How many rows the whole transcript takes, to hold the place of someone reading further up.
pub(super) fn rows_in_all(drawer: &Drawer, width: usize) -> usize {
    let lk = Look::new(drawer.style);
    let task_dir = Path::new(&drawer.task_dir);
    let mut entries = drawer.chat_entries.clone();
    entries.extend(drawer.sending.iter().map(|text| ChatEntry::User { text: text.clone(), at_ms: 0 }));
    (0..entries.len()).map(|i| entry_rows(&entries, i, task_dir, width, &lk).len()).sum()
}

fn nothing_yet(drawer: &Drawer, width: usize, lk: &Look) -> Vec<String> {
    let wide = width.saturating_sub(4);
    let said = if drawer.opening {
        "Opening the task…".to_string()
    } else if drawer.current_task.as_deref() == Some(EVERYTHING_KEY) {
        format!(
            "★ Everything coordinator — ask it to check, start, steer, wait on, or resolve your other chats. It runs in {}.",
            mode_words(mode_here(drawer))
        )
    } else if drawer.current_task.as_deref().is_some_and(is_channel) {
        format!("{}: say what this repo needs. Its tasks do the work, and you hear here how they went. It runs in {}.", task_title(drawer), mode_words(mode_here(drawer)))
    } else {
        format!("Write what the task should do. It runs in {}.", mode_words(mode_here(drawer)))
    };
    std::iter::once(String::new()).chain(wrap_to_width(&said, wide).iter().map(|l| format!("  {}", lk.secondary(l)))).collect()
}

/// The transcript at the person's place in it: exactly `most` rows, **bottom-anchored** above
/// the working row and composer (matching plain `kael`'s `Transcript::window_cut`), with scroll
/// indicators reserving their own rows instead of overwriting content.
fn transcript(drawer: &Drawer, width: usize, most: usize, now: Instant, lk: &Look) -> Vec<String> {
    let mut entries = drawer.chat_entries.clone();
    entries.extend(drawer.sending.iter().map(|text| ChatEntry::User { text: text.clone(), at_ms: 0 }));
    let working = status_now(drawer) == "working";
    if entries.is_empty() && !working {
        let mut rows = nothing_yet(drawer, width, lk);
        rows.resize(most, String::new());
        return rows;
    }
    let (mut rows, mut above) = if entries.is_empty() {
        (Vec::new(), false)
    } else {
        tail_animated(&entries, &drawer.chat_arrived, Path::new(&drawer.task_dir), (drawer.motion, now), width, most + drawer.chat_scroll, lk)
    };
    let mut below = 0;
    if drawer.chat_scroll > 0 && rows.len() > most {
        below = (rows.len() - most).min(drawer.chat_scroll);
        rows.truncate(rows.len() - below);
        let cut = rows.len().saturating_sub(most);
        above |= cut > 0;
        rows.drain(..cut);
    }
    let show_above = above && most > 3;
    let show_below = below > 0 && most > 3;
    let content_room = most.saturating_sub(usize::from(show_above) + usize::from(show_below));
    if rows.len() > content_room {
        let excess = rows.len() - content_room;
        if !above && show_below {
            rows.truncate(content_room);
            below += excess;
        } else {
            rows.drain(..excess);
        }
    }
    let mut out = Vec::with_capacity(most);
    if show_above {
        out.push(lk.faint(text!("  ", word::UP, " ", word::PAGE_UP, " or scroll for more")));
    }
    let pad_top = content_room.saturating_sub(rows.len());
    out.extend(std::iter::repeat_n(String::new(), pad_top));
    out.extend(rows);
    if show_below {
        out.push(lk.decide(&format!("  ↓ {below} newer rows · End follows again")));
    }
    out.resize(most, String::new());
    out
}

fn chat_footer(drawer: &Drawer, width: usize, now: Instant, lk: &Look) -> String {
    let mode_raw = mode_here(drawer);
    let word = look::mode_word(mode_raw, lk);
    let word = match drawer.moved("mode", now) {
        Some(since) => {
            let shown = mode_raw.to_uppercase();
            word.replace(&shown, &drawer.motion.swap(drawer.moments.before("mode"), &shown, since))
        }
        None => word,
    };
    let status = status_now(drawer);
    let mut keys: Vec<(&str, &str)> = Vec::new();
    let answer_key = format!("1-{}", drawer.open_questions.first().map_or(0, |q| q.choices.len().min(9)));
    if drawer.open_questions.first().is_some_and(|q| !q.choices.is_empty()) {
        keys.push((&answer_key, "answer"));
    }
    keys.push((word::CTRL_B, "board"));
    if drawer.has_agents() {
        keys.push((word::ALT_A, "agents"));
    }
    if matches!(status, "working" | "waiting for you") {
        keys.push((word::ESC, "stop"));
    }
    keys.extend([("?", "keys"), (word::SHIFT_TAB, "mode")]);
    let left_w = display_width(&word);
    let right = party_board::fit_keys(&keys, (word::CTRL_C, "leave"), width.saturating_sub(left_w + 3), lk);
    crate::render::width::spread(&word, &right, width)
}

/// Whether the chat screen shows the right-hand side panel at `width`.
pub(super) fn has_panel(drawer: &Drawer, width: usize) -> bool {
    width >= CHAT_PANEL_FROM && !drawer.board.is_empty()
}

pub(super) fn chat_pane_width(drawer: &Drawer, w: usize) -> usize {
    if has_panel(drawer, w) {
        w.saturating_sub(CHAT_PANEL_W + PANEL_GAP)
    } else {
        w
    }
}

fn slash_menu_rows(drawer: &Drawer, width: usize, max_rows: usize, lk: &Look) -> Vec<String> {
    if max_rows < 2 {
        return Vec::new();
    }
    let typed = drawer.input.text();
    if !typed.starts_with('/') || typed.contains(char::is_whitespace) {
        return Vec::new();
    }
    let matches = super::party_keys::slash_matches(typed);
    if matches.is_empty() {
        return Vec::new();
    }
    let show = matches.len().min(max_rows.saturating_sub(1).min(7));
    let sel = drawer.slash_selected.min(matches.len() - 1);
    let start = sel.saturating_sub(show / 2).min(matches.len().saturating_sub(show));
    let mut rows = vec![look::section("Commands", text!(cap::UP_DOWN, " pick · ", word::TAB, "/", word::ENTER, " · ", word::ESC), width, lk)];
    for (offset, (cmd, desc)) in matches.iter().skip(start).take(show).enumerate() {
        let active = start + offset == sel;
        let lead = if active { lk.decide("▸") } else { " ".into() };
        let line = truncate_to_width(&format!("{lead} {}  {}", lk.strong(&format!("{cmd:<12}")), lk.faint(desc)), width);
        rows.push(if active { lk.band(&line, width, lk.palette.raised) } else { line });
    }
    rows
}

/// Clamps `drawer.chat_scroll` to the maximum scrollable rows so scrolling past the top never
/// accumulates dead scroll ticks, using the actual transcript height after composer/card/plan.
pub(super) fn clamp_scroll(drawer: &mut Drawer, width: usize, height: usize) {
    if drawer.chat_scroll == 0 {
        return;
    }
    let w = width.saturating_sub(1).max(1);
    let tight = height < ROOMY_ROWS || width < ROOMY_COLS;
    let cw = chat_pane_width(drawer, w);
    let body_top = 1 + usize::from(!tight);
    let panel_h = height.saturating_sub(body_top + chat_footer_rows(drawer));
    let (input, _) = frame::field(&drawer.input, cw.saturating_sub(3).max(1), if tight { 2 } else { (height / 3).min(8) });
    let working = status_now(drawer) == "working";
    let composer_h = usize::from(!tight) + usize::from(working) + input.len().max(1) + usize::from(!tight);
    let body_h = panel_h.saturating_sub(composer_h);
    let lk = Look::new(drawer.style);
    let card_h = drawer.open_questions.first().map_or(0, |q| {
        let side = if cw >= 80 { GUTTER } else { 0 };
        let most = if tight { body_h } else { body_h * 2 / 3 };
        let card_width = cw.saturating_sub(side).clamp(20, look::PROSE_MAX);
        (frame::question_card(q, drawer.open_questions.len(), true, card_width, most, &lk).len() + usize::from(!tight)).min(body_h)
    });
    let slash_h = slash_menu_rows(drawer, cw, body_h.saturating_sub(card_h + 2), &lk).len();
    let todos_h = if drawer.task_todos.is_empty() {
        0
    } else {
        todos_strip(drawer, cw, body_h.saturating_sub(card_h + slash_h), tight, &lk).len()
    };
    let visible = body_h.saturating_sub(card_h + todos_h + slash_h).max(1);
    let total = rows_in_all(drawer, cw);
    let content_room = if total > visible && visible > 3 { visible - 1 } else { visible };
    let max_scroll = total.saturating_sub(content_room);
    if drawer.chat_scroll > max_scroll {
        drawer.chat_scroll = max_scroll;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SidebarHit {
    Task { key: String, suggested: bool },
    Agent(String),
    AllAgents,
}

/// The left-hand navigation panel in wide chat view (`≥120` cols):
/// `THIS TASK` metadata on top, then `TASKS` / `SUGGESTED` / `RESOLVED` windowed around the
/// active task with live status marks and ages.
fn panel_rows(drawer: &Drawer, width: usize, height: usize, now: Instant, lk: &Look) -> Vec<(String, Option<SidebarHit>)> {
    let mut top: Vec<(String, Option<SidebarHit>)> = Vec::new();
    let status = status_now(drawer);
    top.push((look::section("This task", "", width, lk), None));
    top.push((String::new(), None));
    if status == "working" {
        let s = now.saturating_duration_since(drawer.working_since.unwrap_or(drawer.started)).as_secs();
        let elapsed = if s >= 60 { format!("{}m {:02}s", s / 60, s % 60) } else { format!("{s}s") };
        let speaker = if drawer.last_speaker.is_empty() { "active" } else { drawer.last_speaker.as_str() };
        top.push((crate::render::width::spread(&lk.ink(speaker), &lk.faint(&elapsed), width), None));
    } else {
        let status_painted = if status.is_empty() {
            lk.faint("idle")
        } else {
            lk.paint(status_role(status), &status_label(status))
        };
        top.push((status_painted, None));
    }
    if !drawer.task_dir.is_empty() {
        top.push((lk.faint(&truncate_to_width(&frame::tilde(&drawer.task_dir), width)), None));
    }
    let mode_and_terms = if drawer.task_terminals > 1 {
        format!("{} mode · {}", mode_here(drawer), party_board::plural(drawer.task_terminals, "terminal"))
    } else {
        format!("{} mode", mode_here(drawer))
    };
    top.push((lk.faint(&truncate_to_width(&mode_and_terms, width)), None));
    if let Some(cur) = drawer.current_task.as_deref().and_then(|k| drawer.board.iter().find(|t| t.task == k)) {
        if !cur.workers.is_empty() || cur.grill.is_some() {
            top.push((String::new(), None));
            let room = (height / 3).max(4);
            for (line, worker_id) in party_board::render_workers_block_with_ids(&cur.workers, cur.grill.as_deref(), width, room, lk) {
                let hit = match worker_id {
                    Some(id) => Some(SidebarHit::Agent(id)),
                    None if !cur.workers.is_empty() => Some(SidebarHit::AllAgents),
                    None => None,
                };
                top.push((line, hit));
            }
        }
    }
    let live_agents: Vec<(usize, usize)> = drawer
        .ordered_agents()
        .into_iter()
        .enumerate()
        .filter(|&(_, idx)| matches!(drawer.task_sub_agents[idx].state.as_str(), "spawned" | "running"))
        .collect();
    if !live_agents.is_empty() {
        let total = drawer.task_sub_agents.len();
        let live = live_agents.len();
        let done = total.saturating_sub(live);
        let tag = if done > 0 { format!("{live}/{total} live") } else { format!("{live} live") };
        top.push((String::new(), None));
        top.push((look::section("Agents", &tag, width, lk), Some(SidebarHit::AllAgents)));
        let limit = (height / 3).clamp(4, 8);
        let reserve_more = usize::from(done > 0 || live > limit);
        let show = live.min(limit.saturating_sub(reserve_more).max(1));
        for &(_, idx) in live_agents.iter().take(show) {
            let a = &drawer.task_sub_agents[idx];
            let right = lk.faint(&clean(&a.state).replace('\n', " "));
            let title = truncate_to_width(&clean(&a.name).replace('\n', " "), width.saturating_sub(3 + display_width(&right)));
            let left = format!("{} {}", lk.paint(Role::Ink, "●"), lk.ink(&title));
            top.push((crate::render::width::spread(&left, &right, width), Some(SidebarHit::Agent(a.id.clone()))));
        }
        let hidden_live = live.saturating_sub(show);
        if hidden_live > 0 || done > 0 {
            let more_text = match (hidden_live, done) {
                (l, 0) => format!("  … +{l} live · {alt_a} /agents", alt_a = word::ALT_A),
                (0, d) => format!("  … +{d} done · {alt_a} /agents", alt_a = word::ALT_A),
                (l, d) => format!("  … +{l} live, {d} done · {alt_a} /agents", alt_a = word::ALT_A),
            };
            top.push((lk.decide(&truncate_to_width(&more_text, width)), Some(SidebarHit::AllAgents)));
        }
    }
    top.push((String::new(), None));

    let list_h = height.saturating_sub(top.len());
    if list_h == 0 {
        top.truncate(height);
        return top;
    }

    let tasks = drawer.ordered_tasks();
    let now_ms = super::party::now_ms();
    let mut list: Vec<(String, Option<SidebarHit>)> = Vec::new();
    let mut active_row: Option<usize> = None;
    let current_is_resolved = drawer
        .current_task
        .as_deref()
        .is_some_and(|cur| tasks.iter().any(|t| t.task == cur && t.group == "resolved"));
    for (group, label) in [("important", "Tasks"), ("suggested", "Suggested"), ("resolved", "Resolved")] {
        let of: Vec<_> = if group == "resolved" {
            if !current_is_resolved {
                continue;
            }
            tasks
                .iter()
                .filter(|t| t.group == "resolved" && drawer.current_task.as_deref() == Some(t.task.as_str()))
                .collect()
        } else {
            tasks.iter().filter(|t| t.group == group).collect()
        };
        if of.is_empty() {
            continue;
        }
        if !list.is_empty() {
            list.push((String::new(), None));
        }
        let count_tag = of.len().to_string();
        list.push((look::section(label, &count_tag, width, lk), None));
        list.push((String::new(), None));
        for task in of {
            let active = drawer.current_task.as_deref() == Some(task.task.as_str());
            if active {
                active_row = Some(list.len());
            }
            let sl = status_label(&task.status);
            let mark = if task.status == "resolved" { "·" } else { sl.split(' ').next().unwrap_or("·") };
            let when = party_board::age(task.updated_ms, now_ms);
            let right = if when.is_empty() { String::new() } else { lk.faint(&when) };
            let right_w = if right.is_empty() { 0 } else { display_width(&right) + 1 };
            let indent = if party_board::is_nested(task, &tasks) { "  " } else { "" };
            let title = truncate_to_width(&party_board::display_title(task), width.saturating_sub(5 + indent.len() + right_w));
            let title = if active { lk.strong(&title) } else { lk.secondary(&title) };
            let left = format!("{}{indent}{} {title}", look::marker(active), lk.paint(status_role(&task.status), mark));
            let row = crate::render::width::spread(&left, &right, width);
            let row = if active { lk.band(&row, width, lk.palette.raised) } else { row };
            list.push((row, Some(SidebarHit::Task { key: task.task.clone(), suggested: task.group == "suggested" })));
        }
    }
    if list.len() > list_h {
        let room = list_h.saturating_sub(2).max(1);
        let at = active_row.unwrap_or(0);
        let from = at.saturating_sub(room / 2).min(list.len().saturating_sub(room));
        let count_tasks = |slice: &[(String, Option<SidebarHit>)]| slice.iter().filter(|(_, k)| matches!(k, Some(SidebarHit::Task { .. }))).count();
        let more = |n: usize, arrow: &str| if n == 0 { String::new() } else { lk.faint(&format!("  {arrow} {n} more")) };
        let mut windowed = vec![(more(count_tasks(&list[..from]), "↑"), None)];
        windowed.extend(list[from..from + room].iter().cloned());
        windowed.push((more(count_tasks(&list[from + room..]), "↓"), None));
        top.extend(windowed);
    } else {
        top.extend(list);
    }
    top.truncate(height);
    top
}

fn chat_footer_rows(drawer: &Drawer) -> usize {
    usize::from(drawer.notice.is_some()) + 1
}

/// If `(row, col)` clicks on an interactive row in the left-hand chat side panel, returns what was hit.
pub(super) fn sidebar_hit_at(drawer: &Drawer, width: usize, height: usize, row: usize, col: usize) -> Option<SidebarHit> {
    let w = width.saturating_sub(1).max(1);
    if !has_panel(drawer, w) || col >= CHAT_PANEL_W {
        return None;
    }
    let tight = height < ROOMY_ROWS || width < ROOMY_COLS;
    let body_top = 1 + usize::from(!tight);
    let panel_h = height.saturating_sub(body_top + chat_footer_rows(drawer));
    let at = row.checked_sub(body_top)?;
    if at >= panel_h {
        return None;
    }
    let lk = Look::new(drawer.style);
    let rows = panel_rows(drawer, CHAT_PANEL_W, panel_h, Instant::now(), &lk);
    rows.get(at)?.1.clone()
}

/// If `(row, col)` clicks on a task in the left-hand chat side panel, returns `(task_key, is_suggestion)`.
#[cfg(test)]
pub(super) fn sidebar_task_at(drawer: &Drawer, width: usize, height: usize, row: usize, col: usize) -> Option<(String, bool)> {
    match sidebar_hit_at(drawer, width, height, row, col)? {
        SidebarHit::Task { key, suggested } => Some((key, suggested)),
        _ => None,
    }
}

/// The panes of the chat frame for mouse selection, so dragging in chat never highlights the left panel.
pub(super) fn chat_panes(drawer: &Drawer, width: usize, height: usize) -> Vec<Pane> {
    let w = width.saturating_sub(1).max(1);
    let tight = height < ROOMY_ROWS || width < ROOMY_COLS;
    let top = 1 + usize::from(!tight);
    let bottom = height.saturating_sub(chat_footer_rows(drawer));
    if has_panel(drawer, w) {
        vec![
            Pane { top, bottom, left: 0, right: CHAT_PANEL_W },
            Pane { top, bottom, left: CHAT_PANEL_W + PANEL_GAP, right: w },
        ]
    } else {
        vec![Pane { top, bottom, left: 0, right: w }]
    }
}

/// Last non-empty assistant answer in this task, for `/copy`.
pub(super) fn last_answer(drawer: &Drawer) -> Option<&str> {
    drawer.chat_entries.iter().rev().find_map(|e| match e {
        ChatEntry::Answer { text, .. } if !text.trim().is_empty() => Some(text.as_str()),
        _ => None,
    })
}

fn todos_strip(drawer: &Drawer, width: usize, room: usize, tight: bool, lk: &Look) -> Vec<String> {
    if drawer.task_todos.is_empty() || room < 3 {
        return Vec::new();
    }
    if tight || room < 8 || !drawer.open_questions.is_empty() {
        let done = drawer.task_todos.iter().filter(|t| t.state == kael_backend::TodoState::Done).count();
        let active = drawer
            .task_todos
            .iter()
            .find(|t| t.state == kael_backend::TodoState::Doing)
            .or_else(|| drawer.task_todos.iter().find(|t| t.state == kael_backend::TodoState::Open));
        let summary = match active {
            Some(t) => {
                let g = if t.state == kael_backend::TodoState::Doing { "●" } else { "○" };
                format!("{g} {}", clean(&t.text).replace('\n', " "))
            }
            None => format!("✓ {}", clean(drawer.task_todos.last().map_or("", |t| t.text.as_str()))),
        };
        let line = format!("{}  {}  {}", lk.faint("PLAN"), lk.faint(&format!("{done}/{}", drawer.task_todos.len())), lk.secondary(&summary));
        return vec![truncate_to_width(&line, width)];
    }
    let mut rows = party_board::render_todos_block(&drawer.task_todos, width, (room / 3).clamp(3, 7), lk);
    if !rows.is_empty() {
        rows.push(String::new());
    }
    rows
}

pub(super) fn chat_frame(drawer: &Drawer, width: usize, height: usize, now: Instant) -> Frame {
    if let Some(small) = frame::too_small(width, height) {
        return small;
    }
    let lk = Look::new(drawer.style);
    let w = width.saturating_sub(1).max(1);
    let tight = height < ROOMY_ROWS || width < ROOMY_COLS;
    let panel = has_panel(drawer, w);
    let cw = chat_pane_width(drawer, w);

    let mut rows = vec![header(drawer, w, now, &lk)];
    if !tight {
        rows.push(String::new());
    }
    let body_top = rows.len();

    let mut footer_rows: Vec<String> = Vec::new();
    footer_rows.extend(party_board::notice_row(drawer, w, now, &lk));
    footer_rows.push(chat_footer(drawer, w, now, &lk));

    let working = status_now(drawer) == "working";
    let (input, (row, col)) = frame::field(&drawer.input, cw.saturating_sub(3).max(1), if tight { 2 } else { (height / 3).min(8) });
    let mut composer: Vec<String> = Vec::new();
    if !tight {
        composer.push(String::new());
    }
    if working {
        composer.push(working_line(drawer, cw, now, &lk));
    }
    let first = composer.len();
    if drawer.input.is_empty() {
        let ask = if drawer.open_questions.is_empty() {
            text!("ask anything · ", word::CTRL_V, " paste · /copy")
        } else {
            "press a number to answer, or type a message for after"
        };
        let [top_line, under] = look::input_line("›", "", ask, cw, false, &lk);
        composer.push(top_line);
        if !tight {
            let under = match drawer.moved("screen", now).filter(|s| *s < motion::RULE_DRAW) {
                Some(since) => drawer.motion.draw_rule(&under, cw, since, Edge::Left),
                None => under,
            };
            composer.push(under);
        }
    } else {
        composer.extend(input.iter().enumerate().map(|(i, l)| format!("{} {}", lk.ink(if i == 0 { "›" } else { " " }), lk.ink(l))));
        if !tight {
            let under = lk.empty(&look::rule(cw));
            let under = match drawer.moved("screen", now).filter(|s| *s < motion::RULE_DRAW) {
                Some(since) => drawer.motion.draw_rule(&under, cw, since, Edge::Left),
                None => under,
            };
            composer.push(under);
        }
    }

    let side = if cw >= 80 { GUTTER } else { 0 };
    let panel_h = height.saturating_sub(body_top + footer_rows.len());
    let body_h = panel_h.saturating_sub(composer.len());
    let card = drawer.open_questions.first().map(|q| {
        let most = if tight { body_h } else { body_h * 2 / 3 };
        let card_width = cw.saturating_sub(side).clamp(20, look::PROSE_MAX);
        let mut card = frame::question_card(q, drawer.open_questions.len(), true, card_width, most, &lk);
        drawer.reveal("question", now).rows(&mut card, card_width, Edge::Left, &lk);
        let mut card: Vec<String> = card.into_iter().map(|r| format!("{}{r}", " ".repeat(side))).collect();
        if !tight && card.len() < body_h {
            card.insert(0, String::new());
        }
        card.truncate(body_h);
        card
    });
    let card = card.unwrap_or_default();
    let slash_menu = slash_menu_rows(drawer, cw, body_h.saturating_sub(card.len() + 2), &lk);
    let todos_strip = todos_strip(drawer, cw, body_h.saturating_sub(card.len() + slash_menu.len()), tight, &lk);
    let transcript_h = body_h.saturating_sub(card.len() + todos_strip.len() + slash_menu.len());
    let mut chat_col = todos_strip;
    let mut entries_rows = transcript(drawer, cw, transcript_h, now, &lk);
    if let Some(since) = drawer.moved("screen", now).filter(|s| *s < motion::BLOCK_TIME) {
        for (i, r) in entries_rows.iter_mut().enumerate() {
            if !r.is_empty() {
                *r = match since.checked_sub(Motion::stagger(i)) {
                    Some(t) => drawer.motion.ink_row(r, t, &lk),
                    None => String::new(),
                };
            }
        }
    }
    chat_col.extend(entries_rows);
    chat_col.extend(card);
    chat_col.extend(slash_menu);
    chat_col.resize(body_h, String::new());
    chat_col.extend(composer);
    chat_col.resize(panel_h, String::new());

    if panel {
        let left = panel_rows(drawer, CHAT_PANEL_W, panel_h, now, &lk);
        let bar = format!(" {} ", lk.rule_ink("┊"));
        for i in 0..panel_h {
            let l = left.get(i).map_or("", |(s, _)| s.as_str());
            let r = chat_col.get(i).map_or("", String::as_str);
            let used = display_width(l);
            let l_fit = if used > CHAT_PANEL_W { truncate_to_width(l, CHAT_PANEL_W) } else { l.to_string() };
            let pad = " ".repeat(CHAT_PANEL_W.saturating_sub(display_width(&l_fit)));
            rows.push(format!("{l_fit}{pad}{bar}{r}"));
        }
    } else {
        rows.extend(chat_col);
    }

    let cursor_row = body_top + body_h + first + row;
    let cursor_col = if panel { CHAT_PANEL_W + PANEL_GAP } else { 0 } + 2 + col;
    rows.extend(footer_rows);
    let under = Frame { rows, cursor: Some((cursor_row, cursor_col)) }.fit(height);
    party_board::dialogs(drawer, under, width, height, now, &lk)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Style;

    #[test]
    fn steps_align_to_prose_width_coalesce_thinking_and_keep_answer_speaker() {
        let mut drawer = Drawer::new(Style::off());
        drawer.task_dir = "/repo".into();
        record_event(&mut drawer, &PartyEvent::User { text: "fix it".into() }, 1000);
        record_event(
            &mut drawer,
            &PartyEvent::Route {
                text: "task: simple_edit (0.20) -> antigravity gemini-4-hydrogen-high; same task".into(),
                provider: Some("antigravity".into()),
                model: Some("gemini-4-hydrogen-high".into()),
            },
            1000,
        );
        record_event(&mut drawer, &PartyEvent::Thinking { text: "first thought".into() }, 1010);
        record_event(&mut drawer, &PartyEvent::Thinking { text: "second thought".into() }, 1020);
        record_event(&mut drawer, &PartyEvent::Tool { call: None, text: "read_file /repo/src/main.rs".into() }, 1030);
        record_event(&mut drawer, &PartyEvent::Tool { call: None, text: "Bash rg foo src/".into() }, 1040);
        record_event(&mut drawer, &PartyEvent::Tool { call: Some("c1".into()), text: "Bash cargo test".into() }, 2000);
        record_event(&mut drawer, &PartyEvent::ToolResult { call: Some("c1".into()), ok: true, text: "ok".into(), exit: Some(0) }, 3500);
        record_event(&mut drawer, &PartyEvent::Hint { text: "✓ auto-allowed read_file /repo/src/main.rs".into() }, 3510);
        record_event(&mut drawer, &PartyEvent::Tool { call: None, text: "edit_file /repo/src/main.rs (-1 +1)".into() }, 3520);
        record_event(&mut drawer, &PartyEvent::Edit { call: None, path: "/repo/src/main.rs".into(), removed: vec!["old".into()], added: vec!["new".into()] }, 3525);
        record_event(&mut drawer, &PartyEvent::Hint { text: "[verify] running 'cargo check'".into() }, 3600);
        record_event(&mut drawer, &PartyEvent::Hint { text: "[verify] the check passed".into() }, 4100);
        assert_eq!(drawer.live_thought.as_deref(), Some("second thought"));
        record_event(&mut drawer, &PartyEvent::Text { answer: 1, text: "Done.".into() }, 4200);
        assert!(drawer.live_thought.is_none(), "answer clears live thought");

        let lk = Look::new(Style::off());
        let (rows, _) = tail(&drawer.chat_entries, 120, 40, &lk);
        let rendered = rows.join("\n");
        assert!(rendered.contains("→ route  agy · gemini-4-hydrogen-high"), "compact route step:\n{rendered}");
        assert!(!rendered.contains("same task"), "raw route debug text hidden:\n{rendered}");
        assert!(!rendered.contains("first thought") && !rendered.contains("second thought"), "thoughts stay out of transcript:\n{rendered}");
        assert!(rendered.contains("→ read") && rendered.contains("1 file") && rendered.contains("searched 1"), "reads & searches folded into ToolGroup:\n{rendered}");
        assert!(rendered.contains("$ cargo test") && rendered.contains("✓ exit 0 · 1.5s"), "real elapsed time on shell command:\n{rendered}");
        assert!(!rendered.contains("auto-allowed"), "duplicate auto-allowed hint suppressed:\n{rendered}");
        assert!(!rendered.contains("edit_file"), "duplicate edit_file tool row replaced by edit + diff:\n{rendered}");
        assert!(rendered.contains("+1 −1"), "edit diff preview shown:\n{rendered}");
        assert!(rendered.contains("✓ the check passed") && !rendered.contains("[verify]"), "clean verify row:\n{rendered}");
        assert!(rendered.contains("agy") && rendered.contains("Done."), "answer keeps speaker name after steps:\n{rendered}");
        assert!(rows.iter().all(|r| display_width(r) <= look::turn_width(120)), "all rows stay within chat width:\n{rendered}");
    }

    #[test]
    fn repeated_route_same_provider_and_model_is_suppressed_until_it_changes() {
        let mut drawer = Drawer::new(Style::off());
        record_event(
            &mut drawer,
            &PartyEvent::Route {
                text: "turn 1".into(),
                provider: Some("claude".into()),
                model: Some("claude-sonnet-4-6".into()),
            },
            100,
        );
        record_event(&mut drawer, &PartyEvent::Text { answer: 1, text: "First.".into() }, 200);
        record_event(
            &mut drawer,
            &PartyEvent::Route {
                text: "turn 2".into(),
                provider: Some("claude".into()),
                model: Some("claude-sonnet-4-6".into()),
            },
            300,
        );
        record_event(&mut drawer, &PartyEvent::Text { answer: 2, text: "Second.".into() }, 400);
        record_event(
            &mut drawer,
            &PartyEvent::Route {
                text: "turn 3".into(),
                provider: Some("codex".into()),
                model: Some("gpt-5".into()),
            },
            500,
        );
        let routes: Vec<&str> = drawer
            .chat_entries
            .iter()
            .filter_map(|e| match e {
                ChatEntry::Route(s) => Some(s.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(routes.len(), 2, "same (provider, model) suppressed on turn 2: {routes:?}");
        assert!(routes[0].contains("claude-sonnet-4-6") && routes[1].contains("gpt-5"), "{routes:?}");
    }

    #[test]
    fn todos_checklist_renders_cleanly_in_chat_and_working_status_is_not_triplicated() {
        use kael_backend::{Todo, TodoState};
        use kael_turn::domain::party_event::{BoardTask, PartyLine};

        let mut drawer = Drawer::new(Style::off());
        drawer.draw(&PartyLine::Joined {
            task: "t1".into(),
            dir: "/repo".into(),
            mode: "auto".into(),
            first: 0,
            last: 0,
            terminals: 1,
            epoch: "e1".into(),
        });
        drawer.draw(&PartyLine::Board {
            tasks: vec![BoardTask {
                task: "t1".into(),
                title: "Fix login".into(),
                dir: "/repo".into(),
                status: "working".into(),
                group: "important".into(),
                updated_ms: 0,
                prompt: None,
                summary: None,
                question: None,
                todos: Vec::new(),
                workers: Vec::new(),
                grill: None,
                channel: None,
            }],
        });
        record_event(
            &mut drawer,
            &PartyEvent::Todos {
                items: vec![
                    Todo { text: "Inspect auth".into(), state: TodoState::Done },
                    Todo { text: "Patch token check".into(), state: TodoState::Doing },
                    Todo { text: "Run tests".into(), state: TodoState::Open },
                ],
            },
            100,
        );
        record_event(&mut drawer, &PartyEvent::Status { status: "working".into() }, 110);
        record_event(&mut drawer, &PartyEvent::Thinking { text: "checking clippy".into() }, 120);

        let frame = drawer.frame(125, 30);
        let wide = frame.text();
        assert!(!wide.contains('\x1b'));
        assert!(wide.contains("PLAN") && wide.contains("1/3") && wide.contains("✓ Inspect auth") && wide.contains("● Patch token check") && wide.contains("○ Run tests"), "{wide}");
        assert_eq!(wide.matches("working").count(), 1, "working appears once (only on the live working row):\n{wide}");
        assert!(wide.contains("checking clippy"), "{wide}");
        let divider_row = wide.lines().find(|l| l.contains(" ┊ ")).expect("wide chat has left rail");
        let (left, right) = divider_row.split_once(" ┊ ").unwrap();
        assert!(left.contains("THIS TASK") || left.contains("TASKS") || left.contains("Fix login") || left.contains("/repo") || left.contains("auto mode") || !right.contains("THIS TASK"), "left={left:?} right={right:?}");
        let prompt_row = wide.lines().find(|l| l.contains("› ask anything")).expect("prompt row rendered");
        let (p_left, p_right) = prompt_row.split_once(" ┊ ").expect("prompt sits to the right of the rail divider");
        assert_eq!(display_width(p_left), CHAT_PANEL_W, "prompt aligns cleanly with chat column: {prompt_row:?}");
        assert!(p_right.starts_with("› ask anything"), "prompt starts at chat column left edge: {p_right:?}");
        let (_, cursor_col) = frame.cursor.expect("chat frame has cursor");
        assert_eq!(cursor_col, CHAT_PANEL_W + PANEL_GAP + 2, "cursor sits after › in chat column");
        assert!((7..=12).any(|r| sidebar_task_at(&drawer, 125, 30, r, 5).is_some()), "clicking left rail selects task:\n{wide}");
        assert!((7..=12).all(|r| sidebar_task_at(&drawer, 125, 30, r, 60).is_none()), "right side is chat, not task rail");
        assert!(sidebar_task_at(&drawer, 125, 30, 29, 5).is_none(), "clicking footer never hits sidebar");

        for (w, h) in [(80, 24), (60, 24), (40, 10)] {
            let f = drawer.frame(w, h).text();
            assert!(!f.contains('\x1b'));
            assert!(f.lines().all(|l| display_width(l) <= w), "overflow at {w}x{h}:\n{f}");
        }
        assert!(drawer.frame(36, 8).text().contains("Too small"));
    }

    #[test]
    fn workers_and_grill_render_in_board_rail_and_working_line() {
        use kael_turn::domain::party_event::{BoardTask, BoardWorker, PartyLine};

        let mut drawer = Drawer::new(Style::off());
        drawer.draw(&PartyLine::Joined {
            task: "t1".into(),
            dir: "/repo".into(),
            mode: "auto".into(),
            first: 0,
            last: 0,
            terminals: 1,
            epoch: "e1".into(),
        });
        drawer.draw(&PartyLine::Board {
            tasks: vec![BoardTask {
                task: "t1".into(),
                title: "Swarm audit".into(),
                dir: "/repo".into(),
                status: "working".into(),
                group: "important".into(),
                updated_ms: 0,
                channel: None,
                prompt: None,
                summary: None,
                question: None,
                todos: Vec::new(),
                workers: vec![
                    BoardWorker {
                        id: "w1".into(),
                        title: "Security".into(),
                        provider: "codex".into(),
                        model: "gpt-5.4".into(),
                        state: "grilling".into(),
                        activity: Some("cargo test -p kael-turn".into()),
                        started_ms: 0,
                    },
                    BoardWorker {
                        id: "w2".into(),
                        title: "TUI".into(),
                        provider: "claude".into(),
                        model: "claude-sonnet-4-6".into(),
                        state: "running".into(),
                        activity: Some("rg party_chat".into()),
                        started_ms: 0,
                    },
                ],
                grill: Some("1 grilling".into()),
            }],
        });
        record_event(
            &mut drawer,
            &PartyEvent::SubAgent {
                agent_id: "a1".into(),
                nickname: Some("Duet Auditor".into()),
                model: Some("gemini-4-neon-high".into()),
                prompt: None,
                state: "running".into(),
                message: None,
            },
            100,
        );

        let chat_wide = drawer.frame(125, 34).text();
        assert!(chat_wide.contains("WORKERS") && chat_wide.contains("2 live") && chat_wide.contains("1 grilling"), "{chat_wide}");
        assert!(chat_wide.contains("Security") && chat_wide.contains("gpt-5.4") && chat_wide.contains("cargo test -p kael-turn"), "{chat_wide}");
        assert!(chat_wide.contains("AGENTS") && chat_wide.contains("Duet Auditor"), "{chat_wide}");
        assert!(chat_wide.contains("2 live (1 grilling)"), "{chat_wide}");

        drawer.screen = super::super::party::Screen::Board;
        let board_wide = drawer.frame(125, 34).text();
        assert!(board_wide.contains("2/2 workers · 1 grilling"), "{board_wide}");
        assert!(board_wide.contains("WORKERS") && board_wide.contains("Security"), "{board_wide}");
    }

    #[test]
    fn sub_agents_sidebar_shows_overflow_and_inspector_scrolls_all_twelve() {
        use kael_turn::domain::party_event::{BoardTask, PartyLine};

        let mut drawer = Drawer::new(Style::off());
        drawer.draw(&PartyLine::Joined {
            task: "t1".into(),
            dir: "/repo".into(),
            mode: "auto".into(),
            first: 1,
            last: 0,
            terminals: 1,
            epoch: "e1".into(),
        });
        drawer.draw(&PartyLine::Board {
            tasks: vec![BoardTask {
                task: "t1".into(),
                title: "Swarm audit".into(),
                dir: "/repo".into(),
                status: "working".into(),
                group: "important".into(),
                updated_ms: 0,
                prompt: None,
                summary: None,
                question: None,
                todos: Vec::new(),
                workers: Vec::new(),
                grill: None,
                channel: None,
            }],
        });

        for i in 1..=12 {
            let state = if i == 11 { "running" } else { "done" };
            record_event(
                &mut drawer,
                &PartyEvent::SubAgent {
                    agent_id: format!("a{i}"),
                    nickname: Some(format!("Agent {i}")),
                    model: Some("gemini-4-neon-medium".into()),
                    prompt: Some(format!("Audit subsystem {i}")),
                    state: state.into(),
                    message: (state == "done").then(|| format!("Completed audit {i} with 0 issues.")),
                },
                i as u64 * 1000,
            );
        }

        let wide = drawer.frame(125, 34).text();
        let left_rail: String = wide.lines().map(|l| l.split('┊').next().unwrap_or(l)).collect::<Vec<_>>().join("\n");
        assert!(left_rail.contains("1/12 LIVE"), "header should show live/total count:\n{left_rail}");
        assert!(left_rail.contains("Agent 11"), "live agent should sort to the top:\n{left_rail}");
        assert!(!left_rail.contains("Agent 1 "), "finished agents must not clog the live sidebar:\n{left_rail}");
        assert!(left_rail.contains("+11 done · Alt-A /agents"), "finished overflow hint must point to /agents:\n{left_rail}");

        drawer.show_agents = true;
        drawer.selected_agent = 0;
        let modal0 = drawer.frame(125, 34).text();
        assert!(modal0.contains("Sub-agents · 1 live · 12 total"), "{modal0}");
        assert!(modal0.contains("Audit subsystem 11") && modal0.contains("Still working"), "{modal0}");

        drawer.move_agent_selection(11);
        assert_eq!(drawer.selected_agent, 11);
        let modal_last = drawer.frame(125, 34).text();
        assert!(modal_last.contains("Agent 1") && modal_last.contains("Completed audit 1"), "{modal_last}");

        drawer.show_agents = false;
        record_event(&mut drawer, &PartyEvent::TurnEnded { turn: 1, status: "answered".into(), text: "done".into() }, 20_000);
        let after_end = drawer.frame(125, 34).text();
        assert!(!after_end.contains("AGENTS ──"), "sidebar must hide AGENTS once all agents finish:\n{after_end}");
        assert!(drawer.task_sub_agents.iter().all(|a| a.state == "done"), "TurnEnded must settle still-running agents to done");

        record_event(&mut drawer, &PartyEvent::User { text: "next turn".into() }, 21_000);
        assert!(drawer.task_sub_agents.is_empty(), "finished sub-agents must clear when the next turn starts");
    }

    #[test]
    fn workers_appear_in_sub_agents_inspector_and_sidebar_hits() {
        use kael_turn::domain::party_event::{BoardTask, BoardWorker};
        use super::super::party::Screen;

        let mut drawer = Drawer::new(Style::off());
        drawer.screen = Screen::Chat;
        drawer.current_task = Some("t1".into());
        drawer.task_dir = "/repo".into();
        drawer.board = vec![BoardTask {
            task: "t1".into(),
            title: "Main task".into(),
            dir: "/repo".into(),
            status: "working".into(),
            group: "important".into(),
            updated_ms: 1_000,
            channel: None,
            prompt: None,
            summary: None,
            question: None,
            todos: Vec::new(),
            workers: vec![
                BoardWorker {
                    id: "w1".into(),
                    title: "Fix PR #1348".into(),
                    provider: "codex".into(),
                    model: "gpt-5".into(),
                    state: "grilling".into(),
                    activity: Some("cargo test -p kael-tui".into()),
                    started_ms: 2_000,
                },
                BoardWorker {
                    id: "w2".into(),
                    title: "Audit docs".into(),
                    provider: "claude".into(),
                    model: "claude-sonnet".into(),
                    state: "merged".into(),
                    activity: None,
                    started_ms: 1_000,
                },
            ],
            grill: Some("1 grilling".into()),
        }];

        assert!(drawer.has_agents(), "workers should enable /agents and Alt-A");
        let frame_text = drawer.frame(125, 34).text();
        assert!(frame_text.contains("[Alt-A] agents"), "footer should advertise Alt-A agents for workers:\n{frame_text}");

        let lk = Look::new(Style::off());
        let sidebar = panel_rows(&drawer, CHAT_PANEL_W, 28, Instant::now(), &lk);
        assert!(sidebar.iter().any(|(_, hit)| matches!(hit, Some(SidebarHit::AllAgents))), "Workers header should open AllAgents");
        assert!(sidebar.iter().any(|(_, hit)| matches!(hit, Some(SidebarHit::Agent(id)) if id == "w1")), "worker row should hit Agent(w1)");

        drawer.show_agents = true;
        drawer.selected_agent = 0;
        let modal0 = drawer.frame(125, 34).text();
        assert!(modal0.contains("Sub-agents · 1 live · 2 total"), "{modal0}");
        assert!(modal0.contains("Fix PR #1348"), "{modal0}");
        assert!(modal0.contains("worker · codex/gpt-5 · id w1"), "{modal0}");
        assert!(modal0.contains("ACTIVITY") && modal0.contains("cargo test -p kael-tui"), "{modal0}");

        drawer.move_agent_selection(1);
        let modal1 = drawer.frame(125, 34).text();
        assert!(modal1.contains("Audit docs") && modal1.contains("worker · claude/claude-sonnet · id w2"), "{modal1}");
        assert!(modal1.contains("No activity recorded."), "{modal1}");
    }

    #[test]
    fn slash_menu_and_tool_hints_render_and_tab_completes() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use super::super::party_keys::handle_key;

        let mut drawer = Drawer::new(Style::off());
        drawer.task_dir = "/repo".into();
        record_event(&mut drawer, &PartyEvent::Tool { call: None, text: "rg party_chat crates/common/tui".into() }, 100);
        record_event(&mut drawer, &PartyEvent::Tool { call: None, text: "read_file /repo/src/main.rs".into() }, 110);

        let lk = Look::new(Style::off());
        let (rows, _) = tail(&drawer.chat_entries, 100, 10, &lk);
        let joined = rows.join("\n");
        assert!(joined.contains("party_chat") && joined.contains("main.rs"), "tool run should show concise hints:\n{joined}");

        drawer.input.set("/re");
        let with_menu = drawer.frame(100, 24).text();
        assert!(with_menu.contains("COMMANDS") && with_menu.contains("/rename") && with_menu.contains("/resolve"), "{with_menu}");

        let mut next_id = 1;
        handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE), &mut drawer, &mut next_id);
        assert_eq!(drawer.input.text(), "/rename");
    }

    #[test]
    fn everything_pins_first_opens_via_e_and_slash_and_renders_party_tools_visibly() {
        use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
        use kael_turn::domain::party_event::{BoardTask, PartyCommand, PartyLine};
        use super::super::party::Screen;
        use super::super::party_keys::{handle_key, KeyOutcome};

        let mut drawer = Drawer::new(Style::off());
        drawer.task_dir = "/repo".into();
        drawer.screen = Screen::Board;
        drawer.draw(&PartyLine::Board {
            tasks: vec![
                BoardTask {
                    task: "t-urgent".into(),
                    title: "Urgent waiting".into(),
                    dir: "/repo".into(),
                    status: "waiting for you".into(),
                    group: "important".into(),
                    updated_ms: 200,
                    prompt: None,
                    summary: None,
                    question: None,
                    todos: Vec::new(),
                    workers: Vec::new(),
                    grill: None,
                    channel: None,
                },
                BoardTask {
                    task: EVERYTHING_KEY.into(),
                    title: "Everything".into(),
                    dir: "/repo".into(),
                    status: "ready for review".into(),
                    group: "important".into(),
                    updated_ms: 100,
                    prompt: None,
                    summary: None,
                    question: None,
                    todos: Vec::new(),
                    workers: Vec::new(),
                    grill: None,
                    channel: None,
                },
            ],
        });

        let ordered = drawer.ordered_tasks();
        assert_eq!(ordered[0].task, EVERYTHING_KEY, "Everything must pin above urgent tasks");
        let board = drawer.frame(120, 30).text();
        assert!(board.contains("★ Everything"), "board should mark Everything:\n{board}");

        let mut next_id = 1;
        let out = handle_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE), &mut drawer, &mut next_id);
        assert_eq!(out, KeyOutcome::Send(PartyCommand::Open { id: "c1".into(), task: EVERYTHING_KEY.into() }));

        drawer.screen = Screen::Chat;
        drawer.current_task = Some("t-urgent".into());
        drawer.input.set("/everything");
        let out2 = handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), &mut drawer, &mut next_id);
        assert_eq!(out2, KeyOutcome::Send(PartyCommand::Open { id: "c2".into(), task: EVERYTHING_KEY.into() }));

        record_event(&mut drawer, &PartyEvent::Tool { call: Some("c1".into()), text: "mcp__kael__party_start audit auth".into() }, 100);
        record_event(&mut drawer, &PartyEvent::ToolResult { call: Some("c1".into()), ok: false, exit: None, text: "cannot start another chat in Plan mode".into() }, 105);
        record_event(&mut drawer, &PartyEvent::Tool { call: None, text: "call_mcp_tool kael party_list".into() }, 110);
        assert!(
            !drawer.chat_entries.iter().any(|e| matches!(e, ChatEntry::ToolRun { .. })),
            "party_* tools must render as distinct tool steps, never folded into ToolRun: {:?}",
            drawer.chat_entries
        );
        assert!(
            drawer.chat_entries.iter().any(|e| matches!(e, ChatEntry::ToolError(text) if text.contains("Plan mode"))),
            "failed party_* tool call must render an error entry: {:?}",
            drawer.chat_entries
        );
        let lk = Look::new(Style::off());
        let (rows, _) = tail(&drawer.chat_entries, 100, 10, &lk);
        let rendered = rows.join("\n");
        assert!(rendered.contains("party start") && rendered.contains("party list") && rendered.contains("Plan mode"), "{rendered}");

        let mut empty_drawer = Drawer::new(Style::off());
        empty_drawer.screen = Screen::Board;
        let tiny = empty_drawer.frame(40, 10);
        assert_eq!(tiny.rows.len(), 10);
        for row in &tiny.rows {
            assert!(display_width(row) <= 40, "empty board overflowed 40 cols: {row:?}");
        }
        assert!(!super::super::party_board::preview_visible(&drawer, 60, 14), "no preview pane at 60x14");
        assert!(super::super::party_board::preview_visible(&drawer, 120, 30), "preview pane visible at 120x30");
    }

    #[test]
    fn left_rail_omits_resolved_unless_open_task_is_resolved() {
        use kael_turn::domain::party_event::{BoardTask, PartyLine};

        let mut drawer = Drawer::new(Style::off());
        let task = |key: &str, title: &str, group: &str| BoardTask {
            task: key.into(),
            title: title.into(),
            dir: "/repo".into(),
            status: if group == "resolved" { "resolved" } else { "ready for review" }.into(),
            group: group.into(),
            updated_ms: 100,
            prompt: None,
            summary: None,
            question: None,
            todos: Vec::new(),
            workers: Vec::new(),
            grill: None,
            channel: None,
        };
        drawer.draw(&PartyLine::Joined {
            task: "a1".into(),
            dir: "/repo".into(),
            mode: "edit".into(),
            first: 0,
            last: 0,
            terminals: 1,
            epoch: "e1".into(),
        });
        drawer.draw(&PartyLine::Board {
            tasks: vec![
                task("a1", "Active One", "important"),
                task("r1", "Resolved Hidden", "resolved"),
                task("r2", "Resolved Other", "resolved"),
            ],
        });

        let active_rail = drawer.frame(125, 30).text();
        assert!(!active_rail.contains("RESOLVED") && !active_rail.contains("Resolved Hidden"), "{active_rail}");

        drawer.current_task = Some("r1".into());
        let resolved_rail = drawer.frame(125, 30).text();
        assert!(resolved_rail.contains("RESOLVED") && resolved_rail.contains("Resolved Hidden"), "{resolved_rail}");
        assert!(!resolved_rail.contains("Resolved Other"), "rail shows only the open resolved task:\n{resolved_rail}");
    }

    #[test]
    fn working_line_shows_queued_count_and_clears_on_steered_or_next_turn() {
        let mut drawer = Drawer::new(Style::off());
        drawer.task_status = "working".into();
        let lk = Look::new(Style::off());
        let now = Instant::now();

        record_event(&mut drawer, &PartyEvent::User { text: "first".into() }, 100);
        record_event(&mut drawer, &PartyEvent::TurnStarted { turn: 1 }, 110);
        assert!(!working_line(&drawer, 100, now, &lk).contains("queued"));

        record_event(&mut drawer, &PartyEvent::User { text: "second".into() }, 120);
        assert!(working_line(&drawer, 100, now, &lk).contains("1 queued"));

        record_event(&mut drawer, &PartyEvent::User { text: "third".into() }, 130);
        assert!(working_line(&drawer, 100, now, &lk).contains("2 queued"));

        record_event(&mut drawer, &PartyEvent::Steered { text: "second".into() }, 140);
        assert!(working_line(&drawer, 100, now, &lk).contains("1 queued"));

        record_event(&mut drawer, &PartyEvent::TurnEnded { turn: 1, status: "answered".into(), text: "ok".into() }, 150);
        record_event(&mut drawer, &PartyEvent::TurnStarted { turn: 2 }, 160);
        assert!(!working_line(&drawer, 100, now, &lk).contains("queued"));
    }
}
