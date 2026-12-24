//! The changes view: the diff of every file the session's turns changed, read from git, with
//! Open in editor per file and Undo for the last turn's edits; and the files list beside it.

use gpui::{div, prelude::*, px, Context, Div, Hsla};
use turnout_core::application::Canned;
use turnout_core::domain::diff::{DiffLine, FileDiff, LineKind, Unshown};
use turnout_core::domain::paths::relative;
use turnout_core::domain::transcript::Edit;
use turnout_core::infrastructure::diff::{diffs, Diffs};

use crate::icon::Icon;
use crate::theme::{face, Palette, Radius, Type};
use crate::ui::{counts, pane_header, Button, Kind};
use crate::window::{Centre, Workspace};

/// `n`, or "`n`+" when there are `more`.
pub(crate) fn number(n: usize, more: bool) -> String {
    format!("{n}{}", if more { "+" } else { "" })
}

/// "1 file", "3 files", or "200+ files" when there are `more`.
pub(crate) fn how_many(n: usize, more: bool) -> String {
    format!("{} {}", number(n, more), if n == 1 && !more { "file" } else { "files" })
}

/// "Commit 2 files", or only "Commit" with none to.
fn commit_label(n: usize, more: bool) -> String {
    match n {
        0 => "Commit".into(),
        n => format!("Commit {}", how_many(n, more)),
    }
}

/// The files whose lines show without being asked for: laying out hundreds of diffs at once is
/// slow, and nobody reads them all.
const FIRST_FILES: usize = 30;

/// Lines shown per file before "Show N more lines".
const FIRST_LINES: usize = 40;

/// Where `path` is among the changes view's scrolled items: the diffs follow the notice, when
/// one shows, and the files `outside` the repository come after them, all in one.
fn diff_item(notice: bool, diffs: &[FileDiff], outside: &[String], path: &str) -> Option<usize> {
    diffs
        .iter()
        .position(|d| d.path == path)
        .or_else(|| outside.iter().any(|o| o == path).then_some(diffs.len()))
        .map(|i| i + usize::from(notice))
}

impl Workspace {
    /// Opens the changes view and reads the diff from git again.
    pub(crate) fn show_changes(&mut self, cx: &mut Context<Self>) {
        self.centre = Centre::Changes;
        self.refresh_diffs(cx);
        cx.notify();
    }

