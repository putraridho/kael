//! A server question uses its own form, never the permission mode's approval card.
//!
//! The form opens under the same amber rule as an approval (`── LUNAGRAPH NEEDS YOUR INPUT ──`).
//! Each field is a label in faint spaced capitals over a `›` input line on an underline: the
//! underline is ink while the field is being typed in, the empty colour otherwise.

use kael_shared::domain::kbd::{cap, text};
use super::squeeze::{tightest, Tight};
use super::{approval::choice, theme::Theme, CARD_INPUT_ROWS};
use crate::render::look::decide_rule;
use crate::app::screen_state::Elicitation;
use crate::render::look::{caps, keys, rule, Look};
use crate::render::{truncate_to_width, wrap_to_width};
use kael_approval::domain::visible_text::visible;
use kael_backend::{ElicitationKind, FieldKind};

/// A field's label: faint spaced capitals, with `detail` (may be empty) after it.
fn label(title: &str, detail: &str, width: usize, lk: &Look) -> String {
    let text = if detail.is_empty() { caps(title) } else { format!("{}  {}", caps(title), caps(detail)) };
    truncate_to_width(&lk.faint(&text), width)
}

/// A field's input rows: `› first line`, continuation lines under it, then the underline.
pub(super) fn input_rows(lines: &[String], width: usize, focused: bool, lk: &Look) -> Vec<String> {
    let mut rows: Vec<String> = lines
        .iter()
        .enumerate()
        .map(|(i, l)| truncate_to_width(&format!("{} {l}", if i == 0 { lk.ink("›") } else { " ".to_string() }), width))
        .collect();
    if rows.is_empty() {
        rows.push(lk.ink("›"));
    }
    rows.push(if focused { lk.ink(&rule(width)) } else { lk.empty(&rule(width)) });
    rows
}

/// The form within `budget` rows: a taller one keeps its title rule (which server asks), the
/// start of the message, the field being typed in and the choices (see [`super::squeeze`]).
pub(super) fn card(e: &Elicitation, width: usize, budget: usize, th: &Theme) -> (Vec<String>, Option<(usize, usize)>) {
    let lk = Look::new(th.0);
    tightest(budget, CARD_INPUT_ROWS, |t| card_in(e, width, t, th, &lk), |(rows, _)| rows.len())
}

