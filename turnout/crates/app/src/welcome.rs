//! The first window: what Turnout found from jev-code, the folder, how much the AI may do
//! before it asks, and the text size. Shown once, until "Open" is pressed.

use gpui::{div, prelude::*, Context, Div, Focusable, FontWeight, Hsla};
use turnout_core::domain::session::Mode;
use turnout_core::infrastructure::engine::now_ms;

use crate::conversation::state_words;
use crate::icon::{self, Icon};
use crate::sessions::{folder_name, tilde};
use crate::theme::{face, Palette, Radius, TextSize, Type};
use crate::ui::{cmd, kbd, menu, rich, Button, Kind, MenuRow};
use crate::window::{Menu, Workspace};

/// The name of a folder as the button that opens it has room for.
fn short(name: &str) -> String {
    const MOST: usize = 24;
    match name.chars().count() > MOST {
        true => name.chars().take(MOST - 1).chain(['\u{2026}']).collect(),
        false => name.to_owned(),
    }
}

/// The three choices shown, each one of jev-code's modes.
const CHOICES: [(Mode, &str, &str); 3] = [
    (
        Mode::Ask,
        "Ask before changes",
        "Reads freely, asks before editing or running",
    ),
    (
        Mode::Plan,
        "Plan first",
        "Reads and writes a plan, changes nothing",
    ),
    (
        Mode::Auto,
        "Full auto",
        "Runs everything, asks only about protected files. Shown in amber",
    ),
];

fn step(
    n: &'static str,
    title: &'static str,
    note: Option<String>,
    body: impl IntoElement,
    t: Type,
) -> Div {
    div()
        .flex()
        .gap(t.len(20.0))
        .child(
            div()
                .w(t.len(18.0))
                .flex_none()
                .font_family(face::SERIF)
                .text_size(t.len(24.0))
                .line_height(t.len(24.0))
                .text_color(Palette::muted())
                .child(n),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(t.len(12.0))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(t.len(10.0))
                        .child(div().font_weight(FontWeight::MEDIUM).child(title))
                        .children(note.map(|n| {
                            div()
                                .text_size(t.small())
                                .text_color(Palette::muted())
                                .child(n)
                        })),
                )
                .child(body),
        )
}

fn card(t: Type) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(Radius::CARD)
        .border_1()
        .border_color(Palette::line())
        .bg(Palette::surface())
        .overflow_hidden()
        .text_size(t.body())
}

fn foot(text: &'static str, t: Type) -> Div {
    div()
        .max_w_full()
        .text_size(t.small())
        .text_color(Palette::muted())
        .child(text)
}

