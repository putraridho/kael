//! Turnout's look, on the Waffle system's faces and spacing: one solid background, dark or
//! light, warm greys, amber only for "needs you", red for failures, green for added lines. No glow; the
//! only things that loop are the slow marks of a running turn (see `crate::mark`).

use std::cell::{Cell, RefCell};

use gpui::{hsla, px, rgb, Global, Hsla, Pixels, Rgba, SharedString};
use turnout_core::domain::motion::Motion;

thread_local! {
    /// Only the window's own thread draws, so only that one asks for this and the next ones.
    static LIGHT: Cell<bool> = const { Cell::new(false) };
    static STILL: Cell<bool> = const { Cell::new(false) };
    /// The face of the code inside a sentence.
    static CODE_FACE: RefCell<SharedString> = const { RefCell::new(SharedString::new_static(face::MONO)) };
}

/// Whether motion is reduced: what moves or fades changes at once instead.
pub fn still() -> bool {
    STILL.get()
}

/// Turns reduced motion on or off for everything drawn after this.
pub fn set_still(on: bool) {
    STILL.set(on);
}

/// The face of the code inside a sentence: the code face, its letters as large as the code text
/// size has them beside the text around.
pub fn code_face() -> SharedString {
    CODE_FACE.with_borrow(Clone::clone)
}

/// Has the code inside sentences drawn after this follow the look `t`.
pub fn set_code_face(t: Type) {
    let face = crate::code_face::in_sentence(t);
    CODE_FACE.with_borrow_mut(|now| {
        if now.as_ref() != face {
            *now = face.into();
        }
    });
}

/// Draws everything after this with the light palette, or the dark one.
pub fn set_light(on: bool) {
    LIGHT.set(on);
}

/// Whether the light palette is in use now (Light, or System on a light system).
pub fn light() -> bool {
    LIGHT.get()
}

fn pick(dark: u32, light: u32) -> Rgba {
    rgb(if LIGHT.get() {
        light
    } else {
        dark
    })
}

/// The colours.
pub struct Palette;

#[allow(missing_docs)]
/// The most the slow light changes a colour's brightness.
const LIT: f32 = 0.09;