    /// Reads the git diff of the files the session's turns edited again, in the background:
    /// when a session opens, when a turn ends, after an undo and when the changes view opens.
    /// Only the latest read lands, so an older one that ends later can't undo a newer one.
    pub(crate) fn refresh_diffs(&mut self, cx: &mut Context<Self>) {
        // A chat behind is read again when it comes on screen, and a long one once its first
        // turns are in.
        if self.chats.taking_in() || !self.session.turns.whole() {
            return;
        }
        self.diffs_asked = self.diffs_asked.wrapping_add(1);
        let asked = self.diffs_asked;
        let folder = self.session.folder.clone();
        let paths: Vec<String> = self.edited_files().into_iter().map(|e| e.path).collect();
        if folder.is_empty() {
            return;
        }
        let task = cx
            .background_executor()
            .spawn(async move { diffs(&folder, &paths) });
        cx.spawn(async move |this, cx| {
            let found = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.diffs_asked == asked {
                    this.diffs = Some(found);
                    this.scroll_to_diff_target();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// A file chip, an edit step or a Details file row was clicked: the changes view, that
    /// file's diff in full and scrolled to once the diff is read again.
    pub(crate) fn show_file_changes(&mut self, path: &str, cx: &mut Context<Self>) {
        // The diff names files relative to the folder; a turn's edits may name them in full.
        let path = relative(&self.session.folder, path);
        self.diff_open.insert(path.clone());
        self.diff_target = Some(path);
        self.show_changes(cx);
    }

    /// Where `path`'s diff is among the changes view's scrolled items, when it shows one.
    fn diff_item(&self, path: &str) -> Option<usize> {
        match &self.diffs {
            Some(Diffs::Files { changed, outside }) => {
                diff_item(self.notice.is_some(), changed, outside, path)
            }
            _ => None,
        }
    }

    /// Scrolls the changes view to the file asked for with [`Self::show_file_changes`].
    fn scroll_to_diff_target(&mut self) {
        if let Some(i) = self.diff_target.take().and_then(|p| self.diff_item(&p)) {
            self.changes_scroll.scroll_to_top_of_item(i);
        }
    }

    pub(crate) fn changes(&self, t: Type, cx: &mut Context<Self>) -> impl IntoElement {
        let files = self.changed_files();
        // A commit here has none of the files outside the repository.
        let outside = self.outside_files();
        let to_commit = match &self.diffs {
            // Nor can git commit what it can't read, or where there is no repository.
            Some(Diffs::Unread | Diffs::NotGit) => 0,
            _ => files.len().saturating_sub(outside.len()),
        };
        let busy = self.session.busy();
        // Why each button is grey, in the words its command has in the menu.
        let no_git = match &self.diffs {
            Some(Diffs::Unread) => Some("Git can't read the changes."),
            Some(Diffs::NotGit) => Some("This folder isn't in a git repository."),
            _ => None,
        };
        let turn = |running: &'static str| busy.then_some(running);
        let none = |none: bool, why: &'static str| none.then_some(why);
        let no_undo = turn("Stop the running turn before you undo.")
            .or(none(files.is_empty() || !self.session.undoable, "There's nothing to put back."))
            .or(none(
                self.session.turns.last().is_some_and(|t| t.changed_shared && !t.can_put_back()),
                "Another chat may have changed these files too.",
            ));
        let no_pr = turn("Wait for the running turn to finish first.").or(no_git);
        let no_commit = no_pr.or(none(to_commit == 0, "There's nothing to commit."));
        let who = self.asker();
        // In a narrow window the buttons go under the title as one row, rather than squeezing
        // the title until "Changes" breaks inside the word.
        // Grows from its own width (not from nothing, as `flex_1` would), so the row wraps
        // the buttons once title and buttons no longer fit side by side.
        let title = div()
            .flex()
            .flex_col()
            .flex_grow(1.0)
            .min_w_0()
            .child(
                div()
                    .whitespace_nowrap()
                    .font_family(face::SERIF)
                    .text_size(t.headline())
                    .line_height(gpui::relative(1.2))
                    .child("Changes"),
            )
            .child(
                div()
                    .truncate()
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child(format!("Made by {who} in this chat")),
            );
        let buttons = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(t.len(10.0))
            .child(
                Button::new("back", "Back")
                    .icon(Icon::ArrowLeft)
                    .kind(Kind::Quiet)
                    .render(t)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.centre = Centre::Conversation;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("undo", "Undo the last turn")
                    .icon(Icon::Rewind)
                    .kind(Kind::Danger)
                    .disabled_for(no_undo)
                    .tooltip("Puts back the files the last turn changed")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.put_files_back(cx);
                    }))
                    .render(t),
            )
            .child(
                Button::new("pr", "Open PR")
                    .icon(Icon::Branch)
                    .kind(Kind::Secondary)
                    .disabled_for(no_pr)
                    .tooltip("The agent commits on a branch and opens a pull request with gh")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.ask_canned(Canned::PullRequest, None, cx);
                    }))
                    .render(t),
            )
            .child(
                Button::new("commit", commit_label(to_commit, self.more_changed() > 0))
                    .kind(Kind::Primary)
                    .disabled_for(no_commit)
                    .tooltip("The agent commits in this repo's message style, without pushing")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.ask_canned(Canned::Commit, None, cx);
                    }))
                    .render(t),
            );
        let head = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(t.len(10.0))
            .px(t.len(32.0))
            .py(t.len(18.0))
            .border_b_1()
            .border_color(Palette::line())
            .child(title)
            .child(buttons);
        let mut body = div()
            .flex()
            .flex_col()
            .gap(t.len(16.0))
            .px(t.len(32.0))
            .py(t.len(20.0));
        if let Some(n) = self.notice.clone() {
            body = body.child(
                div()
                    .flex_none()
                    .text_size(t.small())
                    .text_color(Palette::text2())
                    .child(n),
            );
        }
        match &self.diffs {
            _ if files.is_empty() && self.edited_files().is_empty() => {
                body = body.child(
                    div()
                        .text_color(Palette::muted())
                        .child("Nothing changed yet."),
                )
            }
            None => {
                body = body.child(
                    div()
                        .text_color(Palette::muted())
                        .child("Reading the changes…"),
                )
            }
            Some(why @ (Diffs::NotGit | Diffs::Unread)) => {
                let why = match why {
                    Diffs::NotGit => "This folder isn't in a git repository, so only the counts are shown.",
                    _ => "Git couldn't read the changes, so only the counts are shown.",
                };
                body = body.child(self.counted(why, &files, false, t));
            }
            Some(Diffs::Files { changed, .. }) if changed.is_empty() && outside.is_empty() => {
                body = body.child(div().text_color(Palette::muted()).child("Git shows no difference from the last commit: the changes may be committed or undone already."));
            }
            Some(Diffs::Files { changed, .. }) => {
                for (i, d) in changed.iter().enumerate() {
                    body = body.child(self.file_diff(i, d, t, cx));
                }
                if !outside.is_empty() {
                    body = body.child(self.counted(
                        "Outside this project. Commit and Undo leave these out.",
                        &outside,
                        true,
                        t,
                    ));
                }
            }
        }
        let more = self.more_changed();
        if more > 0 {
            let noun = if more == 1 { "file" } else { "files" };
            let more = format!("Commands changed {more} more {noun}, too many to list here.");
            body = body.child(div().flex_none().text_size(t.small()).text_color(Palette::muted()).child(more));
        }
        // The list scrolls; its children keep their full height (`flex_none`) instead of
        // shrinking to fit it, so a long diff and the files after it are scrolled to, not cut.
        // Each child is one item of `changes_scroll`, which the files pane scrolls to.
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(head)
            .children(self.waiting_strip(t, cx).map(|strip| {
                div().flex_none().px(t.len(32.0)).pt(t.len(14.0)).child(strip)
            }))
            .child(
                body.id("changes")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.changes_scroll),
            )
    }

    /// Files only the edits' own counts are known of, under a line that says why. Where a file
    /// `opens`, it has the button for it.
    fn counted(&self, why: &'static str, files: &[Edit], opens: bool, t: Type) -> Div {
        let mut list = div()
            .flex()
            .flex_col()
            .flex_none()
            .child(
                div()
                    .pb(t.len(8.0))
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child(why),
            );
        for (i, f) in files.iter().enumerate() {
            let path = std::path::Path::new(&self.session.folder).join(&f.path);
            list = list.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(t.len(10.0))
                    .h(t.len(36.0))
                    .border_b_1()
                    .border_color(Palette::line())
                    .child(Icon::FileText.view(t.icon(), Palette::text2()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_start()
                            .font_family(face::MONO)
                            .text_size(t.mono())
                            .child(crate::details::relative_path(&self.session.folder, &f.path)),
                    )
                    .child(counts(f.added, f.removed, t))
                    .when(opens, |d| {
                        d.child(
                            Button::new(("open-outside", i), "Open in editor")
                                .kind(Kind::Quiet)
                                .on_click(move |_, _, _| open_in_editor(&path))
                                .render(t),
                        )
                    }),
            );
        }
        list
    }

    fn file_diff(&self, index: usize, d: &FileDiff, t: Type, cx: &mut Context<Self>) -> Div {
        let open = self.diff_open.contains(&d.path);
        let shown = match open {
            true => d.lines.len(),
            false if index >= FIRST_FILES => 0,
            false => d.lines.len().min(FIRST_LINES),
        };
        let path = std::path::Path::new(&self.session.folder).join(&d.path);
        let mut head = div()
            .flex()
            .items_center()
            .gap(t.len(8.0))
            .h(t.len(40.0))
            .px(t.len(14.0))
            .border_b_1()
            .border_color(Palette::line())
            .child(Icon::FileText.view(t.icon(), Palette::text2()))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_start()
                    .font_family(face::MONO)
                    .text_size(t.mono())
                    .child(crate::details::relative_path(
                        &self.session.folder,
                        &d.path,
                    )),
            );
        if d.new_file {
            head = head.child(tag("new", Palette::added().into(), t));
        }
        if d.deleted {
            head = head.child(tag("deleted", Palette::failed().into(), t));
        }
        head = head
            .child(counts(d.added, d.removed, t))
            .child(div().flex_1());
        if !d.deleted {
            head = head.child(
                Button::new(("open-file", index), "Open in editor")
                    .kind(Kind::Quiet)
                    .render(t)
                    .on_click(move |_, _, _| open_in_editor(&path)),
            );
        }
        let mut lines = div()
            .flex()
            .flex_col()
            .py(t.len(4.0))
            .font_family(face::MONO)
            .text_size(t.mono());
        if d.lines.is_empty() {
            let why = div().px(t.len(14.0)).py(t.len(6.0)).text_color(Palette::muted());
            lines = lines.child(why.child(no_lines(d)));
        }
        for line in &d.lines[..shown] {
            lines = lines.child(diff_line(line, t));
        }
        let mut card = div()
            .flex()
            .flex_col()
            .flex_none()
            .rounded(Radius::CARD)
            .overflow_hidden()
            .border_1()
            .border_color(Palette::line())
            .bg(Palette::well())
            .child(head)
            .when(shown > 0 || d.lines.is_empty(), |card| card.child(lines));
        if shown < d.lines.len() {
            let more = d.lines.len() - shown;
            let key = d.path.clone();
            card = card.child(
                div()
                    .id(("more-lines", index))
                    .flex()
                    .items_center()
                    .gap(t.len(8.0))
                    .h(t.len(34.0))
                    .px(t.len(14.0))
                    .border_t_1()
                    .border_color(Palette::line())
                    .text_size(t.small())
                    .text_color(Palette::text2())
                    .cursor_pointer()
                    .hover(|s| s.text_color(Palette::text()))
                    .child(Icon::ChevronDown.view(t.icon(), Palette::muted()))
                    .child(format!(
                        "Show {more} {}{}",
                        if shown > 0 { "more " } else { "" },
                        if more == 1 { "line" } else { "lines" }
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.diff_open.insert(key.clone());
                        cx.notify();
                    })),
            );
        }
        card
    }

    /// The files list beside the changes view.
    pub(crate) fn changes_files_pane(
        &self,
        t: Type,
        width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // A row brings its file's diff into view, when there are diffs to show.
        let diffs_shown = matches!(&self.diffs, Some(Diffs::Files { .. }));
        let mut files: Vec<(String, &str, u32, u32)> = match &self.diffs {
            Some(Diffs::Files { changed, .. }) => changed
                .iter()
                .map(|f| {
                    let how = if f.new_file { "A" } else if f.deleted { "D" } else { "M" };
                    (f.path.clone(), how, f.added, f.removed)
                })
                .collect(),
            _ => self
                .changed_files()
                .into_iter()
                .map(|e| (e.path, "M", e.added, e.removed))
                .collect(),
        };
        let inside = files.len();
        let outside = self.outside_files().into_iter();
        files.extend(outside.map(|e| (e.path, "", e.added, e.removed)));
        let mut list = div().flex().flex_col().gap(t.len(2.0)).p(t.len(8.0));
        for (i, (path, how, added, removed)) in files.iter().enumerate() {
            let shown = crate::details::relative_path(&self.session.folder, path);
            let (dir, name) = match shown.rsplit_once('/') {
                Some((dir, name)) => (format!("{}/", crate::sessions::tilde(dir)), name.to_owned()),
                None => (String::new(), shown.clone()),
            };
            let row_path = path.clone();
            if i == inside {
                list = list.child(
                    div()
                        .px(t.len(4.0))
                        .pt(t.len(10.0))
                        .pb(t.len(4.0))
                        .text_size(t.small())
                        .text_color(Palette::muted())
                        .child("Outside this project"),
                );
            }
            list = list.child(
                div()
                    .id(("changed-file", i))
                    .when(diffs_shown, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(Palette::hover()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if i >= FIRST_FILES {
                                    this.diff_open.insert(row_path.clone());
                                }
                                if let Some(item) = this.diff_item(&row_path) {
                                    this.changes_scroll.scroll_to_top_of_item(item);
                                }
                                cx.notify();
                            }))
                    })
                    .flex()
                    .items_center()
                    .gap(t.len(10.0))
                    .px(t.len(8.0))
                    .py(t.len(6.0))
                    .rounded(Radius::ROW)
                    .child(
                        div()
                            .flex_none()
                            .w(t.len(12.0))
                            .font_family(face::MONO)
                            .text_size(t.mono())
                            .text_color(match *how {
                                "A" => Palette::added(),
                                "D" => Palette::failed(),
                                _ => Palette::muted(),
                            })
                            .child(*how),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(name))
                            .when(!dir.is_empty(), |d| {
                                d.child(
                                    div()
                                        .truncate()
                                        .font_family(face::MONO)
                                        .text_size(t.mono())
                                        .text_color(Palette::muted())
                                        .child(dir),
                                )
                            }),
                    )
                    .child(counts(*added, *removed, t)),
            );
        }
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(width))
            .h_full()
            .bg(Palette::chrome())
            .border_l_1()
            .border_color(Palette::line())
            .child(pane_header(
                "Files",
                Some(number(files.len(), self.more_changed() > 0).into()),
                t,
            ))
            .child(
                div()
                    .id("changed-files")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(list),
            )
            .child(
                div()
                    .p(t.len(14.0))
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child(
                        "Nothing here is committed for you. The terminal shows the same changes.",
                    ),
            )
    }
}

