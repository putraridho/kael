//! The Always allowed page: every rule that lets the AI act without asking, the file it is kept
//! in, and the way to take it back. The files are read off the window's own thread when the page
//! opens, and again after a change.

use std::path::Path;
use std::sync::Arc;

use gpui::{div, prelude::*, ClickEvent, Context, Div, FontWeight, SharedString};
use turnout_core::application::AllowedPort;
use turnout_core::domain::allowed::{others, Group, Place, What};
use turnout_core::domain::asks::click_counts;
use turnout_core::infrastructure::allowed::SettingsFiles;
use turnout_core::infrastructure::engine::now_ms;
use turnout_core::infrastructure::rules::rule_words;

use super::{note, note_of};
use crate::sessions::{folder_name, tilde};
use crate::theme::{face, Palette, Type};
use crate::ui::Button;
use crate::window::Workspace;

/// Something that is to be taken back: the folder it is kept for, and what it is.
type Taking = (String, What);

pub(crate) struct AllowedView {
    pub(crate) files: Arc<dyn AllowedPort + Send + Sync>,
    /// What was read last; none before the first time.
    groups: Option<Vec<Group>>,
    /// Which read is the latest: an older one that ends later is dropped.
    asked: u64,
    taking: Option<Taking>,
    /// What couldn't be taken back, and why.
    failed: Option<(Taking, String)>,
    /// When the rows last changed places: a second press of a double click would hit the next one.
    moved_ms: u64,
}

/// A test's window reads none of the files of who runs it, but those the test gives it.
impl Default for AllowedView {
    fn default() -> Self {
        let none = SettingsFiles { home: None };
        Self {
            files: Arc::new(if cfg!(test) { none } else { SettingsFiles::of_this_person() }),
            groups: None,
            asked: 0,
            taking: None,
            failed: None,
            moved_ms: 0,
        }
    }
}

impl AllowedView {
    #[cfg(test)]
    pub(crate) fn groups(&self) -> &[Group] {
        self.groups.as_deref().unwrap_or_default()
    }

    #[cfg(test)]
    pub(crate) fn failed(&self) -> Option<&str> {
        self.failed.as_ref().map(|(_, why)| why.as_str())
    }
}

/// What the row of `what` says: the rule itself, when there are no plainer words for it.
fn words(what: &What) -> String {
    match what {
        What::Rule(rule) => rule_words(rule),
        What::Folder(folder) => format!("working in the folder {}", tilde(folder)),
    }
}

/// Where a group is kept, and what to know about it.
fn about(group: &Group) -> (String, String) {
    let file = tilde(&group.file);
    match &group.place {
        Place::Folder(folder) if group.counts => {
            (folder_name(folder).to_owned(), format!("Only in this folder. Kept in {file}."))
        }
        Place::Folder(folder) => (
            folder_name(folder).to_owned(),
            match group.what.iter().any(|what| matches!(what, What::Folder(_))) {
                // What the engine does with a file like that: no rule of it, but each folder.
                true => format!("The rules here don't count, but the AI may work in the folders: {file} came with the project, or another program changed it. To take one out, edit that file."),
                false => format!("These don't count: {file} came with the project, or another program changed it. To take one out, edit that file."),
            },
        ),
        Place::Project(folder) if group.counts => (
            format!("{}, for everyone who works on it", folder_name(folder)),
            format!("Kept in {file}, which comes with the project. Only an AI that runs in Claude Code goes by it. To take one out, edit that file."),
        ),
        Place::Project(folder) => (
            format!("{}, for everyone who works on it", folder_name(folder)),
            format!("These don't count, because you haven't trusted the project's own settings (see /hooks in the terminal). Kept in {file}, which comes with the project. To take one out, edit that file."),
        ),
        Place::Everywhere => (
            "Every folder".to_owned(),
            format!("Kept in {file}, your settings for Claude Code. To take one out, edit that file."),
        ),
        Place::Setting => (
            "Every folder and every AI, by a setting of Kael's".to_owned(),
            format!("Kept in KAEL_ALLOWED_TOOLS, in {file} or your shell. To take one out, change it there and start Turnout again."),
        ),
    }
}

