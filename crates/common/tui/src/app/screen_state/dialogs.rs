//! Keys while an approval card or a confirm question is up.

use super::*;

impl App {
    pub(super) fn confirm_key(&mut self, k: KeyEvent, now: Instant) -> Vec<Action> {
        let Some(c) = self.confirm.as_mut() else { return Vec::new() };
        if now.saturating_duration_since(c.shown_at) < CARD_GRACE && !ctrl(&k) {
            return Vec::new();
        }
        let answer = match k.code {
            KeyCode::Char('y' | 'Y') => Some(true),
            KeyCode::Char('n' | 'N') | KeyCode::Esc => Some(false),
            KeyCode::Char('c') if ctrl(&k) => Some(false),
            KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right | KeyCode::Tab => {
                c.selected = 1 - c.selected;
                None
            }
            KeyCode::Enter => Some(c.selected == 0),
            _ => None,
        };
        if let Some(yes) = answer {
            c.answer(yes);
            self.confirm = None;
        }
        Vec::new()
    }

    /// Whether a question of the turn waits: a permission, a form, or the model's own.
    pub fn question_up(&self) -> bool {
        self.approval.is_some() || self.elicitation.is_some() || self.asking.is_some()
    }

    /// Whether a question's card has the box's place, and a `/` typed there means nothing to it.
    fn card_without_text(&self) -> bool {
        self.approval.is_some() || self.desk_card().is_some() || self.asking.as_ref().is_some_and(|a| !a.typing) || self.elicitation.as_ref().is_some_and(|e| !e.editing())
    }

    /// `/` over a question's card starts a command in the box, with what was in it put aside; Esc
    /// drops the command. `true` when `k` did one of the two.
    pub(super) fn starts_or_drops_a_command(&mut self, k: &KeyEvent) -> bool {
        if !self.card_without_text() {
            return false;
        }
        if self.command_over_card && k.code == KeyCode::Esc {
            self.editor.take();
            self.menu = None;
            return true;
        }
        if self.command_over_card || k.code != KeyCode::Char('/') || ctrl(k) {
            return false;
        }
        self.box_over_card();
        self.editor.insert_str("/");
        self.edited();
        true
    }

    /// Put an empty box in the place of a question's card, when it has no use for text.
    pub(super) fn box_over_card(&mut self) -> bool {
        if !self.card_without_text() {
            return false;
        }
        self.draft = Some(self.editor.take()).filter(|text| !text.is_empty());
        self.command_over_card = true;
        if let Some(vim) = self.vim.as_mut() {
            vim.type_on();
        }
        true
    }

    /// The card is back once the command typed over it was sent or taken away, and so is the draft.
    pub(super) fn command_is_gone(&mut self, now: Instant) {
        if !self.command_over_card || !self.editor.is_empty() {
            return;
        }
        self.command_over_card = false;
        if let Some(draft) = self.draft.take() {
            self.editor.set(&draft);
        }
        let shown = [self.approval.as_mut().map(|a| &mut a.shown_at), self.asking.as_mut().map(|a| &mut a.shown_at), self.elicitation.as_mut().map(|e| &mut e.shown_at)];
        shown.into_iter().flatten().for_each(|at| *at = now);
        self.desk_card_is_back(now);
    }

    /// A question came: it waits behind a command that is being typed.
    pub(super) fn question_came(&mut self) {
        self.sheet = None;
        self.command_over_card |= self.editor.text().starts_with('/');
    }

    pub(super) fn approval_key(&mut self, k: KeyEvent, now: Instant) -> Vec<Action> {
        let Some(a) = self.approval.as_mut() else { return Vec::new() };
        let stop = matches!(k.code, KeyCode::Char('c')) && ctrl(&k);
        if !stop && now.saturating_duration_since(a.shown_at) < CARD_GRACE {
            return Vec::new();
        }
        let choices = a.choices();
        let pick = |key: AnswerKey| choices.iter().any(|(c, _)| *c == key).then_some(key);
        let answer = match k.code {
            KeyCode::Char('c') if ctrl(&k) => Some(AnswerKey::Interrupt),
            KeyCode::Char('y' | 'Y') => Some(AnswerKey::Yes),
            KeyCode::Char('a' | 'A') => pick(AnswerKey::Always),
            KeyCode::Char('n' | 'N') | KeyCode::Esc => Some(AnswerKey::No),
            KeyCode::Char(c @ '1'..='9') => c.to_digit(10).and_then(|d| choices.get(d as usize - 1)).map(|(key, _)| *key),
            KeyCode::Up | KeyCode::Down => None,
            KeyCode::Left => {
                a.selected = (a.selected + choices.len() - 1) % choices.len();
                None
            }
            KeyCode::Right | KeyCode::Tab => {
                a.selected = (a.selected + 1) % choices.len();
                None
            }
            KeyCode::PageUp => {
                a.scroll = a.scroll.saturating_sub(5);
                None
            }
            KeyCode::PageDown => {
                a.scroll = (a.scroll + 5).min(a.lines.len().saturating_sub(1));
                None
            }
            KeyCode::Enter => choices.get(a.selected).map(|(key, _)| *key),
            _ => None,
        };
        if let Some(key) = answer {
            a.answer(key);
            self.approval = None;
            if key == AnswerKey::Interrupt {
                self.clear_plan_auto();
            }
        }
        Vec::new()
    }
}
