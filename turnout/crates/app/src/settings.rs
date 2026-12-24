//! Turnout's own settings (text size, code size, theme and spacing), in a small JSON file beside jev-code's config, and
//! the Settings screen. Mode, models and always-allow rules are jev-code's and live there.

use std::path::PathBuf;

use gpui::{div, prelude::*, px, Context, Div, FontWeight};
use turnout_core::domain::motion::Motion;

use crate::icon::Icon;
use crate::theme::{face, Palette, Radius, TextSize, Theme, Type};
use crate::ui::{cmd, kbd, menu, MenuRow};
use crate::window::{Menu, Workspace};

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
    Shortcuts,
    Commands,
    WhatsNew,
    About,
}

impl Page {
    const ALL: [Page; 6] = [
        Page::Appearance,
        Page::Shared,
        Page::Shortcuts,
        Page::Commands,
        Page::WhatsNew,
        Page::About,
    ];

    fn label(self) -> &'static str {
        match self {
            Page::Appearance => "Appearance",
            Page::Shared => "Shared with Kael",
            Page::Shortcuts => "Shortcuts",
            Page::Commands => "Commands",
            Page::WhatsNew => "What's new",
            Page::About => "About",
        }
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
                    .text_color(if on {
                        Palette::text()
                    } else {
                        Palette::text2()
                    })
                    .when(on, |d| d.bg(Palette::raised()))
                    .when(!on, |d| d.hover(|s| s.bg(Palette::hover())))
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
            Page::Shortcuts => shortcuts(t).into_any_element(),
            Page::Commands => commands(t).into_any_element(),
            Page::WhatsNew => whats_new(t).into_any_element(),
            Page::About => about(t).into_any_element(),
        };
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(nav)
            .child(self.resize_handle(
                "resize-settings",
                crate::window::PanelSide::Settings,
                cx,
            ))
            .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .children(self.waiting_strip(t, cx).map(|strip| {
                    div().flex_none().px(t.len(48.0)).pt(t.len(20.0)).child(strip)
                }))
                .child(
            div()
                .id("settings")
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .overflow_y_scroll()
                .track_scroll(&self.settings_scroll)
                .px(t.len(48.0))
                .py(t.len(32.0))
                .child(crate::ui::enter(
                    gpui::SharedString::from(self.settings_page.label()),
                    div()
                        .flex()
                        .flex_col()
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
                        .child(body),
                    4.0,
                )),
            ),
        )
    }

    fn appearance(&self, t: Type, cx: &mut Context<Self>) -> impl IntoElement {
        let current = t.size;
        let mut picker = div()
            .flex()
            .p(t.len(4.0))
            .gap(t.len(4.0))
            .rounded(Radius::CARD)
            .border_1()
            .border_color(Palette::line())
            .bg(Palette::well());
        for size in TextSize::ALL {
            let on = size == current;
            let sample = px(size.body() * 1.15);
            let button = div()
                .id(gpui::ElementId::Name(
                    format!("text-size-{}", size.label()).into(),
                ))
                .relative()
                .focus_visible(crate::ui::focus_ring);
            picker = picker.child(
                self.revealing(button, ("text-size-tab", size as usize), &self.settings_scroll, cx)
                    .flex()
                    .flex_col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap(t.len(2.0))
                    .py(t.len(10.0))
                    .rounded(Radius::CONTROL)
                    .text_color(if on {
                        Palette::text()
                    } else {
                        Palette::text2()
                    })
                    .when(on, |d| d.bg(Palette::raised()))
                    .when(!on, |d| d.hover(|s| s.bg(Palette::hover())))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .justify_center()
                            .h(t.len(26.0))
                            .text_size(sample)
                            .line_height(sample)
                            .child("Aa"),
                    )
                    .child(
                        div()
                            .text_size(t.small())
                            .text_color(if on {
                                Palette::text()
                            } else {
                                Palette::muted()
                            })
                            .child(format!("{} \u{b7} {}", size.label(), size.body() as u32)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.set_text_size(size, cx))),
            );
        }
        let hint = div()
            .flex()
            .items_center()
            .gap(t.len(4.0))
            .text_size(t.small())
            .text_color(Palette::muted())
            .child("Also")
            .child(kbd(cmd(), t))
            .child(kbd("=", t))
            .child("and")
            .child(kbd(cmd(), t))
            .child(kbd("\u{2212}", t))
            .child("anywhere");
        let preview = crate::prose::inline(
            "Blank input now returns `ParseError::EmptyInput` instead of panicking.",
        );
        div()
            .flex()
            .flex_col()
            .gap(t.len(12.0))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .child(div().font_weight(FontWeight::MEDIUM).child("Text size"))
                    .child(hint),
            )
            .child(picker)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(t.len(8.0))
                    .mt(t.len(8.0))
                    .p(t.len(16.0))
                    .rounded(Radius::CARD)
                    .border_1()
                    .border_color(Palette::line())
                    .bg(Palette::surface())
                    .child(
                        div()
                            .text_size(t.small())
                            .text_color(Palette::muted())
                            .child("Preview"),
                    )
                    .child(crate::conversation::styled(&preview)),
            )
            .child(div().my(t.len(8.0)).h(px(1.0)).bg(Palette::line()))
            .child(choice(
                "Code and command text",
                "Follows text size, or set it on its own",
                self.code_size(t, cx),
                t,
            ))
            .child(choice(
                "Theme",
                "Dark, light, or the same as your system",
                self.segments(
                    "theme",
                    Theme::ALL
                        .map(|theme| (theme.label(), Type { theme, ..t }))
                        .to_vec(),
                    t,
                    cx,
                ),
                t,
            ))
            .child(choice(
                "Spacing",
                "How tightly lists and the conversation pack",
                self.segments(
                    "spacing",
                    vec![
                        ("Compact", Type { compact: true, ..t }),
                        (
                            "Comfortable",
                            Type {
                                compact: false,
                                ..t
                            },
                        ),
                    ],
                    t,
                    cx,
                ),
                t,
            ))
            .child(choice(
                "Motion",
                "Reduced shows everything at once, with no fading. System does what this computer's own setting asks",
                self.segments(
                    "motion",
                    Motion::ALL
                        .map(|motion| (motion.label(), Type { motion, ..t }))
                        .to_vec(),
                    t,
                    cx,
                ),
                t,
            ))
    }

    /// A row of choices, the current one raised. Each sets the whole look it carries.
    fn segments(
        &self,
        id: &'static str,
        options: Vec<(&'static str, Type)>,
        t: Type,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut bar = div()
            .flex()
            .flex_none()
            .p(t.len(3.0))
            .gap(t.len(2.0))
            .rounded(Radius::CONTROL)
            .border_1()
            .border_color(Palette::line())
            .bg(Palette::well());
        for (i, (label, look)) in options.into_iter().enumerate() {
            let on = look == t;
            let button = div().id((id, i)).relative().focus_visible(crate::ui::focus_ring);
            let tab = gpui::ElementId::Name(format!("{id}-tab-{i}").into());
            bar = bar.child(
                self.revealing(button, tab, &self.settings_scroll, cx)
                    .flex()
                    .items_center()
                    .h(t.len(26.0))
                    .px(t.len(12.0))
                    .rounded(Radius::ROW)
                    .text_color(if on {
                        Palette::text()
                    } else {
                        Palette::text2()
                    })
                    .when(on, |d| d.bg(Palette::raised()))
                    .when(!on, |d| d.hover(|s| s.bg(Palette::hover())))
                    .cursor_pointer()
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_look(look, cx))),
            );
        }
        bar
    }

    /// The code text size: "Same as text", or a size of its own, from a small menu.
    fn code_size(&self, t: Type, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.menu == Some(Menu::CodeSize);
        let label = t.code.map_or("Same as text".to_owned(), |s| {
            format!("{} \u{b7} {}", s.label(), s.body() as u32 - 1)
        });
        let button = Self::trigger("code-size", div().into_any_element(), label, open, t).relative();
        let mut el = self
            .revealing(button, "code-size-tab", &self.settings_scroll, cx)
            .text_size(t.body())
            .text_color(Palette::text())
            .border_1()
            .border_color(Palette::line_strong())
            .child(Icon::ChevronsUpdown.view(t.icon(), Palette::muted()))
            .on_click(cx.listener(|this, _, _, cx| {
                this.menu = (this.menu != Some(Menu::CodeSize)).then_some(Menu::CodeSize);
                cx.notify();
            }));
        if open {
            let mut m = menu(t).child(
                MenuRow::new("code-same", "Same as text")
                    .checked(t.code.is_none())
                    .render(t)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.set_look(Type { code: None, ..t }, cx);
                    })),
            );
            for s in TextSize::ALL {
                m = m.child(
                    MenuRow::new(("code-size-row", s as usize), s.label())
                        .hint(format!("{} px", s.body() as u32 - 1))
                        .checked(t.code == Some(s))
                        .render(t)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.menu = None;
                            this.set_look(Type { code: Some(s), ..t }, cx);
                        })),
                );
            }
            el = el.child(self.popover_end(m, t, cx));
        }
        el
    }
}

