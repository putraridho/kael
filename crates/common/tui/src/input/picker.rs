//! An open picker and what each key does to it: ↑↓ (and j/k) move, enter chooses, Esc (or q)
//! closes, ←→ switch tabs, digits choose by number, typing filters where the picker has a
//! filter line, and the picker's own keys (`backspace` remove, `r` refresh) do what the selected
//! choice says; `/` closes it and starts a command in the box. Pure: the screen carries out the [`Picked`] it returns.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::input::list_cursor::FilteredCursor;
use crate::render::look::Look;
use crate::render::picker::{self, Choice, PickAction, PickKey, PickView, Picker};

/// What a key did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picked {
    /// Still open (moved, filtered, or nothing).
    Stay,
    /// Closed without choosing.
    Close,
    /// Closed by choosing: do this.
    Act(PickAction),
    /// Closed, and the key goes on to the box: `/` starts a command there.
    Pass,
}

/// Rows PgUp/PgDn move.
const PAGE: usize = 8;

#[derive(Debug, Clone)]
pub struct PickerState {
    pub picker: Picker,
    pub tab: usize,
    /// The filter and the selected row, an index into [`PickerState::visible`].
    pub list: FilteredCursor,
}

impl PickerState {
    /// Open on the current choice (and its tab).
    pub fn new(picker: Picker) -> Self {
        let tab = picker.choices.iter().find(|c| c.current).map_or(0, |c| c.tab);
        let mut s = Self { picker, tab, list: FilteredCursor::default() };
        s.list.cursor.selected = s.visible().iter().position(|&i| s.picker.choices[i].current).unwrap_or(0);
        s
    }

    /// The choices listed now: on the open tab and matching the filter.
    pub fn visible(&self) -> Vec<usize> {
        let filter = self.list.filter.to_lowercase();
        self.picker.choices.iter().enumerate().filter(|(_, c)| c.tab == self.tab && c.matches(&filter)).map(|(i, _)| i).collect()
    }

    pub fn selected(&self) -> Option<&Choice> {
        self.visible().get(self.cursor()).map(|&i| &self.picker.choices[i])
    }

    fn filters(&self) -> bool {
        self.picker.placeholder.is_some()
    }

    /// The selected row, an index into [`PickerState::visible`].
    pub fn cursor(&self) -> usize {
        self.list.selected()
    }

    fn move_by(&mut self, by: isize) {
        let len = self.visible().len();
        self.list.cursor.step(by, len);
    }

    fn switch_tab(&mut self, by: isize) {
        let n = self.picker.tabs.len();
        if n > 1 {
            self.tab = (self.tab as isize + by).rem_euclid(n as isize) as usize;
            self.list.cursor.reset();
        }
    }

    /// What `key` does here: the selected choice's own action, else the picker's binding
    /// for the open tab.
    fn action(&self, key: PickKey) -> Option<PickAction> {
        if let Some(a) = self.selected().and_then(|c| c.action(key)) {
            return Some(a.clone());
        }
        self.picker.bindings.iter().filter(|b| b.key == key && b.tab.is_none_or(|t| t == self.tab)).find_map(|b| b.action.clone())
    }

    fn act(&self, key: PickKey) -> Picked {
        self.action(key).map_or(Picked::Stay, Picked::Act)
    }

    pub fn on_key(&mut self, k: &KeyEvent) -> Picked {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let len = self.visible().len();
        if self.list.cursor.key(k, len, PAGE) {
            return Picked::Stay;
        }
        match k.code {
            KeyCode::Esc => return Picked::Close,
            KeyCode::Char('c') if ctrl => return Picked::Close,
            KeyCode::Left => self.switch_tab(-1),
            KeyCode::Right => self.switch_tab(1),
            KeyCode::Tab => {
                if self.picker.tabs.len() > 1 {
                    self.switch_tab(1);
                } else {
                    return self.act(PickKey::Tab);
                }
            }
            KeyCode::BackTab => self.switch_tab(-1),
            KeyCode::Enter => return self.act(PickKey::Enter),
            KeyCode::Backspace if self.filters() && self.list.pop() => {}
            KeyCode::Backspace => return self.act(PickKey::Backspace),
            KeyCode::Char('/') if !ctrl => return Picked::Pass,
            KeyCode::Char(c) if !ctrl => return self.typed(c),
            _ => {}
        }
        Picked::Stay
    }

    /// A printable key: a number, the picker's own key, a filter letter, or j/k/q.
    fn typed(&mut self, c: char) -> Picked {
        if self.filters() {
            self.list.push(c);
            return Picked::Stay;
        }
        if self.picker.numbers {
            if let Some(n) = c.to_digit(10).filter(|n| (1..=9).contains(n)) {
                if (n as usize) <= self.visible().len() {
                    self.list.cursor.selected = n as usize - 1;
                    return self.act(PickKey::Enter);
                }
                return Picked::Stay;
            }
        }
        if let Some(a) = self.action(PickKey::Char(c)) {
            return Picked::Act(a);
        }
        match c {
            'q' => return Picked::Close,
            'j' => self.move_by(1),
            'k' => self.move_by(-1),
            _ => {}
        }
        Picked::Stay
    }

    /// The rows to draw, `width` wide and at most `max_rows` tall.
    pub fn rows(&self, width: usize, max_rows: usize, lk: &Look) -> Vec<String> {
        let visible = self.visible();
        let view = PickView { filter: &self.list.filter, tab: self.tab, visible: &visible, cursor: self.cursor() };
        picker::interactive(&self.picker, &view, width, max_rows, lk)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::picker::Binding;
    use crossterm::event::KeyEventKind;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent { code, modifiers: KeyModifiers::NONE, kind: KeyEventKind::Press, state: crossterm::event::KeyEventState::NONE }
    }

