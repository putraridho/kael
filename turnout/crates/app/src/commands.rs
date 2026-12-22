//! The command menu: "/" in the composer, or ⌘K. Most entries Turnout does itself; Compact,
//! Commit and Pull request run a turn.

use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::Focusable;
use gpui::{anchored, deferred, div, px, Anchor, ClipboardItem, Context, FontWeight, Window};
use turnout_core::application::{Canned, Command};
use turnout_core::domain::palette::{by_name, matching, Action, Entry, Group};
use turnout_core::domain::session::SessionMark;

use crate::theme::{face, Palette, Radius, Type};
use crate::ui::{cmd, kbd, menu_label};
use crate::window::{Centre, Menu, Workspace};

enum PaletteItem {
    Command(Entry),
    Session {
        key: String,
        folder: String,
        title: String,
        hint: String,
    },
}

impl Workspace {
    /// The entries the composer's text asks for, and the words after the command; `None` while
    /// the menu is shut.
    pub(crate) fn commands(&self, cx: &Context<Self>) -> Option<(Vec<Entry>, String)> {
        if self.commands_hidden
            || self.centre != Centre::Conversation
            || self.session.approval.is_some()
            || self.session.questions.is_some()
        {
            return None;
        }
        let text = self.composer.read(cx).text();
        matching(text).map(|(found, arg)| (found, arg.to_owned()))
    }

