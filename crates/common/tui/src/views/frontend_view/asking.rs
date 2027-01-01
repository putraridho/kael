//! The model's questions (`AskUserQuestion`): the same amber rule as an approval, then the
//! question, its numbered choices (with `[x]` boxes for a multiple choice) and an "Other" row
//! that takes free text.

use kael_shared::domain::kbd::cap;
use super::elicitation::input_rows;
use super::squeeze::{tightest, Tight};
use super::{approval::choice, theme::Theme, CARD_INPUT_ROWS};
use crate::app::screen_state::Asking;
use crate::render::look::{decide_rule, keys, Look};
use crate::render::{truncate_to_width, wrap_to_width};
use kael_approval::domain::visible_text::visible;

/// What the "Other" row says.
const OTHER: &str = "Other…";

pub(super) fn card(a: &Asking, width: usize, budget: usize, th: &Theme) -> (Vec<String>, Option<(usize, usize)>) {
    let lk = Look::new(th.0);
    tightest(budget, CARD_INPUT_ROWS, |t| card_in(a, width, t, th, &lk), |(rows, _)| rows.len())
}

/// The keys of a card only Enter answers.
pub(super) fn desk_keys(a: &Asking, width: usize, lk: &Look) -> String {
    let numbers = format!("1-{} {up_down}", a.question().options.len(), up_down = cap::UP_DOWN);
    keys(&[(&numbers, "move"), (cap::ENTER, "choose"), ("a-z", "write a message")], width, lk)
}

/// The text of one row: its number, the box of a multiple choice and the label.
fn row_text(a: &Asking, i: usize, label: &str) -> String {
    let boxed = if a.question().multi_select { format!("[{}] ", if a.is_on(i) { "x" } else { " " }) } else { String::new() };
    format!("{} {boxed}{label}", i + 1)
}

fn card_in(a: &Asking, width: usize, t: Tight, th: &Theme, lk: &Look) -> (Vec<String>, Option<(usize, usize)>) {
    let inner = width.saturating_sub(2).max(2);
    let q = a.question();
    let position = if a.request.questions.len() > 1 { format!("{}/{}", a.at + 1, a.request.questions.len()) } else { String::new() };
    let title = if q.header.trim().is_empty() { "Question".to_string() } else { visible(&q.header) };
    let mut rows = vec![decide_rule(&title, &position, width, lk)];
    if t.spaced {
        rows.push(String::new());
    }
    let body: Vec<String> = q.text.lines().flat_map(|l| wrap_to_width(&visible(l), inner)).collect();
    let shown = body.len().min(t.body.max(1));
    rows.extend(body.iter().take(shown).enumerate().map(|(i, l)| {
        let cut = match body.len() - shown {
            left if left > 0 && i + 1 == shown => format!(" … +{left} line{}", if left == 1 { "" } else { "s" }),
            _ => String::new(),
        };
        lk.ink(&format!("{}{cut}", truncate_to_width(l, inner.saturating_sub(cut.chars().count()))))
    }));
    if t.spaced {
        rows.push(String::new());
    }
    for (i, option) in q.options.iter().enumerate() {
        rows.push(choice(&row_text(a, i, &visible(&option.label)), a.cursor == i, width, th));
        let description = visible(&option.description);
        if !description.is_empty() {
            let lines = wrap_to_width(&description, inner.saturating_sub(6).max(1));
            rows.extend(t.aside(lines.iter().map(|l| truncate_to_width(&format!("      {}", lk.secondary(l)), width)).collect(), width));
        }
    }
    let other = a.other_row();
    let typed = if a.other.is_empty() { String::new() } else { format!(": {}", visible(&a.other)) };
    if q.allow_other {
        rows.push(choice(&row_text(a, other, &format!("{OTHER}{typed}")), a.cursor == other, width, th));
    }
    let mut cursor = None;
    if a.typing {
        let (text, at) = a.editor.layout(inner.saturating_sub(1));
        let start = at.0.saturating_sub(2);
        cursor = Some((rows.len() + at.0 - start, at.1 + 2));
        let shown: Vec<String> = text.iter().skip(start).take(3).map(|l| visible(l)).collect();
        rows.extend(input_rows(&shown, width, true, lk));
        if t.keys {
            rows.push(keys(&[(cap::ENTER, "use this text"), (cap::ESC, "back")], width, lk));
        }
    } else if t.keys && !a.enter_only {
        let pairs: &[(&str, &str)] = if q.multi_select {
            &[("1-9", "toggle"), (cap::SPACE, "toggle"), (cap::UP_DOWN, "move"), (cap::ENTER, "send"), (cap::ESC, "skip")]
        } else {
            &[("1-9", "choose"), (cap::UP_DOWN, "move"), (cap::ENTER, "choose"), (cap::ESC, "skip")]
        };
        rows.push(keys(pairs, width, lk));
    }
    (rows, cursor)
}
