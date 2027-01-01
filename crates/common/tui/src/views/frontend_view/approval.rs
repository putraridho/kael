//! The cards that take the input box's place: a tool's approval and yes/no questions.
//!
//! A card opens under an amber rule with its title set into it (`── ALLOW THIS COMMAND? ───`),
//! shows what the answer approves, then its choices on one row as keycaps
//! (`▸ [y] Allow once   [a] Always for …   [n] No, and say why`): `▸` and ink on the selected
//! one, the rest secondary. No raised band and no bar: amber means the person decides.

use kael_shared::domain::kbd::cap;
use kael_approval::domain::mode::Mode;
use super::theme::Theme;
use super::squeeze::{tightest, Tight};
use super::CARD_INPUT_ROWS;
use crate::input::line_editor::approval::AnswerKey;
use crate::render::look::{self, decide_rule, keys, marker, Look};
use crate::render::{display_width, truncate_to_width, wrap_to_width};

/// How far the card's body sits in from the rule.
const INDENT: &str = "  ";
/// The gap between choices on one row (an unselected choice's empty marker adds two more).
const CHOICE_GAP: &str = "    ";

/// One choice in a vertical list (a form's answers): `▸ Send answer` in ink when selected,
/// secondary otherwise.
pub(super) fn choice(label: &str, selected: bool, width: usize, th: &Theme) -> String {
    look::list_row(selected, label, width, &Look::new(th.0))
}

/// The title of an approval card, shared with the console's question.
pub(super) use crate::render::permissions::approval_title;

/// One choice as it sits in the row: the marker, the keycap, the label.
struct Choice<'a> {
    key: &'a str,
    label: String,
    selected: bool,
}

/// The choices on one row, `▸ [y] Allow once   [a] Always …   [n] No`, or one per row when
/// they do not fit side by side. Every row is cut to `width`.
fn choice_rows(choices: &[Choice], width: usize, lk: &Look) -> Vec<String> {
    let piece = |c: &Choice| {
        let label = if c.selected { lk.ink(&c.label) } else { lk.secondary(&c.label) };
        let mark = if c.selected { lk.ink(marker(true)) } else { marker(false).to_string() };
        format!("{mark}{} {label}", lk.keycap(c.key))
    };
    let pieces: Vec<String> = choices.iter().map(piece).collect();
    for gap in [CHOICE_GAP, "  "] {
        let one = format!("{INDENT}{}", pieces.join(gap));
        if display_width(&one) <= width {
            return vec![truncate_to_width(&one, width)];
        }
    }
    pieces.iter().map(|p| truncate_to_width(&format!("{INDENT}{p}"), width)).collect()
}

/// The status line while a card waits: the session's `mode`, what waits, and the card's keys flush
/// right. The keys come first: on a narrow row the words give way.
fn waiting_row(mode: Mode, pairs: &[(&str, &str)], width: usize, lk: &Look) -> String {
    let right = keys(pairs, width, lk);
    let left = format!("{}   {}", look::mode_word(mode.name(), lk), lk.faint("waiting for your answer"));
    if display_width(&right) + 2 + WAITING_MIN > width {
        return right;
    }
    crate::render::width::spread(&left, &right, width)
}

/// The fewest columns of the waiting words worth showing beside the keys.
const WAITING_MIN: usize = 12;

/// A tool waiting for an answer, in place of the box: the amber title rule, the command (or
/// the tool's input) with its notes as secondary why-lines, the choices on one row, and the
/// keys under it. A card taller than `budget` rows gives up rows as [`squeeze`] says, never
/// its title, the start of the command or its choices.
///
/// [`squeeze`]: super::squeeze
pub(super) fn approval_card(a: &crate::app::screen_state::Approval, mode: Mode, w: usize, budget: usize, th: &Theme) -> Vec<String> {
    let lk = Look::new(th.0);
    tightest(budget, CARD_INPUT_ROWS, |t| approval_rows(a, mode, w, t, &lk), Vec::len)
}

fn approval_rows(a: &crate::app::screen_state::Approval, mode: Mode, w: usize, t: Tight, lk: &Look) -> Vec<String> {
    let shell = a.tool == "Bash";
    let inner = w.saturating_sub(4).max(1);
    let mut rows = vec![decide_rule(&approval_title(&a.tool, None), "", w, lk)];
    if t.spaced {
        rows.push(String::new());
    }
    let mut body: Vec<String> = Vec::new();
    for (i, line) in a.lines.iter().enumerate() {
        for (j, row) in wrap_to_width(line, inner).into_iter().enumerate() {
            let lead = if shell && i == 0 && j == 0 { lk.ink("$ ") } else { "  ".to_string() };
            body.push(format!("{INDENT}{lead}{}", lk.ink(&row)));
        }
    }
    let window = CARD_INPUT_ROWS.min(t.body).max(1);
    let first = a.scroll.min(body.len().saturating_sub(1));
    for line in body.iter().skip(first).take(window) {
        rows.push(truncate_to_width(line, w));
    }
    let below = body.len().saturating_sub(first + window);
    if first > 0 || below > 0 {
        rows.push(truncate_to_width(&format!("{INDENT}  {}", lk.faint(&format!("… {} more lines · {}/{} to scroll", first + below, cap::PAGE_UP, cap::PAGE_DOWN))), w));
    }
    for note in &a.notes {
        let lines = wrap_to_width(&crate::render::clean(note), inner).iter().map(|line| truncate_to_width(&format!("{INDENT}  {}", lk.secondary(line)), w)).collect();
        rows.extend(t.aside(lines, w));
    }
    if t.spaced {
        rows.push(String::new());
    }
    let choices: Vec<Choice> = a
        .choices()
        .iter()
        .enumerate()
        .map(|(i, (key, _))| {
            let (k, label) = match key {
                AnswerKey::Yes => ("y", "Allow once".to_string()),
                AnswerKey::Always => ("a", format!("Always for {}", kael_shared::domain::text::one_line(a.always.as_deref().unwrap_or_default()))),
                AnswerKey::No | AnswerKey::Interrupt => ("n", "No, and say why".to_string()),
            };
            Choice { key: k, label, selected: i == a.selected }
        })
        .collect();
    rows.extend(choice_rows(&choices, w, lk));
    if let Some(note) = &a.note {
        let lines = wrap_to_width(&crate::render::clean(note), w.saturating_sub(2)).iter().map(|line| truncate_to_width(&format!("{INDENT}{}", lk.decide(line)), w)).collect();
        rows.extend(t.aside(lines, w));
    }
    if t.keys {
        rows.push(waiting_row(mode, &[(cap::LEFT_RIGHT, "choose"), (cap::ENTER, "confirm"), (cap::ESC, "no")], w, lk));
    }
    rows
}

