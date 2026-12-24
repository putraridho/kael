//! Cmd-K as it is drawn: the field, the list under it, and a line that says what Enter does.

use gpui::{
    deferred, div, prelude::*, px, AnyElement, Context, Div, FontWeight, HighlightStyle,
    MouseDownEvent, MouseMoveEvent, SharedString, Stateful, StyledText, Window,
};
use turnout_core::domain::palette::find::Said;
use turnout_core::domain::palette::rank::Found;
use turnout_core::domain::palette::{Action, Entry, Finder, Group, Row};
use turnout_core::domain::session::Mode;
use turnout_core::domain::sidebar::Doing;

use super::Open;
use crate::icon::Icon;
use crate::panel::rows::{age_of, mark};
use crate::theme::{Palette, Radius, Type};
use crate::ui::{elevation, enter, shortcut};
use crate::window::Workspace;

/// How wide it is, how tall its field, its rows, the ones with what was said, and its last line
/// are, and how tall the list gets, at the default text size.
const WIDE: f32 = 600.0;
const FIELD: f32 = 48.0;
const ROW: f32 = 34.0;
const SAID: f32 = 52.0;
pub(super) const FOOT: f32 = 34.0;
const LIST: f32 = 430.0;

/// The space around the rows, and in them before what they say: the field's words stand over
/// theirs.
pub(super) const EDGE: f32 = 6.0;
const IN: f32 = 10.0;

/// How far down the window its top is.
const DOWN: f32 = 0.19;

/// The room kept beside it and under it.
const MARGIN: f32 = 16.0;

/// The heading over `row`, before anything is typed. What is typed for is one list.
fn heading(finder: &Finder, row: &Row) -> Option<&'static str> {
    finder.text().trim().is_empty().then(|| match row {
        Row::Chat(_) => "Chats",
        Row::Command(entry) => entry.group.label(),
        Row::Name(_) => Group::Chat.label(),
    })
}

/// Whether row `at` is the first under its heading.
fn headed(finder: &Finder, at: usize) -> Option<&'static str> {
    let rows = finder.rows();
    let own = heading(finder, rows.get(at)?)?;
    let over = at.checked_sub(1).and_then(|i| heading(finder, &rows[i]));
    (over != Some(own)).then_some(own)
}

/// Where row `at` is among what the list holds, or, `with_heading`, the heading right over it.
pub(super) fn place_of(finder: &Finder, at: usize, with_heading: bool) -> usize {
    let headings = (0..=at).filter(|i| headed(finder, *i).is_some()).count();
    at + headings - usize::from(with_heading && headed(finder, at).is_some())
}

fn icon_of(action: Action) -> Icon {
    match action {
        Action::Compact => Icon::Layers,
        Action::Context => Icon::Ask,
        Action::Cost => Icon::Log,
        Action::Copy => Icon::Copy,
        Action::Export => Icon::Download,
        Action::Rename => Icon::Edit,
        Action::New => Icon::Plus,
        Action::Pin => Icon::Pin,
        Action::Archive | Action::Archived => Icon::Archive,
        Action::Restore => Icon::Rewind,
        Action::Delete => Icon::Trash,
        Action::Stop => Icon::Stop,
        Action::Modes => Icon::ChevronsUpdown,
        Action::Mode(Mode::Ask) => Icon::Ask,
        Action::Mode(Mode::Edit) => Icon::Edit,
        Action::Mode(Mode::Plan) => Icon::Plan,
        Action::Mode(Mode::Auto) => Icon::AutoMode,
        Action::Model => Icon::Auto,
        Action::Effort => Icon::Effort,
        Action::Orchestrate => Icon::Orchestrate,
        Action::Why => Icon::Brain,
        Action::Check | Action::Allowed => Icon::Done,
        Action::Providers => Icon::Layers,
        Action::Privacy => Icon::Folder,
        Action::Diff => Icon::Changes,
        Action::Undo => Icon::Rewind,
        Action::Commit => Icon::Done,
        Action::PullRequest | Action::Fork => Icon::Branch,
        Action::Folder => Icon::Folder,
        Action::Sessions => Icon::PanelLeft,
        Action::List => Icon::ArrowLeft,
        Action::Details => Icon::PanelRight,
        Action::Theme if crate::theme::light() => Icon::Moon,
        Action::Theme => Icon::Sun,
        Action::LargerText => Icon::Plus,
        Action::SmallerText => Icon::Minus,
        Action::Settings => Icon::Settings,
        Action::Help => Icon::FileText,
        Action::Setting(_) => Icon::Settings,
    }
}