fn card_in(e: &Elicitation, width: usize, t: Tight, th: &Theme, lk: &Look) -> (Vec<String>, Option<(usize, usize)>) {
    let inner = width.saturating_sub(2).max(2);
    let mut rows = vec![decide_rule(&format!("{} needs your input", visible(&e.request.server)), "", width, lk)];
    if t.spaced {
        rows.push(String::new());
    }
    let mut body = Vec::new();
    for line in e.request.message.split('\n') { body.extend(wrap_to_width(&visible(line), inner).into_iter().map(|l| lk.ink(&l))); }
    match &e.request.kind {
        ElicitationKind::Url(url) => {
            body.extend(wrap_to_width(&format!("Open this URL in your browser: {}", visible(url)), inner).into_iter().map(|l| lk.ink(&l)));
            body.extend(wrap_to_width("Choose Send answer to acknowledge the request. Complete the action in your browser.", inner).into_iter().map(|l| lk.secondary(&l)));
        }
        ElicitationKind::Unsupported(reason) => body.extend(wrap_to_width(&visible(reason), inner).into_iter().map(|l| lk.secondary(&l))),
        _ => {},
    }
    if !e.editing() {
        for (field, value) in e.fields().iter().zip(&e.values) {
            if value.is_empty() && !field.required {
                continue;
            }
            let display = match &field.kind {
                FieldKind::MultiChoice { choices, .. } => {
                    let labels: Vec<&str> = value
                        .split_whitespace()
                        .filter_map(|w| w.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).and_then(|i| choices.get(i)))
                        .map(|c| c.label.as_str())
                        .collect();
                    if labels.is_empty() { value.clone() } else { labels.join(", ") }
                }
                _ => field
                    .options()
                    .into_iter()
                    .find(|(v, _)| v == value)
                    .map(|(_, l)| l)
                    .unwrap_or_else(|| value.clone()),
            };
            let summary = format!("{}: {}", visible(&field.title), visible(&display));
            body.extend(wrap_to_width(&summary, inner).into_iter().map(|l| lk.secondary(&l)));
        }
    }
    let window = CARD_INPUT_ROWS.min(t.body).max(1);
    let first = e.scroll.min(body.len().saturating_sub(window));
    for line in body.iter().skip(first).take(window) { rows.push(truncate_to_width(line, width)); }
    if body.len() > window {
        rows.push(truncate_to_width(&lk.faint(text!(cap::PAGE_UP, "/", cap::PAGE_DOWN, " to read the rest")), width));
    }
    let mut cursor = None;
    if t.spaced {
        rows.push(String::new());
    }
    if e.editing() {
        let field = &e.fields()[e.field];
        let required = if field.required { "required" } else { "optional · leave blank to omit" };
        let detail = format!("{}/{} · {required}", e.field + 1, e.fields().len());
        rows.push(label(&visible(&field.title), &detail, width, lk));
        rows.extend(t.aside(wrap_to_width(&visible(&field.description), inner).iter().map(|l| lk.ink(l)).collect(), width));
        let options = field.options();
        if !options.is_empty() {
            let current = e.editor.text();
            let list = options.iter().enumerate().map(|(i, (value, label))| {
                let on = value == current;
                let text = truncate_to_width(&format!("{} {}. {}", if on { "›" } else { " " }, i + 1, visible(label)), width);
                if on { lk.ink(&text) } else { lk.secondary(&text) }
            }).collect();
            rows.extend(t.aside(list, width));
        }
        let hint = match &field.kind {
            FieldKind::Boolean | FieldKind::Choice(_) | FieldKind::LabeledChoice(_) => text!(cap::UP_DOWN, " or a number to choose").into(),
            FieldKind::MultiChoice { choices, .. } => format!("{} · enter numbers separated by spaces", choices.iter().enumerate().map(|(i, c)| format!("{}: {}", i + 1, visible(&c.label))).collect::<Vec<_>>().join(" / ")),
            FieldKind::Number => "Enter a number".into(), FieldKind::Integer => "Enter a whole number".into(),
            FieldKind::Text => String::new(),
        };
        rows.extend(t.aside(wrap_to_width(&hint, inner).iter().map(|l| lk.faint(l)).collect(), width));
        let (text, at) = e.editor.layout(inner.saturating_sub(1));
        let start = at.0.saturating_sub(2);
        cursor = Some((rows.len() + at.0 - start, at.1 + 2));
        let shown: Vec<String> = text.iter().skip(start).take(3).map(|l| visible(l)).collect();
        rows.extend(input_rows(&shown, width, true, lk));
        if let Some(error) = &e.error { rows.push(truncate_to_width(&lk.alert(error), width)); }
        if t.keys { rows.push(keys(&[(cap::ENTER, "next"), (cap::SHIFT_TAB, "back"), (cap::ESC, "cancel")], width, lk)); }
    } else {
        for (i, l) in e.choices().iter().enumerate() { rows.push(choice(l, i == e.selected, width, th)); }
        if t.keys { rows.push(keys(&[(cap::UP_DOWN, "move"), (cap::ENTER, "confirm"), (cap::SHIFT_TAB, "edit"), (cap::ESC, "cancel")], width, lk)); }
    }
    (rows, cursor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{display_width, ColorDepth, Style};

    fn plain() -> Look {
        Look::with(Style::off(), ColorDepth::TrueColor, crate::render::look::DARK)
    }

    #[test]
    fn a_field_is_a_faint_label_over_a_prompt_on_an_underline() {
        assert_eq!(label("Branch name", "1/2 · required", 40, &plain()), "BRANCH NAME  1/2 · REQUIRED");
        let rows = input_rows(&["main".into()], 10, false, &plain());
        assert_eq!(rows, vec!["› main".to_string(), "──────────".to_string()]);
        let on = Look::with(Style::on(), ColorDepth::TrueColor, crate::render::look::DARK);
        assert!(label("x", "", 10, &on).contains("38;2;138;132;120"), "faint");
        let focused = input_rows(&[], 6, true, &on);
        assert!(focused[1].contains("38;2;242;239;232"), "ink underline while typing: {focused:?}");
        assert!(input_rows(&["x".repeat(30)], 8, false, &plain()).iter().all(|r| display_width(r) <= 8));
    }
}
