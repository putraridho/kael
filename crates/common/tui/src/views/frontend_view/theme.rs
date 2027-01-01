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
    /// Key hints as keycaps on one row of `width`, `[enter] send   [shift+tab] mode`: the key on a
    /// keycap, what it does faint. The ones that do not fit are left off whole, never cut in half.
    pub(super) fn keys(&self, pairs: &[(&str, &str)], width: usize) -> String {
        look::keys(pairs, width, &self.look())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_read_as_keycaps() {
        use kael_shared::domain::kbd::cap;
        let th = Theme::new(Style::off());
        let hints = [(cap::ENTER, "send"), (cap::SHIFT_TAB, "mode")];
        assert_eq!(th.keys(&hints, 40), "[enter] send   [shift+tab] mode");
        assert_eq!(th.keys(&hints, 12), "[enter] send", "a hint that does not fit is left off whole");
    }
}
