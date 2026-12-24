//! What each command does, from the menu a "/" opens over the composer ([`crate::slash`]) or from
//! Cmd-K ([`crate::palette`]). Most Turnout does itself; Compact, Commit and Pull request run a
//! turn.

use std::path::{Path, PathBuf};

use gpui::{App, ClipboardItem, Context, Window};
use turnout_core::application::{Canned, SteerPart};
use turnout_core::domain::palette::{unavailable, Action, Arg, Shade, State};
use turnout_core::domain::session::{Check, Effort, Mode, Pick, SessionMark};
use turnout_core::infrastructure::diff::Diffs;
use turnout_core::infrastructure::engine::provider_name;

use crate::settings::Page;
use crate::theme::{Theme, Type};
use crate::window::{Centre, Workspace};

impl Workspace {
    /// What decides which commands can run.
    pub(crate) fn state_now(&self, cx: &App) -> State {
        let (chat, size) = (&self.session, Self::t(cx).size);
        State {
            started: !chat.turns.is_empty(),
            answered: chat.turns.iter().rev().any(|t| !t.answer.trim().is_empty()),
            saved: chat.key.is_some(),
            busy: chat.busy(),
            runs_elsewhere: chat.elsewhere.turn.is_some(),
            pinned: self.pinned(),
            archived: self.archived(),
            mode: chat.mode,
            limit: chat.limit.as_ref().map(|l| l.most),
            measured: chat.context.is_some_and(|(_, size)| size > 0),
            spent: chat.spent.turns > 0,
            changed: !self.changed_files().is_empty(),
            undoable: chat.undoable,
            no_git: matches!(self.diffs, Some(Diffs::NotGit)),
            helpers: chat.orchestrate,
            in_settings: self.centre == Centre::Settings,
            sessions_shown: self.panel.shown,
            details_shown: self.details_shown(),
            any_archived: self.panel.any_archived,
            largest: size == size.larger(),
            smallest: size == size.smaller(),
            light: crate::theme::light(),
        }
    }

    /// Does what `action` says, if it can be done now; `arg` is what the words after its name ask.
    pub(crate) fn run_command(
        &mut self,
        action: Action,
        arg: Arg,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(why) = unavailable(action, &self.state_now(cx)) {
            self.notice = Some(why.into());
            cx.notify();
            return;
        }
        self.notice = None;
        let (action, arg) = match self.run_asked(action, arg, window, cx) {
            Some(alone) => alone,
            None => return self.command_ran(cx),
        };
        let words = match arg {
            Arg::Text(words) => Some(words),
            _ => None,
        };
        match action {
            Action::Context => {
                let (used, size) = self.session.context.unwrap_or_default();
                let (used, size) = (tokens(used), tokens(size));
                let full = self.session.context_percent().unwrap_or(0);
                self.notice = Some(if self.session.context_estimated {
                    format!("The chat is about {full}% full: about {used} of {size} tokens, an estimate of the saved chat until a turn reports how full it is.")
                } else {
                    format!("The chat is {full}% full: {used} of {size} tokens.")
                });
            }
            Action::Compact => self.compact(words, cx),
            Action::Cost => self.notice = Some(spent_line(&self.session.spent)),
            Action::Commit => self.ask_canned(Canned::Commit, words, cx),
            Action::PullRequest => self.ask_canned(Canned::PullRequest, None, cx),
            Action::Copy => self.copy_last_answer(cx),
            Action::Export => self.export(cx),
            Action::Fork => self.fork_here(cx),
            Action::Rename => match words {
                Some(name) => self.rename(name, cx),
                None => self.start_rename(window, cx),
            },
            Action::New => {
                let folder = self.session.folder.clone();
                // Files attached to a message go with it.
                let files = words.as_ref().map(|_| std::mem::take(&mut self.attachments));
                self.new_chat_in(&folder, window, cx);
                for file in files.unwrap_or_default() {
                    if !self.attachments.contains(&file) {
                        self.attachments.push(file);
                    }
                }
                self.write_first(words, cx);
            }
            Action::Pin => self.mark_session(SessionMark::Pin(!self.pinned()), cx),
            Action::Archive => self.mark_session(SessionMark::Archive(true), cx),
            Action::Restore => self.mark_session(SessionMark::Archive(false), cx),
            Action::Delete => self.ask_delete_here(window, cx),
            Action::Stop => {
                self.stop(cx);
                self.write_first(words, cx);
            }
            Action::Mode(mode) => {
                self.pick_mode(mode, cx);
            }
            Action::Modes => self.open_mode_menu(window, cx),
            Action::Model => self.open_model_menu(window, cx),
            Action::Effort => self.open_effort_menu(window, cx),
            Action::Orchestrate => {
                self.set_helpers(!self.session.orchestrate, cx);
            }
            Action::Providers => {
                self.look_at_ais_again(cx);
                self.check_models(cx);
            }
            Action::Check => self.open_check_menu(),
            Action::Why => {
                self.folds.insert("Why this model");
                self.show_details();
            }
            Action::Diff => self.show_changes(cx),
            Action::Undo => self.put_files_back(cx),
            Action::Folder => self.choose_folder(cx),
            Action::Archived => self.go_to_archived(window, cx),
            Action::Sessions => self.flip_sessions(cx),
            Action::List => self.go_to_list(window, cx),
            Action::Details => self.flip_details(cx),
            Action::Theme => self.flip_theme(cx),
            Action::LargerText => self.set_text_size(Self::t(cx).size.larger(), cx),
            Action::SmallerText => self.set_text_size(Self::t(cx).size.smaller(), cx),
            Action::Settings => self.centre = Centre::Settings,
            Action::Allowed => self.open_settings_at(Page::Allowed),
            Action::Privacy => self.open_settings_at(Page::Shared),
            Action::Help => self.open_settings_at(Page::Commands),
        }
        self.command_ran(cx);
    }

