//! The tooltip of a chat: its whole title, and the folder it works in. It shows only where the
//! row leaves either out, so it isn't in the way of the rows under it.

use gpui::{div, prelude::*, AnyView, App, Context, Pixels, SharedString, TextRun, Window};

use crate::theme::{Palette, Radius};
use crate::window::Workspace;

struct ChatTip {
    /// The row shows less than this.
    room: Pixels,
    always: bool,
    title: SharedString,
    folder: SharedString,
}

impl Render for ChatTip {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Workspace::t(cx);
        let cut = || width_of(&self.title, t.body(), window) > self.room;
        if crate::tooltip::menu_open() || !(self.always || cut()) {
            return div();
        }
        div()
            .flex()
            .flex_col()
            .max_w(t.len(360.0))
            .px(t.len(8.0))
            .py(t.len(5.0))
            .rounded(Radius::ROW)
            .border_1()
            .border_color(Palette::line_strong())
            .bg(Palette::raised())
            .shadow(crate::ui::elevation())
            .font_family(crate::theme::face::SANS)
            .text_size(t.small())
            .text_color(Palette::text())
            .child(self.title.clone())
            .child(
                div()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_start()
                    .text_color(Palette::muted())
                    .child(self.folder.clone()),
            )
    }
}

/// How wide `text` is on one line in the app's own face.
pub(super) fn width_of(text: &SharedString, size: Pixels, window: &Window) -> Pixels {
    let run = TextRun {
        len: text.len(),
        font: gpui::font(crate::theme::face::SANS),
        color: gpui::black(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text.clone(), size, &[run], None)
        .width
}

/// Builds the tooltip of the chat called `title` in `folder`, for a row with `room` for the
/// title; `always` when the row doesn't say which folder it is in.
pub(super) fn of_chat(
    title: &str,
    folder: &str,
    room: Pixels,
    always: bool,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let (title, folder): (SharedString, SharedString) =
        (title.to_owned().into(), folder.to_owned().into());
    move |_, cx| {
        cx.new(|_| ChatTip {
            title: title.clone(),
            folder: folder.clone(),
            room,
            always,
        })
        .into()
    }
}
