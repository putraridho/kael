use kael_approval::domain::mode::Mode;
use crate::render::look::{self, Look};
use crate::render::Style;

/// The roles colour plays on this screen, in one place, painted in the jev palette
/// (`render::look`). Nothing here is colour alone: each role also has a glyph or a word.
pub(super) struct Theme(pub(super) Style, Look);

impl Theme {
    /// The theme for a frame: one painter built here and reused by every role below.
    pub(super) fn new(style: Style) -> Self {
        Self(style, Look::new(style))
    }

    /// The painter for this frame.
    pub(super) fn look(&self) -> Look {
        self.1
    }
    pub(super) fn muted(&self, s: &str) -> String {
        self.look().faint(s)
    }
    /// Amber: the person decides.
    pub(super) fn warning(&self, s: &str) -> String {
        self.look().decide(s)
    }
    /// A control's edge (the input's underline): the empty colour.
    pub(super) fn field(&self, s: &str) -> String {
        self.look().empty(s)
    }
    /// The mode's word in spaced capitals, `EDIT`; ask and auto in amber.
    pub(super) fn mode(&self, m: Mode) -> String {
        look::mode_word(m.name(), &self.look())
    }
    /// Key hints as keycaps on one row of `width`, `[⏎] send   [shift+tab] mode`: the key on a
    /// keycap, what it does faint. The ones that do not fit are left off whole, never cut in half.
    pub(super) fn keys(&self, pairs: &[(&str, &str)], width: usize) -> String {
        let named: Vec<(String, &str)> = pairs.iter().map(|(k, does)| (keycap_name(k), *does)).collect();
        let pairs: Vec<(&str, &str)> = named.iter().map(|(k, does)| (k.as_str(), *does)).collect();
        look::keys(&pairs, width, &self.look())
    }
}

/// A key as its keycap reads: `Shift+Tab` → `shift+tab`, `Enter` → `⏎`, `Ctrl+C` → `ctrl c`.
pub(super) fn keycap_name(key: &str) -> String {
    let k = key.to_lowercase().replace('+', " ");
    let k = k.replace("shift tab", "shift+tab").replace("shift enter", "⇧⏎");
    k.split('/').map(|part| if part == "enter" { "⏎" } else { part }).collect::<Vec<_>>().join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_read_as_keycaps() {
        assert_eq!(keycap_name("Shift+Tab"), "shift+tab");
        assert_eq!(keycap_name("Shift+Enter"), "⇧⏎");
        assert_eq!(keycap_name("Enter"), "⏎");
        assert_eq!(keycap_name("Ctrl+C"), "ctrl c");
        assert_eq!(keycap_name("n/Esc"), "n/esc");
        let th = Theme::new(Style::off());
        assert_eq!(th.keys(&[("Enter", "send"), ("Shift+Tab", "mode")], 40), "[⏎] send   [shift+tab] mode");
        assert_eq!(th.keys(&[("Enter", "send"), ("Shift+Tab", "mode")], 12), "[⏎] send", "a hint that does not fit is left off whole");
    }
}
