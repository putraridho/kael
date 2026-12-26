//! Composing: carried notes, pasted attachments, `!command`, `#note`, `/edit` and canned prompts.

use crate::render::Notice;
use crate::render::look::Look;
use crate::repl::session::{Flow, Io, Repl};
use kael_turn::application::attach;
use crate::app::host;
use kael_approval::domain::mode::Mode;
use kael_session::infrastructure::repository_map as repomap;
use super::context::COMPACT_NOTE;

impl Repl {

    /// Of the next message, `words` and what the person's commands printed are theirs; what else
    /// waits in front of it, Kael wrote.
    fn only_theirs(&mut self, words: &str) {
        let kaels = |note: &&String| note.starts_with(COMPACT_NOTE) || note.starts_with(repomap::NOTE);
        let theirs: Vec<&str> = self.carry.iter().filter(|note| !kaels(note)).map(String::as_str).chain([words]).collect();
        self.engine.judge_by(&theirs.join("\n\n"));
    }

    /// `text` with the waiting notes in front of it.
    pub(in crate::repl) fn with_carry(&mut self, text: &str) -> String {
        self.only_theirs(text);
        let memory = if self.is_fresh() { self.memory_note() } else { None };
        let notes: Vec<&str> = memory.iter().chain(self.carry.iter()).map(String::as_str).collect();
        if notes.is_empty() {
            return text.to_string();
        }
        format!("{}{}{text}", notes.join("\n\n"), kael_session::domain::turn_record::NOTES_END)
    }

    /// The pasted paths of what the person typed (never of carried notes): images go to
    /// the engine for the next turn and are named on screen; the text comes back with them
    /// replaced by `[image: name]`.
    pub(in crate::repl) fn take_attachments(&mut self, typed: &str) -> String {
        let found = attach::extract(typed, self.engine.dir());
        let style = self.console.err_style();
        for image in &found.images {
            let name = image.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            self.console.err(&format!("  {} {}", Look::new(style).secondary("⎘"), style.dim(&format!("image: {name}"))));
        }
        self.engine.attach_images(found.images);
        found.text
    }

    /// `!command`: run it with its latest line on the working row, then show the block (the
    /// head says how it ended) and keep the output for the next message.
    pub(in crate::repl) async fn shell(&mut self, command: &str, io: &mut Io<'_>) {
        let lk = crate::render::look::Look::new(self.out_style());
        let width = self.console.width();
        let run = self.run_with_activity(command, io).await;
        self.carry.push(host::shell::shell_note(&run));
        self.console.out(&host::shell::view::block(&run, width, &lk).join("\n"));
        self.console.out("");
    }

    /// Run `command` as [`Repl::run_stoppable`] does, its newest line shown as the working
    /// row's activity (at most every tenth of a second) instead of printed.
    async fn run_with_activity(&self, command: &str, io: &mut Io<'_>) -> host::shell::ShellRun {
        let console = self.console.clone();
        let mut shown: Option<std::time::Instant> = None;
        self.run_job_shell(command, io, move |line| {
            let line = crate::render::clean(line);
            if !line.trim().is_empty() && shown.is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(100)) {
                shown = Some(std::time::Instant::now());
                console.set_activity(line.trim());
            }
        })
        .await
    }

    /// Run `command` in the project as [`host::shell::run_shell_with`] does, each line shown as
    /// `row` paints it, with the working row up: Esc or Ctrl-C stops it and all it started.
    pub(in crate::repl) async fn run_stoppable(&self, command: &str, row: impl Fn(&str) -> String + Send + 'static, io: &mut Io<'_>) -> host::shell::ShellRun {
        let console = self.console.clone();
        self.run_job_shell(command, io, move |line| console.out(&row(line))).await
    }

    /// Run `command` in the project with the working row up (`running <command>`), each line
    /// handed to `on_line`: Esc or Ctrl-C stops it and all it started.
    async fn run_job_shell(&self, command: &str, io: &mut Io<'_>, mut on_line: impl FnMut(&str) + Send + 'static) -> host::shell::ShellRun {
        let dir = self.engine.dir().to_path_buf();
        let keep = host::shell::keep_dir(&dir).map(std::path::Path::to_path_buf);
        let owned = command.to_string();
        let label = format!("running {command}");
        crate::repl::session::turn_race::run_job(&self.console, &label, io.interrupt, move |stop| host::shell::run_shell_with(&owned, &dir, keep.as_deref(), stop, &mut on_line)).await
    }

    /// `#note`: append it to the project's AGENTS.md.
    pub(in crate::repl) fn note(&mut self, note: &str) {
        let style = self.out_style();
        let path = self.engine.dir().join("AGENTS.md");
        let line = match crate::input::shortcuts::append_note(&path, note) {
            Ok(()) => format!("{} noted in AGENTS.md", Notice::Done.paint(style)),
            Err(e) => format!("{} could not write AGENTS.md: {e}", Notice::Failed.paint(style)),
        };
        self.console.out(&line);
        self.console.out("");
    }

    /// `/edit`: write the message in the editor, then send it.
    pub(in crate::repl) async fn edit(&mut self, io: &mut Io<'_>) -> Flow {
        let style = self.out_style();
        match self.console.with_terminal(|| host::editor::compose(self.state_dir.as_deref())) {
            Ok(Some(text)) => {
                let first = text.lines().next().unwrap_or_default();
                let more = text.lines().count().saturating_sub(1);
                let tail = if more > 0 { format!(" (+{more} lines)") } else { String::new() };
                self.console.out(&format!("{} {first}{}", Look::new(style).ink("›"), style.dim(&tail)));
                self.prompt(&text, io).await
            }
            Ok(None) => {
                self.console.out(&format!("  {}", style.dim("Nothing written, nothing sent.")));
                Flow::Continue
            }
            Err(e) => {
                self.console.out(&format!("{} {e}", Notice::Failed.paint(style)));
                Flow::Continue
            }
        }
    }

    /// A prompt the command writes for the person, run under `mode` when given (then put
    /// back), and kept in the log under the command's name. `words` say what the
    /// person asks for with it.
    pub(in crate::repl) async fn canned(&mut self, prompt: &str, words: &str, label: &str, mode: Option<Mode>, io: &mut Io<'_>) -> Flow {
        if let Some(m) = mode {
            self.engine.lend_mode(m);
            self.console.err(&format!("  {}", self.console.err_style().dim(&format!("{label} runs in {m} mode: it only reads"))));
        }
        self.engine.read_command_prompt(prompt);
        let sent = self.with_carry(prompt);
        self.only_theirs(words);
        let flow = self.run_recorded(&sent, label, io).await;
        if mode.is_some() {
            self.engine.take_back_mode();
        }
        flow
    }
}
