//! What `kael key` and the first-start screen draw, in Kael's own look: a sheet that opens
//! with the bright `━━` edge and its title set into a rule, label and value rows, the input on
//! an underline, and keycaps for the keys that work right now. Every row is painted and cut to
//! the width given; nothing here touches the terminal, so each screen can be tested as text.

use std::time::Duration;

use crate::render::look::{self, Look, Role};
use crate::render::{display_width, truncate_to_width, wrap_to_width};

/// The widest a card is drawn: wider than this, rows get hard to read across.
pub const MAX_WIDTH: usize = 72;
/// The indent of prose and rows under a card's title.
const INDENT: usize = 2;
/// The label column of a row, the gap after the label included: `Status    ✓ set`.
const LABEL: usize = 10;
/// How many dots the input shows before it only counts.
const DOTS_SHOWN: usize = 24;

/// A state mark. Each has its own glyph, so it reads with colour off too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// `✓`, green: done, set, working.
    Done,
    /// `○`, faint: not set, not checked, nothing changed.
    Off,
    /// `✗`, rust: refused or failed.
    Failed,
    /// `◆`, amber: something the person has to do.
    Decide,
    /// `●`, in the colour of its pulse: under way.
    Working(Role),
}

impl Mark {
    fn paint(self, lk: &Look) -> String {
        match self {
            Self::Done => lk.added("✓"),
            Self::Off => lk.faint("○"),
            Self::Failed => lk.alert("✗"),
            Self::Decide => lk.decide("◆"),
            Self::Working(role) => lk.paint(role, "●"),
        }
    }
}

/// How a value is painted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// Ink: a value that matters, or a command to type.
    Ink,
    /// Secondary: prose.
    Secondary,
    /// Faint: a hint.
    Faint,
    /// A file path: ink, italic and underlined.
    Path,
    /// Bold ink: the line that says how it ended.
    Strong,
}

fn paint(tone: Tone, s: &str, lk: &Look) -> String {
    match tone {
        Tone::Ink => lk.ink(s),
        Tone::Secondary => lk.secondary(s),
        Tone::Faint => lk.faint(s),
        Tone::Path => lk.link(s),
        Tone::Strong => lk.strong(s),
    }
}

/// One wrapped row of text in `tone`, with each `` `command` `` in ink and its backticks taken
/// off. `open` carries a command that a wrap split across rows.
fn spans(row: &str, tone: Tone, open: &mut bool, lk: &Look) -> String {
    let mut out = String::new();
    for (i, part) in row.split('`').enumerate() {
        if i > 0 {
            *open = !*open;
        }
        if !part.is_empty() {
            out.push_str(&if *open { lk.ink(part) } else { paint(tone, part, lk) });
        }
    }
    out
}

/// `text` wrapped to `width` after `first` on the first row and `rest` on the others (both
/// already painted, `lead` columns wide), each row cut to `width`.
fn hanging(first: &str, rest: &str, lead: usize, text: &str, tone: Tone, width: usize, lk: &Look) -> Vec<String> {
    let mut open = false;
    wrap_to_width(text, width.saturating_sub(lead).max(8))
        .iter()
        .enumerate()
        .map(|(i, row)| truncate_to_width(&format!("{}{}", if i == 0 { first } else { rest }, spans(row, tone, &mut open, lk)), width))
        .collect()
}

/// The card's title row: `━━ JEV KEY ─────────── kael`.
pub fn title(name: &str, right: &str, width: usize, lk: &Look) -> String {
    look::menu_top(name, right, width, lk)
}

/// Prose under a title, indented and wrapped, in secondary ink.
pub fn prose(text: &str, width: usize, lk: &Look) -> Vec<String> {
    let pad = " ".repeat(INDENT);
    hanging(&pad, &pad, INDENT, text, Tone::Secondary, width, lk)
}

/// A label and its value: `  Status    ✓ set`. The label is faint; a long value wraps under
/// itself, never under the label.
pub fn row(label: &str, mark: Option<Mark>, value: &str, tone: Tone, width: usize, lk: &Look) -> Vec<String> {
    let label = truncate_to_width(label, LABEL - 2);
    let gap = " ".repeat(LABEL - display_width(&label));
    let mut first = format!("{}{}{gap}", " ".repeat(INDENT), lk.faint(&label));
    let mut lead = INDENT + LABEL;
    if let Some(m) = mark {
        first.push_str(&m.paint(lk));
        first.push(' ');
        lead += 2;
    }
    hanging(&first, &" ".repeat(lead), lead, value, tone, width, lk)
}

/// A line that says how something went: the mark at the left edge, the text after it, wrapped
/// under itself.
pub fn line(mark: Mark, text: &str, tone: Tone, width: usize, lk: &Look) -> Vec<String> {
    hanging(&format!("{} ", mark.paint(lk)), "  ", 2, text, tone, width, lk)
}

/// The input: `›`, a dot for each character typed and a count (or a faint placeholder), on an
/// underline that is ink while it takes keys. Returns the two rows and the cursor's column.
pub fn field(typed: usize, placeholder: &str, focused: bool, width: usize, lk: &Look) -> ([String; 2], usize) {
    let dots = "•".repeat(typed.min(DOTS_SHOWN));
    let text = match typed {
        0 => String::new(),
        n => {
            let count = if n == 1 { "1 character".to_string() } else { format!("{n} characters") };
            let dots = if focused { lk.ink(&dots) } else { lk.secondary(&dots) };
            format!("{dots}  {}", lk.faint(&count))
        }
    };
    let rows = look::input_line("›", &text, placeholder, width, focused, lk);
    (rows, (2 + display_width(&dots)).min(width.saturating_sub(1)))
}

