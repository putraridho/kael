//! A plain tooltip: a few words on the raised fill, never wider than the window, shown after
//! GPUI's usual delay.

use std::sync::atomic::{AtomicBool, Ordering};

use gpui::{div, prelude::*, px, AnyView, App, Context, SharedString, Window};

use crate::theme::{Palette, Radius};

/// Whether a menu is open: tooltips then stay hidden, so none sits over the menu or the
/// buttons beside it.
static MENU_OPEN: AtomicBool = AtomicBool::new(false);

/// Notes whether a menu is open, once per frame.
pub fn set_menu_open(open: bool) {
    MENU_OPEN.store(open, Ordering::Relaxed);
}

struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = crate::window::Workspace::t(cx);
        if MENU_OPEN.load(Ordering::Relaxed) {
            return div();
        }
        div()
            .max_w(window.viewport_size().width - px(16.0))
            .px(t.len(8.0))
            .py(t.len(4.0))
            .rounded(Radius::ROW)
            .border_1()
            .border_color(Palette::line_strong())
            .bg(Palette::raised())
            .shadow(crate::ui::elevation())
            .text_size(t.small())
            .text_color(Palette::text())
            .font_family(crate::theme::face::SANS)
            .child(self.0.clone())
    }
}

/// A tooltip builder showing `text`.
pub fn text(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}
