//! The commands: the menu over the composer while it holds a "/", and what each command does,
//! from there or from Cmd-K ([`crate::palette`]). Most Turnout does itself; Compact, Commit and
//! Pull request run a turn.

use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::{
    anchored, deferred, div, px, Anchor, ClipboardItem, Context, FontWeight, Pixels, ScrollHandle,
    Window,
};
use turnout_core::application::Canned;
use turnout_core::domain::palette::{
    by_name, matching, offered, unavailable, Action, Entry, Group, State,
};
use turnout_core::domain::session::SessionMark;
use turnout_core::infrastructure::diff::Diffs;

use crate::theme::{face, Palette, Radius, Type};
use crate::ui::{cmd, kbd, menu_label};
use crate::window::{Centre, Workspace};

/// The menu over the composer.
#[derive(Default)]
pub(crate) struct Slash {
    /// Esc or a click elsewhere shut it over the "/" that is still there.
    pub(crate) hidden: bool,
    /// The command picked with the arrows.
    picked: Option<Action>,
    scroll: ScrollHandle,
    /// How tall the window is.
    pub(crate) window: Pixels,
}

/// What the composer's text asks of the menu.
pub(crate) struct Asked {
    pub(crate) entries: Vec<Entry>,
    /// The words after the command.
    arg: String,
    /// Why the command typed by its name can't run now.
    why_not: Option<&'static str>,
}

impl Workspace {
    /// What decides which commands can run.
    pub(crate) fn state_now(&self) -> State {
        let chat = &self.session;
        State {
            started: !chat.turns.is_empty(),
            answered: chat.turns.iter().rev().any(|t| !t.answer.trim().is_empty()),
            saved: chat.key.is_some(),
            busy: chat.busy(),
            runs_elsewhere: chat.elsewhere.turn.is_some(),
            pinned: self.pinned(),
            measured: chat.context.is_some_and(|(_, size)| size > 0),
            spent: chat.spent.turns > 0,
            changed: !self.changed_files().is_empty(),
            undoable: chat.undoable,
            no_git: matches!(self.diffs, Some(Diffs::NotGit)),
            helpers: chat.orchestrate,
            in_settings: self.centre == Centre::Settings,
            sessions_shown: self.panel.shown,
            details_shown: self.details_shown(),
            light: crate::theme::light(),
        }
    }

    /// The commands the composer's text asks for; `None` while the menu is shut. Over a card
    /// there is none: a "/" typed there answers the card.
    pub(crate) fn commands(&self, cx: &Context<Self>) -> Option<Asked> {
        let text = self.composer.read(cx).text();
        let shut = self.slash.hidden || self.asking() || self.centre != Centre::Conversation;
        if shut || !text.starts_with('/') {
            return None;
        }
        let now = self.state_now();
        let (entries, arg) = matching(text, &offered(&now))?;
        let named = by_name(text).filter(|e| {
            entries.is_empty() && (arg.is_empty() || e.action == Action::Rename)
        });
        Some(Asked {
            why_not: named.and_then(|e| unavailable(e.action, &now)),
            entries,
            arg: arg.to_owned(),
        })
    }

    /// Esc or a click elsewhere: shuts the menu. It stays shut until the "/" goes.
    pub(crate) fn close_commands(&mut self, cx: &mut Context<Self>) {
        self.slash.hidden = self.composer.read(cx).text().starts_with('/');
        self.slash.picked = None;
        cx.notify();
    }

    /// The composer's text is `text` now.
    pub(crate) fn commands_typed(&mut self, text: &str) {
        self.slash.picked = None;
        self.slash.hidden &= text.starts_with('/');
    }

    /// The highlighted one of `entries`: the one picked with the arrows, else the one typed by
    /// its name. `None` with neither, when Enter runs nothing.
    fn highlighted(&self, entries: &[Entry], cx: &Context<Self>) -> Option<usize> {
        let at = |action: Action| entries.iter().position(|e| e.action == action);
        let named = || by_name(self.composer.read(cx).text()).and_then(|e| at(e.action));
        self.slash.picked.and_then(at).or_else(named)
    }

