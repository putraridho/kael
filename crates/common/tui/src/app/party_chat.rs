//! Full-screen Flashboard chat screen renderer for `kael party`.

use kael_turn::domain::party_event::PartyEvent;

use super::party::{Drawer, OpenQuestion};
use super::party_board::{join_footer, status_label, status_role};
use crate::render::look::{self, Look, Role};
use crate::render::width::{clean, display_width, spread, truncate_to_width};
use crate::render::wrap_to_width;

const TOO_SMALL_MSG: &str = "Terminal too small (need 40×10)\nResize window or press q to quit\n";
const MIN_COLS: usize = 40;
const MIN_ROWS: usize = 10;
const GUTTER_W: usize = 8;

/// One structured item in the interactive full-screen chat transcript.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ChatEntry {
    User(String),
    Answer { id: u64, speaker: String, text: String },
    Meta(String),
    Warn(String),
    Error(String),
}

fn short_speaker(model: Option<&str>, provider: Option<&str>) -> String {
    if let Some(m) = model.filter(|s| !s.is_empty()) {
        for tag in ["opus", "sonnet", "haiku", "neon", "hydrogen", "carbon", "helium", "codex", "grok", "deepseek"] {
            if m.to_ascii_lowercase().contains(tag) {
                return tag.to_string();
            }
        }
        let last = m.rsplit(['/', ' ']).next().unwrap_or(m);
        return truncate_to_width(last, 6);
    }
    provider.filter(|s| !s.is_empty()).map(|p| truncate_to_width(p, 6)).unwrap_or_else(|| "kael".into())
}

/// Updates the structured chat transcript and live header metadata from a cleaned event.
pub(super) fn record_event(drawer: &mut Drawer, event: &PartyEvent) {
    match event {
        PartyEvent::User { text } => {
            drawer.chat_scroll = 0;
            drawer.chat_entries.push(ChatEntry::User(text.clone()));
        }
        PartyEvent::Route { text, provider, model } => {
            drawer.last_speaker = short_speaker(model.as_deref(), provider.as_deref());
            drawer.chat_entries.push(ChatEntry::Meta(text.clone()));
        }
        PartyEvent::TextDelta { answer, text } => {
            if let Some(ChatEntry::Answer { id, text: body, .. }) = drawer.chat_entries.last_mut() {
                if id == answer {
                    body.push_str(text);
                    return;
                }
            }
            drawer.chat_entries.push(ChatEntry::Answer {
                id: *answer,
                speaker: drawer.last_speaker.clone(),
                text: text.clone(),
            });
        }
        PartyEvent::Text { answer, text } => {
            if let Some(ChatEntry::Answer { id, text: body, .. }) = drawer.chat_entries.last_mut() {
                if id == answer {
                    *body = text.clone();
                    return;
                }
            }
            drawer.chat_entries.push(ChatEntry::Answer {
                id: *answer,
                speaker: drawer.last_speaker.clone(),
                text: text.clone(),
            });
        }
        PartyEvent::Status { status } => {
            drawer.task_status = status.clone();
        }
        PartyEvent::Terminals { count } => {
            drawer.task_terminals = *count;
        }
        PartyEvent::Question { .. } | PartyEvent::TurnStarted { .. } | PartyEvent::Todos { .. } => {}
        PartyEvent::Answered { id, choice, by } => {
            drawer.chat_entries.push(ChatEntry::Meta(format!("✓ answered [{id}]: {choice} ({by})")));
        }
        PartyEvent::QuestionWithdrawn { id } => {
            drawer.chat_entries.push(ChatEntry::Meta(format!("question withdrawn [{id}]")));
        }
        PartyEvent::Thinking { text } => {
            let first = text.lines().next().unwrap_or_default().trim();
            if !first.is_empty() {
                drawer.chat_entries.push(ChatEntry::Meta(format!("thinking: {first}")));
            }
        }
        PartyEvent::Tool { text, .. } => {
            drawer.chat_entries.push(ChatEntry::Meta(format!("· {text}")));
        }
        PartyEvent::Edit { path, removed, added, .. } => {
            drawer.chat_entries.push(ChatEntry::Meta(format!("· edit {path} (-{} +{})", removed.len(), added.len())));
        }
        PartyEvent::ToolResult { ok: false, text, .. } => {
            drawer.chat_entries.push(ChatEntry::Error(format!("✗ {}", text.lines().next().unwrap_or_default())));
        }
        PartyEvent::ToolResult { .. } => {}
        PartyEvent::Hint { text } | PartyEvent::Note { text } => {
            drawer.chat_entries.push(ChatEntry::Meta(text.lines().next().unwrap_or_default().to_string()));
        }
        PartyEvent::Failover { text, answer: Some(_), .. } => {
            drawer.chat_entries.push(ChatEntry::Warn(format!("{text} (taken back)")));
        }
        PartyEvent::Failover { text, .. } => {
            drawer.chat_entries.push(ChatEntry::Warn(text.clone()));
        }
        PartyEvent::Moved { text, .. } => {
            drawer.chat_entries.push(ChatEntry::Warn(format!("→ {text}")));
        }
        PartyEvent::SubAgent { agent_id, nickname, state, .. } => {
            drawer.chat_entries.push(ChatEntry::Meta(format!("· agent {} {state}", nickname.as_deref().unwrap_or(agent_id))));
        }
        PartyEvent::BackgroundGroup { command, .. } => {
            drawer.chat_entries.push(ChatEntry::Meta(format!("· left running: {command}")));
        }
        PartyEvent::Steered { text } => {
            drawer.chat_entries.push(ChatEntry::Meta(format!("(added to the turn: {text})")));
        }
        PartyEvent::TurnEnded { status, .. } if status == "answered" => {}
        PartyEvent::TurnEnded { status, text, .. } => {
            let status_s = status.replace('_', " ");
            let why = text.lines().next().unwrap_or_default();
            let msg = if why.is_empty() { format!("turn {status_s}") } else { format!("turn {status_s}: {why}") };
            if matches!(status.as_str(), "failed" | "no_route") {
                drawer.chat_entries.push(ChatEntry::Error(msg));
            } else {
                drawer.chat_entries.push(ChatEntry::Meta(msg));
            }
        }
    }
}

