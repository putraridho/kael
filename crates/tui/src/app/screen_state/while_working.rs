//! A line sent while the session works: a message, skill or prompt command waits in the queue;
//! a built-in command never does (see [`crate::command::while_working`]).

use super::*;
use crate::command::while_working::{while_working, WhileWorking};
use crate::command::Command;

impl App {
    /// `text`, sent while the session works (a turn, or a command that takes a while).
    pub fn while_working(&mut self, text: String) -> Vec<Action> {
        let cmd = crate::command::parse(&text);
        match while_working(&cmd) {
            WhileWorking::Queue if self.no_such_command(&cmd) => vec![Action::RunNow(text)],
            WhileWorking::Queue => {
                self.queue.push_back(text.clone());
                vec![Action::Steer(text)]
            }
            WhileWorking::Screen => self.screen_command(cmd, text),
            WhileWorking::View => vec![Action::RunNow(text)],
            WhileWorking::Setting => {
                let said = format!("  {} · from the next turn", text.trim());
                self.after_turn.push_back(text);
                vec![Action::Print(said)]
            }
            WhileWorking::Refused(why) => {
                let head = text.split_whitespace().next().unwrap_or_default().to_string();
                if self.editor.is_empty() {
                    self.editor.set(&text);
                    self.menu_closed_for = Some(text.clone());
                    self.edited();
                }
                self.notice = Some((format!("{head} can't run while a turn works: {why}. It's back in the box"), Instant::now()));
                Vec::new()
            }
        }
    }

    /// ↑ took `text` out of the queue, but the turn had already written it to the CLI, which
    /// reads it at its next pause: it goes back to the end of the queue it came from, out of
    /// the box, and the footer says why. Stopping the turn (Esc, Ctrl-C) still drops it.
    pub fn already_sent(&mut self, text: String) {
        if self.editor.text() == text {
            self.editor.take();
            self.menu = None;
            self.menu_closed_for = None;
        }
        self.queue.push_back(text);
        self.notice = Some(("Already sent to the running turn, so it can't be taken back. Esc stops the turn without it".to_string(), Instant::now()));
    }

    /// `/word` that is no command, custom command, skill or recipe: a typo, said at once
    /// rather than after the turn.
    fn no_such_command(&self, cmd: &Command) -> bool {
        let Command::Unknown { typed, .. } = cmd else { return false };
        let places = kael_approval::application::extensions::Places::from_env(&self.project);
        kael_approval::application::extension_library::Library::discover(&places, &crate::render::command_names()).find(typed.trim_start_matches('/')).is_none()
    }

    /// What the screen does at once by itself: quit once the turn has stopped, copy the last
    /// answer, and show help and usage lines.
    fn screen_command(&mut self, cmd: Command, text: String) -> Vec<Action> {
        match cmd {
            Command::Empty => Vec::new(),
            Command::Quit => {
                self.quit_after_turn = true;
                self.notice = Some(("stopping the turn, then quitting".to_string(), Instant::now()));
                vec![Action::Stop]
            }
            Command::Copy => match self.last_answer.clone() {
                Some(answer) => vec![Action::Copy(answer.trim_end().to_string())],
                None => {
                    self.notice = Some(("No answer to copy yet.".to_string(), Instant::now()));
                    Vec::new()
                }
            },
            _ => vec![Action::RunNow(text)],
        }
    }
}
