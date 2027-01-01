//! One key press: routing to the open dialog or menu, and the box's own editing keys.

use kael_shared::domain::kbd::{text, word};
use super::*;

impl App {
    /// One key press.
    pub fn on_key(&mut self, k: KeyEvent, now: Instant) -> Vec<Action> {
        if k.kind == KeyEventKind::Release {
            return Vec::new();
        }
        let out = self.pressed(k, now);
        self.command_is_gone(now);
        out
    }

    fn pressed(&mut self, k: KeyEvent, now: Instant) -> Vec<Action> {
        self.drop_withdrawn_cards();
        self.selection = None;
        if let Some(actions) = self.picker_key(&k) {
            return actions;
        }
        if let Some(actions) = self.view_key(&k, now) {
            return actions;
        }
        if let Some(actions) = self.sheet_key(&k) {
            return actions;
        }
        if let Some(actions) = self.stop_menu_key(&k) {
            return actions;
        }
        if self.fullscreen && k.code == KeyCode::Char('.') && ctrl(&k) != alt(&k) && self.keymap.action(&k).is_none() {
            return self.jump_needs_you();
        }
        if self.confirm.is_some() && self.elicitation.is_none() && self.asking.is_none() {
            return self.confirm_key(k, now);
        }
        if self.starts_or_drops_a_command(&k) {
            return Vec::new();
        }
        if !self.command_over_card {
            if self.elicitation.is_some() {
                return self.elicitation_key(k, now);
            }
            if self.asking.is_some() {
                return self.asking_key(k, now);
            }
            if self.approval.is_some() && !self.cycles_mode(&k) {
                return self.approval_key(k, now);
            }
            if let Some(actions) = self.desk_key(&k, now) {
                return actions;
            }
        }
        if self.menu.is_none() {
            if let Some(actions) = self.agent_view_key(&k, now) {
                return actions;
            }
            if let Some(actions) = self.worker_view_key(&k, now) {
                return actions;
            }
            if let Some(actions) = self.team_key(&k) {
                return actions;
            }
            if let Some(actions) = self.plan_key(&k) {
                return actions;
            }
        }
        if self.menu.is_some() {
            if let Some(actions) = self.menu_key(&k) {
                return actions;
            }
        }
        if let Some(actions) = self.shortcut_key(&k) {
            return actions;
        }
        self.edit_key(k, now)
    }

    /// Take away a card whose question nobody waits on any more: its attempt was left, or stopped.
    pub fn drop_withdrawn_cards(&mut self) {
        self.approval.take_if(|a| a.withdrawn());
        self.elicitation.take_if(|e| e.withdrawn());
        self.asking.take_if(|a| a.withdrawn());
        self.lay_out_desk(Instant::now());
    }

    /// Enter: send the text; while a turn runs, see [`App::while_working`].
    pub(super) fn submit(&mut self) -> Vec<Action> {
        let text = self.editor.take();
        self.menu = None;
        self.menu_closed_for = None;
        if text.trim().is_empty() {
            return Vec::new();
        }
        if let Some(actions) = self.agents_command(text.trim()) {
            self.history.remember(&text);
            return actions;
        }
        if let Some(actions) = self.plan_command(text.trim()) {
            self.history.remember(&text);
            return actions;
        }
        if let Some(actions) = self.pilot_command(text.trim()) {
            self.history.remember(&text);
            return actions;
        }
        self.agent_view = None;
        self.suggestion = None;
        self.history.remember(&text);
        self.clear_plan_auto_on_submit(&text);
        if self.working.is_some() {
            return self.while_working(text);
        }
        vec![Action::Submit(text)]
    }

    fn newline(&mut self) {
        self.editor.insert_char('\n');
        self.edited();
    }

    fn cycles_mode(&self, k: &KeyEvent) -> bool {
        k.code == KeyCode::BackTab || matches!(self.keymap.action(k), Some(UserAction::CycleMode))
    }