    fn palette_items(&self, cx: &Context<Self>) -> Option<(Vec<PaletteItem>, String)> {
        let (found, arg) = self.commands(cx)?;
        let raw = self.composer.read(cx).text();
        let query = raw
            .trim()
            .strip_prefix('/')
            .unwrap_or("")
            .trim()
            .to_lowercase();
        let tag_query = query.trim_start_matches('#');
        let mut items: Vec<PaletteItem> = found.into_iter().map(PaletteItem::Command).collect();
        let open_key = self.session.key.as_ref();
        let limit = if query.is_empty() { 5 } else { 8 };
        for s in self
            .saved
            .iter()
            .filter(|s| Some(&s.key) != open_key)
            .filter(|s| {
                query.is_empty()
                    || s.title.to_lowercase().contains(&query)
                    || s.folder.to_lowercase().contains(&query)
                    || (!tag_query.is_empty()
                        && s.tags
                            .iter()
                            .any(|t| t.to_lowercase().contains(tag_query)))
            })
            .take(limit)
        {
            let folder_label = Path::new(&s.folder)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&s.folder)
                .to_owned();
            items.push(PaletteItem::Session {
                key: s.key.clone(),
                folder: s.folder.clone(),
                title: s.title.clone(),
                hint: folder_label,
            });
        }
        Some((items, arg))
    }

    /// ⌘K: starts a command or session search in the composer. A draft there is put aside and
    /// comes back when the menu shuts or its command has run; a "/" already typed just shows
    /// the menu again.
    pub(crate) fn open_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.centre = Centre::Conversation;
        self.commands_hidden = false;
        self.composer.update(cx, |a, cx| {
            if !a.text().starts_with('/') {
                a.set_aside("/", cx);
            }
        });
        let area = self.composer.read(cx).focus_handle(cx);
        window.focus(&area, cx);
        cx.notify();
    }

    /// Esc or a click elsewhere: shuts the command menu, and puts back the draft ⌘K set aside.
    pub(crate) fn close_commands(&mut self, cx: &mut Context<Self>) {
        self.composer.update(cx, |a, cx| {
            a.bring_back(cx);
        });
        self.commands_hidden = true;
        cx.notify();
    }

    /// The composer's text stopped being a command: with the "/" deleted the draft ⌘K set aside
    /// comes back; with other words in its place, those are the draft now.
    pub(crate) fn left_commands(&mut self, text: &str, cx: &mut Context<Self>) {
        self.composer.update(cx, |a, cx| {
            if text.is_empty() {
                a.bring_back(cx);
            } else {
                a.drop_aside();
            }
        });
    }

    /// After a command from the menu ran: the draft ⌘K set aside comes back.
    fn bring_back_draft(&mut self, cx: &mut Context<Self>) {
        self.composer.update(cx, |a, cx| {
            a.bring_back(cx);
        });
    }

    /// The highlighted row of `items`: the one picked with the arrows, else the command typed
    /// by its name; `None` while neither, when Enter runs nothing.
    fn highlighted(&self, items: &[PaletteItem], cx: &Context<Self>) -> Option<usize> {
        if let Some(at) = self.command_at {
            return (!items.is_empty()).then(|| at.min(items.len() - 1));
        }
        let named = by_name(self.composer.read(cx).text())?;
        items
            .iter()
            .position(|i| matches!(i, PaletteItem::Command(e) if e.action == named.action))
    }

    /// Moves the highlight up or down, wrapping; from no highlight, Down takes the first row
    /// and Up the last.
    pub(crate) fn command_step(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some((found, _)) = self.palette_items(cx) else {
            return;
        };
        if found.is_empty() {
            return;
        }
        let n = found.len() as isize;
        let at = match self.highlighted(&found, cx) {
            Some(at) => (at as isize + by).rem_euclid(n),
            None if by < 0 => n - 1,
            None => 0,
        };
        self.command_at = Some(usize::try_from(at).unwrap_or(0));
        cx.notify();
    }

    /// Enter with the menu open: runs the highlighted entry. False when nothing matches, so the
    /// text goes as a message; true with matches but none highlighted, so a word that only
    /// matches a label (like "changes" in "Commit the changes") runs nothing and isn't sent.
    pub(crate) fn run_highlighted(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((found, arg)) = self.palette_items(cx) else {
            return false;
        };
        if found.is_empty() {
            return false;
        }
        let Some(item) = self.highlighted(&found, cx).and_then(|at| found.get(at)) else {
            return true;
        };
        match item {
            PaletteItem::Command(entry) => self.run_command(entry.action, arg, window, cx),
            PaletteItem::Session { folder, key, .. } => {
                self.open_palette_session(folder.clone(), key.clone(), window, cx);
            }
        }
        true
    }

    fn open_palette_session(
        &mut self,
        folder: String,
        key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer.update(cx, |a, cx| {
            a.take(window, cx);
        });
        self.bring_back_draft(cx);
        self.command_at = None;
        self.open(folder, Some(key), cx);
    }

    fn run_command(
        &mut self,
        action: Action,
        arg: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action == Action::Rename && arg.is_empty() {
            self.composer.update(cx, |a, cx| {
                a.take(window, cx);
            });
            self.bring_back_draft(cx);
            self.start_rename(window, cx);
            return;
        }
        self.composer.update(cx, |a, cx| {
            a.take(window, cx);
        });
        self.bring_back_draft(cx);
        self.command_at = None;
        self.notice = None;
        match action {
            Action::Context => {
                self.notice = Some(match self.session.context {
                    Some((used, size)) if size > 0 && self.session.context_estimated => format!(
                        "The chat is about {}% full: about {} of {} tokens, an estimate of the saved chat until a turn reports how full it is.",
                        self.session.context_percent().unwrap_or(0),
                        tokens(used),
                        tokens(size)
                    ),
                    Some((used, size)) if size > 0 => format!(
                        "The chat is {}% full: {} of {} tokens.",
                        self.session.context_percent().unwrap_or(0),
                        tokens(used),
                        tokens(size)
                    ),
                    _ => "How full the chat is shows once a turn finishes.".into(),
                });
            }
            Action::Compact => self.compact(cx),
            Action::Cost => self.notice = Some(spent_line(&self.session.spent)),
            Action::Commit => self.ask_canned(Canned::Commit, cx),
            Action::PullRequest => self.ask_canned(Canned::PullRequest, cx),
            Action::Copy => self.copy_last_answer(cx),
            Action::Export => self.export(cx),
            Action::Rename => self.rename(arg, cx),
            Action::New => {
                let folder = self.session.folder.clone();
                self.open(folder, None, cx);
            }
            Action::Pin => {
                if self.session.key.is_some() {
                    self.mark_session(SessionMark::Pin(!self.pinned()), cx);
                } else {
                    self.notice = Some("You can pin a session after its first turn.".into());
                }
            }
            Action::Archive => {
                if self.session.key.is_none() {
                    self.notice = Some("You can archive a session after its first turn.".into());
                } else if self.session.busy() {
                    self.notice = Some("Stop the running turn before you archive.".into());
                } else {
                    self.mark_session(SessionMark::Archive(true), cx);
                }
            }
            Action::Model => self.menu = Some(Menu::Model),
            Action::Effort => self.menu = Some(Menu::Effort),
            Action::Orchestrate => {
                self.session.orchestrate = !self.session.orchestrate;
                self.keep_steer();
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
            Action::Undo => {
                if self.session.busy() {
                    self.notice = Some("Stop the running turn before you undo.".into());
                } else {
                    self.host.send(Command::Undo);
                }
            }
            Action::Settings => self.centre = Centre::Settings,
        }
        if self.notice.is_some() {
            self.scroll.scroll_to_bottom();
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
        self.session.title.clone_from(&title);
        if self.session.key.is_some() {
            self.host.send(Command::Rename(title));
        }
        self.reload_saved(cx);
    }

    /// Writes the chat to a Markdown file in Downloads (else home) and shows it.
    pub(crate) fn export(&mut self, cx: &mut Context<Self>) {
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
        for turn in &self.session.turns {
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
        let (found, _) = self.palette_items(cx)?;
        let at = self.highlighted(&found, cx);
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
                    .child("Type to filter commands or sessions"),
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
            .max_h(t.len(440.0))
            .overflow_y_scroll()
            .p(t.len(4.0));
        if found.is_empty() {
            list = list.child(
                div()
                    .px(t.len(8.0))
                    .py(t.len(10.0))
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child("No matching command or session. Enter sends it as a message."),
            );
        }
        let mut group: Option<Group> = None;
        let mut sessions_headed = false;
        for (i, item) in found.iter().enumerate() {
            match item {
                PaletteItem::Command(e) => {
                    if group != Some(e.group) {
                        group = Some(e.group);
                        list = list.child(menu_label(e.group.label(), t));
                    }
                    let mut words = div()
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
                                .child(e.label),
                        );
                    if !e.hint.is_empty() {
                        words = words.child(
                            div()
                                .truncate()
                                .text_size(t.small())
                                .text_color(Palette::muted())
                                .child(e.hint),
                        );
                    }
                    let action = e.action;
                    list = list.child(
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
                            .when(at == Some(i), |d| d.bg(Palette::hover()))
                            .hover(|d| d.bg(Palette::hover()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let arg =
                                    this.commands(cx).map(|(_, a)| a).unwrap_or_default();
                                this.run_command(action, arg, window, cx);
                            }))
                            .child(words)
                            .child(
                                div()
                                    .flex_none()
                                    .font_family(face::MONO)
                                    .text_size(t.mono())
                                    .text_color(Palette::muted())
                                    .child(format!("/{}", e.slug)),
                            ),
                    );
                }
                PaletteItem::Session {
                    key,
                    folder,
                    title,
                    hint,
                } => {
                    if !sessions_headed {
                        sessions_headed = true;
                        list = list.child(menu_label("Sessions", t));
                    }
                    let (folder_click, key_click) = (folder.clone(), key.clone());
                    list = list.child(
                        div()
                            .id(("command-session", i))
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(t.len(12.0))
                            .h(t.len(30.0))
                            .px(t.len(8.0))
                            .rounded(Radius::ROW)
                            .cursor_pointer()
                            .when(at == Some(i), |d| d.bg(Palette::hover()))
                            .hover(|d| d.bg(Palette::hover()))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_palette_session(
                                    folder_click.clone(),
                                    key_click.clone(),
                                    window,
                                    cx,
                                );
                            }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(t.body())
                                    .text_color(Palette::text())
                                    .child(title.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(t.small())
                                    .text_color(Palette::muted())
                                    .child(hint.clone()),
                            ),
                    );
                }
            }
        }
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
            .when(!found.is_empty() && at.is_none(), |d| {
                // Nothing typed by name: Enter waits for a pick, so say how to pick.
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child("Enter runs a command typed by its name. Pick another with"),
                )
                .child(kbd("↑", t))
                .child(kbd("↓", t))
            })
            .when(found.is_empty() || at.is_some(), |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child("Compact, commit and pull request ask the AI. The rest runs here."),
                )
                .child(div().flex_none().child("Also opens with"))
                .child(kbd(cmd(), t))
                .child(kbd("K", t))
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
}

/// What the session's turns spent, as `/cost` says it. Turns with no token counts (their
/// provider reported none, or they were saved before the window opened the session) are
/// named, and with none counted the tokens aren't given as zero.
pub(crate) fn spent_line(s: &turnout_core::domain::session::Spent) -> String {
    if s.turns == 0 {
        return "Nothing spent yet in this session.".into();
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
        assert_eq!(spent_line(&Spent::default()), "Nothing spent yet in this session.");
    }

    #[test]
    fn titles_make_safe_file_names() {
        assert_eq!(file_stem("Empty input: error?"), "Empty input error");
        assert_eq!(file_stem("///"), "Turnout chat");
    }
}
