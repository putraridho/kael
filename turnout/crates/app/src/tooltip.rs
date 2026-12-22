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
        if MENU_OPEN.load(Ordering::Relaxed) {
            return div();
        }
        let view = window.viewport_size();
        let most = view.width - MARGIN * 2.0;
        let tip = div()
            .max_w(most)
            .px(t.len(PAD.0))
            .py(t.len(PAD.1))
            .rounded(Radius::ROW)
            .border_1()
            .border_color(Palette::line_strong())
            .bg(Palette::raised())
            .shadow(crate::ui::elevation())
            .text_size(t.small())
            .text_color(Palette::text())
            .font_family(face::SANS)
            .child(self.text.clone());
        let Some(about) = &self.off else {
            return tip;
        };
        // GPUI puts a tooltip at the pointer, which is on the button. One as large as the window
        // it can only put at the window's corner, and in that the words go where they should.
        let around = size(t.len(PAD.0 * 2.0) + px(2.0), t.len(PAD.1 * 2.0) + px(2.0));
        let sized = |lines: f32| {
            let line = (t.small() * lines).round();
            let words = words(&self.text, most - around.width, line, t, window);
            (line, words + around)
        };
        let about = about.get();
        let (mut line, mut all) = sized(1.6);
        if about.bottom() + all.height > view.height {
            // Over the button there's only the message's own line before the buttons of a card.
            (line, all) = sized(1.2);
        }
        let at = off(about, all, view);
        div()
            .w(view.width)
            .h(view.height)
            .child(tip.absolute().left(at.x).top(at.y).line_height(line))
    }
}

/// How much room `text` takes in lines `line` high, in at most `most` across.
fn words(
    text: &SharedString,
    most: Pixels,
    line: Pixels,
    t: Type,
    window: &Window,
) -> Size<Pixels> {
    let run = TextRun {
        len: text.len(),
        font: font(face::SANS),
        color: Palette::text().into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let system = window.text_system();
    let shaped = system.shape_text(text.clone(), t.small(), &[run], Some(most), None);
    let size = shaped
        .ok()
        .and_then(|lines| Some(lines.first()?.size(line)));
    size.unwrap_or_default().map(|side| side.ceil())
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
