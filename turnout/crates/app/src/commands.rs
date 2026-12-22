//! The command menu: "/" in the composer, or ⌘K, which also finds any chat (see
//! [`crate::finding`]). Most entries Turnout does itself; Compact, Commit and Pull request run a
//! turn.

use std::path::{Path, PathBuf};

use gpui::prelude::*;
use gpui::Focusable;
use gpui::{anchored, deferred, div, px, Anchor, ClipboardItem, Context, FontWeight, Window};
use turnout_core::application::Canned;
use turnout_core::domain::palette::{by_name, matching, Action, Entry};
use turnout_core::domain::session::SessionMark;
use turnout_core::domain::sidebar::find::{By, Found};

use crate::finding::RowId;
use crate::theme::{face, Palette, Radius, Type};
use crate::ui::{cmd, kbd, menu_label};
use crate::window::{Centre, Workspace};

/// A row of the menu.
#[derive(Clone, Copy)]
enum Item<'a> {
    Command(Entry),
    Chat(&'a Found),
}

impl Item<'_> {
    fn id(self) -> RowId {
        match self {
            Item::Command(entry) => RowId::Command(entry.action),
            Item::Chat(found) => RowId::Chat(found.chat.id.clone()),
        }
    }

    /// The heading it stands under.
    fn heading(self) -> &'static str {
        match self {
            Item::Command(entry) => entry.group.label(),
            Item::Chat(_) => "Chats",
        }
    }
}

impl Workspace {
    /// The entries the composer's text asks for, and the words after the command; `None` while
    /// the menu is shut. Over a card only its key opens it: a "/" typed there answers the card.
    pub(crate) fn commands(&self, cx: &Context<Self>) -> Option<(Vec<Entry>, String)> {
        let card = self.session.approval.is_some() || self.session.questions.is_some();
        let by_key = self.finding.by_key;
        if self.commands_hidden || self.centre != Centre::Conversation || (card && !by_key) {
            return None;
        }
        let (mut found, arg) = matching(self.composer.read(cx).text())?;
        found.retain(|entry| !by_key || entry.means(arg));
        Some((found, arg.to_owned()))
    }

    /// The rows of the menu: the commands, then the chats.
    fn menu_rows(&self, cx: &Context<Self>) -> Option<(Vec<Item<'_>>, String)> {
        let (found, arg) = self.commands(cx)?;
        let chats = self.finding.chats.iter().map(Item::Chat);
        Some((found.into_iter().map(Item::Command).chain(chats).collect(), arg))
    }

    /// Whether the menu has no row.
    pub(crate) fn menu_empty(&self, cx: &Context<Self>) -> bool {
        self.menu_rows(cx).is_none_or(|(items, _)| items.is_empty())
    }

