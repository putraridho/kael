//! A line sent while the session works: a message, skill or prompt command waits in the queue;
//! any other command never does (see [`crate::command::while_working`]).

use kael_shared::domain::kbd::{text, word};
use super::*;
use crate::command::while_working::{leaves_conversation, while_working, WhileWorking};
use crate::command::Command;
use crate::repl::skipped_cmds::SkippedCmd;

impl App {
    /// `text`, sent while the session works (a turn, or a command that takes a while).
    pub fn while_working(&mut self, text: String) -> Vec<Action> {
        let cmd = crate::command::parse(&text);
        match while_working(&cmd) {
            WhileWorking::Queue => match self.cannot_run(&cmd, &text) {
                Some(said) => vec![said],
                None => {
                    self.queue.push_back(text.clone());
                    vec![Action::Steer(text)]
                }
            },
            WhileWorking::Screen => self.screen_command(cmd, text),
            WhileWorking::Now => vec![Action::RunNow(text)],
            WhileWorking::StopFirst => self.stop_first(&cmd, text),
        }
    }

    /// `text`, which a copy of the session handed over: it needs the session itself.
    pub(super) fn handed_over(&mut self, text: String) -> Vec<Action> {
        let cmd = crate::command::parse(&text);
        match while_working(&cmd) {
            WhileWorking::Queue => self.while_working(text),
            _ if matches!(cmd, Command::Skipped(SkippedCmd::Run(_))) => {
                self.queue.push_back(text);
                Vec::new()
            }
            _ => self.stop_first(&cmd, text),
        }
    }

    /// Stop the turn, then run `text`. What waits in the queue was meant for this conversation, so
    /// it does not go on in another one.
    fn stop_first(&mut self, cmd: &Command, text: String) -> Vec<Action> {
        let mut out = Vec::new();
        if leaves_conversation(cmd) {
            out = self.drop_queue("they were for this conversation; ↑ brings them back");
        }
        self.notice = Some((format!("stopping, then {}", text.split_whitespace().next().unwrap_or_default()), Instant::now()));
        self.after_stop.push_back(text);
        self.stopping_all = true;
        out.extend(self.stop_once());
        out
    }

    /// Stop what runs, unless it is stopping already.
    pub(super) fn stop_once(&mut self) -> Option<Action> {
        self.clear_plan_auto();
        (!std::mem::replace(&mut self.stopping, true)).then_some(Action::Stop)
    }

    /// Another part of a command starts (a recipe's next step, the message after a compaction).
    /// It is stopped too once the person asked for something that comes after the whole command;
    /// what they typed in the moment between two parts counts as typed during it.
    pub(super) fn next_part_started(&mut self) -> Vec<Action> {
        if self.stopping_all {
            return self.stop_once().into_iter().collect();
        }
        let typed: Vec<String> = self.after_stop.drain(..).collect();
        typed.into_iter().flat_map(|line| self.while_working(line)).collect()
    }

    /// Whether what runs was stopped to go to another conversation.
    pub fn leaves_conversation(&self) -> bool {
        self.after_stop.front().is_some_and(|line| leaves_conversation(&crate::command::parse(line)))
    }

    /// `text`, typed in the moment between a turn's end on the screen and the session's return.
    pub fn typed_while_ending(&mut self, text: String) {
        self.stopping_all |= while_working(&crate::command::parse(&text)) == WhileWorking::StopFirst;
        self.after_stop.push_back(text);
    }

    /// Take every waiting message out of the queue, and say so with `why`.
    pub(super) fn drop_queue(&mut self, why: &str) -> Vec<Action> {
        let dropped = self.queue.len();
        let mut out: Vec<_> = self.queue.drain(..).map(Action::Unsteer).collect();
        if dropped > 0 {
            let noun = if dropped == 1 { "message" } else { "messages" };
            out.push(Action::Print(format!("  dropped {dropped} queued {noun} ({why})")));
        }
        out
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
        self.notice = Some((text!("Already sent to the running turn, so it can't be taken back. ", word::ESC, " stops the turn without it").to_string(), Instant::now()));
    }

    /// What to say at once, rather than after the turn, of a `/word` that is no command, custom
    /// command, skill or recipe, or one whose file has a mistake.
    fn cannot_run(&self, cmd: &Command, text: &str) -> Option<Action> {
        let Command::Unknown { typed, .. } = cmd else { return None };
        use kael_approval::application::extension_library::{is_of_a_plugin, Library};
        let (name, taken) = (typed.trim_start_matches('/'), crate::render::taken_names());
        let with_plugins = || {
            let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
            kael_backend::infrastructure::plugin_list::library(&self.project, home.as_deref(), &taken)
        };
        let lib = if is_of_a_plugin(name) {
            with_plugins()
        } else {
            Library::discover(&kael_approval::application::extensions::Places::from_env(&self.project), &taken)
        };
        match lib.problem_of(name) {
            _ if lib.find(name).is_some() => None,
            Some(why) => Some(Action::Problem(why.into())),
            None if is_of_a_plugin(name) => Some(Action::Explain(text.into())),
            None => Some(with_plugins().is_a_plugins(name).map_or_else(|| Action::Explain(text.into()), Action::Problem)),
        }
    }

    /// What the screen does at once by itself: quit once the turn has stopped, copy the last
    /// answer, and show help and usage lines.
    fn screen_command(&mut self, cmd: Command, text: String) -> Vec<Action> {
        match cmd {
            Command::Empty => Vec::new(),
            Command::Quit => {
                self.quit_after_turn = true;
                self.stopping_all = true;
                self.notice = Some(("stopping the turn, then quitting".to_string(), Instant::now()));
                self.stop_once().into_iter().collect()
            }
            Command::Copy => match self.last_answer.clone() {
                Some(answer) => vec![Action::Copy(answer.trim_end().to_string())],
                None => {
                    self.notice = Some(("No answer to copy yet.".to_string(), Instant::now()));
                    Vec::new()
                }
            },
            _ => vec![Action::Explain(text)],
        }
    }
}
