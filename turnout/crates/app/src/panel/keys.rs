//! The panel from the keyboard: the list is one stop for Tab, and the arrows move in it.

use gpui::{Context, Keystroke, Window};
use turnout_core::domain::sidebar::keys::{self, Go};
use turnout_core::domain::sidebar::{say, ChatLine, Line, LineId};

use super::{Bar, View};
use crate::window::Workspace;

/// How many lines Page Up and Page Down pass.
const PAGE: isize = 10;

/// The move `key` makes in a list.
fn go(key: &str) -> Option<Go> {
    Some(match key {
        "up" => Go::Up,
        "down" => Go::Down,
        "home" => Go::First,
        "end" => Go::Last,
        "pageup" => Go::By(-PAGE),
        "pagedown" => Go::By(PAGE),
        _ => return None,
    })
}

impl Workspace {
    /// A key for the panel, before anything else sees it. True when it took it.
    pub(crate) fn panel_key(
        &mut self,
        key: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = key.modifiers;
        let plain = !m.modified();
        if self.panel.menu.is_some() {
            return self.key_in_menu(key, window, cx);
        }
        // Between the two answers to a question; any other key is the button's own.
        let on_keep = self.panel.keep.is_focused(window);
        if on_keep || self.panel.go.is_focused(window) {
            let other = matches!(key.key.as_str(), "left" | "right") && plain;
            if !other && key.key != "tab" {
                return false;
            }
            let to = if on_keep {
                self.panel.go.clone()
            } else {
                self.panel.keep.clone()
            };
            window.focus(&to, cx);
            cx.notify();
            return true;
        }
        use gpui::Focusable;
        let field = self.panel.field.read(cx).focus_handle(cx);
        if field.is_focused(window) {
            let go = match key.key.as_str() {
                "home" | "end" => None,
                other => go(other),
            };
            return match go.filter(|_| plain && self.panel.search.on()) {
                Some(go) => {
                    self.step_found(go, cx);
                    true
                }
                None if plain && key.key == "down" => {
                    self.key_to_list(window, cx);
                    true
                }
                // Up has nowhere to go in one line of text.
                None => false,
            };
        }
        let undoes = m.secondary(cx) && key.key == "z" && !m.shift && !m.alt;
        if undoes && (self.panel.list.is_focused(window) || self.panel.undo.is_focused(window)) {
            self.undo_offered(window, cx);
            return true;
        }
        if !self.panel.list.is_focused(window) {
            return false;
        }
        self.key_in_list(key, window, cx)
    }