    fn models() -> Picker {
        Picker {
            title: "model".into(),
            placeholder: Some("type to filter".into()),
            choices: vec![
                Choice::new("auto", "router", false).runs("/model auto"),
                Choice::new("claude-opus-5-5", "top", true).group("claude").runs("/model claude:claude-opus-5-5"),
                Choice::new("gpt-6.1-sol", "top", false).group("codex").runs("/model codex:gpt-6.1-sol"),
            ],
            ..Picker::default()
        }
    }

    #[test]
    fn it_opens_on_the_current_choice_and_the_arrows_move_within_the_list() {
        let mut s = PickerState::new(models());
        assert_eq!(s.selected().unwrap().name, "claude-opus-5-5");
        s.on_key(&key(KeyCode::Down));
        s.on_key(&key(KeyCode::Down));
        assert_eq!(s.selected().unwrap().name, "gpt-6.1-sol", "stops at the last");
        s.on_key(&key(KeyCode::Home));
        s.on_key(&key(KeyCode::Up));
        assert_eq!(s.cursor(), 0);
        assert_eq!(s.on_key(&key(KeyCode::Enter)), Picked::Act(PickAction::Run("/model auto".into())));
        assert_eq!(s.on_key(&key(KeyCode::Esc)), Picked::Close);
        assert_eq!(s.on_key(&key(KeyCode::Char('/'))), Picked::Pass, "a command starts in the box");
    }

    #[test]
    fn typing_filters_and_backspace_takes_it_back() {
        let mut s = PickerState::new(models());
        for c in "gpt".chars() {
            assert_eq!(s.on_key(&key(KeyCode::Char(c))), Picked::Stay);
        }
        assert_eq!(s.visible(), [2]);
        assert_eq!(s.on_key(&key(KeyCode::Enter)), Picked::Act(PickAction::Run("/model codex:gpt-6.1-sol".into())));
        s.on_key(&key(KeyCode::Char('q')));
        assert!(s.visible().is_empty(), "q is a letter of the filter here");
        assert_eq!(s.on_key(&key(KeyCode::Enter)), Picked::Stay, "nothing to choose");
        for _ in 0..4 {
            s.on_key(&key(KeyCode::Backspace));
        }
        assert_eq!(s.visible().len(), 3);
    }

    #[test]
    fn without_a_filter_j_k_move_q_closes_and_digits_choose() {
        let p = Picker { placeholder: None, numbers: true, ..models() };
        let mut s = PickerState::new(p);
        s.on_key(&key(KeyCode::Char('k')));
        assert_eq!(s.cursor(), 0);
        s.on_key(&key(KeyCode::Char('j')));
        assert_eq!(s.cursor(), 1);
        assert_eq!(s.on_key(&key(KeyCode::Char('3'))), Picked::Act(PickAction::Run("/model codex:gpt-6.1-sol".into())));
        assert_eq!(s.on_key(&key(KeyCode::Char('7'))), Picked::Stay);
        assert_eq!(s.on_key(&key(KeyCode::Char('q'))), Picked::Close);
    }

    #[test]
    fn tabs_and_the_pickers_own_keys() {
        let p = Picker {
            tabs: vec!["Allowed".into(), "Folders".into()],
            choices: vec![
                Choice::new("Bash(ls:*)", "", false).on(PickKey::Backspace, PickAction::Run("/permissions remove Bash(ls:*)".into())),
                Choice::new("../other", "", false).tab(1),
            ],
            bindings: vec![
                Binding::does(PickKey::Char('n'), "new rule", PickAction::Type("/permissions allow ".into())).on_tab(0),
                Binding::does(PickKey::Char('n'), "add folder", PickAction::Type("/permissions dir ".into())).on_tab(1),
            ],
            ..Picker::default()
        };
        let mut s = PickerState::new(p);
        assert_eq!(s.on_key(&key(KeyCode::Backspace)), Picked::Act(PickAction::Run("/permissions remove Bash(ls:*)".into())));
        assert_eq!(s.on_key(&key(KeyCode::Char('n'))), Picked::Act(PickAction::Type("/permissions allow ".into())));
        s.on_key(&key(KeyCode::Right));
        assert_eq!(s.selected().unwrap().name, "../other");
        assert_eq!(s.on_key(&key(KeyCode::Backspace)), Picked::Stay, "a folder has no remove");
        assert_eq!(s.on_key(&key(KeyCode::Char('n'))), Picked::Act(PickAction::Type("/permissions dir ".into())));
        s.on_key(&key(KeyCode::Right));
        assert_eq!(s.tab, 0, "the tabs go round");
    }

    #[test]
    fn tab_toggles_when_there_are_no_tabs() {
        let p = Picker {
            choices: vec![
                Choice::new("auto", "router", true).runs("/model auto"),
                Choice::new("claude-opus-5-5", "top", false)
                    .runs("/model claude:claude-opus-5-5")
                    .on(PickKey::Tab, PickAction::Run("/model claude:claude-opus-5-5 off".into())),
            ],
            ..models()
        };
        let mut s = PickerState::new(p);
        assert_eq!(s.on_key(&key(KeyCode::Tab)), Picked::Stay, "auto has no Tab action");
        s.on_key(&key(KeyCode::Down));
        assert_eq!(
            s.on_key(&key(KeyCode::Tab)),
            Picked::Act(PickAction::Run("/model claude:claude-opus-5-5 off".into()))
        );
    }
}