    /// ⌘K: starts a command or a search for a chat in the composer. A draft there is put aside
    /// and comes back when the menu shuts or its command has run; a "/" just typed goes on as
    /// the search.
    pub(crate) fn open_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.welcome {
            return;
        }
        self.centre = Centre::Conversation;
        self.menu = None;
        self.preview = None;
        let area = self.composer.read(cx).focus_handle(cx);
        window.focus(&area, cx);
        if self.commands(cx).is_none() {
            self.composer.update(cx, |a, cx| a.set_aside("/", cx));
        }
        self.commands_hidden = false;
        self.finding.by_key = true;
        self.find_chats(window, cx);
    }

    /// Esc or a click elsewhere: shuts the command menu, and puts back the draft ⌘K set aside.
    pub(crate) fn close_commands(&mut self, cx: &mut Context<Self>) {
        self.leave_commands(cx);
        cx.notify();
    }

    /// The menu is done with: the draft ⌘K set aside comes back. One that starts with "/" doesn't
    /// open it again.
    pub(crate) fn leave_commands(&mut self, cx: &mut Context<Self>) {
        self.composer.update(cx, |a, cx| a.bring_back(cx));
        self.commands_hidden = self.composer.read(cx).text().starts_with('/');
        self.finding.stop();
    }

    /// The composer's text is `text` now. With all of it deleted, the "/" too, the draft ⌘K set
    /// aside comes back; other words in its place are what is searched for next.
    pub(crate) fn commands_typed(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if !text.starts_with('/') {
            if self.finding.by_key && !text.is_empty() {
                let text = format!("/{text}");
                self.composer.update(cx, |a, cx| a.set_text(&text, cx));
                return;
            }
            self.leave_commands(cx);
        }
        self.find_chats(window, cx);
    }

    /// The highlighted row of `items`: the one picked with the arrows, else the command typed
    /// by its name, else, once ⌘K opened the menu and what is typed is no command, the first
    /// chat. `None` with none of them, when Enter runs nothing.
    fn highlighted(&self, items: &[Item], cx: &Context<Self>) -> Option<usize> {
        let at = |id: &RowId| items.iter().position(|i| i.id() == *id);
        if let Some(picked) = self.finding.picked.as_ref().and_then(at) {
            return Some(picked);
        }
        let named = by_name(self.composer.read(cx).text());
        if let Some(named) = named.and_then(|e| at(&RowId::Command(e.action))) {
            return Some(named);
        }
        let search = self.finding.by_key && self.finding.search.on();
        (search && matches!(items.first(), Some(Item::Chat(_)))).then_some(0)
    }

    /// Moves the highlight up or down, wrapping, and brings it into view; from no highlight,
    /// Down takes the first row and Up the last.
    pub(crate) fn command_step(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some((items, _)) = self.menu_rows(cx) else {
            return;
        };
        let n = items.len() as isize;
        let at = match self.highlighted(&items, cx) {
            _ if n == 0 => return,
            Some(at) => (at as isize + by).rem_euclid(n),
            None if by < 0 => n - 1,
            None => 0,
        };
        let at = usize::try_from(at).unwrap_or(0);
        // Its place among what the list holds: a heading stands over the first of each group.
        let headed = |i: usize| i == 0 || items[i].heading() != items[i - 1].heading();
        let headings = (0..=at).filter(|i| headed(*i)).count();
        let place = at + headings;
        let with_heading = headed(at) && (by < 0 || at == 0);
        self.finding.scroll.scroll_to_item(place - usize::from(with_heading));
        self.finding.picked = items.get(at).map(|i| i.id());
        cx.notify();
    }

    /// Enter with the menu open: runs the highlighted row. False when the text goes as a message
    /// instead: a "/" typed by hand that is no command and in no chat's name. True with matches
    /// but none highlighted, so a word that only matches a label (like "changes" in "Commit the
    /// changes") runs nothing and isn't sent, and always once ⌘K opened the menu.
    pub(crate) fn run_highlighted(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((items, arg)) = self.menu_rows(cx) else {
            return false;
        };
        match self.highlighted(&items, cx).and_then(|at| items.get(at).copied()) {
            Some(Item::Command(entry)) => self.run_command(entry.action, arg, window, cx),
            Some(Item::Chat(found)) => {
                let found = found.clone();
                self.press_found(&found, window, cx);
            }
            None if self.finding.by_key => {
                if items.is_empty() {
                    self.open_when_found();
                }
            }
            None => return !sends(&items),
        }
        true
    }

    /// The titles of the chats the menu shows, the highlighted one after "> ".
    #[cfg(test)]
    pub(crate) fn menu_chats(&self, cx: &Context<Self>) -> Option<Vec<String>> {
        let (items, _) = self.menu_rows(cx)?;
        let at = self.highlighted(&items, cx);
        let title = |(i, item): (usize, &Item)| match item {
            Item::Command(_) => None,
            Item::Chat(f) if at == Some(i) => Some(format!("> {}", f.chat.title)),
            Item::Chat(f) => Some(f.chat.title.clone()),
        };
        Some(items.iter().enumerate().filter_map(title).collect())
    }

    fn run_command(
        &mut self,
        action: Action,
        arg: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer.update(cx, |a, cx| {
            a.take(window, cx);
        });
        self.leave_commands(cx);
        if action == Action::Rename && arg.is_empty() {
            self.start_rename(window, cx);
            return;
        }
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
                self.new_chat(folder, cx);
            }
            Action::Pin => {
                if self.session.key.is_some() {
                    self.mark_session(SessionMark::Pin(!self.pinned()), cx);
                } else {
                    self.notice = Some("You can pin a chat after its first turn.".into());
                }
            }
            Action::Archive => {
                if self.session.key.is_none() {
                    self.notice = Some("You can archive a chat after its first turn.".into());
                } else if self.session.busy() {
                    self.notice = Some("Stop the running turn before you archive.".into());
                } else {
                    self.mark_session(SessionMark::Archive(true), cx);
                }
            }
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
        let (items, _) = self.menu_rows(cx)?;
        let at = self.highlighted(&items, cx);
        let (by_key, waiting) = (self.finding.by_key, self.finding.search.waiting());
        // Under the window's edge, with the message box it is typed in still in sight.
        let room = (self.finding.window - t.len(180.0) - px(18.0)).max(t.len(120.0));
        let tall = t.len(440.0).min(room);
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
                    .child("Type a command, or any words from a chat"),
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
            // As tall whatever it holds, so no row moves while more are found; small with nothing.
            .when(!items.is_empty() || (by_key && !self.finding.none), |d| d.h(tall))
            .overflow_y_scroll()
            .track_scroll(&self.finding.scroll)
            .p(t.len(4.0));
        if items.is_empty() {
            let says = match (waiting, by_key) {
                (true, true) => "Looking through your chats\u{2026}",
                (true, false) => "Looking through your chats. Enter sends it as a message.",
                (false, true) => "No matching command or chat.",
                (false, false) => "No matching command or chat. Enter sends it as a message.",
            };
            list = list.child(
                div()
                    .px(t.len(8.0))
                    .py(t.len(10.0))
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child(says),
            );
        }
        let mut heading = "";
        for (i, item) in items.iter().enumerate() {
            if item.heading() != heading {
                heading = item.heading();
                list = list.child(menu_label(heading, t));
            }
            match item {
                Item::Command(e) => {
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
                Item::Chat(found) => {
                    list = list.child(self.found_row(i, found, at == Some(i), t, cx));
                }
            }
        }
        // Nothing is highlighted: Enter waits for a pick, so say how to pick.
        let picks = !items.is_empty() && at.is_none();
        let does = match at.and_then(|at| items.get(at)) {
            Some(Item::Chat(found)) if found.said.is_some() => "Enter opens the chat at these words.",
            Some(Item::Chat(_)) => "Enter opens the chat.",
            None if picks && !by_key && sends(&items) => {
                "Enter sends it as a message. Pick a chat with"
            }
            None if picks => "Enter runs a command typed by its name. Pick another with",
            None => "",
            _ => "Compact, commit and pull request ask the AI.",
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
                    .child(div().flex_none().child("Also opens with"))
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
}

/// Whether Enter sends what was typed by hand after a "/", with these rows under it and none of
/// them highlighted: chats that only have it said in them don't keep it from being a message.
fn sends(items: &[Item]) -> bool {
    items.iter().all(|i| matches!(i, Item::Chat(found) if found.by == By::Said))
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