/// A colour's brightness, 0 (black) to 1 (white), as WCAG counts it.
fn brightness(c: Rgba) -> f32 {
    let line = |v: f32| {
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * line(c.r) + 0.7152 * line(c.g) + 0.0722 * line(c.b)
}

/// `share` of the way from one colour to another.
fn mix(from: Rgba, to: Rgba, share: f32) -> Rgba {
    let at = |a: f32, b: f32| a + (b - a) * share;
    Rgba {
        r: at(from.r, to.r),
        g: at(from.g, to.g),
        b: at(from.b, to.b),
        a: at(from.a, to.a),
    }
}

/// `from` with `light` (0 to 1) on it: on its way to `to`, but never further than `LIT` from its
/// own brightness.
fn lit(from: Rgba, to: Rgba, light: f32) -> Rgba {
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    for _ in 0..12 {
        let mid = (low + high) / 2.0;
        if (brightness(mix(from, to, mid)) - brightness(from)).abs() < LIT {
            low = mid;
        } else {
            high = mid;
        }
    }
    mix(from, to, light * low)
}

impl Palette {
    pub fn text() -> Rgba {
        pick(0x00EC_E9E2, 0x001F_1E1B)
    }
    pub fn text2() -> Rgba {
        pick(0x00A2_9B90, 0x005E_5850)
    }
    /// The quiet text colour with `light` (0 to 1) of the slow light on it that crosses what is
    /// running. At its brightest it is less than a tenth of full brightness away, which is too
    /// little for a change to count as a flash (WCAG 2.3.1), however often it came.
    pub fn text2_lit(light: f32) -> Rgba {
        lit(Self::text2(), Self::text(), light)
    }
    pub fn muted() -> Rgba {
        pick(0x0092_8C81, 0x006F_695F)
    }
    /// [`Self::muted`] for the small words of a row that may be `lit` with [`Self::hover`], which
    /// leaves them too little contrast to read at that size.
    pub fn muted_on(lit: bool) -> Rgba {
        if lit { pick(0x00AA_A399, 0x005E_5850) } else { Self::muted() }
    }
    pub fn faint() -> Rgba {
        pick(0x007A_746A, 0x008C_857A)
    }
    pub fn needs() -> Rgba {
        pick(0x00D9_A441, 0x00B0_7A12)
    }
    /// The needs-you colour for small words: on the light palette the other one is too pale to
    /// read at that size.
    pub fn needs_text() -> Rgba {
        pick(0x00D9_A441, 0x0087_5A08)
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
    /// The needs-you colour, dimmed: the edge of what is on and amber.
    pub fn needs_line() -> Rgba {
        pick(0x0080_6430, 0x00D9_B978)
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
        pick(0x0026_262B, 0x00FB_FAF7)
    }
    pub fn raised() -> Rgba {
        pick(0x002E_2E34, 0x00FF_FFFF)
    }
    pub fn hover() -> Rgba {
        pick(0x0036_353B, 0x00E8_E4DC)
    }
    /// The fill of a row of the message box's menu that is lit or whose submenu shows, and the
    /// outline of the lit one. It's [`Self::hover`], but for the light one, which is less than a
    /// tenth of full brightness from the menu's own: two rows of the largest text are enough to
    /// flash (WCAG 2.3.1) when a pointer or a key goes back and forth between them.
    pub fn menu_row() -> Rgba {
        pick(0x0036_353B, 0x00F1_EEE8)
    }
    pub fn menu_row_line() -> Rgba {
        pick(0x004C_4A51, 0x00D2_CCC0)
    }
    /// The one of a few side by side that is on: its fill and its edge.
    pub fn on() -> Rgba {
        pick(0x0040_3E45, 0x00FF_FFFF)
    }
    pub fn on_line() -> Rgba {
        pick(0x0056_5359, 0x00C9_C2B5)
    }
    /// The outline of the one that is on where which one it is has to be seen at a glance: three
    /// times as bright as its own fill and what is around it, or as dark (WCAG 1.4.11).
    pub fn chosen_line() -> Rgba {
        pick(0x00A2_9B90, 0x006F_695F)
    }
    /// The fill of one beside it with the pointer on it: less than [`Self::on`] is.
    pub fn beside_chosen() -> Rgba {
        pick(0x0027_272C, 0x00E8_E4DC)
    }
    pub fn line() -> Rgba {
        pick(0x0034_3338, 0x00E3_DFD6)
    }
    pub fn line_strong() -> Rgba {
        pick(0x0046_444A, 0x00D2_CCC0)
    }
    /// The highlight behind text selected in the conversation.
    pub fn selection() -> Hsla {
        if LIGHT.get() {
            hsla(213.0 / 360.0, 0.88, 0.56, 0.24)
        } else {
            hsla(213.0 / 360.0, 0.78, 0.54, 0.34)
        }
    }
    /// Laid over the window behind what has it all to itself for a moment.
    pub fn dim() -> Hsla {
        hsla(0.0, 0.0, 0.0, if light() { 0.08 } else { 0.22 })
    }
    /// The shadow under what floats over the window: menus, the command menu, tooltips. Darker
    /// on the dark palette, where a light one would not show.
    pub fn shadow() -> Hsla {
        if LIGHT.get() {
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
    /// The words typed in a field that stands by itself.
    pub fn lead(self) -> Pixels {
        self.scale(15.0)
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
    fn the_light_on_running_words_is_too_faint_to_be_a_flash() {
        for (text2, text) in [(0x00A2_9B90, 0x00EC_E9E2), (0x005E_5850, 0x001F_1E1B)] {
            let (from, to) = (rgb(text2), rgb(text));
            assert!((brightness(lit(from, to, 0.0)) - brightness(from)).abs() < 0.001);
            let most = (brightness(lit(from, to, 1.0)) - brightness(from)).abs();
            assert!(most < 0.1 && most > 0.05, "{most}");
        }
    }

    fn contrast(a: Rgba, b: Rgba) -> f32 {
        let (a, b) = (brightness(a) + 0.05, brightness(b) + 0.05);
        a.max(b) / a.min(b)
    }

    #[test]
    fn the_chosen_one_is_seen_at_a_glance_and_a_lit_one_beside_it_is_less() {
        for light in [false, true] {
            set_light(light);
            for around in [Palette::well(), Palette::chrome()] {
                for beside in [around, Palette::on(), Palette::beside_chosen()] {
                    let line = contrast(Palette::chosen_line(), beside);
                    assert!(line >= 3.0, "light {light}: {line}");
                }
                let lit = contrast(Palette::beside_chosen(), around);
                let on = contrast(Palette::on(), around);
                assert!(lit < on, "light {light}: {lit} beside {on}");
            }
        }
        set_light(false);
    }

    #[test]
    fn small_words_can_be_read_on_a_menu_and_on_its_lit_row() {
        for light in [false, true] {
            set_light(light);
            let least = contrast(Palette::muted_on(false), Palette::surface())
                .min(contrast(Palette::muted_on(true), Palette::hover()));
            assert!(least >= 4.5, "{least}");
        }
        set_light(false);
    }

    #[test]
    fn a_lit_menu_row_is_too_faint_to_flash() {
        for light in [false, true] {
            set_light(light);
            let (row, menu) = (
                brightness(Palette::menu_row()),
                brightness(Palette::surface()),
            );
            assert!((row - menu).abs() < 0.1);
        }
        set_light(false);
    }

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