    /// Moves the highlight up or down, wrapping, and brings it into view; from no highlight,
    /// Down takes the first row and Up the last.
    pub(crate) fn command_step(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(Asked { entries, .. }) = self.commands(cx) else {
            return;
        };
        let n = entries.len() as isize;
        let at = match self.highlighted(&entries, cx) {
            _ if n == 0 => return,
            Some(at) => (at as isize + by).rem_euclid(n),
            None if by < 0 => n - 1,
            None => 0,
        };
        let at = usize::try_from(at).unwrap_or(0);
        // Its place among what the list holds: a heading stands over the first of each group.
        let headed = |i: usize| i == 0 || entries[i].group != entries[i - 1].group;
        let headings = (0..=at).filter(|i| headed(*i)).count();
        let with_heading = headed(at) && (by < 0 || at == 0);
        let place = at + headings - usize::from(with_heading);
        self.slash.scroll.scroll_to_item(place);
        self.slash.picked = entries.get(at).map(|e| e.action);
        cx.notify();
    }

    /// Enter with the menu open: runs the highlighted command. False when the text goes as a
    /// message instead: it is no command. True with matches but none highlighted, so a word that
    /// only matches a label (like "changes" in "Commit the changes") runs nothing and isn't sent.
    pub(crate) fn run_highlighted(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(asked) = self.commands(cx) else {
            return false;
        };
        let at = self.highlighted(&asked.entries, cx);
        match at.and_then(|at| asked.entries.get(at)) {
            Some(entry) => {
                self.run_typed(entry.action, asked.arg, window, cx);
                true
            }
            None => !asked.entries.is_empty() || asked.why_not.is_some(),
        }
    }

    /// Runs a command of the menu, in place of the "/" typed for it.
    fn run_typed(
        &mut self,
        action: Action,
        arg: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer.update(cx, |a, cx| {
            a.take(window, cx);
        });
        self.run_command(action, arg, window, cx);
    }

    /// Does what `action` says, if it can be done now; `arg` is what was typed after its name.
    pub(crate) fn run_command(
        &mut self,
        action: Action,
        arg: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(why) = unavailable(action, &self.state_now()) {
            self.notice = Some(why.into());
            cx.notify();
            return;
        }
        self.notice = None;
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
            Action::Compact => self.compact(cx),
            Action::Cost => self.notice = Some(spent_line(&self.session.spent)),
            Action::Commit => self.ask_canned(Canned::Commit, cx),
            Action::PullRequest => self.ask_canned(Canned::PullRequest, cx),
            Action::Copy => self.copy_last_answer(cx),
            Action::Export => self.export(cx),
            Action::Rename if arg.is_empty() => self.start_rename(window, cx),
            Action::Rename => self.rename(arg, cx),
            Action::New => {
                let folder = self.session.folder.clone();
                self.new_chat_in(&folder, window, cx);
            }
            Action::Pin => self.mark_session(SessionMark::Pin(!self.pinned()), cx),
            Action::Archive => self.mark_session(SessionMark::Archive(true), cx),
            Action::Model => self.open_model_menu(window, cx),
            Action::Effort => self.open_effort_menu(window, cx),
            Action::Orchestrate => {
                self.session.orchestrate = !self.session.orchestrate;
                self.keep_steer(cx);
                self.notice = Some(if self.session.orchestrate {
                    "Helpers are on for the next turn.".into()
                } else {
                    "Helpers are off for the next turn.".into()
                });
            }
            Action::Why => {
                self.folds.insert("Why this model");
                self.show_details();
            }
            Action::Diff => self.show_changes(cx),
            Action::Undo => self.put_files_back(cx),
            Action::Folder => self.choose_folder(cx),
            Action::Sessions => self.flip_sessions(cx),
            Action::Details => self.flip_details(cx),
            Action::Theme => self.flip_theme(cx),
            Action::Settings => self.centre = Centre::Settings,
        }
        if self.notice.is_some() {
            self.scroll_to_end();
        }
        cx.notify();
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