fn tag(label: &'static str, color: Hsla, t: Type) -> Div {
    div()
        .px(t.len(6.0))
        .rounded(Radius::KEY)
        .border_1()
        .border_color(color.opacity(0.5))
        .text_size(t.small())
        .text_color(color)
        .child(label)
}

/// Why the diff of a changed file has no lines.
fn no_lines(d: &FileDiff) -> String {
    match d.unshown {
        Some(Unshown::Binary) => "This isn't text, so it has no lines to show.".into(),
        Some(Unshown::Large(bytes)) => {
            format!("This file is too large to show here ({} MB).", bytes.div_ceil(1_000_000))
        }
        None if d.new_file || d.deleted => "This file is empty.".into(),
        None => "No line changed, only what the file is allowed to do.".into(),
    }
}

/// The most characters shown of one line: more than a person reads, and few enough to lay out.
const LONGEST_LINE: usize = 2_000;

/// A line's text as the view has it: a tab as spaces, and an end that is cut said to be.
fn line_text(text: &str) -> String {
    match text.char_indices().nth(LONGEST_LINE) {
        Some((at, _)) => {
            let more = text[at..].chars().count();
            format!("{} … and {more} more characters", &text[..at])
        }
        None => text.to_owned(),
    }
    .replace('\t', "    ")
}