impl Workspace {
    /// Reads what is allowed again.
    pub(crate) fn read_allowed(&mut self, cx: &mut Context<Self>) {
        let view = &mut self.prefs.allowed;
        view.asked += 1;
        let (asked, files) = (view.asked, view.files.clone());
        let folder = self.session.folder.clone();
        let others = others(&folder, self.saved.iter().map(|row| row.folder.as_str()));
        let read = cx
            .background_executor()
            .spawn(async move { files.always_allowed(&folder, &others) });
        cx.spawn(async move |this, cx| {
            let groups = read.await;
            this.update(cx, |this, cx| {
                let view = &mut this.prefs.allowed;
                if view.asked == asked {
                    if view.groups.as_ref().is_some_and(|was| *was != groups) {
                        view.moved_ms = now_ms();
                    }
                    view.groups = Some(groups);
                    cx.notify();
                }
            })
        })
        .detach_and_log_err(cx);
    }

    /// Another page or chat: what was read for this one is no longer so.
    pub(super) fn forget_allowed(&mut self) {
        let view = &mut self.prefs.allowed;
        view.asked += 1;
        view.groups = None;
        view.failed = None;
    }

    /// Takes `what`, kept for `folder`, back. Its row goes once the file no longer has it.
    fn take_back(&mut self, folder: String, what: What, cx: &mut Context<Self>) {
        let view = &mut self.prefs.allowed;
        if view.taking.is_some() {
            return;
        }
        let taking = (folder, what);
        view.taking = Some(taking.clone());
        view.failed = None;
        let (files, (of, gone)) = (view.files.clone(), taking.clone());
        let done = cx.background_executor().spawn(async move { files.take_back(&of, &gone) });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| {
                let view = &mut this.prefs.allowed;
                view.taking = None;
                view.failed = done.err().map(|why| (taking, why));
                this.read_allowed(cx);
                cx.notify();
            })
        })
        .detach_and_log_err(cx);
        cx.notify();
    }

    pub(super) fn always_allowed(&self, t: Type, cx: &mut Context<Self>) -> impl IntoElement {
        let mut page = div()
            .flex()
            .flex_col()
            .gap(t.len(10.0))
            .child(note(
                "What the AI does without asking, because you picked “Always allow” here or in the terminal. Remove one, and it asks again from your next message on, also in a chat that is open.",
                t,
            ))
            .child(note(FOR_WHOM, t));
        let Some(groups) = &self.prefs.allowed.groups else {
            return page.child(note("Reading what you allowed\u{2026}", t));
        };
        if groups.is_empty() {
            page = page.child(note("Nothing is always allowed now.", t));
        }
        let own = |g: &&Group| matches!(&g.place, Place::Folder(f) if Path::new(f) != Path::new(&self.session.folder));
        let elsewhere = groups.iter().position(|g| own(&g));
        for (i, group) in groups.iter().enumerate() {
            if Some(i) == elsewhere {
                page = page.child(
                    div()
                        .mt(t.len(16.0))
                        .text_size(t.small())
                        .text_color(Palette::muted())
                        .child("Folders of your other chats"),
                );
            }
            page = page.child(self.allowed_group(i, group, t, cx));
        }
        page
    }

    fn allowed_group(&self, nth: usize, group: &Group, t: Type, cx: &mut Context<Self>) -> Div {
        let (title, kept) = about(group);
        let mut list = div().flex().flex_col();
        for (i, what) in group.what.iter().enumerate() {
            list = list.child(self.allowed_row((nth, i), group, what, t, cx));
        }
        div()
            .flex()
            .flex_col()
            .gap(t.len(2.0))
            .mt(t.len(14.0))
            .child(div().font_weight(FontWeight::MEDIUM).child(title))
            .when(!group.what.is_empty(), |d| d.child(note_of(kept, t)))
            .children(group.problem.as_ref().map(|why| {
                failure(format!("Couldn't read what is allowed here: {}", tilde(why)), t)
            }))
            .child(list)
    }

    fn allowed_row(&self, at: (usize, usize), group: &Group, what: &What, t: Type, cx: &mut Context<Self>) -> Div {
        let says = words(what);
        let (says, rule) = match what {
            What::Rule(rule) if *rule == says => (None, Some(says)),
            What::Rule(rule) => (Some(says), Some(rule.clone())),
            What::Folder(_) => (Some(says), None),
        };
        let view = &self.prefs.allowed;
        let folder = group.takes_back().map(str::to_owned);
        let is_this = |(of, taken): &Taking| Some(of) == folder.as_ref() && taken == what;
        let failed = view.failed.as_ref().filter(|(taking, _)| is_this(taking));
        let why_not = failed.map(|(_, why)| format!("Couldn't remove it, so it is still allowed: {}", tilde(why)));
        let button = folder.map(|folder| {
            let what = what.clone();
            let id = SharedString::from(format!("take-back-{}-{}", at.0, at.1));
            let button = Button::new(id.clone(), "Remove").disabled(view.taking.is_some()).on_click(
                cx.listener(move |this, e: &ClickEvent, _, cx| {
                    let meant = e.click_count() < 2 && click_counts(this.prefs.allowed.moved_ms, now_ms());
                    if e.is_keyboard() || meant {
                        this.take_back(folder.clone(), what.clone(), cx);
                    }
                }),
            );
            self.revealing(button.render(t).relative(), id, &self.page_scroll(t), cx)
        });
        div()
            .flex()
            .flex_col()
            .gap(t.len(4.0))
            .py(t.len(8.0))
            .border_b_1()
            .border_color(Palette::line())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(t.len(16.0))
                    .min_h(t.control())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .children(says.map(|says| first_large(&says)))
                            .children(rule.map(|rule| {
                                div()
                                    .font_family(face::MONO)
                                    .text_size(t.mono())
                                    .text_color(Palette::muted())
                                    .child(rule)
                            })),
                    )
                    .children(button),
            )
            .children(why_not.map(|why| failure(why, t)))
    }
}

