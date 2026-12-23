//! The menu of commands over the composer while it holds a "/". What each does is in
//! [`crate::commands`].

use gpui::prelude::*;
use gpui::{
    anchored, deferred, div, px, Anchor, Context, FontWeight, MouseMoveEvent, Pixels, Point,
    ScrollHandle, Window,
};
use turnout_core::domain::palette::{
    by_name, matching, offered, unavailable, Action, Entry, Group,
};

use crate::theme::{face, Palette, Radius, Type};
use crate::ui::{cmd, kbd, menu_label};
use crate::window::{Centre, Workspace};

/// The menu over the composer.
#[derive(Default)]
pub(crate) struct Slash {
    /// Esc or a click elsewhere shut it over the "/" that is still there.
    pub(crate) hidden: bool,
    /// The command picked with the arrows or the pointer.
    picked: Option<Action>,
    /// Where the pointer was last, so that rows coming up under a still one pick nothing.
    pointer: Point<Pixels>,
    pub(crate) scroll: ScrollHandle,
    /// How tall the window is.
    pub(crate) window: Pixels,
}

/// What the composer's text asks of the menu.
pub(crate) struct Asked {
    pub(crate) entries: Vec<Entry>,
    /// The words after the command.
    arg: String,
    /// Why the command typed by its name can't run now.
    why_not: Option<&'static str>,
}

impl Workspace {
    /// The commands the composer's text asks for; `None` while the menu is shut. Over a card
    /// there is none: a "/" typed there answers the card.
    pub(crate) fn commands(&self, cx: &Context<Self>) -> Option<Asked> {
        let text = self.composer.read(cx).text();
        let shut = self.slash.hidden
            || self.asking()
            || self.palette.is_some()
            || self.centre != Centre::Conversation;
        if shut || !text.starts_with('/') {
            return None;
        }
        let now = self.state_now(cx);
        let (entries, arg) = matching(text, &offered(&now))?;
        let named = by_name(text).filter(|e| {
            entries.is_empty() && (arg.is_empty() || e.action == Action::Rename)
        });
        Some(Asked {
            why_not: named.and_then(|e| unavailable(e.action, &now)),
            entries,
            arg: arg.to_owned(),
        })
    }

    /// Esc or a click elsewhere: shuts the menu. It stays shut until the "/" goes.
    pub(crate) fn close_commands(&mut self, cx: &mut Context<Self>) {
        self.slash.hidden = self.composer.read(cx).text().starts_with('/');
        self.slash.picked = None;
        cx.notify();
    }

    /// The composer's text is `text` now.
    pub(crate) fn commands_typed(&mut self, text: &str) {
        self.slash.picked = None;
        self.slash.hidden &= text.starts_with('/');
    }

    /// The highlighted one of `entries`: the one picked with the arrows or the pointer, else the
    /// one typed by its name, else the only one there is, unless it is a careful one. `None` with
    /// none of these, when Enter runs nothing.
    pub(crate) fn highlighted(&self, entries: &[Entry], cx: &Context<Self>) -> Option<usize> {
        let at = |action: Action| entries.iter().position(|e| e.action == action);
        let named = || by_name(self.composer.read(cx).text()).and_then(|e| at(e.action));
        let only = || (entries.len() == 1 && !entries[0].careful).then_some(0);
        self.slash.picked.and_then(at).or_else(named).or_else(only)
    }

    /// Moves the highlight up or down, wrapping, and brings it into view; from no highlight,
    /// Down takes the first row and Up the last.
    pub(crate) fn command_step(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(Asked { entries, .. }) = self.commands(cx) else {
            return;
        };
        let n = entries.len() as isize;
        let at = match self.highlighted(&entries, cx) {
            _ if n == 0 => return,
            Some(at) => (at as isize + by).rem_euclid(n),
            None if by < 0 => n - 1,
            None => 0,
        };
        let at = usize::try_from(at).unwrap_or(0);
        // Its place among what the list holds: a heading stands over the first of each group.
        let headed = |i: usize| i == 0 || entries[i].group != entries[i - 1].group;
        let headings = (0..=at).filter(|i| headed(*i)).count();
        let with_heading = headed(at) && (by < 0 || at == 0);
        let place = at + headings - usize::from(with_heading);
        self.slash.scroll.scroll_to_item(place);
        self.slash.picked = entries.get(at).map(|e| e.action);
        cx.notify();
    }

    /// Enter with the menu open: runs the highlighted command. False when the text goes as a
    /// message instead: it is no command. True with matches but none highlighted, so a word that
    /// only matches a label (like "changes" in "Commit the changes") runs nothing and isn't sent.
    pub(crate) fn run_highlighted(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(asked) = self.commands(cx) else {
            return false;
        };
        let at = self.highlighted(&asked.entries, cx);
        match at.and_then(|at| asked.entries.get(at)) {
            Some(entry) => {
                self.run_typed(entry.action, asked.arg, window, cx);
                true
            }
            None => !asked.entries.is_empty() || asked.why_not.is_some(),
        }
    }