fn diff_line(line: &DiffLine, t: Type) -> Div {
    let number = |n: Option<u32>| {
        div()
            .flex_none()
            .w(t.len(48.0))
            .pr(t.len(8.0))
            .whitespace_nowrap()
            .text_right()
            .text_color(Palette::faint())
            .child(n.map(|n| n.to_string()).unwrap_or_default())
    };
    let (bg, mark, fg): (Option<Hsla>, &str, Hsla) = match line.kind {
        LineKind::Added => (
            Some(Palette::added_wash().into()),
            "+",
            Palette::text().into(),
        ),
        LineKind::Removed => (
            Some(Palette::removed_wash().into()),
            "−",
            Palette::text().into(),
        ),
        LineKind::Context => (None, "", Palette::text2().into()),
        LineKind::Hunk => (None, "", Palette::muted().into()),
    };
    let mark_color: Hsla = match line.kind {
        LineKind::Added => Palette::added().into(),
        LineKind::Removed => Palette::failed().into(),
        _ => Palette::faint().into(),
    };
    let text = if line.kind == LineKind::Hunk {
        if line.text.is_empty() {
            "⋯".to_string()
        } else {
            format!("⋯  {}", line.text)
        }
    } else {
        line_text(&line.text)
    };
    div()
        .flex()
        .min_h(t.len(22.0))
        .items_start()
        .line_height(t.len(22.0))
        .when_some(bg, |d, bg| d.bg(bg))
        .child(number(line.old))
        .child(number(line.new))
        .child(
            div()
                .flex_none()
                .w(t.len(20.0))
                .text_color(mark_color)
                .child(mark),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .pr(t.len(14.0))
                .text_color(fg)
                .overflow_hidden()
                .child(text),
        )
}

