//! The tooltips of the list: a chat's whole title and the folder it works in, where the row
//! leaves either out, and a folder's path. They stand at the panel's right edge, level with their
//! row, so they are never in the way of it or of the rows under it.

use gpui::{
    div, point, prelude::*, px, AnyView, App, Context, Empty, Pixels, Point, SharedString, TextRun,
    WeakEntity, Window,
};
use turnout_core::domain::sidebar::{ChatLine, LineId};

use crate::sessions::tilde;
use crate::theme::{Palette, Radius, Type};
use crate::window::Workspace;

/// The space between the panel's edge and a tooltip, and between that and the window's edge.
const APART: f32 = 6.0;

struct RowTip {
    title: Option<SharedString>,
    folder: SharedString,
    /// From where GPUI puts a tooltip, by the pointer, to where this one goes.
    from_pointer: Point<Pixels>,
    width: Pixels,
}

impl Render for RowTip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Workspace::t(cx);
        if crate::tooltip::menu_open() {
            return div();
        }
        let path = div()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis_start()
            .child(self.folder.clone());
        let tip = div()
            .absolute()
            .left(self.from_pointer.x)
            .top(self.from_pointer.y)
            .flex()
            .flex_col()
            .w(self.width)
            .px(t.len(8.0))
            .py(t.len(4.0))
            .rounded(Radius::ROW)
            .border_1()
            .border_color(Palette::line_strong())
            .bg(Palette::raised())
            .shadow(crate::ui::elevation())
            .font_family(crate::theme::face::SANS)
            .text_size(t.small())
            .text_color(Palette::text());
        // It takes no room itself, so GPUI has nothing to move away from the window's edges.
        div().child(match &self.title {
            Some(title) => tip.child(title.clone()).child(path.text_color(Palette::muted())),
            None => tip.child(path),
        })
    }
}

impl Workspace {
    /// Where the tooltip of `line` goes: its top left corner in the window.
    fn tip_place(&self, line: &LineId, t: Type) -> Option<Point<Pixels>> {
        let pane = self.panel.pane();
        let spot = pane.spots.iter().find(|s| s.line.id() == *line)?;
        let list = pane.scroll.bounds();
        let top = list.top() + pane.scroll.offset().y + px(spot.top);
        // Its first line of text is level with the row's.
        let own = t.small() * 1.5 + t.len(8.0) + px(2.0);
        let first = t.len(30.0).min(px(spot.full));
        Some(point(list.right() + px(APART), top + (first - own) / 2.0))
    }
}

/// Shows `title` over `folder` beside `line`, unless `needed` says that the row has it all.
fn beside(
    list: WeakEntity<Workspace>,
    line: LineId,
    title: Option<SharedString>,
    folder: SharedString,
    needed: impl Fn(&Window, Type) -> bool + Clone + 'static,
) -> impl Fn(&mut Window, &mut App) -> AnyView + Clone + 'static {
    move |window, cx| {
        let t = Workspace::t(cx);
        let place = list.read_with(cx, |list, _| list.tip_place(&line, t));
        let place = place.ok().flatten().filter(|_| needed(window, t));
        let Some(place) = place else {
            return cx.new(|_| Empty).into();
        };
        let pointer = window.mouse_position() + point(px(1.0), px(1.0));
        // As wide as what it says, within the window: a longer title goes on under itself.
        let room = window.viewport_size().width - place.x - px(APART);
        let title_wide = title.as_ref().map_or(px(0.0), |s| width_of(s, t.small(), window));
        let words = title_wide.max(width_of(&folder, t.small(), window));
        let around = t.len(16.0) + px(3.0);
        let width = (words + around).ceil().min(t.len(360.0)).min(room);
        cx.new(|_| RowTip {
            title: title.clone(),
            folder: folder.clone(),
            from_pointer: place - pointer,
            width,
        })
        .into()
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

/// The tooltip of `chat`, for a row with `room` for its title; `always` when the row doesn't say
/// which folder it is in.
pub(super) fn of_chat(
    list: WeakEntity<Workspace>,
    chat: &ChatLine,
    room: Pixels,
    always: bool,
) -> impl Fn(&mut Window, &mut App) -> AnyView + Clone + 'static {
    let title: SharedString = chat.title.clone().into();
    let folder = tilde(&chat.folder).into();
    let whole = title.clone();
    beside(list, chat.id.clone(), Some(title), folder, move |window, t| {
        always || width_of(&whole, t.body(), window) > room
    })
}

/// The tooltip of the folder `path`: all of its path.
pub(super) fn of_folder(
    list: WeakEntity<Workspace>,
    path: &str,
) -> impl Fn(&mut Window, &mut App) -> AnyView + Clone + 'static {
    beside(list, LineId::Folder(path.to_owned()), None, tilde(path).into(), |_, _| true)
}
