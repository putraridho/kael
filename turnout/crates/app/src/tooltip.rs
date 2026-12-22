//! A plain tooltip: a few words on the raised fill, never wider than the window, shown after
//! GPUI's usual delay.

use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{
    div, font, prelude::*, px, size, AnyView, App, Context, Pixels, SharedString, Size, TextRun,
    Window,
};

use crate::floating::{off, Measured, MARGIN};
use crate::theme::{face, Palette, Radius, Type};

/// Whether a menu is open: tooltips then stay hidden, so none sits over the menu or the
/// buttons beside it.
static MENU_OPEN: AtomicBool = AtomicBool::new(false);

/// Notes whether a menu is open, once per frame.
pub fn set_menu_open(open: bool) {
    MENU_OPEN.store(open, Ordering::Relaxed);
}

/// Whether a menu is open, so no tooltip shows.
pub fn menu_open() -> bool {
    MENU_OPEN.load(Ordering::Relaxed)
}

struct Tip {
    text: SharedString,
    /// What it's about, when it must not lie on that.
    off: Option<Measured>,
}

/// The room beside a tooltip's words, and over and under them.
const PAD: (f32, f32) = (8.0, 4.0);

impl Render for Tip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = crate::window::Workspace::t(cx);
        if menu_open() {
            return div();
        }
        let view = window.viewport_size();
        let most = view.width - MARGIN * 2.0;
        let tip = div()
            .max_w(most)
            .px(t.len(PAD.0))
            .rounded(Radius::ROW)
            .border_1()
            .border_color(Palette::line_strong())
            .bg(Palette::raised())
            .shadow(crate::ui::elevation())
            .text_size(t.small())
            .text_color(Palette::text())
            .font_family(face::SANS);
        let pad = t.len(PAD.1);
        let Some(about) = &self.off else {
            return tip.py(pad).child(self.text.clone());
        };
        // GPUI puts a tooltip at the pointer, which is on the button. One as large as the window
        // it can only put at the window's corner, and in that the words go where they should.
        let across = most - t.len(PAD.0 * 2.0) - px(2.0);
        let one = (t.small() * 1.6).round();
        let text = in_lines(&self.text, |line| {
            words(line.to_owned().into(), px(f32::MAX), one, t, window).width <= across
        });
        let sized = |line: Pixels, pad: Pixels| {
            words(text.clone(), across, line, t, window)
                + size(t.len(PAD.0 * 2.0) + px(2.0), pad * 2.0 + px(2.0))
        };
        let about = about.get();
        let (mut line, mut pad, mut all) = (one, pad, sized(one, pad));
        if about.bottom() + all.height > view.height {
            // Over the button there's only the message's own line before the buttons of a card,
            // and even less with compact spacing.
            line = (t.small() * 1.2).round();
            pad = if t.compact { px(1.0) } else { pad };
            all = sized(line, pad);
        }
        let at = off(about, all, view);
        div().w(view.width).h(view.height).child(
            tip.py(pad)
                .absolute()
                .left(at.x)
                .top(at.y)
                .line_height(line)
                .child(text),
        )
    }
}

/// `text`, whose parts have dots between them, with a line break in place of the dot where the next
/// part no longer fits on the line (`fits`).
fn in_lines(text: &str, fits: impl Fn(&str) -> bool) -> SharedString {
    const DOT: &str = " \u{b7} ";
    let mut lines: Vec<String> = Vec::new();
    for part in text.split(DOT) {
        match lines.last_mut() {
            Some(line) if fits(&format!("{line}{DOT}{part}")) => {
                line.push_str(DOT);
                line.push_str(part);
            }
            _ => lines.push(part.to_owned()),
        }
    }
    lines.join("\n").into()
}

/// How much room `text` takes in lines `line` high, in at most `most` across.
fn words(text: SharedString, most: Pixels, line: Pixels, t: Type, window: &Window) -> Size<Pixels> {
    let run = TextRun {
        len: text.len(),
        font: font(face::SANS),
        color: Palette::text().into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let system = window.text_system();
    let shaped = system.shape_text(text, t.small(), &[run], Some(most), None);
    let all = shaped
        .unwrap_or_default()
        .iter()
        .map(|text| text.size(line))
        .fold(Size::default(), |all: Size<Pixels>, one| {
            size(all.width.max(one.width), all.height + one.height)
        });
    all.map(|side| side.ceil())
}

/// A tooltip builder showing `text`.
pub fn text(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    built(text.into(), None)
}

/// A tooltip builder showing `text` under or over the box `about` notes, but never on it.
pub(crate) fn text_off(
    text: impl Into<SharedString>,
    about: &Measured,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    built(text.into(), Some(about.clone()))
}

fn built(
    text: SharedString,
    off: Option<Measured>,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_, cx| {
        let (text, off) = (text.clone(), off.clone());
        cx.new(|_| Tip { text, off }).into()
    }
}

#[cfg(test)]
mod tests {
    use super::in_lines;

    #[test]
    fn a_line_breaks_in_place_of_a_dot() {
        let text = "a-model from X \u{b7} Ask \u{b7} Effort: High \u{b7} Helpers: on";
        let within = |most: usize| in_lines(text, |line| line.chars().count() <= most);
        assert_eq!(within(60), text);
        assert_eq!(
            within(35),
            "a-model from X \u{b7} Ask \u{b7} Effort: High\nHelpers: on"
        );
        assert_eq!(
            within(20),
            "a-model from X \u{b7} Ask\nEffort: High\nHelpers: on"
        );
        // A part too long for a line has its own, and wraps.
        assert_eq!(within(5), "a-model from X\nAsk\nEffort: High\nHelpers: on");
    }
}