    /// Runs a command of the menu, in place of the "/" typed for it.
    fn run_typed(
        &mut self,
        action: Action,
        arg: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer.update(cx, |a, cx| {
            a.take(window, cx);
        });
        self.run_command(action, arg, window, cx);
    }

    /// The menu over the composer, or nothing while it's shut.
    pub(crate) fn command_menu(&self, t: Type, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let Asked { entries, why_not, .. } = self.commands(cx)?;
        let at = self.highlighted(&entries, cx);
        // Under the window's edge, with the message box it is typed in still in sight.
        let room = (self.slash.window - t.len(180.0) - px(18.0)).max(t.len(120.0));
        let head = div()
            .flex()
            .items_center()
            .gap(t.len(8.0))
            .h(t.len(40.0))
            .px(t.len(12.0))
            .border_b_1()
            .border_color(Palette::line())
            .child(
                div()
                    .text_size(t.body())
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(Palette::text())
                    .child("Commands"),
            )
            .child(
                div()
                    .flex_1()
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child("Type to filter"),
            )
            .child(
                div()
                    .flex()
                    .gap(t.len(4.0))
                    .child(kbd("↑", t))
                    .child(kbd("↓", t)),
            )
            .child(kbd("Enter", t))
            .child(kbd("Esc", t));
        let mut list = div()
            .id("command-list")
            .flex()
            .flex_col()
            .max_h(t.len(440.0).min(room))
            .overflow_y_scroll()
            .track_scroll(&self.slash.scroll)
            .p(t.len(4.0));
        if entries.is_empty() {
            list = list.child(
                div()
                    .px(t.len(8.0))
                    .py(t.len(10.0))
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child(why_not.unwrap_or("No matching command. Enter sends it as a message.")),
            );
        }
        let mut group: Option<Group> = None;
        for (i, entry) in entries.iter().enumerate() {
            if group.replace(entry.group) != Some(entry.group) {
                list = list.child(menu_label(entry.group.label(), t));
            }
            list = list.child(self.command_row(i, entry, at == Some(i), t, cx));
        }
        // Nothing is highlighted: Enter waits for a pick, so say how to pick.
        let picks = !entries.is_empty() && at.is_none();
        let does = match (picks, entries.is_empty()) {
            (true, _) => "Enter runs a command typed by its name. Pick another with",
            (false, true) => "",
            (false, false) => "Compact, commit and pull request ask the AI.",
        };
        let foot = div()
            .flex()
            .items_center()
            .gap(t.len(6.0))
            .h(t.len(36.0))
            .px(t.len(12.0))
            .border_t_1()
            .border_color(Palette::line())
            .text_size(t.small())
            .text_color(Palette::muted())
            .child(div().flex_1().min_w_0().truncate().child(does))
            .map(|d| match picks {
                true => d.child(kbd("↑", t)).child(kbd("↓", t)),
                false => d
                    .child(div().flex_none().child("Find a chat with"))
                    .child(kbd(cmd(), t))
                    .child(kbd("K", t)),
            });
        let panel = div()
            .flex()
            .flex_col()
            .w(t.len(520.0))
            .mb(t.len(8.0))
            .rounded(Radius::CARD)
            .border_1()
            .border_color(Palette::line_strong())
            .bg(Palette::surface())
            .shadow(crate::ui::elevation())
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_commands(cx)))
            .child(head)
            .child(list)
            .child(foot);
        Some(
            deferred(
                anchored()
                    .anchor(Anchor::BottomLeft)
                    .snap_to_window_with_margin(px(8.0))
                    .child(panel),
            )
            .with_priority(1),
        )
    }

    fn command_row(
        &self,
        i: usize,
        entry: &Entry,
        lit: bool,
        t: Type,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hint = (!entry.hint.is_empty()).then(|| {
            div()
                .truncate()
                .text_size(t.small())
                .text_color(Palette::muted_on(lit))
                .child(entry.hint)
        });
        let action = entry.action;
        div()
            .id(("command", i))
            .flex()
            .flex_none()
            .items_center()
            .gap(t.len(12.0))
            .h(t.len(30.0))
            .px(t.len(8.0))
            .rounded(Radius::ROW)
            .cursor_pointer()
            .when(lit, |d| d.bg(Palette::hover()))
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                if std::mem::replace(&mut this.slash.pointer, e.position) != e.position
                    && this.slash.picked != Some(action)
                {
                    this.slash.picked = Some(action);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                let arg = this.commands(cx).map(|asked| asked.arg).unwrap_or_default();
                this.run_typed(action, arg, window, cx);
            }))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_baseline()
                    .gap(t.len(8.0))
                    .child(
                        div()
                            .flex_none()
                            .text_size(t.body())
                            .text_color(Palette::text())
                            .child(entry.label),
                    )
                    .children(hint),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(face::MONO)
                    .text_size(t.mono())
                    .text_color(Palette::muted_on(lit))
                    .child(format!("/{}", entry.slug)),
            )
    }
}

