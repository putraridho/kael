//! The first window: what Turnout found from jev-code, the folder, how much the AI may do
//! before it asks, and the text size. Shown once, until "Open" is pressed.

use gpui::{div, prelude::*, Context, Div, Focusable, FontWeight, Hsla};
use turnout_core::domain::session::Mode;
use turnout_core::infrastructure::engine::now_ms;

use crate::conversation::state_words;
use crate::icon::{self, Icon};
use crate::sessions::{folder_name, tilde};
use crate::theme::{face, Palette, Radius, TextSize, Type};
use crate::ui::{cmd, kbd, menu, Button, Kind, MenuRow};
use crate::window::{Menu, Workspace};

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
        let mut models = card(t);
        for (i, p) in self.providers.iter().enumerate() {
            let right: Div = if p.ready {
                let plan = if p.detail.is_empty() {
                    "from Kael".to_owned()
                } else {
                    format!("{} \u{b7} from Kael", p.detail)
                };
                div()
                    .text_size(t.small())
                    .text_color(Palette::text2())
                    .child(plan)
            } else if p.set_up {
                // Signed in, and kept from turns by something signing in wouldn't change.
                div().text_size(t.small()).text_color(Palette::muted()).child(state_words(p, now_ms()))
            } else {
                div()
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child(format!("{}. Sign in from Kael", p.detail))
            };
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
                    .h(t.len(44.0))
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
                    .child(right),
            );
        }
        let found = match found {
            0 => "No sign-ins found in Kael yet".to_owned(),
            1 => "Found 1 sign-in from Kael".to_owned(),
            n => format!("Found {n} sign-ins from Kael"),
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
                    Button::new("welcome-folder", "Choose\u{2026}")
                        .kind(Kind::Secondary)
                        .render(t)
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
                div()
                    .id(("welcome-mode", mode as usize))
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
            .items_center()
            .gap(t.len(8.0))
            .pt(t.len(20.0))
            .border_t_1()
            .border_color(Palette::line())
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
                Button::new("welcome-open", format!("Open {name}"))
                    .icon(Icon::Send)
                    .kind(Kind::Primary)
                    .render(t)
                    .on_click(cx.listener(|this, _, window, cx| this.finish_welcome(window, cx))),
            );

        div().id("welcome").flex().flex_1().min_h_0().items_start().justify_center().overflow_y_scroll().child(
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
                    div().flex().flex_col().gap(t.len(10.0)).child(models).child(foot(
                        "You can add the rest later. Work goes to whichever model you're signed in to.",
                        t,
                    )),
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
                ))
                .child(footer),
        )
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