/// A setting: its name and a line under it, the control at the right.
fn choice(title: &'static str, body: &'static str, control: impl IntoElement, t: Type) -> Div {
    div()
        .flex()
        // In a narrow window the control goes under the words.
        .flex_wrap()
        .items_center()
        .gap_x(t.len(16.0))
        .gap_y(t.len(8.0))
        .py(t.len(8.0))
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w(t.len(200.0))
                .gap(t.len(4.0))
                .child(div().font_weight(FontWeight::MEDIUM).child(title))
                .child(
                    div()
                        .text_size(t.small())
                        .text_color(Palette::muted())
                        .child(body),
                ),
        )
        .child(control)
}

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

fn shortcuts(t: Type) -> impl IntoElement {
    let enter = crate::ui::cmd_enter();
    let rows: [(&str, Vec<String>); 8] = [
        ("New chat", vec![cmd().into(), "N".into()]),
        ("Find a chat, or run a command", vec![cmd().into(), "K".into()]),
        ("Send, or reply to a question", vec!["\u{21b5}".into()]),
        ("Allow once, or the next question", vec![enter.into()]),
        ("Stop the turn, or go back", vec!["Esc".into()]),
        (
            "Larger and smaller text",
            vec![cmd().into(), "=".into(), cmd().into(), "\u{2212}".into()],
        ),
        ("Settings", vec![cmd().into(), ",".into()]),
        (
            "Close Turnout",
            vec![cmd().into(), "W".into(), cmd().into(), "Q".into()],
        ),
    ];
    let mut list = div().flex().flex_col();
    for (label, keys) in rows {
        let mut caps = div().flex().flex_none().items_center().gap(t.len(4.0));
        for k in &keys {
            caps = caps.child(kbd(k, t));
        }
        list = list.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(t.len(16.0))
                .py(t.len(10.0))
                .border_b_1()
                .border_color(Palette::line())
                .child(div().min_w_0().child(label))
                .child(caps),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap(t.len(12.0))
        .child(note("Everything here also has a button. The commands you type are under Commands.", t))
        .child(list)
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

/// jev-code's changelog, as built into this copy.
const CHANGELOG: &str = include_str!("../../../../CHANGELOG.md");

fn whats_new(t: Type) -> impl IntoElement {
    let releases = turnout_core::domain::changelog::releases(CHANGELOG, 8);
    let mut list = div().flex().flex_col();
    for (i, r) in releases.iter().enumerate() {
        list = list.child(
            div()
                .flex()
                .flex_col()
                .gap(t.len(6.0))
                .py(t.len(16.0))
                .when(i > 0, |d| d.border_t_1().border_color(Palette::line()))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(t.len(10.0))
                        .child(
                            div()
                                .font_family(face::MONO)
                                .text_size(t.mono())
                                .child(r.version.clone()),
                        )
                        .when(i == 0, |d| {
                            d.child(
                                div()
                                    .text_size(t.small())
                                    .text_color(Palette::muted())
                                    .child("You're on this one"),
                            )
                        }),
                )
                .child(
                    div()
                        .text_color(Palette::text2())
                        .child(crate::conversation::styled(
                            &crate::prose::inline(&r.summary),
                        )),
                ),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap(t.len(4.0))
        .mt(-t.len(14.0))
        .child(note(
            "Read from Kael's changelog, so there's nothing to keep up by hand.",
            t,
        ))
        .child(list)
}

fn about(t: Type) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(t.len(6.0))
        .child(heading("Turnout"))
        .child(note(
            "Kael in a window: the same engine, chats and settings as the terminal.",
            t,
        ))
        .child(
            div()
                .text_size(t.small())
                .text_color(Palette::muted())
                .child(format!("Version {}", env!("CARGO_PKG_VERSION"))),
        )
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