/// Opens a file in the system's default editor for it.
fn open_in_editor(path: &std::path::Path) {
    let mut cmd = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(target_os = "windows") {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    } else {
        std::process::Command::new("xdg-open")
    };
    let _ = cmd.arg(path).spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str) -> FileDiff {
        FileDiff {
            path: path.into(),
            ..FileDiff::default()
        }
    }

    #[test]
    fn a_file_scrolls_to_its_own_diff_after_the_notice() {
        let diffs = [file("a.txt"), file("src/new.txt")];
        let outside = ["/home/me/note.md".to_owned()];
        let diff_item = |notice, diffs: &[FileDiff], path| super::diff_item(notice, diffs, &outside, path);
        assert_eq!(diff_item(false, &diffs, "src/new.txt"), Some(1));
        assert_eq!(diff_item(true, &diffs, "src/new.txt"), Some(2), "the notice comes first");
        assert_eq!(diff_item(false, &diffs, "gone.txt"), None);
        assert_eq!(diff_item(false, &diffs, "/home/me/note.md"), Some(2), "after the diffs");
    }

    #[test]
    fn the_commit_button_counts_files() {
        assert_eq!(commit_label(1, false), "Commit 1 file");
        assert_eq!(commit_label(3, false), "Commit 3 files");
        assert_eq!(commit_label(0, true), "Commit");
        assert_eq!(commit_label(200, true), "Commit 200+ files");
        assert_eq!(how_many(1, true), "1+ files");
    }
}
