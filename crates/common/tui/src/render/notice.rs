//! A one-line notice printed outside the full screen: its mark in the colour the mark means,
//! then the text. `✓ saved` (added: done), `✗ not copied: …` (alert: failed), `◆ give another
//! name` (decide: the person has something to do). The text stays in the terminal's own ink;
//! with colour off the notice is the mark and the text, nothing else.

use crate::render::look::{Look, Role};
use crate::render::style::Style;

/// What a notice says happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Notice {
    /// It worked: `✓`.
    Done,
    /// It did not: `✗`.
    Failed,
    /// It needs the person: `◆`.
    NeedsYou,
}

impl Notice {
    pub fn mark(self) -> &'static str {
        match self {
            Self::Done => "\u{2713}",
            Self::Failed => "\u{2717}",
            Self::NeedsYou => "\u{25c6}",
        }
    }

    /// The mark alone, painted: for a notice whose text is laid out around it.
    pub fn paint(self, style: Style) -> String {
        Look::new(style).paint(self.role(), self.mark())
    }

    fn role(self) -> Role {
        match self {
            Self::Done => Role::Added,
            Self::Failed => Role::Alert,
            Self::NeedsYou => Role::Decide,
        }
    }
}

/// `✓ text`, the mark painted in the look.
pub fn notice(kind: Notice, text: &str, style: Style) -> String {
    format!("{} {text}", kind.paint(style))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::strip_ansi;

    #[test]
    fn a_notice_is_its_mark_and_text_and_plain_without_colour() {
        assert_eq!(notice(Notice::Done, "saved", Style::off()), "\u{2713} saved");
        assert_eq!(notice(Notice::Failed, "not copied", Style::off()), "\u{2717} not copied");
        assert_eq!(notice(Notice::NeedsYou, "give another name", Style::off()), "\u{25c6} give another name");
        for kind in [Notice::Done, Notice::Failed, Notice::NeedsYou] {
            let on = notice(kind, "text", Style::on());
            assert!(on.contains('\x1b') && on.ends_with(" text"), "only the mark is painted: {on:?}");
            assert_eq!(strip_ansi(&on), notice(kind, "text", Style::off()));
            assert!(!notice(kind, "text", Style::off()).contains('\x1b'));
        }
    }
}