fn task_title(drawer: &Drawer) -> String {
    if let Some(key) = drawer.current_task.as_deref() {
        if let Some(row) = drawer.board.iter().find(|t| t.task == key) {
            if !row.title.is_empty() {
                return clean(&row.title).into_owned();
            }
        }
        return clean(key).into_owned();
    }
    if !drawer.task_dir.is_empty() {
        return clean(&drawer.task_dir).into_owned();
    }
    "New task".into()
}

fn effective_status(drawer: &Drawer) -> &str {
    if !drawer.open_questions.is_empty() {
        return "waiting for you";
    }
    if !drawer.task_status.is_empty() {
        return &drawer.task_status;
    }
    if let Some(key) = drawer.current_task.as_deref() {
        if let Some(row) = drawer.board.iter().find(|t| t.task == key) {
            return &row.status;
        }
    }
    ""
}

fn render_chat_top(drawer: &Drawer, width: usize, lk: &Look) -> Vec<String> {
    let mut right_parts = Vec::new();
    let status = effective_status(drawer);
    if !status.is_empty() {
        let label = status_label(status);
        right_parts.push(lk.paint(status_role(status), &label));
    }
    if drawer.task_terminals > 1 {
        right_parts.push(lk.faint(&format!("{} terms", drawer.task_terminals)));
    }
    if !drawer.task_mode.is_empty() {
        right_parts.push(lk.faint(&drawer.task_mode));
    }
    let sep = lk.rule_ink(" · ");
    let right = right_parts.join(&sep);
    let right_w = display_width(&right);
    let prefix = if width < 60 { "PARTY › " } else { "KAEL PARTY › " };
    let title_budget = width.saturating_sub(display_width(prefix) + right_w + 2);
    let title = truncate_to_width(&task_title(drawer), title_budget);
    let left = format!("{}{}", lk.strong(prefix), lk.ink(&title));
    vec![spread(&left, &right, width), lk.rule_ink(&look::rule(width))]
}