    /// The menu over the composer, or nothing while it's shut.
    pub(crate) fn command_menu(&self, t: Type, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let Asked { entries, why_not, .. } = self.commands(cx)?;
        let at = self.highlighted(&entries, cx);
        // Under the window's edge, with the message box it is typed in still in sight.
        let room = (self.slash.window - t.len(180.0) - px(18.0)).max(t.len(120.0));
        let head = div()
            .flex()
            .items_center()
            .gap(t.len(8.0))
            .h(t.len(40.0))
            .px(t.len(12.0))
            .border_b_1()
            .border_color(Palette::line())
            .child(
                div()
                    .text_size(t.body())
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(Palette::text())
                    .child("Commands"),
            )
            .child(
                div()
                    .flex_1()
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child("Type to filter"),
            )
            .child(
                div()
                    .flex()
                    .gap(t.len(4.0))
                    .child(kbd("↑", t))
                    .child(kbd("↓", t)),
            )
            .child(kbd("Enter", t))
            .child(kbd("Esc", t));
        let mut list = div()
            .id("command-list")
            .flex()
            .flex_col()
            .max_h(t.len(440.0).min(room))
            .overflow_y_scroll()
            .track_scroll(&self.slash.scroll)
            .p(t.len(4.0));
        if entries.is_empty() {
            list = list.child(
                div()
                    .px(t.len(8.0))
                    .py(t.len(10.0))
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child(why_not.unwrap_or("No matching command. Enter sends it as a message.")),
            );
        }
        let mut group: Option<Group> = None;
        for (i, entry) in entries.iter().enumerate() {
            if group.replace(entry.group) != Some(entry.group) {
                list = list.child(menu_label(entry.group.label(), t));
            }
            list = list.child(self.command_row(i, entry, at == Some(i), t, cx));
        }
        // Nothing is highlighted: Enter waits for a pick, so say how to pick.
        let picks = !entries.is_empty() && at.is_none();
        let does = match (picks, entries.is_empty()) {
            (true, _) => "Enter runs a command typed by its name. Pick another with",
            (false, true) => "",
            (false, false) => "Compact, commit and pull request ask the AI.",
        };
        let foot = div()
            .flex()
            .items_center()
            .gap(t.len(6.0))
            .h(t.len(36.0))
            .px(t.len(12.0))
            .border_t_1()
            .border_color(Palette::line())
            .text_size(t.small())
            .text_color(Palette::muted())
            .child(div().flex_1().min_w_0().truncate().child(does))
            .map(|d| match picks {
                true => d.child(kbd("↑", t)).child(kbd("↓", t)),
                false => d
                    .child(div().flex_none().child("Find a chat with"))
                    .child(kbd(cmd(), t))
                    .child(kbd("K", t)),
            });
        let panel = div()
            .flex()
            .flex_col()
            .w(t.len(520.0))
            .mb(t.len(8.0))
            .rounded(Radius::CARD)
            .border_1()
            .border_color(Palette::line_strong())
            .bg(Palette::surface())
            .shadow(crate::ui::elevation())
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_commands(cx)))
            .child(head)
            .child(list)
            .child(foot);
        Some(
            deferred(
                anchored()
                    .anchor(Anchor::BottomLeft)
                    .snap_to_window_with_margin(px(8.0))
                    .child(panel),
            )
            .with_priority(1),
        )
    }

    fn command_row(
        &self,
        i: usize,
        entry: &Entry,
        lit: bool,
        t: Type,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hint = (!entry.hint.is_empty()).then(|| {
            div()
                .truncate()
                .text_size(t.small())
                .text_color(Palette::muted())
                .child(entry.hint)
        });
        let action = entry.action;
        div()
            .id(("command", i))
            .flex()
            .flex_none()
            .items_center()
            .gap(t.len(12.0))
            .h(t.len(30.0))
            .px(t.len(8.0))
            .rounded(Radius::ROW)
            .cursor_pointer()
            .when(lit, |d| d.bg(Palette::hover()))
            .hover(|d| d.bg(Palette::hover()))
            .on_click(cx.listener(move |this, _, window, cx| {
                let arg = this.commands(cx).map(|asked| asked.arg).unwrap_or_default();
                this.run_typed(action, arg, window, cx);
            }))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_baseline()
                    .gap(t.len(8.0))
                    .child(
                        div()
                            .flex_none()
                            .text_size(t.body())
                            .text_color(Palette::text())
                            .child(entry.label),
                    )
                    .children(hint),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(face::MONO)
                    .text_size(t.mono())
                    .text_color(Palette::muted())
                    .child(format!("/{}", entry.slug)),
            )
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
