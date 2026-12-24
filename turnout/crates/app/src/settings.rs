//! Turnout's own settings (text size, code size, theme and spacing), in a small JSON file beside
//! Kael's, and the Settings screen, which shows and changes what the terminal keeps too.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui::{div, prelude::*, px, Context, Div, FocusHandle, Pixels, Window};
use turnout_core::application::Steer;
use turnout_core::domain::settings::Setting;

pub(crate) use about::newest;
pub use dropdown::Drop;
pub use file::{first_run, load};
pub use turnout_core::domain::settings::Page;

use crate::icon::Icon;
use crate::theme::{face, Palette, Radius, Theme, Type};
use crate::ui::Kind;
use crate::window::{Centre, Menu, Workspace};

mod about;
mod appearance;
mod connections;
mod dropdown;
pub(crate) mod file;
mod find;
mod held;
mod models;
pub(crate) mod more;
mod new_chats;
mod parts;
mod permissions;
mod read;
mod shortcuts;

/// The folder Turnout keeps its own files in, beside jev-code's config.
pub(crate) fn folder() -> Option<PathBuf> {
    // A test's window reads and writes none of the files of who runs it.
    if cfg!(test) {
        return None;
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("turnout"))
}

/// The widest a page gets, so that a control stays near what it is called.
const WIDEST: Pixels = px(700.0);

/// What a reset changed, to take it back for as long as nothing else was picked since.
enum Undo {
    Look(Type),
    NewChats {
        was: Steer,
        /// What the reset made of it.
        now: Steer,
    },
}

/// What Settings keeps between frames.
#[derive(Default)]
pub(crate) struct State {
    /// The page the last frame showed, and the folder of the chat then.
    shown: Option<(Page, String)>,
    /// What the notice said as Settings opened: another one since then is about Settings.
    said: Option<String>,
    /// What has the keyboard, as of this frame.
    keyboard: Option<FocusHandle>,
    pub(crate) hold: std::rc::Rc<held::Hold>,
    pub(crate) drop: dropdown::DropMenu,
    pub(crate) allowed: permissions::AllowedView,
    pub(crate) keys: models::KeysView,
    pub(crate) spending: models::SpendingView,
    pub(crate) connections: connections::ConnectionsView,
    /// The AIs that were switched just now, until the engine says so too.
    switching: HashMap<String, bool>,
    check: Option<new_chats::CheckField>,
    /// "My command" was picked, and none is typed yet.
    own_check: bool,
    find: Option<find::Find>,
    goal: parts::Goal,
    undo: Option<Undo>,
    /// The versions were copied on this visit.
    copied: bool,
    /// Why the terminal that checks the setup didn't open.
    no_terminal: Option<String>,
}

impl State {
    /// Whether something is searched for.
    pub(crate) fn finding(&self) -> bool {
        self.find.as_ref().is_some_and(|find| !find.query.is_empty())
    }

    /// Whether something of the page is still to come from files, which may move the rest.
    fn reading(&self) -> bool {
        self.allowed.seen.first() || self.connections.all.first()
    }

    #[cfg(test)]
    pub(crate) fn check_field(&self) -> Option<gpui::Entity<crate::input::TextArea>> {
        self.check.as_ref().map(new_chats::CheckField::field)
    }

    #[cfg(test)]
    pub(crate) fn query(&self) -> &str {
        self.find.as_ref().map(|find| find.query.as_str()).unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn goal(&self) -> Option<Setting> {
        self.goal.marked()
    }
}

/// The theme the sun and moon button switches to: the other of dark and light from the one
/// showing now (a System theme counts as whichever the system shows).
pub(crate) fn flipped(showing_light: bool) -> Theme {
    if showing_light {
        Theme::Dark
    } else {
        Theme::Light
    }
}

impl Workspace {
    /// The sun and moon button: switches between dark and light and remembers it, as Settings'
    /// Theme does.
    pub(crate) fn flip_theme(&mut self, cx: &mut Context<Self>) {
        let t = Self::t(cx);
        self.set_look(
            Type {
                theme: flipped(crate::theme::light()),
                ..t
            },
            cx,
        );
    }

    fn page_scroll(&self, t: Type) -> more::PageScroll {
        more::PageScroll(self.settings_scroll.clone(), t)
    }

    /// Opens Settings, or goes back to the chat: at the AIs when none of them can work, else at the
    /// page that was open last.
    pub(crate) fn flip_settings(&mut self, cx: &mut Context<Self>) {
        if self.centre == Centre::Settings {
            self.centre = Centre::Conversation;
        } else {
            self.centre = Centre::Settings;
            if models::none_works(&self.providers) {
                self.settings_page = Page::Models;
            }
        }
        cx.notify();
    }

    /// Opens Settings at `setting`, and marks it.
    pub(crate) fn open_settings_at(&mut self, setting: Setting, cx: &mut Context<Self>) {
        self.stop_finding(cx);
        self.settings_page = setting.page();
        self.centre = Centre::Settings;
        // The keys and the AIs are at the top of their page.
        self.prefs.goal.set(Some(setting));
    }