    fn open_settings_at(&mut self, page: Page) {
        self.settings_page = page;
        self.centre = Centre::Settings;
    }

    fn command_ran(&mut self, cx: &mut Context<Self>) {
        if self.notice.is_some() {
            self.scroll_to_end();
        }
        cx.notify();
    }

    /// Does what the words after a command ask, where they name one of its choices. Gives back
    /// the command when they don't, to do on its own or with the person's own words.
    fn run_asked(
        &mut self,
        action: Action,
        arg: Arg,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Action, Arg)> {
        match arg {
            Arg::None | Arg::Text(_) => return Some((action, arg)),
            Arg::Mode(mode) => {
                self.pick_mode(mode, cx);
                if self.notice.is_none() {
                    self.notice = Some(mode_line(mode));
                }
            }
            Arg::Effort(effort) => {
                self.session.effort = effort;
                self.keep_steer(SteerPart::Effort, cx);
                self.notice = Some(effort_line(effort));
            }
            Arg::Helpers(on) => self.set_helpers(on, cx),
            Arg::Switch(name, on) => match self.ai_called(&name) {
                Ok(id) => self.switch_ai(id, on, cx),
                Err(why) => self.notice = Some(why),
            },
            Arg::Check(check) => {
                self.notice = Some(check_line(&check));
                self.pick_check(check, cx);
            }
            Arg::Theme(shade) => {
                let theme = match shade {
                    Shade::Dark => Theme::Dark,
                    Shade::Light => Theme::Light,
                    Shade::System => Theme::System,
                };
                self.set_look(Type { theme, ..Self::t(cx) }, cx);
            }
            Arg::Message(number) => match self.message_to_fork(number) {
                Ok(index) => self.fork_at(index, cx),
                Err(why) => self.notice = Some(why),
            },
            Arg::Model(name) => match self.model_named(&name) {
                Ok(pick) => {
                    self.notice = Some(pick_line(&pick));
                    self.session.pick = pick;
                    self.keep_steer(SteerPart::Model, cx);
                }
                Err(why) => self.notice = Some(why),
            },
        }
        self.type_message(window, cx);
        None
    }

    fn set_helpers(&mut self, on: bool, cx: &mut Context<Self>) {
        self.session.orchestrate = on;
        self.keep_steer(SteerPart::Helpers, cx);
        let now = if on { "on" } else { "off" };
        self.notice = Some(format!("Helpers are {now} for the next turn."));
    }

    /// Puts `words` in the message box, to be sent or changed, over what is there.
    pub(crate) fn write_first(&mut self, words: Option<String>, cx: &mut Context<Self>) {
        let Some(words) = words else { return };
        self.composer.update(cx, |a, cx| {
            let text = match a.text().trim() {
                "" => words,
                draft => format!("{words}\n\n{draft}"),
            };
            a.set_text(&text, cx);
        });
    }

    /// Copies the newest answer, or says there is none.
    pub(crate) fn copy_last_answer(&mut self, cx: &mut Context<Self>) {
        let last = self
            .session
            .turns
            .iter()
            .rev()
            .find(|t| !t.answer.trim().is_empty());
        self.notice = Some(match last {
            Some(turn) => {
                cx.write_to_clipboard(ClipboardItem::new_string(turn.answer.clone()));
                "Copied the last answer.".into()
            }
            None => "There's no answer to copy yet.".into(),
        });
    }

    /// Renames the session, here and in the store once it's saved.
    pub(crate) fn rename(&mut self, title: String, cx: &mut Context<Self>) {
        let title = title.trim().to_owned();
        if title.is_empty() || title == self.session.title {
            return;
        }
        if let Err(why) = self.name_here(title) {
            self.notice = Some(format!("Couldn\u{2019}t rename that: {why}."));
        }
        self.reload_saved(cx);
    }

