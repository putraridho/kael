//! Turnout's look, on the Waffle system's faces and spacing: one solid background, dark or
//! light, warm greys, amber only for "needs you", red for failures, green for added lines. No glow, no
//! looping motion.

use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{hsla, px, rgb, Global, Hsla, Pixels, Rgba};
use turnout_core::domain::motion::Motion;

static LIGHT: AtomicBool = AtomicBool::new(false);
static STILL: AtomicBool = AtomicBool::new(false);

/// Whether motion is reduced: what moves or fades changes at once instead.
pub fn still() -> bool {
    STILL.load(Ordering::Relaxed)
}

/// Turns reduced motion on or off for everything drawn after this.
pub fn set_still(on: bool) {
    STILL.store(on, Ordering::Relaxed);
}

/// Draws everything after this with the light palette, or the dark one.
pub fn set_light(on: bool) {
    LIGHT.store(on, Ordering::Relaxed);
}

/// Whether the light palette is in use now (Light, or System on a light system).
pub fn light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}

fn pick(dark: u32, light: u32) -> Rgba {
    rgb(if LIGHT.load(Ordering::Relaxed) {
        light
    } else {
        dark
    })
}

/// The colours.
pub struct Palette;

#[allow(missing_docs)]
impl Palette {
    pub fn text() -> Rgba {
        pick(0x00EC_E9E2, 0x001F_1E1B)
    }
    pub fn text2() -> Rgba {
        pick(0x00A2_9B90, 0x005E_5850)
    }
    pub fn muted() -> Rgba {
        pick(0x007C_766B, 0x0085_7E73)
    }
    pub fn faint() -> Rgba {
        pick(0x0062_5D54, 0x00A8_A196)
    }
    pub fn needs() -> Rgba {
        pick(0x00D9_A441, 0x00B0_7A12)
    }
    /// The added colour washed into the well: an added line's background.
    pub fn added_wash() -> Rgba {
        pick(0x0020_2A20, 0x00E3_EEDD)
    }
    /// The failed colour washed into the well: a removed line's background.
    pub fn removed_wash() -> Rgba {
        pick(0x002E_1F1C, 0x00F6_E1DB)
    }
    /// The failed colour, dimmed: the border of a failed step's log.
    pub fn failed_line() -> Rgba {
        pick(0x005A_2E26, 0x00E2_B3A6)
    }
    /// The needs-you colour, lighter: the hover on its button.
    pub fn needs_hover() -> Rgba {
        pick(0x00E4_B864, 0x00C4_8A1C)
    }
    /// The needs-you colour washed into the surface: the strip of an approval.
    pub fn needs_wash() -> Rgba {
        pick(0x0030_2A1E, 0x00F5_ECD9)
    }
    pub fn failed() -> Rgba {
        pick(0x00E5_6E52, 0x00C2_412A)
    }
    pub fn added() -> Rgba {
        pick(0x009C_CB8A, 0x003F_7A2E)
    }
    pub fn bg() -> Rgba {
        pick(0x001B_1B1E, 0x00F7_F5F0)
    }
    pub fn chrome() -> Rgba {
        pick(0x0014_1416, 0x00EF_ECE6)
    }
    pub fn well() -> Rgba {
        pick(0x0018_181B, 0x00F2_EFE9)
    }
    pub fn surface() -> Rgba {
        pick(0x0020_2023, 0x00FB_FAF7)
    }
    pub fn raised() -> Rgba {
        pick(0x0026_2529, 0x00FF_FFFF)
    }
    pub fn hover() -> Rgba {
        pick(0x002E_2D31, 0x00E8_E4DC)
    }
    pub fn line() -> Rgba {
        pick(0x002C_2B28, 0x00E3_DFD6)
    }
    pub fn line_strong() -> Rgba {
        pick(0x003A_3833, 0x00D2_CCC0)
    }
    /// The shadow under what floats over the window: menus, the command menu, tooltips. Darker
    /// on the dark palette, where a light one would not show.
    pub fn shadow() -> Hsla {
        if LIGHT.load(Ordering::Relaxed) {
            hsla(0.0, 0.0, 0.0, 0.18)
        } else {
            hsla(0.0, 0.0, 0.0, 0.6)
        }
    }
}

/// The corner radii. Every rounded corner in Turnout is one of these, or fully round for dots,
/// rings and switches.
pub struct Radius;

impl Radius {
    /// Thin marks: usage bars, the question pager, the inside of a tick box.
    pub const MARK: Pixels = px(2.0);
    /// Key caps and tick boxes.
    pub const KEY: Pixels = px(4.0);
    /// Rows inside a list or menu, tooltips, segments.
    pub const ROW: Pixels = px(6.0);
    /// Controls: buttons, fields, choices, chips, menus.
    pub const CONTROL: Pixels = px(8.0);
    /// Cards and wells: the cards on the message box, step lists, previews.
    pub const CARD: Pixels = px(10.0);
    /// The large surfaces: the message box, sent messages, problem boxes.
    pub const PANEL: Pixels = px(14.0);