/// The keys that work right now, as keycaps.
pub fn keys(pairs: &[(&str, &str)], width: usize, lk: &Look) -> String {
    look::keys(pairs, width, lk)
}

/// The row shown while Jev checks the key: a pulsing `●`, and after a second how long it has
/// taken, so a slow answer still shows life.
pub fn checking(pulse: Role, took: Duration, width: usize, lk: &Look) -> Vec<String> {
    let secs = took.as_secs();
    let text = if secs >= 1 { format!("Checking the key with Jev · {secs}s") } else { "Checking the key with Jev".to_string() };
    line(Mark::Working(pulse), &text, Tone::Secondary, width, lk)
}

/// A card's rows: the title, then blocks with an empty row between them.
pub fn stack(blocks: Vec<Vec<String>>) -> Vec<String> {
    let mut rows = Vec::new();
    for block in blocks.into_iter().filter(|b| !b.is_empty()) {
        if !rows.is_empty() {
            rows.push(String::new());
        }
        rows.extend(block);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::color::ColorDepth;
    use crate::render::look::DARK;
    use crate::render::{strip_ansi, Style};

    fn plain() -> Look {
        Look::with(Style::off(), ColorDepth::TrueColor, DARK)
    }

    fn colour() -> Look {
        Look::with(Style::on(), ColorDepth::TrueColor, DARK)
    }

    #[test]
    fn a_row_puts_the_value_in_its_own_column_and_wraps_under_it() {
        let rows = row("Saved in", None, "~/.kael.env, readable only by you", Tone::Path, 30, &plain());
        assert_eq!(rows, vec!["  Saved in  ~/.kael.env,", "            readable only by", "            you"]);
        let marked = row("Status", Some(Mark::Done), "set", Tone::Ink, 40, &plain());
        assert_eq!(marked, vec!["  Status    ✓ set"]);
    }

    #[test]
    fn every_row_fits_the_width_with_colour_on_or_off() {
        for lk in [plain(), colour()] {
            for width in [20, 40, 60, 80] {
                let mut rows = vec![title("Jev key", "kael", width, &lk)];
                rows.extend(prose("Optional. With a key, Jev picks the best model for each task. Run `kael key` to change it.", width, &lk));
                rows.extend(row("Get one", None, "console.typesafe.ai, under API Keys", Tone::Ink, width, &lk));
                rows.extend(line(Mark::Failed, "Jev turned that key down. Check it at console.typesafe.ai and paste it again.", Tone::Secondary, width, &lk));
                rows.extend(field(41, "paste your Jev key", true, width, &lk).0);
                rows.push(keys(&[("enter", "check and save"), ("ctrl u", "clear"), ("esc", "cancel")], width, &lk));
                for r in &rows {
                    assert!(display_width(&strip_ansi(r)) <= width, "{width}: {r:?}");
                }
            }
        }
    }

    #[test]
    fn colour_off_leaves_no_escapes_and_keeps_every_mark() {
        let lk = plain();
        let text = [title("Jev key", "kael", 60, &lk)]
            .into_iter()
            .chain(line(Mark::Done, "Key saved.", Tone::Strong, 60, &lk))
            .chain(line(Mark::Failed, "Refused.", Tone::Secondary, 60, &lk))
            .chain(line(Mark::Off, "Nothing changed.", Tone::Faint, 60, &lk))
            .chain([keys(&[("esc", "cancel")], 60, &lk)])
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!text.contains('\x1b'), "{text:?}");
        for mark in ["━━ JEV KEY", "✓ Key saved.", "✗ Refused.", "○ Nothing changed.", "[esc] cancel"] {
            assert!(text.contains(mark), "{mark} in {text}");
        }
    }

    #[test]
    fn a_command_in_backticks_is_ink_without_its_backticks_even_across_a_wrap() {
        let lk = colour();
        let rows = prose("Change it any time with `kael key remove` here.", 30, &lk);
        let shown: String = rows.iter().map(|r| strip_ansi(r)).collect::<Vec<_>>().join("|");
        assert!(!shown.contains('`'), "{shown}");
        assert!(rows.iter().any(|r| r.contains(&lk.ink("remove")) || r.contains(&lk.ink("kael key remove"))), "{rows:?}");
    }

    #[test]
    fn the_input_shows_dots_and_a_count_never_the_key() {
        let lk = plain();
        let ([top, under], col) = field(41, "paste your Jev key", true, 60, &lk);
        assert_eq!(top, format!("› {}  41 characters", "•".repeat(24)));
        assert_eq!(col, 26);
        assert_eq!(under, "─".repeat(60));
        let ([empty, _], col) = field(0, "paste your Jev key", true, 60, &lk);
        assert_eq!((empty.as_str(), col), ("› paste your Jev key", 2));
        assert_eq!(field(1, "", true, 60, &lk).0[0], "› •  1 character");
    }

    #[test]
    fn the_check_row_counts_seconds_once_it_is_slow() {
        let lk = plain();
        assert_eq!(checking(Role::Ink, Duration::from_millis(300), 60, &lk), vec!["● Checking the key with Jev"]);
        assert_eq!(checking(Role::Faint, Duration::from_millis(2400), 60, &lk), vec!["● Checking the key with Jev · 2s"]);
    }

    #[test]
    fn blocks_stack_with_one_empty_row_between_them() {
        let s = stack(vec![vec!["a".into()], vec![], vec!["b".into(), "c".into()]]);
        assert_eq!(s, vec!["a", "", "b", "c"]);
    }
}