    /// Writes the chat to a Markdown file in Downloads (else home) and shows it.
    pub(crate) fn export(&mut self, cx: &mut Context<Self>) {
        // The first turns of a long chat may still be coming in.
        self.wants_export = !self.session.turns.whole();
        if self.wants_export {
            return;
        }
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from);
        let Some(home) = home else {
            self.notice = Some("Couldn't find your home folder to save the chat in.".into());
            return;
        };
        let downloads = home.join("Downloads");
        let dir = if downloads.is_dir() { downloads } else { home };
        let path = free_name(&dir, &file_stem(&self.session.title));
        match std::fs::write(&path, self.markdown()) {
            Ok(()) => {
                self.notice = Some(format!("Saved the chat to {}.", path.display()));
                cx.reveal_path(&path);
            }
            Err(e) => self.notice = Some(format!("Couldn't save the chat: {e}.")),
        }
    }

    fn markdown(&self) -> String {
        let mut out = format!("# {}\n\n", self.session.title);
        for turn in self.session.turns.iter() {
            out.push_str("**You:** ");
            out.push_str(turn.prompt.trim());
            out.push_str("\n\n");
            for path in &turn.attachments {
                out.push_str(&format!("- Attached `{path}`\n"));
            }
            if !turn.attachments.is_empty() {
                out.push('\n');
            }
            if !turn.answer.trim().is_empty() {
                out.push_str(turn.answer.trim());
                out.push_str("\n\n");
            }
        }
        out
    }
}

/// What the chat says once `mode` was picked by its name.
fn mode_line(mode: Mode) -> String {
    format!("{} is on. {}.", mode.label(), mode.meaning())
}

/// The same for how hard the model thinks.
fn effort_line(effort: Effort) -> String {
    format!("Effort is {} from the next turn on.", effort.label())
}

/// And for the check after a turn.
fn check_line(check: &Check) -> String {
    match check {
        Check::Auto => "After a turn that changes files, the project's cheapest check runs.".into(),
        Check::Off => "No check runs after a turn.".into(),
        Check::Command(command) => format!("After a turn that changes files, this runs: {command}"),
    }
}

/// And for the model.
fn pick_line(pick: &Pick) -> String {
    match pick {
        Pick::Auto => "The next turn goes to the model that suits it.".into(),
        Pick::Provider(p) => format!("The next turn goes to {}.", provider_name(p)),
        Pick::Model { model, .. } => format!("The next turn goes to {model}."),
    }
}

/// What the session's turns spent, as `/cost` says it. Turns with no token counts (their
/// provider reported none, or they were saved before the window opened the session) are
/// named, and with none counted the tokens aren't given as zero.
pub(crate) fn spent_line(s: &turnout_core::domain::session::Spent) -> String {
    if s.turns == 0 {
        return "Nothing spent yet in this chat.".into();
    }
    let turns = if s.turns == 1 {
        "1 turn".into()
    } else {
        format!("{} turns", s.turns)
    };
    let clock = crate::conversation::clock(s.ms);
    if s.unreported >= s.turns {
        return format!("{turns}, {clock}. No token counts for them.");
    }
    let mut line = format!(
        "{turns}: {} tokens in, {} out, {clock}.",
        tokens(s.input),
        tokens(s.output),
    );
    if s.unreported > 0 {
        line.push_str(&format!(" {} with no token counts.", s.unreported));
    }
    line
}

/// "124k", "1.2M".
pub(crate) fn tokens(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{}k", n / 1_000),
        _ => format!("{:.1}M", n as f64 / 1_000_000.0),
    }
}

/// A file name from the title: letters, digits, spaces and dashes.
fn file_stem(title: &str) -> String {
    let stem: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '-' {
                c
            } else {
                ' '
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if stem.is_empty() {
        "Turnout chat".into()
    } else {
        stem
    }
}

/// `dir/stem.md`, or `dir/stem 2.md` and on if taken.
fn free_name(dir: &Path, stem: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.md"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{stem} {n}.md")))
        .find(|p| !p.exists())
        .unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_counts_read_short() {
        assert_eq!(tokens(640), "640");
        assert_eq!(tokens(124_300), "124k");
        assert_eq!(tokens(1_250_000), "1.2M");
    }

    #[test]
    fn cost_never_gives_tokens_it_does_not_know_as_zero() {
        use turnout_core::domain::session::Spent;
        let reopened = Spent { turns: 3, unreported: 3, ms: 95_000, ..Spent::default() };
        assert_eq!(spent_line(&reopened), "3 turns, 1:35. No token counts for them.");
        let mixed = Spent { turns: 4, input: 2_000, output: 300, unreported: 3, ms: 95_000 };
        assert_eq!(
            spent_line(&mixed),
            "4 turns: 2k tokens in, 300 out, 1:35. 3 with no token counts."
        );
        assert_eq!(spent_line(&Spent::default()), "Nothing spent yet in this chat.");
    }

    #[test]
    fn titles_make_safe_file_names() {
        assert_eq!(file_stem("Empty input: error?"), "Empty input error");
        assert_eq!(file_stem("///"), "Turnout chat");
    }
}