fn format_gutter_block(speaker: &str, text: &str, speaker_role: Role, body_role: Role, width: usize, lk: &Look) -> Vec<String> {
    let use_gutter = width >= 60;
    let body_w = if use_gutter { width.saturating_sub(GUTTER_W).max(16) } else { width.saturating_sub(2).max(16) };
    let mut out = Vec::new();
    let mut first = true;
    for raw in text.lines() {
        let wrapped = if raw.is_empty() { vec![String::new()] } else { wrap_to_width(raw, body_w) };
        for piece in wrapped {
            if use_gutter {
                let tag = if first { lk.paint(speaker_role, &format!("{speaker:>6}  ")) } else { "        ".to_string() };
                out.push(format!("{tag}{}", lk.paint(body_role, &piece)));
            } else if first {
                out.push(format!("{} {}", lk.paint(speaker_role, &format!("{speaker}:")), lk.paint(body_role, &piece)));
            } else {
                out.push(format!("  {}", lk.paint(body_role, &piece)));
            }
            first = false;
        }
    }
    if out.is_empty() {
        let tag = if use_gutter { lk.paint(speaker_role, &format!("{speaker:>6}  ")) } else { lk.paint(speaker_role, speaker) };
        out.push(tag);
    }
    out
}

fn render_entries(entries: &[ChatEntry], width: usize, lk: &Look) -> Vec<String> {
    if entries.is_empty() {
        return vec![
            String::new(),
            truncate_to_width(&lk.secondary("  No messages yet — type below to start a turn"), width),
            truncate_to_width(&lk.faint("  Ctrl-B opens the board · /quit leaves without stopping tasks"), width),
        ];
    }
    let indent = if width >= 60 { "        " } else { "  " };
    let meta_w = width.saturating_sub(indent.len()).max(16);
    let mut lines = Vec::new();
    for (idx, entry) in entries.iter().enumerate() {
        match entry {
            ChatEntry::User(text) => {
                if idx > 0 {
                    lines.push(String::new());
                }
                lines.extend(format_gutter_block("you", text, Role::Ink, Role::Ink, width, lk));
            }
            ChatEntry::Answer { speaker, text, .. } => {
                if matches!(entries.get(idx.wrapping_sub(1)), Some(ChatEntry::User(_))) {
                    lines.push(String::new());
                }
                lines.extend(format_gutter_block(speaker, text, Role::Faint, Role::Secondary, width, lk));
            }
            ChatEntry::Meta(text) => {
                let fit = truncate_to_width(text, meta_w);
                lines.push(format!("{indent}{}", lk.faint(&fit)));
            }
            ChatEntry::Warn(text) => {
                for piece in wrap_to_width(text, meta_w) {
                    lines.push(format!("{indent}{}", lk.decide(&piece)));
                }
            }
            ChatEntry::Error(text) => {
                for piece in wrap_to_width(text, meta_w) {
                    lines.push(format!("{indent}{}", lk.alert(&piece)));
                }
            }
        }
    }
    lines
}

fn render_question_card(q: &OpenQuestion, more: usize, width: usize, lk: &Look) -> Vec<String> {
    let inner = width.saturating_sub(4).max(16);
    let extra = if more > 0 { format!(" (+{more} more)") } else { String::new() };
    let title = truncate_to_width(&format!("● [{}] {}:{}", clean(&q.id), q.ask, extra), inner.saturating_sub(2));
    let fill = inner.saturating_sub(display_width(&title) + 1);
    let top = lk.decide(&format!("╭─ {title} {}╮", "─".repeat(fill)));
    let bar = lk.decide("│");
    let mut lines = vec![top];
    let head = format!("[{}] {}: {}", clean(&q.id), q.ask, q.summary);
    for piece in wrap_to_width(&head, inner).into_iter().take(3) {
        let pad = inner.saturating_sub(display_width(&piece));
        lines.push(format!("{bar} {}{} {bar}", lk.ink(&piece), " ".repeat(pad)));
    }
    let choices_row = q
        .choices
        .iter()
        .enumerate()
        .map(|(i, c)| format!("{}. {}", i + 1, clean(c)))
        .collect::<Vec<_>>()
        .join("   ");
    for piece in wrap_to_width(&choices_row, inner).into_iter().take(2) {
        let pad = inner.saturating_sub(display_width(&piece));
        lines.push(format!("{bar} {}{} {bar}", lk.secondary(&piece), " ".repeat(pad)));
    }
    let hint = match q.choices.len() {
        0 => "/answer <choice>".to_string(),
        1 => "press 1 or /answer <choice>".to_string(),
        n @ 2..=9 => format!("press 1..{n} or /answer <choice>"),
        _ => "press 1..9 or /answer <choice>".to_string(),
    };
    let hint_fit = truncate_to_width(&hint, inner);
    let pad = inner.saturating_sub(display_width(&hint_fit));
    lines.push(format!("{bar} {}{} {bar}", lk.faint(&hint_fit), " ".repeat(pad)));
    lines.push(lk.decide(&format!("╰{}╯", "─".repeat(inner + 2))));
    lines
}

