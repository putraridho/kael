//! Turnout's own settings (text size, code size, theme and spacing), in a small JSON file beside jev-code's config, and
//! the Settings screen. Mode, models and always-allow rules are jev-code's and live there.

use std::path::PathBuf;

use gpui::{div, prelude::*, px, Context, Div, FontWeight, Pixels};
use turnout_core::domain::motion::Motion;

use crate::theme::{face, Palette, Radius, TextSize, Theme, Type};
use crate::window::{Centre, Menu, Workspace};

mod allowed;
mod appearance;
mod code_size;
mod held;
mod keys;
pub(crate) mod more;
mod news;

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

fn file() -> Option<PathBuf> {
    Some(folder()?.join("settings.json"))
}

fn parse(text: &str) -> Type {
    let v: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
    let get = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_owned();
    let size = |name: String| TextSize::ALL.into_iter().find(|s| s.label() == name);
    Type {
        size: size(get("text_size")).unwrap_or_default(),
        code: size(get("code_text")),
        theme: Theme::ALL
            .into_iter()
            .find(|th| th.label() == get("theme"))
            .unwrap_or_default(),
        compact: get("spacing") == "Compact",
        motion: Motion::ALL
            .into_iter()
            .find(|m| m.label() == get("motion"))
            .unwrap_or_default(),
    }
}

/// Whether Turnout has never been opened here: no settings file yet.
pub fn first_run() -> bool {
    file().is_some_and(|f| !f.exists())
}

/// The saved look, else the defaults.
pub fn load() -> Type {
    file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|t| parse(&t))
        .unwrap_or_default()
}

/// Saves the look for the next time.
pub fn save(t: Type) -> std::io::Result<()> {
    if let Some(f) = file() {
        if let Some(dir) = f.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let spacing = if t.compact { "Compact" } else { "Comfortable" };
        let json = serde_json::json!({
            "text_size": t.size.label(),
            "code_text": t.code.map(TextSize::label),
            "theme": t.theme.label(),
            "spacing": spacing,
            "motion": t.motion.label(),
        });
        std::fs::write(f, json.to_string())?;
    }
    Ok(())
}

/// The sections of Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Appearance,
    Shared,
    Allowed,
    Shortcuts,
    Commands,
    WhatsNew,
    About,
}

impl Page {
    const ALL: [Page; 7] = [
        Page::Appearance,
        Page::Shared,
        Page::Allowed,
        Page::Shortcuts,
        Page::Commands,
        Page::WhatsNew,
        Page::About,
    ];

    fn label(self) -> &'static str {
        match self {
            Page::Appearance => "Appearance",
            Page::Shared => "Shared with Kael",
            Page::Allowed => "Always allowed",
            Page::Shortcuts => "Shortcuts",
            Page::Commands => "Commands",
            Page::WhatsNew => "What's new",
            Page::About => "About",
        }
    }
}

/// The widest a page gets, so that a control stays near what it is called.
const WIDEST: Pixels = px(700.0);

/// What Settings keeps between frames.
#[derive(Default)]
pub(crate) struct State {
    /// The page the last frame showed, and the folder of the chat then.
    shown: Option<(Page, String)>,
    pub(crate) hold: std::rc::Rc<held::Hold>,
    pub(crate) code: code_size::CodeMenu,
    pub(crate) allowed: allowed::AllowedView,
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

    /// Before each frame, whatever it shows: a page starts at its top, however it was opened, and
    /// nothing of one that was left stays open.
    pub(crate) fn settings_frame(&mut self, cx: &mut Context<Self>) {
        let on = !self.welcome && self.centre == Centre::Settings;
        let shows = on.then(|| (self.settings_page, self.session.folder.clone()));
        if shows == self.prefs.shown {
            return;
        }
        self.prefs.shown = shows;
        self.settings_scroll.set_offset(gpui::Point::default());
        self.prefs.hold.let_go();
        if self.menu == Some(Menu::CodeSize) {
            self.menu = None;
        }
        self.forget_allowed();
        if on && self.settings_page == Page::Allowed {
            self.read_allowed(cx);
        }
    }