    /// The keyboard goes from the search field into the list: to the open chat, or the first line.
    fn key_to_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel.pane_mut().at = None;
        window.focus(&self.panel.list, cx);
        cx.notify();
    }

    /// A key with a row's menu open: all but Esc end here, so none is typed into what is behind
    /// the menu. One with Cmd or Ctrl shuts it and does what it always does.
    fn key_in_menu(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let m = key.modifiers;
        if m.control || m.alt || m.platform || m.function {
            self.panel.menu = None;
            cx.notify();
            return false;
        }
        let key = key.key.as_str();
        match key {
            "up" | "down" => self.step_menu(key == "down", cx),
            "enter" | "space" => {
                if let Some(i) = self.panel.menu.as_ref().and_then(|m| m.on) {
                    self.press_menu(i, window, cx);
                }
            }
            "tab" => {
                self.panel.menu = None;
                cx.notify();
            }
            "f2" | "delete" => self.key_of_menu(key, window, cx),
            "backspace" if cfg!(target_os = "macos") => self.key_of_menu("delete", window, cx),
            "escape" => return false,
            _ => {
                let mut letters = key.chars();
                if let (Some(letter), None) = (letters.next(), letters.next()) {
                    self.type_in_menu(letter, cx);
                }
            }
        }
        true
    }

    fn key_in_list(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let m = key.modifiers;
        let k = key.key.as_str();
        let only_shift = m.shift && !(m.control || m.alt || m.platform || m.function);
        if m.secondary(cx) && k == "a" && !m.shift && !m.alt {
            self.pick_all(cx);
            return true;
        }
        if only_shift && k == "f10" {
            if let Some(line) = self.keyed_line() {
                self.menu_under(&line.id(), window, cx);
            }
            return true;
        }
        if let Some(go) = go(k) {
            if m.modified() && !only_shift {
                return false;
            }
            if let (true, Some(LineId::Chat(key))) = (only_shift, self.panel.pane().at.clone()) {
                self.panel.picked.begin(&key);
            }
            let pane = self.panel.pane_mut();
            pane.at = keys::step(&pane.lines, pane.at.as_ref(), go);
            pane.reveal.clone_from(&pane.at);
            if only_shift {
                self.pick_to_here();
            }
            cx.notify();
            return true;
        }
        if m.modified() {
            return false;
        }
        let Some(line) = self.keyed_line() else {
            return false;
        };
        match k {
            "enter" => self.press_line(&line, window, cx),
            "space" => {
                if let Some(chat) = line.chat() {
                    self.pick(chat, cx);
                } else {
                    self.press_line(&line, window, cx);
                }
            }
            "left" | "right" if self.panel.view == View::Chats => {
                self.key_sideways(&line, k == "right", cx);
            }
            "f2" => self.start_row_rename_if_listed(&line, window, cx),
            "menu" => self.menu_under(&line.id(), window, cx),
            "delete" => self.delete_from_keys(&line, window, cx),
            "backspace" if cfg!(target_os = "macos") => self.delete_from_keys(&line, window, cx),
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Enter on a line: opens a chat, and typing goes to the message box; opens or closes a
    /// folder; shows more.
    fn press_line(&mut self, line: &Line, window: &mut Window, cx: &mut Context<Self>) {
        match line {
            Line::Heading(_) => {}
            Line::Folder(f) => self.fold_folder(&f.path, !f.open, cx),
            Line::Chat { chat, .. } => {
                if !self.panel.picked.is_empty() {
                    self.pick(chat, cx);
                } else {
                    self.open_line(chat, cx);
                    self.type_message(window, cx);
                }
            }
            Line::More { folder, all, .. } => {
                // The keyboard goes on with the first of the ones that come.
                let pane = &mut self.panel.chats;
                let above = keys::step(&pane.lines, pane.at.as_ref(), Go::Up);
                pane.at = if *all {
                    Some(LineId::Folder(folder.clone()))
                } else {
                    above
                };
                self.show_all(folder, !all, cx);
            }
            Line::Archived => self.show_archived(false, cx),
            Line::Matches(_) => self.show_archived(true, cx),
        }
    }

    /// Left closes a folder or goes from a chat to its folder; Right opens it or goes in.
    fn key_sideways(&mut self, line: &Line, right: bool, cx: &mut Context<Self>) {
        match line {
            Line::Folder(f) if right != f.open => self.fold_folder(&f.path, right, cx),
            Line::Folder(_) if right => {
                let pane = &mut self.panel.chats;
                pane.at = keys::step(&pane.lines, pane.at.as_ref(), Go::Down);
                pane.reveal.clone_from(&pane.at);
            }
            _ if !right => self.key_to_folder(),
            _ => {}
        }
    }

    fn start_row_rename_if_listed(
        &mut self,
        line: &Line,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panel.view != View::Archived {
            self.start_row_rename(&line.id(), window, cx);
        }
    }

    /// Delete: asks about the picked chats, or else the one the keyboard is on.
    fn delete_from_keys(&mut self, line: &Line, window: &mut Window, cx: &mut Context<Self>) {
        if !self.panel.picked.is_empty() {
            let keys = self.panel.picked.keys().to_vec();
            self.ask_delete(&keys, window, cx);
        } else if let Some(chat) = line.chat() {
            match &chat.key {
                Some(key) => self.ask_delete(std::slice::from_ref(key), window, cx),
                None => self.say(Bar::Problem(say::nothing_to_delete(chat).into()), cx),
            }
        }
    }

    /// Picks `chat` or lets it go. One with nothing saved can't be picked, and the panel says why.
    fn pick(&mut self, chat: &ChatLine, cx: &mut Context<Self>) {
        match &chat.key {
            Some(key) => self.panel.picked.flip(key),
            None => self.say(Bar::Problem(say::not_yet("select", chat)), cx),
        }
    }

    /// The keys of the chats that show, in order.
    fn shown_keys(&self) -> Vec<String> {
        let lines = self.panel.pane().lines.iter();
        lines
            .filter_map(|l| l.chat().and_then(|c| c.key.clone()))
            .collect()
    }

    fn pick_all(&mut self, cx: &mut Context<Self>) {
        let keys = self.shown_keys();
        self.panel.picked.only(keys.iter().map(String::as_str));
        cx.notify();
    }

    /// Picks from where picking began to the line the keyboard is on.
    fn pick_to_here(&mut self) {
        if let Some(LineId::Chat(key)) = self.panel.pane().at.clone() {
            self.pick_to(&key);
        }
    }

    fn pick_to(&mut self, key: &str) {
        let keys = self.shown_keys();
        let shown: Vec<&str> = keys.iter().map(String::as_str).collect();
        let open = self.session.key.as_deref();
        self.panel.picked.reach(&shown, open, key);
    }

    /// A click on a chat's row: opens it, or picks it with Cmd, Ctrl or Shift, or while others
    /// are picked.
    pub(super) fn row_clicked(
        &mut self,
        line: &LineId,
        event: &gpui::ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let m = event.modifiers();
        self.panel.pane_mut().at = Some(line.clone());
        self.panel.pressed = Some(line.clone());
        self.pointer_on_list(true, cx);
        cx.notify();
        let lines = &self.panel.pane().lines;
        let chat = lines.iter().find(|l| l.id() == *line).and_then(Line::chat);
        let Some(chat) = chat.cloned() else {
            return;
        };
        match &chat.key {
            Some(key) if m.shift => self.pick_to(key),
            _ if m.shift || m.secondary(cx) || !self.panel.picked.is_empty() => {
                self.pick(&chat, cx);
            }
            _ => {
                self.open_line(&chat, cx);
                self.type_message(window, cx);
            }
        }
    }
}
