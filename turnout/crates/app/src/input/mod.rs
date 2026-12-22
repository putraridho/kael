//! The composer's text area: wrapping, growing up to a most rows, the caret and selection, the
//! clipboard and input methods. Taken from the Waffle field so Turnout keeps working once
//! Flashboard is retired.

pub mod area;
mod edit;
mod history;
mod lines;
mod paint;
mod undo;

pub use area::{bind_keys, Height, TextArea};

/// What the text area tells its owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FieldEvent {
    /// The text changed.
    Changed,
    /// Enter.
    Submit,
    /// Escape.
    Escape,
    /// Files were pasted; the owner collects them with [`TextArea::take_files`].
    Files,
}

/// The colours the text area paints with, from Turnout's palette.
pub(crate) mod ink {
    use gpui::{Hsla, Window};

    use crate::theme::Palette;

    /// The face of inline code.
    pub const MONO: &str = crate::theme::face::MONO;

    /// Turnout has one look; kept so the area reads as it did.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Mode;

    /// Text, placeholder and code-chip colours.
    pub struct Ink {
        pub ink: Hsla,
        pub faint: Hsla,
        pub muted: Hsla,
        pub chip: Hsla,
    }

    impl Ink {
        pub fn for_window(_: Option<Mode>, _: &Window) -> Self {
            Self {
                ink: Palette::text().into(),
                faint: Palette::faint().into(),
                muted: Palette::muted().into(),
                chip: Palette::raised().into(),
            }
        }
    }
}