    pub(crate) fn settings_view(
        &self,
        t: Type,
        viewport_w: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let nav_w = crate::window::clamp_panel_width(
            crate::window::PanelSide::Settings,
            self.settings_width,
            viewport_w,
        );
        let mut nav = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(nav_w))
            .p(t.len(8.0))
            .gap(t.len(2.0))
            .bg(Palette::chrome())
            .border_r_1()
            .border_color(Palette::line());
        for page in Page::ALL {
            let on = page == self.settings_page;
            nav = nav.child(
                div()
                    .id(gpui::ElementId::Name(
                        format!("settings-{}", page.label()).into(),
                    ))
                    .flex()
                    .items_center()
                    .h(t.len(30.0))
                    .px(t.len(10.0))
                    .rounded(Radius::ROW)
                    .map(|d| crate::ui::chosen(d, on))
                    .cursor_pointer()
                    .tab_index(0)
                    .focus_visible(crate::ui::focus_ring)
                    .child(page.label())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings_page = page;
                        cx.notify();
                    })),
            );
        }
        let body = match self.settings_page {
            Page::Appearance => self.appearance(t, cx).into_any_element(),
            Page::Shared => shared(t).into_any_element(),
            Page::Allowed => self.always_allowed(t, cx).into_any_element(),
            Page::Shortcuts => keys::shortcuts(t, cx).into_any_element(),
            Page::Commands => commands(t).into_any_element(),
            Page::WhatsNew => self.whats_new(t, cx).into_any_element(),
            Page::About => news::about(t).into_any_element(),
        };
        let side = if viewport_w < ROOMY { px(24.0) } else { px(48.0) };
        let page = div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .max_w(WIDEST)
            .gap(t.len(20.0))
            .child(
                div()
                    .font_family(face::SERIF)
                    .text_size(t.headline())
                    .child(self.settings_page.label()),
            )
            .when(self.look_unsaved, |d| {
                d.child(
                    div()
                        .text_color(Palette::failed())
                        .child("Couldn't save this. It lasts until you close Turnout."),
                )
            })
            .child(body);
        let page = crate::ui::enter(gpui::SharedString::from(self.settings_page.label()), page, 4.0);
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
                if this.menu.take_if(|m| *m == Menu::CodeSize).is_some() {
                    cx.notify();
                }
            }))
            .child(held::page(page, &self.prefs.hold, &self.settings_scroll));
        let strip = self.waiting_strip(t, cx);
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
                    .children(strip.map(|strip| div().flex_none().px(side).pt(t.len(20.0)).child(strip)))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .child(scrolls)
                            .child(more::edges(&self.settings_scroll, room, t)),
                    ),
            )
            .children(self.code_size_menu(t, cx))
    }
}

/// From this wide on the window has room to spare beside a page, in px.
const ROOMY: f32 = 760.0;

fn heading(text: &'static str) -> Div {
    div().font_weight(FontWeight::MEDIUM).child(text)
}

fn note(text: &'static str, t: Type) -> Div {
    note_of(text.into(), t)
}

fn note_of(text: String, t: Type) -> Div {
    div()
        .text_size(t.small())
        .text_color(Palette::text2())
        .child(text)
}

fn row(title: &'static str, body: &'static str, t: Type) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(t.len(2.0))
        .child(heading(title))
        .child(note(body, t))
}

fn shared(t: Type) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(t.len(18.0))
        .child(note(
            "Turnout is Kael in a window. The two share what is below.",
            t,
        ))
        .child(row("Chats", "Every chat started here or in the terminal shows in both, within two seconds.", t))
        .child(row("Mode and model", "New chats start with what you picked last, here or in the terminal. A terminal that is open already uses it after a restart. Each chat keeps its own mode. While a chat is open in both, a stricter mode counts in both, and a looser one only where you picked it. When you open it again, it has the mode picked last.", t))
        .child(row("Always allow", "A command you always allow here is allowed in the terminal too, for the same folder.", t))
        .child(row("Settings files", "Local-only mode, your profile and Kael's settings for models and privacy in config.env count here too. The theme and the bell are the terminal's own. Turnout reads config.env when it starts, so restart Turnout after you change it.", t))
        .children(turnout_core::infrastructure::engine::settings_files_problems().iter().map(|why| {
            div()
                .text_size(t.small())
                .text_color(Palette::failed())
                .child(format!("Doesn't count: {why}"))
        }))
}

/// Every command "/" has, with the words it takes.
fn commands(t: Type) -> impl IntoElement {
    let mut list = div().flex().flex_col();
    for entry in turnout_core::domain::palette::with_slash() {
        let names: Vec<String> = entry.names().map(|n| format!("/{n}")).collect();
        let takes = (!entry.takes.is_empty()).then(|| note_of(format!("Takes {}", entry.takes), t));
        list = list.child(
            div()
                .flex()
                // In a narrow window what it does goes under the name.
                .flex_wrap()
                .items_start()
                .gap_x(t.len(16.0))
                .gap_y(t.len(2.0))
                .py(t.len(8.0))
                .border_b_1()
                .border_color(Palette::line())
                .child(
                    div()
                        .flex_none()
                        .w(t.len(190.0))
                        .font_family(face::MONO)
                        .text_size(t.mono())
                        .child(names.join(" ")),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w(t.len(200.0))
                        .child(entry.label)
                        .children(takes),
                ),
        );
    }
    let say = format!("Type / in the message box. {} runs these too, and finds your chats.", crate::ui::shortcut("K"));
    div()
        .flex()
        .flex_col()
        .gap(t.len(12.0))
        .child(note_of(say, t))
        .child(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_saved_size_and_ignores_junk() {
        assert_eq!(parse(r#"{"text_size":"Large"}"#).size, TextSize::Large);
        assert_eq!(parse("not json"), Type::default());
        assert_eq!(parse(r#"{"text_size":"Huge"}"#), Type::default());
        let t = parse(r#"{"code_text":"Small","theme":"Light","spacing":"Compact"}"#);
        assert_eq!(t.code, Some(TextSize::Small));
        assert_eq!(t.theme, Theme::Light);
        assert!(t.compact);
        assert_eq!(t.motion, Motion::System);
        assert_eq!(parse(r#"{"motion":"Reduced"}"#).motion, Motion::Reduced);
        assert_eq!(parse(r#"{"motion":"Full"}"#).motion, Motion::Full);
    }

    #[test]
    fn the_theme_button_flips_what_shows() {
        assert_eq!(flipped(true), Theme::Dark);
        assert_eq!(flipped(false), Theme::Light);
    }
}
