//! The size of code and commands: a button and its menu. The button keeps the keyboard while the
//! menu shows, so the menu's keys are taken before the window hears them.

use gpui::{div, prelude::*, px, ClickEvent, Context, FocusHandle, Keystroke, MouseDownEvent, Window};

use crate::floating::{dropped, floating, noted, Measured};
use crate::icon::Icon;
use crate::theme::{Palette, TextSize, Type};
use crate::ui::{enter, menu, MenuRow};
use crate::window::{Centre, Menu, Workspace};

/// The button among [`Workspace::tab_handles`].
const BUTTON: &str = "code-size-tab";

/// What the menu lists: as the text, then every size.
fn sizes() -> [Option<TextSize>; 5] {
    let [a, b, c, d] = TextSize::ALL.map(Some);
    [None, a, b, c, d]
}

/// How large code is in px beside that: [`Type::mono`] in a round number.
fn mono_px(size: TextSize) -> u32 {
    size.body() as u32 - 1
}

/// Where the button and its menu are, and the row that is lit.
#[derive(Default)]
pub(crate) struct CodeMenu {
    button: Measured,
    menu: Measured,
    lit: usize,
}

impl CodeMenu {
    #[cfg(test)]
    pub(crate) fn places(&self) -> (gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>) {
        (self.button.get(), self.menu.get())
    }
}

/// The row `key` goes to from `at`.
fn step(at: usize, key: &str) -> Option<usize> {
    let last = sizes().len() - 1;
    Some(match key {
        "down" => (at + 1).min(last),
        "up" => at.saturating_sub(1),
        "home" | "pageup" => 0,
        "end" | "pagedown" => last,
        _ => return None,
    })
}

impl Workspace {
    fn sizing_code(&self) -> bool {
        self.menu == Some(Menu::CodeSize)
    }

    fn code_button(&self) -> Option<FocusHandle> {
        self.tab_handles.borrow().get(&BUTTON.into()).cloned()
    }

    fn open_code_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = Self::t(cx).code;
        self.prefs.code.lit = sizes().iter().position(|s| *s == now).unwrap_or(0);
        self.menu = Some(Menu::CodeSize);
        self.reveal_focused(window, cx);
    }

    /// Shuts the menu; the keyboard is on its button then.
    fn shut_code_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        if let Some(button) = self.code_button() {
            window.focus(&button, cx);
        }
        cx.notify();
    }

    fn pick_code_size(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(code) = sizes().get(at) {
            let t = Self::t(cx);
            self.set_look(Type { code: *code, ..t }, cx);
        }
        self.shut_code_size(window, cx);
    }

    /// A key pressed anywhere in the window. True when it was for the menu or opened it.
    pub(crate) fn code_size_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.centre != Centre::Settings || self.welcome {
            return false;
        }
        let plain = !key.modifiers.modified();
        let key = key.key.as_str();
        if !self.sizing_code() {
            let on_button = self.code_button().is_some_and(|b| b.is_focused(window));
            let opens = on_button && plain && matches!(key, "up" | "down");
            if opens {
                self.open_code_size(window, cx);
            }
            return opens;
        }
        if key == "tab" {
            self.shut_code_size(window, cx);
            return false;
        }
        if !plain {
            return false;
        }
        if let Some(to) = step(self.prefs.code.lit, key) {
            self.prefs.code.lit = to;
            cx.notify();
        } else if !self.steer_view.is_held() {
            match key {
                "enter" | "space" => self.pick_code_size(self.prefs.code.lit, window, cx),
                "escape" => self.shut_code_size(window, cx),
                _ => {}
            }
        }
        true
    }

    /// The button: "Same as text", or the size code has.
    pub(super) fn code_size(&self, t: Type, cx: &mut Context<Self>) -> impl IntoElement {
        let label = t.code.map_or("Same as text".to_owned(), |s| format!("{} \u{b7} {}", s.label(), mono_px(s)));
        let button = Self::trigger("code-size", div().into_any_element(), label, self.sizing_code(), t);
        self.revealing(button, BUTTON, &self.page_scroll(t), cx)
            .text_size(t.body())
            .text_color(Palette::text())
            .border_1()
            .border_color(Palette::line_strong())
            .child(Icon::ChevronsUpdown.view(t.icon(), Palette::muted()))
            .child(noted(&self.prefs.code.button, px(1.0)))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                if this.sizing_code() {
                    this.shut_code_size(window, cx);
                } else {
                    this.open_code_size(window, cx);
                }
            }))
    }

    /// The menu while it is open, over everything else on the page. A press beside it shuts it, but
    /// for one on its button, whose click does that.
    pub(super) fn code_size_menu(&self, t: Type, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        if !self.sizing_code() {
            return None;
        }
        let code = &self.prefs.code;
        let mut list = menu(t);
        for (i, size) in sizes().into_iter().enumerate() {
            let label = size.map_or("Same as text", TextSize::label);
            let mut row = MenuRow::new(("code-size-row", i), label).checked(t.code == size).lit(code.lit == i);
            if let Some(size) = size {
                row = row.hint(format!("{} px", mono_px(size)));
            }
            list = list.child(
                row.render(t)
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.prefs.code.lit != i {
                            this.prefs.code.lit = i;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| this.pick_code_size(i, window, cx))),
            );
        }
        let panel = div()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, e: &MouseDownEvent, _, cx| {
                if !this.prefs.code.button.get().contains(&e.position) {
                    this.menu = None;
                    cx.notify();
                }
            }))
            .child(enter("code-size-menu", list, 0.0));
        let button = code.button.clone();
        Some(floating(panel, code.menu.clone(), move |size, window| {
            dropped(button.get(), size, window.viewport_size())
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_stop_at_the_ends_of_the_list() {
        assert_eq!(step(0, "up"), Some(0));
        assert_eq!(step(0, "down"), Some(1));
        assert_eq!(step(4, "down"), Some(4));
        assert_eq!((step(2, "home"), step(2, "end")), (Some(0), Some(4)));
        assert_eq!(step(2, "x"), None);
    }

    #[test]
    fn the_sizes_say_the_px_code_has() {
        for size in TextSize::ALL {
            let mono = Type { code: Some(size), ..Type::default() }.mono();
            assert!((f32::from(mono) - mono_px(size) as f32).abs() < 1.0, "{mono:?}");
        }
    }
}