/// A yes/no question in place of the box, shaped like the approval card: an amber `CONFIRM`
/// rule, the question in ink, `▸ [y] Yes   [n] No` with `selected` (0 = yes) marked, and the
/// keys under it. Within `budget` rows the question keeps its start (a cut one ends with `…`).
pub(super) fn confirm_rows(question: &str, selected: usize, mode: Mode, width: usize, budget: usize, th: &Theme) -> Vec<String> {
    let lk = Look::new(th.0);
    tightest(budget, CARD_INPUT_ROWS, |t| confirm_rows_in(question, selected, mode, width, t, &lk), Vec::len)
}

fn confirm_rows_in(question: &str, selected: usize, mode: Mode, width: usize, t: Tight, lk: &Look) -> Vec<String> {
    let mut rows = vec![decide_rule("confirm", "", width, lk)];
    if t.spaced {
        rows.push(String::new());
    }
    let lines = wrap_to_width(question, width.saturating_sub(2).max(1));
    let shown = lines.len().min(t.body.max(1));
    for (i, line) in lines.iter().take(shown).enumerate() {
        let line = if i + 1 == shown && shown < lines.len() { format!("{line} …") } else { line.clone() };
        rows.push(truncate_to_width(&format!("{INDENT}{}", lk.ink(&line)), width));
    }
    if t.spaced {
        rows.push(String::new());
    }
    let choices = [
        Choice { key: "y", label: "Yes".into(), selected: selected == 0 },
        Choice { key: "n", label: "No".into(), selected: selected != 0 },
    ];
    rows.extend(choice_rows(&choices, width, lk));
    if t.keys {
        rows.push(waiting_row(mode, &[(cap::LEFT_RIGHT, "choose"), (cap::ENTER, "confirm"), (cap::ESC, "no")], width, lk));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{ColorDepth, Style};

    fn plain() -> Look {
        Look::with(Style::off(), ColorDepth::TrueColor, crate::render::look::DARK)
    }

    #[test]
    fn the_title_is_set_into_an_amber_rule() {
        let r = decide_rule(&approval_title("Bash", None), "", 40, &plain());
        assert!(r.starts_with("── ALLOW THIS COMMAND? ─"), "{r}");
        assert_eq!(display_width(&r), 40);
        let w = decide_rule(&approval_title("Bash", Some(("w1", "codex"))), "for: tests", 50, &plain());
        assert!(w.starts_with("── W1 · CODEX ASKS ─"), "{w}");
        assert!(w.ends_with("─ for: tests ──"), "{w}");
        assert_eq!(display_width(&w), 50);
        assert_eq!(approval_title("Edit", None), "allow Edit?");
        let on = decide_rule("confirm", "", 30, &Look::with(Style::on(), ColorDepth::TrueColor, crate::render::look::DARK));
        assert!(on.contains("38;2;226;174;76"), "amber: {on:?}");
    }

    #[test]
    fn choices_sit_on_one_row_or_stack_when_narrow() {
        let c = |key, label: &str, selected| Choice { key, label: label.into(), selected };
        let cs = [c("y", "Allow once", true), c("n", "No, and say why", false)];
        assert_eq!(choice_rows(&cs, 80, &plain()), vec!["  ▸ [y] Allow once      [n] No, and say why".to_string()]);
        let narrow = choice_rows(&cs, 24, &plain());
        assert_eq!(narrow, vec!["  ▸ [y] Allow once".to_string(), "    [n] No, and say why".to_string()]);
    }

    #[test]
    fn a_confirm_is_shaped_like_the_approval_card() {
        let rows = confirm_rows_in("Discard the draft?", 1, Mode::Plan, 80, Tight::LOOSE, &plain());
        assert!(rows[0].starts_with("── CONFIRM ─"), "{rows:?}");
        assert_eq!(rows[2], "  Discard the draft?");
        assert_eq!(rows[4], "    [y] Yes    ▸ [n] No");
        assert!(rows[5].ends_with("[←→] choose   [enter] confirm   [esc] no"), "{rows:?}");
        assert!(rows[5].starts_with("PLAN   waiting for your answer"), "the status line says the mode and what waits: {rows:?}");
        let narrow = confirm_rows_in("Discard?", 1, Mode::Plan, 40, Tight::LOOSE, &plain());
        assert_eq!(narrow.last().unwrap(), "[←→] choose   [enter] confirm   [esc] no", "keys first when narrow");
        for w in [1, 10, 30] {
            assert!(confirm_rows_in("Discard the draft?", 0, Mode::Plan, w, Tight::LOOSE, &plain()).iter().all(|r| display_width(r) <= w.max(1) || r.is_empty()));
        }
    }
}