    /// The whole scale, smallest first.
    #[cfg(test)]
    pub const ALL: [Pixels; 6] = [
        Self::MARK,
        Self::KEY,
        Self::ROW,
        Self::CONTROL,
        Self::CARD,
        Self::PANEL,
    ];
}

/// The faces, as registered from the bundled files.
pub mod face {
    /// Body text.
    pub const SANS: &str = "DM Sans";
    /// Code, paths, commands.
    pub const MONO: &str = "DM Mono";
    /// Headlines.
    pub const SERIF: &str = "Instrument Serif";
}

/// The text size setting: every size in the app scales with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextSize {
    Small,
    #[default]
    Default,
    Large,
    Larger,
}

impl TextSize {
    /// Every size, smallest first.
    pub const ALL: [TextSize; 4] = [
        TextSize::Small,
        TextSize::Default,
        TextSize::Large,
        TextSize::Larger,
    ];

    /// Its name in Settings.
    pub fn label(self) -> &'static str {
        match self {
            TextSize::Small => "Small",
            TextSize::Default => "Default",
            TextSize::Large => "Large",
            TextSize::Larger => "Larger",
        }
    }

    /// The body size in px.
    pub fn body(self) -> f32 {
        match self {
            TextSize::Small => 12.0,
            TextSize::Default => 13.0,
            TextSize::Large => 15.0,
            TextSize::Larger => 17.0,
        }
    }

    /// One step larger, if there is one.
    pub fn larger(self) -> Self {
        let i = Self::ALL.iter().position(|s| *s == self).unwrap_or(1);
        Self::ALL.get(i.saturating_add(1)).copied().unwrap_or(self)
    }

    /// One step smaller, if there is one.
    pub fn smaller(self) -> Self {
        let i = Self::ALL.iter().position(|s| *s == self).unwrap_or(1);
        Self::ALL.get(i.saturating_sub(1)).copied().unwrap_or(self)
    }
}

/// Dark, light, or whichever the system uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Theme {
    Light,
    #[default]
    Dark,
    System,
}

impl Theme {
    /// Every theme, in Settings' order.
    pub const ALL: [Theme; 3] = [Theme::Light, Theme::Dark, Theme::System];

    /// Its name in Settings and in the settings file.
    pub fn label(self) -> &'static str {
        match self {
            Theme::Light => "Light",
            Theme::Dark => "Dark",
            Theme::System => "System",
        }
    }
}

/// The look: text size, code size, theme and spacing. Sizes are 13 body, 12 small,
/// 26 headline and 12 mono at Default.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Type {
    pub size: TextSize,
    /// Code and command text, when set on its own.
    pub code: Option<TextSize>,
    pub theme: Theme,
    /// Lists and the conversation pack tighter.
    pub compact: bool,
    /// Whether panels, new text and scrolling ease, or change at once.
    pub motion: Motion,
}

impl Global for Type {}

impl Type {
    fn scale(self, at_default: f32) -> Pixels {
        px(at_default * self.size.body() / 13.0)
    }

    /// Body text.
    pub fn body(self) -> Pixels {
        self.scale(13.0)
    }
    /// Small text: labels, meta.
    pub fn small(self) -> Pixels {
        self.scale(12.0)
    }
    /// Code: its own size when set, else the text size's.
    pub fn mono(self) -> Pixels {
        px(12.0 * self.code.unwrap_or(self.size).body() / 13.0)
    }
    /// The serif headline.
    pub fn headline(self) -> Pixels {
        self.scale(26.0)
    }
    /// An icon beside body text: 1.25 times its size.
    pub fn icon(self) -> Pixels {
        self.scale(16.0)
    }
    /// A control's height.
    pub fn control(self) -> Pixels {
        self.len(28.0)
    }
    /// Any length that follows the text size, 15% shorter when compact.
    pub fn len(self, at_default: f32) -> Pixels {
        self.scale(if self.compact {
            at_default * 0.85
        } else {
            at_default
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_step_and_stop_at_the_ends() {
        assert_eq!(TextSize::Default.larger(), TextSize::Large);
        assert_eq!(TextSize::Larger.larger(), TextSize::Larger);
        assert_eq!(TextSize::Small.smaller(), TextSize::Small);
    }

    #[test]
    fn everything_scales_with_the_body_size() {
        let t = Type {
            size: TextSize::Larger,
            ..Type::default()
        };
        assert_eq!(t.headline(), px(34.0));
        assert_eq!(t.control(), px(28.0 * 17.0 / 13.0));
        let own = Type {
            code: Some(TextSize::Default),
            compact: true,
            ..t
        };
        assert_eq!(own.mono(), px(12.0));
        assert_eq!(own.body(), t.body());
        assert!(own.len(10.0) < t.len(10.0));
    }

    #[test]
    fn the_radius_scale_is_small_and_grows() {
        assert_eq!(Radius::ALL.len(), 6);
        assert!(Radius::ALL.windows(2).all(|w| w[0] < w[1]));
    }
}