/// The key that does the same from anywhere.
fn key_of(action: Action) -> Option<String> {
    match action {
        Action::New => Some(shortcut("N")),
        Action::Settings => Some(shortcut(",")),
        Action::LargerText => Some(shortcut("+")),
        Action::SmallerText => Some(shortcut("-")),
        _ => None,
    }
}

/// What Enter does to `row`.
fn enter_does(row: &Row) -> String {
    match row {
        Row::Chat(found) if found.said.is_some() => "Enter opens the chat at these words".into(),
        Row::Chat(found) if found.chat.open => "Enter goes back to this chat".into(),
        Row::Chat(_) => "Enter opens the chat".into(),
        Row::Name(_) => "Enter gives this chat that name".into(),
        Row::Command(entry) => format!("Enter {}", entry.does()),
    }
}

/// The line under the rows.
fn foot(open: &Open) -> String {
    let picked = open.finder.at().and_then(|at| open.finder.rows().get(at));
    match picked {
        _ if open.finder.old() && open.late() => LOOKING.into(),
        Some(row) => enter_does(row),
        None => "Pick one with the arrows, or type all of its name".into(),
    }
}

/// Said once the store takes its time.
const LOOKING: &str = "Looking through what was said\u{2026}";

impl Workspace {
    /// Cmd-K, or nothing while it is shut.
    pub(crate) fn palette_view(
        &mut self,
        t: Type,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        self.palette_offers(cx);
        let open = self.palette.as_ref()?;
        let runs = |r: &Row| matches!(r, Row::Chat(f) if f.chat.doing == Doing::Running);
        if !crate::theme::still() && open.finder.rows().iter().any(runs) {
            self.beat(cx);
        }
        let open = self.palette.as_ref()?;
        let view = window.viewport_size();
        let wide = t.len(WIDE).min(view.width - px(2.0 * MARGIN));
        let top = (view.height * DOWN).round();
        let room = view.height - top - t.len(FIELD) - t.len(FOOT) - px(MARGIN);
        let tall = t.len(LIST).min(room).max(t.len(ROW));

        let rows = open.finder.rows();
        // Rows for the words before stay as they are for a moment, then say that they are.
        let at = open.finder.at().filter(|_| !(open.finder.old() && open.late()));
        let line = if rows.is_empty() { px(0.0) } else { t.len(FOOT) };
        let mut list = div()
            .id("palette-list")
            .flex()
            .flex_col()
            .max_h(tall)
            .min_h(open.held.min(tall + t.len(FOOT)) - line)
            .overflow_y_scroll()
            .track_scroll(&open.scroll)
            .p(t.len(EDGE));
        for (i, row) in rows.iter().enumerate() {
            if let Some(title) = headed(&open.finder, i) {
                list = list.child(section(title, i == 0, t));
            }
            list = list.child(self.palette_row(i, row, at == Some(i), t, cx));
        }
        if rows.is_empty() {
            let why = open.why_not.unwrap_or("No chat or command matches");
            list = list.child(nothing(if open.late() { LOOKING } else { why }, t));
        }
        let foot = (!rows.is_empty()).then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(t.len(FOOT))
                .px(t.len(EDGE + IN))
                .border_t_1()
                .border_color(Palette::line())
                .text_size(t.small())
                .text_color(Palette::muted())
                .child(div().min_w_0().truncate().child(foot(open)))
        });
        let panel = div()
            .flex()
            .flex_col()
            .w(wide)
            .rounded(Radius::CARD)
            .border_1()
            .border_color(Palette::line_strong())
            .bg(Palette::surface())
            .shadow(elevation())
            .occlude()
            .capture_any_mouse_down(cx.listener(|this, _, _, _| {
                if let Some(open) = &mut this.palette {
                    open.finder.wait_no_more();
                }
            }))
            .child(field(open, t))
            .child(list)
            .children(foot);
        Some(
            deferred(
                div()
                    .id("palette-around")
                    .absolute()
                    .size_full()
                    .occlude()
                    .bg(Palette::dim())
                    .on_any_mouse_down(cx.listener(|this, _: &MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        window.prevent_default();
                        this.close_palette(window, cx);
                    }))
                    .child(
                        div()
                            .absolute()
                            .top(top)
                            .left(((view.width - wide) / 2.0).round())
                            .child(enter("palette", panel, -4.0)),
                    ),
            )
            .with_priority(3),
        )
    }

    fn palette_row(
        &self,
        i: usize,
        row: &Row,
        lit: bool,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let said = match row {
            Row::Chat(found) => found.said.as_ref(),
            Row::Command(_) | Row::Name(_) => None,
        };
        let line = match row {
            Row::Chat(found) => self.chat_line(found, lit, t),
            Row::Command(entry) => command_line(entry, lit, t),
            Row::Name(title) => {
                let words = format!("Rename this chat to \u{201c}{title}\u{201d}");
                line(Icon::Edit, words.into(), t)
            }
        };
        div()
            .id(("palette-row", i))
            .flex()
            .flex_col()
            .flex_none()
            .justify_center()
            .h(t.len(if said.is_some() { SAID } else { ROW }))
            .px(t.len(IN))
            .rounded(Radius::ROW)
            .cursor_pointer()
            .when(lit, |d| d.bg(Palette::hover()))
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                this.palette_point(i, e.position, cx);
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                let open = this.palette.as_ref();
                if let Some(row) = open.and_then(|open| open.finder.rows().get(i)).cloned() {
                    this.run_row(row, window, cx);
                }
            }))
            .child(line)
            .children(said.map(|said| quote(said, lit, t)))
    }

    /// A chat's title, its folder, and what it is doing or how old it is, as in the panel.
    fn chat_line(&self, found: &Found, lit: bool, t: Type) -> Div {
        let chat = &found.chat;
        let rest: AnyElement = match mark(chat.doing, self.moving.borrow().loop_clock(), t) {
            _ if chat.open => div().child("Open").into_any_element(),
            Some(mark) => mark,
            None if chat.draft || chat.unsent => div().child("Draft").into_any_element(),
            None => div().child(age_of(chat)).into_any_element(),
        };
        let tag = found.tag.as_ref().map(|tag| quiet(lit, t).child(format!("#{tag}")));
        line(Icon::Chat, chat.title.clone().into(), t)
            .children(tag)
            .child(div().flex_1())
            .child(quiet(lit, t).max_w(t.len(180.0)).truncate().child(self.folder_of(chat)))
            .child(quiet(lit, t).flex().justify_end().min_w(t.len(30.0)).child(rest))
    }
}