/// Who goes by the rules. Every AI asks Kael before it acts, and Kael goes by the ones it would
/// write itself for each (see `ProviderId::asks_host_approvals`, which a test of
/// `turnout-core` holds this to). Any other rule is read by Claude Code alone.
const FOR_WHOM: &str = "What you picked counts for every AI. A wider rule, written by hand or by Claude Code, counts only for an AI that runs in Claude Code.";

fn failure(why: String, t: Type) -> Div {
    div().text_size(t.small()).text_color(Palette::failed()).child(why)
}

fn first_large(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map(|first| first.to_uppercase().to_string() + letters.as_str()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(place: Place, counts: bool) -> Group {
        Group { place, file: "/w/repo/.claude/settings.json".into(), what: Vec::new(), counts, problem: None }
    }

    #[test]
    fn a_rule_without_a_button_says_how_else_it_goes() {
        let folder = || "/w/repo".to_owned();
        for place in [Place::Folder(folder()), Place::Project(folder()), Place::Everywhere] {
            for counts in [true, false] {
                let group = group(place.clone(), counts);
                let (_, says) = about(&group);
                assert!(says.contains("/w/repo/.claude/settings.json"), "{says}");
                assert_eq!(group.takes_back().is_none(), says.contains("edit that file"), "{says}");
            }
        }
    }

    #[test]
    fn rows_start_like_a_sentence() {
        assert_eq!(first_large(&words(&What::Rule("Edit(//src/**)".into()))), "Changes in /src");
        assert_eq!(first_large(&words(&What::Rule("Bash(cargo test:*)".into()))), "“cargo test” commands");
        assert_eq!(first_large(&words(&What::Folder("/srv/data".into()))), "Working in the folder /srv/data");
    }
}