    fn go_to_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.stop_finding(cx);
        self.prefs.goal.set(None);
        if self.settings_page != page {
            // It was about something on the page that is left.
            self.prefs.said.clone_from(&self.notice);
        }
        self.settings_page = page;
        cx.notify();
    }

    /// Before each frame, whatever it shows: a page starts at its top, however it was opened, and
    /// nothing of one that was left stays open.
    pub(crate) fn settings_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.centre != Centre::Conversation {
            // It shows only over a chat, and would take keys unseen.
            self.shut_session_menu();
        }
        let on = !self.welcome && self.centre == Centre::Settings;
        self.prefs.keyboard = window.focused(cx).filter(|_| on);
        if on {
            self.find_frame(window, cx);
            self.check_field_frame(window, cx);
        } else {
            self.leave_check_field(cx);
        }
        let shows = on.then(|| (self.settings_page, self.session.folder.clone()));
        if shows == self.prefs.shown {
            return;
        }
        let opens = on && self.prefs.shown.is_none();
        self.prefs.shown = shows;
        self.settings_scroll.set_offset(gpui::Point::default());
        self.prefs.hold.let_go();
        if matches!(self.menu, Some(Menu::Setting(_))) {
            self.menu = None;
        }
        self.forget_allowed();
        self.forget_connections();
        self.prefs.spending.forget_failure();
        self.prefs.keys.shut();
        (self.prefs.copied, self.prefs.no_terminal, self.prefs.undo, self.prefs.own_check) = (false, None, None, false);
        if !on {
            self.stop_finding(cx);
            self.prefs.goal.set(None);
            return;
        }
        if opens {
            self.prefs.said.clone_from(&self.notice);
        }
        self.read_spending(cx);
        // A search shows the AIs on every page.
        self.read_keys(cx);
        match self.settings_page {
            Page::Permissions => self.read_allowed(cx),
            Page::Connections => self.read_connections(cx),
            Page::About => self.left.see_news(about::newest()),
            Page::Models | Page::NewChats | Page::Appearance | Page::Shortcuts => {}
        }
    }

    /// The person is back in the window: what they changed elsewhere shows.
    pub(crate) fn back_in_settings(&mut self, cx: &mut Context<Self>) {
        if self.centre != Centre::Settings || self.welcome {
            return;
        }
        self.read_spending(cx);
        self.read_keys(cx);
        match self.settings_page {
            Page::Permissions => self.read_allowed(cx),
            Page::Connections => self.read_connections(cx),
            Page::Models | Page::NewChats | Page::Appearance | Page::Shortcuts | Page::About => {}
        }
    }

    /// The engine said how the AIs are: a switch shows what is so, unless it still waits for the
    /// running turn.
    pub(crate) fn ais_are(&mut self) {
        let (all, waits) = (&self.providers, self.session.busy());
        self.prefs.switching.retain(|id, on| waits && all.iter().any(|p| p.id == *id && p.off == *on));
    }

    /// "Reset to standard" under a page, or the way back after it was pressed.
    fn reset_button(
        &self,
        differs: bool,
        reset: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let undoes = match &self.prefs.undo {
            Some(Undo::Look(_)) => t == Type::default(),
            Some(Undo::NewChats { now, .. }) => self.for_new_chats() == *now,
            None => false,
        };
        // Both are the one button, so the keyboard stays on it.
        let button = if undoes {
            self.press("reset", "Undo the reset", Kind::Quiet, t, cx, |this, _, cx| match this.prefs.undo.take() {
                Some(Undo::Look(look)) => this.set_look(look, cx),
                Some(Undo::NewChats { was, .. }) => this.undo_new_chats(was, cx),
                None => {}
            })
        } else if differs {
            self.press("reset", "Reset to defaults", Kind::Quiet, t, cx, move |this, _, cx| reset(this, cx))
        } else {
            return None;
        };
        Some(div().flex().child(button))
    }

    /// The pages by name, under the way back to the chat and the search.
    fn settings_nav(&self, wide: f32, t: Type, cx: &mut Context<Self>) -> Div {
        let item = |id: String| {
            div()
                .id(gpui::ElementId::Name(id.into()))
                .flex()
                .flex_none()
                .items_center()
                .h(t.len(30.0))
                .px(t.len(10.0))
                .rounded(Radius::ROW)
                .cursor_pointer()
                .tab_index(0)
                .focus_visible(crate::ui::focus_ring)
        };
        let back = item("settings-back".into())
            .gap(t.len(6.0))
            .text_color(Palette::text2())
            .hover(|s| s.bg(Palette::hover()))
            .child(Icon::ArrowLeft.view(t.icon(), Palette::text2()))
            .child("Back to chat")
            .on_click(cx.listener(|this, _, window, cx| {
                this.centre = Centre::Conversation;
                this.type_message(window, cx);
            }));
        let mut nav = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(wide))
            .p(t.len(8.0))
            .gap(t.len(2.0))
            .bg(Palette::chrome())
            .border_r_1()
            .border_color(Palette::line())
            .child(back)
            .children(self.find_field(wide, t, cx));
        for page in Page::ALL {
            let on = page == self.settings_page && !self.prefs.finding();
            let news = page == Page::About && self.left.has_news(&about::newest());
            // From here on they are about Turnout, not about the AIs.
            nav = nav.when(page == Page::Appearance, |d| d.child(crate::ui::divider().mx(t.len(8.0))));
            nav = nav.child(
                item(format!("settings-{}", page.label()))
                    .justify_between()
                    .map(|d| crate::ui::chosen(d, on))
                    .child(page.label())
                    .when(news, |d| {
                        d.child(div().size(t.len(6.0)).rounded_full().bg(Palette::text2()))
                            .tooltip(crate::tooltip::text("Something is new in Turnout"))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.go_to_page(page, cx))),
            );
        }
        nav
    }

    /// What went wrong or is to be known since the page opened: the chat, which says it too, is
    /// behind them.
    fn said_since(&self) -> Option<&String> {
        self.notice.as_ref().filter(|now| self.prefs.said.as_ref() != Some(*now) && !self.look_unsaved)
    }

    pub(crate) fn settings_view(&self, t: Type, viewport_w: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let nav_w = crate::window::clamp_panel_width(crate::window::PanelSide::Settings, self.settings_width, viewport_w);
        let nav = self.settings_nav(nav_w, t, cx);
        let query = self.prefs.find.as_ref().map(|find| find.query.clone()).filter(|query| !query.is_empty());
        let (title, about, body) = match &query {
            Some(query) => (format!("Results for \u{201c}{query}\u{201d}"), "", self.results(query, t, cx)),
            None => {
                let page = self.settings_page;
                let body = match page {
                    Page::Models => self.models_page(t, cx),
                    Page::NewChats => self.new_chats_page(t, cx),
                    Page::Permissions => self.permissions_page(t, cx),
                    Page::Connections => self.connections_page(t, cx),
                    Page::Appearance => self.appearance_page(t, cx),
                    Page::Shortcuts => self.shortcuts_page(t, cx),
                    Page::About => self.about_page(t, cx),
                };
                (page.label().to_owned(), page.about(), body)
            }
        };
        // In the place of what the page is about, so that nothing under it moves.
        let stuck = title == Page::Models.label() && models::none_works(&self.providers);
        let about = if stuck { "No AI can work now. Turn one on, sign in, or add a key." } else { about };
        let side = if viewport_w < ROOMY { px(20.0) } else { px(48.0) };
        let head = div()
            .flex()
            .flex_col()
            .gap(t.len(4.0))
            .child(div().font_family(face::SERIF).text_size(t.headline()).child(title))
            .children((!about.is_empty()).then(|| {
                div().text_color(if stuck { Palette::needs_text() } else { Palette::text2() }).child(about)
            }));
        let page = div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .max_w(WIDEST)
            .gap(t.len(20.0))
            .child(head)
            .child(body);
        // The results change with each letter: only a page comes in.
        let page = match query {
            Some(_) => page.into_any_element(),
            None => crate::ui::enter(gpui::SharedString::from(self.settings_page.label()), page, 4.0).into_any_element(),
        };
        let room = self.prefs.hold.room();
        let scrolls = div()
            .id("settings")
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.settings_scroll)
            .px(side)
            .pt(held::PAD + room.over)
            .pb(held::PAD + room.under)
            .on_scroll(cx.listener(|this, _, _, cx| {
                if this.menu.take_if(|m| matches!(m, Menu::Setting(_))).is_some() {
                    cx.notify();
                }
            }))
            .child(held::page(page, &self.prefs.hold, &self.settings_scroll));
        let strip = self.waiting_strip(t, cx);
        // Under the page: over it, it would push away what is being pressed.
        let foot = |says: Div| div().flex_none().px(side).py(t.len(10.0)).border_t_1().border_color(Palette::line_strong()).child(says.max_w(WIDEST));
        let unsaved = self.look_unsaved.then(|| {
            foot(div().text_color(Palette::failed()).child("Couldn't save this. It lasts until you close Turnout."))
        });
        let said = self.said_since().map(|said| foot(div().child(said.clone())));
        div()
            .relative()
            .flex()
            .flex_1()
            .min_h_0()
            .child(nav)
            .child(self.resize_handle("resize-settings", crate::window::PanelSide::Settings, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .children(strip.map(|strip| div().flex_none().px(side).pt(t.len(20.0)).child(div().max_w(WIDEST).child(strip))))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .child(scrolls)
                            .child(more::edges(&self.settings_scroll, room, t)),
                    )
                    .children(unsaved)
                    .children(said),
            )
            .children(self.drop_menu(t, cx))
    }
}

/// From this wide on the window has room to spare beside a page, in px.
const ROOMY: f32 = 760.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_theme_button_flips_what_shows() {
        assert_eq!(flipped(true), Theme::Dark);
        assert_eq!(flipped(false), Theme::Light);
    }
}