/// The field, with its glyph over the rows' and its words over theirs.
fn field(open: &Open, t: Type) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.len(10.0))
        .h(t.len(FIELD))
        .px(t.len(EDGE + IN))
        .border_b_1()
        .border_color(Palette::line())
        .text_size(t.lead())
        .child(Icon::Search.view(t.icon(), Palette::muted()))
        .child(div().flex().flex_1().min_w_0().child(open.field.clone()))
}

/// The heading over a group, as over the panel's.
fn section(title: &'static str, first: bool, t: Type) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(t.len(26.0))
        .when(!first, |d| d.mt(t.len(8.0)))
        .px(t.len(IN))
        .text_size(t.small())
        .font_weight(FontWeight::MEDIUM)
        .text_color(Palette::muted())
        .child(title)
}

/// Small words that say something about a row, which may be `lit`.
fn quiet(lit: bool, t: Type) -> Div {
    div()
        .flex_none()
        .whitespace_nowrap()
        .text_size(t.small())
        .text_color(Palette::muted_on(lit))
}

/// The start of a row: its glyph and its words, which give way to what comes after.
fn line(icon: Icon, words: SharedString, t: Type) -> Div {
    div()
        .flex()
        .w_full()
        .items_center()
        .gap(t.len(10.0))
        .h(t.len(20.0))
        .child(icon.view(t.icon(), Palette::muted()))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(t.body())
                .text_color(Palette::text())
                .child(words),
        )
}

fn command_line(entry: &Entry, lit: bool, t: Type) -> Div {
    line(icon_of(entry.action), entry.label.into(), t)
        .child(div().flex_1())
        .children(key_of(entry.action).map(|key| quiet(lit, t).child(key)))
}

/// What was said around the words, which stand out in it, under the title.
fn quote(said: &Said, lit: bool, t: Type) -> Div {
    let found = HighlightStyle {
        color: Some(Palette::text().into()),
        ..HighlightStyle::default()
    };
    let marks = said.marks.iter().map(|m| (m.clone(), found));
    div()
        .h(t.len(18.0))
        .pl(t.icon() + t.len(10.0))
        .truncate()
        .text_size(t.small())
        .text_color(Palette::muted_on(lit))
        .child(StyledText::new(said.text.clone()).with_highlights(marks))
}

/// In place of the rows when there are none.
fn nothing(says: &'static str, t: Type) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(t.len(ROW))
        .px(t.len(IN))
        .text_size(t.body())
        .text_color(Palette::muted())
        .child(says)
}
