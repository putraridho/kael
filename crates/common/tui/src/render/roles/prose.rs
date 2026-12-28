//! What the model says: narration, reasoning and the answer.
//!
//! Every block sits in the speaker column ([`look::gutter`]): the answer under the model's
//! short name (`opus`, `codex`), narration and reasoning under an empty gutter in secondary
//! ink, so they stay legible while the answer reads first.

use crate::render::{display_width, truncate_to_width};
use crate::render::width::clean;
use crate::render::look::{self, Look, GUTTER};
use crate::render::style::Style;
use crate::render::width::clamp_width;
use crate::render::wrap::wrap_to_width;

/// The name a model speaks under in the left column: the Claude family (`opus`, `sonnet`,
/// `haiku`) when the model says it, else the provider (`codex`, `grok`; `agy` for
/// antigravity), cut to fit the column.
pub fn speaker_name(provider: &str, model: &str) -> String {
    let model = model.to_ascii_lowercase();
    if let Some(family) = ["opus", "sonnet", "haiku"].into_iter().find(|f| model.contains(f)) {
        return family.to_string();
    }
    let name = match provider.trim() {
        "antigravity" | "gemini" => "agy",
        "opencode-go" => "go",
        p => p,
    };
    name.chars().take(GUTTER - 1).collect()
}

/// The speaker for a working label (`codex · gpt-6.1-sol`, as the route sets it); empty while
/// no route is known yet (`thinking`).
pub fn speaker_from_label(label: &str) -> String {
    match label.split_once(" · ") {
        Some((provider, model)) => speaker_name(provider, model),
        None if label == "thinking" || label.trim().is_empty() => String::new(),
        None => speaker_name(label, ""),
    }
}

/// What the model says between tool calls: secondary ink under an empty speaker column, so
/// it stays legible without competing with the answer that follows.
pub fn narration(text: &str, style: Style, width: usize) -> String {
    let width = look::prose_width(clamp_width(width));
    let lk = Look::new(style);
    let mut rows = Vec::new();
    for line in clean(text).trim().lines() {
        for part in wrap_to_width(line, width.saturating_sub(GUTTER)) {
            rows.push(lk.secondary(&part));
        }
    }
    look::gutter("", &rows, width, &lk).join("\n")
}

/// The word reasoning is shown under.
const THOUGHT: &str = "thought";

/// The rule reasoning hangs from, so a long thought reads as one aside.
const THOUGHT_RULE: &str = "│ ";

/// The most rows one line of reasoning wraps to; the last row shown ends with `…`.
pub const THOUGHT_LINE_ROWS: usize = 5;

/// A reasoning summary's title (`**Inspecting the renderer**`, as Codex writes them), if the
/// line is one.
fn thought_title(line: &str) -> Option<&str> {
    let title = line.trim().strip_prefix("**")?.strip_suffix("**")?.trim();
    (!title.is_empty() && !title.contains("**")).then_some(title)
}

/// The model's reasoning in full, when asked for (`/thinking on`; otherwise its latest line
/// is on the working row and the turn's closing row counts it): `thought` under an empty
/// speaker column, the summary's title beside it when there is one, then every line secondary
/// italic behind a faint rule (a line wrapping past [`THOUGHT_LINE_ROWS`] rows is cut there),
/// paragraphs kept apart. Markdown bold markers are dropped.
pub fn thinking_block(text: &str, style: Style, width: usize) -> String {
    let width = look::prose_width(clamp_width(width));
    let lk = Look::new(style);
    let cleaned = clean(text);
    let mut source: Vec<&str> = cleaned.trim().lines().map(str::trim).collect();
    let title = source.first().and_then(|l| thought_title(l)).map(str::to_string);
    if title.is_some() {
        source.remove(0);
    }
    let mut header = lk.faint(THOUGHT);
    if let Some(title) = &title {
        header.push_str(&lk.faint(" · "));
        header.push_str(&lk.secondary(title));
    }
    let mut rows = vec![header];
    let rule = lk.rule_ink(THOUGHT_RULE);
    let bare_rule = lk.rule_ink(THOUGHT_RULE.trim_end());
    let body = width.saturating_sub(GUTTER + display_width(THOUGHT_RULE));
    let mut gap = false;
    for line in source.into_iter().skip_while(|l| l.is_empty()) {
        if line.is_empty() {
            gap = true;
            continue;
        }
        if std::mem::take(&mut gap) {
            rows.push(bare_rule.clone());
        }
        let mut parts = wrap_to_width(&line.replace("**", ""), body);
        if parts.len() > THOUGHT_LINE_ROWS {
            parts.truncate(THOUGHT_LINE_ROWS);
            if let Some(last) = parts.last_mut() {
                *last = truncate_to_width(&format!("{last}…"), body);
            }
        }
        for part in parts {
            rows.push(format!("{rule}{}", lk.secondary(&style.italic(&part))));
        }
    }
    look::gutter("", &rows, usize::MAX / 2, &lk).join("\n")
}

/// The answer on the interactive screen: set apart by a blank line, with the model that wrote
/// it (`speaker`, may be empty) in the left column. `laid_out` is the answer already laid out
/// to `width - GUTTER` columns.
pub fn answer_panel(laid_out: &str, speaker: &str, style: Style, width: usize) -> String {
    let lk = Look::new(style);
    let rows: Vec<String> = laid_out.trim_end_matches('\n').split('\n').enumerate().map(|(i, l)| answer_row(i, l, speaker, width, &lk)).collect();
    format!("\n{}", rows.join("\n"))
}

/// Row `index` of [`answer_panel`]'s body (after its blank line): the laid-out `line` behind
/// the speaker column, which only the first row fills.
pub fn answer_row(index: usize, line: &str, speaker: &str, width: usize, lk: &Look) -> String {
    let mut row = look::gutter_row(if index == 0 { speaker } else { "" }, line, clamp_width(width), lk);
    row.truncate(row.trim_end().len());
    row
}

/// The answer: laid out text, set apart by a blank line above it and indented `margin`
/// columns so it lines up with the rows around it.
pub fn answer_block(laid_out: &str, margin: usize) -> String {
    let pad = " ".repeat(margin);
    let body: Vec<String> = laid_out.trim_end_matches('\n').split('\n').map(|l| if l.is_empty() { String::new() } else { format!("{pad}{l}") }).collect();
    format!("\n{}", body.join("\n"))
}