impl Workspace {
    pub(crate) fn welcome_view(&self, t: Type, cx: &mut Context<Self>) -> impl IntoElement {
        let folder = self.session.folder.clone();
        let name = folder_name(&folder).to_owned();

        // 1. Models.
        let found = self.providers.iter().filter(|p| p.set_up).count();
        let found_any = found > 0;
        let mut models = card(t);
        for (i, p) in self.providers.iter().enumerate() {
            // Signed in, one may still be kept from turns by something signing in wouldn't change.
            let words = match p.ready {
                true if p.detail.is_empty() => "from Kael".to_owned(),
                true => format!("{} \u{b7} from Kael", p.detail),
                false => state_words(p, now_ms()),
            };
            let color = if p.ready { Palette::text2() } else { Palette::muted() };
            let right = div().min_w_0().text_size(t.small()).text_color(color).child(rich(&words));
            let mark = if p.ready {
                icon::provider(&p.id, t.icon(), Palette::text()).into_any_element()
            } else {
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(t.icon())
                    .child(
                        div()
                            .size(t.len(10.0))
                            .rounded_full()
                            .border_1()
                            .border_color(Palette::muted()),
                    )
                    .into_any_element()
            };
            models = models.child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.len(10.0))
                    .min_h(t.len(44.0))
                    .py(t.len(6.0))
                    .px(t.len(14.0))
                    .when(i > 0, |d| d.border_t_1().border_color(Palette::line()))
                    .child(mark)
                    .child(
                        div()
                            .flex_1()
                            .text_color(if p.ready {
                                Palette::text()
                            } else {
                                Palette::text2()
                            })
                            .child(p.name.clone()),
                    )
                    .child(right)
                    .children(self.ai_help("welcome", p, &self.settings_scroll, t, cx)),
            );
        }
        let again = self.look_again_button("welcome", &self.settings_scroll, t, cx);
        let found = match found {
            0 => "None is ready yet".to_owned(),
            1 => "Found 1 that Kael uses".to_owned(),
            n => format!("Found {n} that Kael uses"),
        };

        let tip = match found_any {
            true => "You can sign in to the rest later. Work goes to whichever is ready.",
            false => "Turnout works with an AI you have. Install Claude Code or Codex, sign in to it, and look again.",
        };

        // 2. Folder.
        let here = self.saved.iter().filter(|s| s.folder == folder).count();
        let folder_row = card(t).child(
            div()
                .flex()
                .items_center()
                .gap(t.len(10.0))
                .px(t.len(14.0))
                .py(t.len(10.0))
                .child(Icon::Folder.view(t.icon(), Palette::text2()))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().child(name.clone()))
                        .child(
                            div()
                                .truncate()
                                .font_family(face::MONO)
                                .text_size(t.mono())
                                .text_color(Palette::muted())
                                .child(tilde(&folder)),
                        ),
                )
                .when(here > 0, |d| {
                    d.child(
                        div()
                            .text_size(t.small())
                            .text_color(Palette::text2())
                            .child(match here {
                                1 => "1 chat from the terminal".to_owned(),
                                n => format!("{n} chats from the terminal"),
                            }),
                    )
                })
                .child(
                    self.revealing(
                        Button::new("welcome-folder", "Choose\u{2026}").kind(Kind::Secondary).render(t),
                        "welcome-folder-tab",
                        &self.settings_scroll,
                        cx,
                    )
                        .on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx))),
                ),
        );

        // 3. When the AI wants to do something.
        let mut choices = div().flex().gap(t.len(10.0));
        for (mode, title, meaning) in CHOICES {
            let on = self.session.mode == mode;
            let amber = mode == Mode::Auto && on;
            let border: Hsla = if amber {
                Palette::needs().into()
            } else if on {
                Palette::text2().into()
            } else {
                Palette::line().into()
            };
            choices = choices.child(
                self.revealing(
                    div().id(("welcome-mode", mode as usize)).relative().focus_visible(crate::ui::focus_ring),
                    ("welcome-mode-tab", mode as usize),
                    &self.settings_scroll,
                    cx,
                )
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .gap(t.len(10.0))
                    .p(t.len(14.0))
                    .rounded(Radius::CARD)
                    .border_1()
                    .border_color(border)
                    .bg(Palette::surface())
                    .cursor_pointer()
                    .when(!on, |d| d.hover(|s| s.bg(Palette::hover())))
                    .child(crate::composer::tick(on, false, t))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(t.len(2.0))
                            .child(
                                div()
                                    .text_color(if amber {
                                        Palette::needs_text()
                                    } else {
                                        Palette::text()
                                    })
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_size(t.small())
                                    .text_color(Palette::muted())
                                    .child(meaning),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pick_mode(mode, cx);
                    })),
            );
        }

        // Text size, and open.
        let open_menu = self.menu == Some(Menu::TextSize);
        let mut size = Self::trigger(
            "welcome-size",
            div().into_any_element(),
            format!("{} \u{b7} {}", t.size.label(), t.size.body() as u32),
            open_menu,
            t,
        )
        .border_1()
        .border_color(Palette::line_strong())
        .on_click(cx.listener(|this, _, _, cx| {
            this.menu = if this.menu == Some(Menu::TextSize) {
                None
            } else {
                Some(Menu::TextSize)
            };
            cx.notify();
        }));
        if open_menu {
            let mut m = menu(t);
            for s in TextSize::ALL {
                m = m.child(
                    MenuRow::new(("welcome-size-row", s as usize), s.label())
                        .hint(format!("{} px", s.body() as u32))
                        .checked(s == t.size)
                        .render(t)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.menu = None;
                            this.set_text_size(s, cx);
                        })),
                );
            }
            size = size.child(self.popover(m, t, cx));
        }
        let footer = div()
            .flex()
            // In a narrow window with large text the button goes under the rest.
            .flex_wrap()
            .items_center()
            .gap(t.len(8.0))
            .w_full()
            .max_w(t.len(660.0))
            .px(t.len(24.0))
            .py(t.len(14.0))
            .text_size(t.small())
            .text_color(Palette::muted())
            .child("Text size")
            .child(size)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.len(4.0))
                    .child(kbd(cmd(), t))
                    .child(kbd("=", t)),
            )
            .child("and")
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.len(4.0))
                    .child(kbd(cmd(), t))
                    .child(kbd("\u{2212}", t)),
            )
            .child("anytime")
            .child(div().flex_1())
            .child(
                self.revealing(
                    Button::new("welcome-open", format!("Open {}", short(&name)))
                        .icon(Icon::Send)
                        .kind(Kind::Primary)
                        .key("\u{21b5}")
                        .render(t),
                    "welcome-open-tab",
                    &self.settings_scroll,
                    cx,
                )
                    .on_click(cx.listener(|this, _, window, cx| this.finish_welcome(window, cx))),
            );

        // The way in stays in sight however low the window is.
        let page = div().id("welcome").track_scroll(&self.settings_scroll).flex().flex_1().min_h_0().w_full().items_start().justify_center().overflow_y_scroll().child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .max_w(t.len(660.0))
                .px(t.len(24.0))
                .py(t.len(44.0))
                .gap(t.len(28.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(t.len(8.0))
                        .child(div().font_family(face::SERIF).text_size(t.headline()).child("Welcome to Turnout"))
                        .child(div().text_color(Palette::text2()).child(
                            "Kael in a window. It uses the same chats, sign-ins and settings as Kael in your terminal, so most of this is already filled in.",
                        )),
                )
                .child(step(
                    "1",
                    "Models",
                    Some(found),
                    div()
                        .flex()
                        .flex_col()
                        .gap(t.len(10.0))
                        .child(models)
                        .children(self.notice.clone().map(|notice| {
                            div().text_size(t.small()).text_color(Palette::text2()).child(notice)
                        }))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(t.len(4.0))
                                .items_center()
                                .justify_between()
                                .child(foot(tip, t))
                                .children(again),
                        ),
                    t,
                ))
                .child(step("2", "Folder", None, folder_row, t))
                .child(step(
                    "3",
                    "When the AI wants to do something",
                    Some(if self.session.mode == Mode::Edit {
                        "Kael is in edit mode; pick one to change it".into()
                    } else {
                        "Same choice as Kael's mode".into()
                    }),
                    div()
                        .flex()
                        .flex_col()
                        .gap(t.len(10.0))
                        .child(choices)
                        .child(foot("Questions from the AI always wait for you, whichever you pick.", t)),
                    t,
                )),
        );
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .items_center()
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(page)
                    .child(crate::settings::more::edges(&self.settings_scroll, Default::default(), t)),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_center()
                    .w_full()
                    .border_t_1()
                    .border_color(Palette::line())
                    .bg(Palette::bg())
                    .child(footer),
            )
    }

    /// Enter goes in, while the keyboard is on none of the buttons.
    pub(crate) fn welcome_key(&mut self, key: &gpui::Keystroke, window: &mut gpui::Window, cx: &mut Context<Self>) -> bool {
        let ours = self.welcome && key.key == "enter" && !key.modifiers.modified();
        let goes = ours && self.focus_handle(cx).is_focused(window);
        if goes {
            self.finish_welcome(window, cx);
        }
        goes
    }

    /// Leaves the welcome: remembers the text size, which also marks the welcome as seen.
    pub(crate) fn finish_welcome(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        self.welcome = false;
        self.menu = None;
        self.save_look(Self::t(cx));
        let focus = self.composer.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }
}