fn render_composer_and_footer(drawer: &Drawer, chat_input: &str, width: usize, lk: &Look) -> Vec<String> {
    let rule = lk.rule_ink(&look::rule(width));
    let prompt_line = if chat_input.is_empty() && lk.style.enabled {
        let placeholder = if drawer.open_questions.is_empty() {
            "Type a message…"
        } else {
            "Press 1..N to answer, or type a message…"
        };
        format!("{} {}", lk.strong("›"), lk.faint(&truncate_to_width(placeholder, width.saturating_sub(2))))
    } else {
        let cleaned = clean(chat_input);
        let (visible, _) = look::in_view(&cleaned, &cleaned, width.saturating_sub(2).max(10));
        format!("{} {visible}", lk.strong("›"))
    };
    let footer = if width < 72 {
        join_footer(&[("Ctrl-B", "board"), ("Esc", "stop"), ("PgUp/Dn", ""), ("/quit", "")], width, lk)
    } else if drawer.open_questions.is_empty() {
        join_footer(
            &[("Ctrl-B", "board"), ("Esc", "stop"), ("PgUp/Dn", "scroll"), ("/quit", "leave")],
            width,
            lk,
        )
    } else {
        join_footer(
            &[("1..N", "answer"), ("Ctrl-B", "board"), ("Esc", "stop"), ("/quit", "leave")],
            width,
            lk,
        )
    };
    vec![rule.clone(), prompt_line, rule, footer]
}

/// Renders one complete full-screen Chat frame sized exactly to `(width, height)`.
pub(super) fn render_chat_at(drawer: &Drawer, chat_input: &str, width: usize, height: usize) -> String {
    if width < MIN_COLS || height < MIN_ROWS {
        return TOO_SMALL_MSG.to_string();
    }
    let lk = Look::new(drawer.style);
    let top = render_chat_top(drawer, width, &lk);
    let card = drawer
        .open_questions
        .first()
        .map(|q| render_question_card(q, drawer.open_questions.len().saturating_sub(1), width, &lk))
        .unwrap_or_default();
    let bottom = render_composer_and_footer(drawer, chat_input, width, &lk);
    let chrome = top.len() + card.len() + bottom.len();
    let body_budget = height.saturating_sub(chrome).max(1);

    let all_lines = render_entries(&drawer.chat_entries, width, &lk);
    let max_scroll = all_lines.len().saturating_sub(body_budget);
    let scroll = drawer.chat_scroll.min(max_scroll);
    let end = all_lines.len().saturating_sub(scroll);
    let start = end.saturating_sub(body_budget);
    let mut body = all_lines[start..end].to_vec();
    if start > 0 && !body.is_empty() {
        body[0] = lk.faint(&format!("  ↑ {start} earlier lines"));
    }
    if scroll > 0 && body.len() > 1 {
        let last = body.len() - 1;
        body[last] = lk.decide(&format!("  ↓ {scroll} newer lines · End to follow"));
    }
    while body.len() < body_budget {
        body.push(String::new());
    }

    let mut out = String::new();
    for line in top.into_iter().chain(body).chain(card).chain(bottom) {
        out.push_str(&line);
        out.push('\n');
    }
    out
}