    fn edit_key(&mut self, k: KeyEvent, now: Instant) -> Vec<Action> {
        let busy = self.working.is_some();
        if let Some(action) = self.keymap.action(&k) {
            return match action {
                UserAction::Clear => vec![Action::ClearScreen],
                UserAction::CycleMode => {
                    self.mode = self.mode.next();
                    vec![Action::Mode(self.mode)]
                }
                UserAction::Quit => self.quit(),
            };
        }
        if let Some(vim) = self.vim.as_mut() {
            match vim.on_key(&mut self.editor, &k, busy) {
                Outcome::Pass => {}
                Outcome::Moved => return Vec::new(),
                Outcome::Edited => {
                    self.edited();
                    return Vec::new();
                }
            }
        }
        match k.code {
            KeyCode::Char('?') if self.editor.is_empty() && !busy && !ctrl(&k) => {
                self.editor.set("/keys");
                return self.submit();
            }
            KeyCode::Enter if k.modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::ALT) => self.newline(),
            KeyCode::Char('j') if ctrl(&k) => self.newline(),
            KeyCode::Enter => {
                if self.editor.before_cursor().ends_with('\\') && self.editor.cursor() == self.editor.text().len() {
                    self.editor.backspace();
                    self.newline();
                } else {
                    return self.submit();
                }
            }
            KeyCode::Char('c') if ctrl(&k) => return self.ctrl_c(now),
            KeyCode::Esc if busy && self.fullscreen && self.workers.iter().any(|w| w.running) => self.stop_menu = Some(0),
            KeyCode::Esc if busy => return self.stop_now(),
            KeyCode::Esc if self.checking => return vec![Action::StopChecks],
            KeyCode::Esc if self.editor.is_empty() && self.running_workers() > 0 => return self.esc_with_workers(now),
            KeyCode::Esc if self.plan_auto => self.clear_plan_auto(),
            KeyCode::Esc => {}
            KeyCode::Char('d') if ctrl(&k) => {
                if self.editor.is_empty() && !busy {
                    return self.quit();
                }
                self.editor.delete();
                self.edited();
            }
            KeyCode::BackTab => {
                self.mode = self.mode.next();
                return vec![Action::Mode(self.mode)];
            }
            KeyCode::Char('o') if ctrl(&k) => self.enter_plan(now),
            KeyCode::Char('o') if alt(&k) && !ctrl(&k) => {
                if let Some(url) = self.last_answer.as_deref().and_then(crate::views::screen_selection::first_url) {
                    return vec![Action::Open(url)];
                }
                self.notice = Some(("No link in the last answer.".into(), now));
            }
            KeyCode::Char('g') if ctrl(&k) => return self.build_plan(now),
            KeyCode::Char('g') if alt(&k) && !ctrl(&k) => return self.toggle_plan_auto(now),
            KeyCode::Char('e') if alt(&k) && !ctrl(&k) => {
                self.transcript.toggle_last_fold();
            }
            KeyCode::Char('l') if ctrl(&k) => return vec![Action::ClearScreen],
            KeyCode::Char('r') if ctrl(&k) => {
                let needle = self.editor.text().to_string();
                if let Some(found) = self.history.search(&needle, &needle) {
                    self.editor.set(&found);
                    self.menu = None;
                }
            }
            KeyCode::Up if !self.editor.up() => {
                if self.editor.is_empty() {
                    if let Some(queued) = self.queue.pop_back() {
                        self.editor.set(&queued);
                        self.menu = None;
                        return vec![Action::TakeBack(queued)];
                    }
                }
                if let Some(older) = self.history.older(self.editor.text()) {
                    self.editor.set(&older);
                    self.menu = None;
                }
            }
            KeyCode::Down if !self.editor.down() => {
                if let Some(newer) = self.history.newer() {
                    self.editor.set(&newer);
                    self.menu = None;
                }
            }
            KeyCode::Left if ctrl(&k) || alt(&k) => self.editor.word_left(),
            KeyCode::Right if ctrl(&k) || alt(&k) => self.editor.word_right(),
            KeyCode::Char('b') if alt(&k) => self.editor.word_left(),
            KeyCode::Char('f') if alt(&k) => self.editor.word_right(),
            KeyCode::Left if self.may_enter_team(&k) => self.enter_team(),
            KeyCode::Left => self.editor.left(),
            KeyCode::Right if !self.accept_ghost() => self.editor.right(),
            KeyCode::Char('b') if ctrl(&k) => self.editor.left(),
            KeyCode::Char('f') if ctrl(&k) => self.editor.right(),
            KeyCode::PageUp => self.scroll_chat(self.pane_rows.saturating_sub(2).max(1) as isize),
            KeyCode::PageDown => self.scroll_chat(-(self.pane_rows.saturating_sub(2).max(1) as isize)),
            KeyCode::End if ctrl(&k) => {
                self.scroll_pending = 0;
                self.transcript.to_end();
            }
            KeyCode::Home if ctrl(&k) => {
                self.scroll_pending = 0;
                self.transcript.to_start(self.pane_rows);
            }
            KeyCode::Home => self.editor.home(),
            KeyCode::End => self.editor.end(),
            KeyCode::Char('a') if ctrl(&k) => self.editor.home(),
            KeyCode::Char('e') if ctrl(&k) => self.editor.end(),
            KeyCode::Backspace if alt(&k) || ctrl(&k) => {
                self.editor.delete_word_back();
                self.edited();
            }
            KeyCode::Char('w') if ctrl(&k) => {
                self.editor.delete_word_back();
                self.edited();
            }
            KeyCode::Char('k') if ctrl(&k) => {
                self.editor.kill_to_end();
                self.edited();
            }
            KeyCode::Char('u') if ctrl(&k) => {
                self.editor.kill_to_start();
                self.edited();
            }
            KeyCode::Char('h') if ctrl(&k) => {
                self.editor.backspace();
                self.edited();
            }
            KeyCode::Backspace => {
                self.editor.backspace();
                self.edited();
            }
            KeyCode::Delete => {
                self.editor.delete();
                self.edited();
            }
            KeyCode::Tab => self.refresh_menu(),
            KeyCode::Char(c) if !ctrl(&k) => {
                self.editor.insert_char(c);
                self.edited();
            }
            _ => {}
        }
        self.last_ctrl_c = None;
        Vec::new()
    }

    /// Ctrl-C: stop a running turn (and drop the queue); at the prompt, clear the text, and on
    /// an empty box twice within the window, exit.
    fn ctrl_c(&mut self, now: Instant) -> Vec<Action> {
        self.clear_plan_auto();
        if self.working.is_some() {
            let mut out = self.drop_queue(text!(word::CTRL_C, "; ", word::ESC, " stops and keeps them"));
            self.stopping = true;
            out.push(Action::Stop);
            if self.checking {
                out.push(Action::StopChecks);
            }
            return out;
        }
        if self.checking {
            return vec![Action::StopChecks];
        }
        if !self.editor.is_empty() {
            self.editor.take();
            self.edited();
            self.last_ctrl_c = None;
            return Vec::new();
        }
        if self.last_ctrl_c.is_some_and(|t| now.duration_since(t) < INTERRUPT_WINDOW) {
            return self.quit();
        }
        self.last_ctrl_c = Some(now);
        self.notice = Some((text!("Press ", word::CTRL_C, " again to exit").into(), now));
        Vec::new()
    }

    /// Quit. A turn that has just ended is noted first, or the next start would take it for one cut
    /// short and run it again; what else the command would run is stopped. Asked twice, quit at once.
    fn quit(&mut self) -> Vec<Action> {
        if self.ending && !self.quit_after_turn {
            self.quit_after_turn = true;
            self.stopping_all = true;
            return Vec::new();
        }
        vec![Action::Quit]
    }
}
