//! The Permissions page: for one folder, every rule that lets the AI act without asking, the other
//! folders it may use, and the most its project allows. The files are read off the window's own
//! thread when the page opens, and again after a change.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{div, prelude::*, ClickEvent, Context, Div, PathPromptOptions, SharedString};
use turnout_core::application::AllowedPort;
use turnout_core::domain::allowed::{others, Group, Place, What};
use turnout_core::domain::asks::click_counts;
use turnout_core::domain::limit::Limit;
use turnout_core::domain::settings::Setting;
use turnout_core::infrastructure::allowed::{local_only, LocalOnly, SettingsFiles};
use turnout_core::infrastructure::engine::now_ms;
use turnout_core::infrastructure::rules::rule_words;

use super::dropdown::Drop;
use super::parts::{failure, group as card_of, padded, row, says, small};
use super::read::Read;
use crate::sessions::{folder_name, tilde};
use crate::theme::{face, Palette, Type};
use crate::ui::{Button, Kind};
use crate::window::Workspace;

/// Something that is to be taken back: the folder it is kept for, and what it is.
type Taking = (String, What);

/// What the page shows of its folder.
pub(crate) struct Seen {
    groups: Vec<Group>,
    /// The most its project allows.
    limit: Option<Limit>,
    local_only: LocalOnly,
}

pub(crate) struct AllowedView {
    pub(crate) files: Arc<dyn AllowedPort + Send + Sync>,
    /// The folder the page is of; none for the open chat's.
    folder: Option<String>,
    pub(super) seen: Read<Seen>,
    taking: Option<Taking>,
    /// What couldn't be taken back, and why.
    failed: Option<(Taking, String)>,
    /// Why a folder couldn't be added.
    not_added: Option<String>,
    /// When the rows last changed places: a second press of a double click would hit the next one.
    moved_ms: u64,
}

/// A test's window reads none of the files of who runs it, but those the test gives it.
impl Default for AllowedView {
    fn default() -> Self {
        let none = SettingsFiles { home: None };
        Self {
            files: Arc::new(if cfg!(test) { none } else { SettingsFiles::of_this_person() }),
            folder: None,
            seen: Read::default(),
            taking: None,
            failed: None,
            not_added: None,
            moved_ms: 0,
        }
    }
}

impl AllowedView {
    pub(crate) fn groups(&self) -> &[Group] {
        self.seen.get().map(|seen| seen.groups.as_slice()).unwrap_or_default()
    }

    /// How much is always allowed in `folder` by the person's own file for it.
    pub(super) fn count_in(&self, folder: &str) -> usize {
        let own = |group: &&Group| matches!(&group.place, Place::Folder(of) if Path::new(of) == Path::new(folder));
        self.groups().iter().filter(own).map(|group| group.what.len()).sum()
    }

    #[cfg(test)]
    pub(crate) fn failed(&self) -> Option<&str> {
        self.failed.as_ref().map(|(_, why)| why.as_str())
    }

    #[cfg(test)]
    pub(crate) fn not_added(&self) -> Option<&str> {
        self.not_added.as_deref()
    }
}

/// What the row of `what` says: the rule itself, when there are no plainer words for it.
fn words(what: &What) -> String {
    match what {
        What::Rule(rule) => rule_words(rule),
        What::Folder(folder) => tilde(folder),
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
    /// The folder the page is of.
    pub(super) fn permissions_of(&self) -> &str {
        self.prefs.allowed.folder.as_deref().unwrap_or(&self.session.folder)
    }

    pub(super) fn show_permissions_of(&mut self, folder: String, cx: &mut Context<Self>) {
        if folder != self.permissions_of() {
            self.forget_allowed();
            self.prefs.allowed.folder = Some(folder);
            self.read_allowed(cx);
        }
    }

    /// Reads what is allowed again.
    pub(crate) fn read_allowed(&mut self, cx: &mut Context<Self>) {
        let files = self.prefs.allowed.files.clone();
        let folder = self.permissions_of().to_owned();
        let listed = std::iter::once(self.session.folder.as_str()).chain(self.saved.iter().map(|row| row.folder.as_str()));
        let others = others(&folder, listed);
        let read = move || Seen {
            groups: files.always_allowed(&folder, &others),
            limit: files.limit(&folder),
            local_only: if cfg!(test) { LocalOnly::default() } else { local_only(Path::new(&folder)) },
        };
        let news = |w: &mut Self, now: &Seen| {
            let was = w.prefs.allowed.seen.get();
            if was.is_some_and(|was| was.groups != now.groups) {
                w.prefs.allowed.moved_ms = now_ms();
            }
        };
        Read::ask_then(|w| &mut w.prefs.allowed.seen, read, news, self, cx);
    }

    /// Another page or chat: what was read for this one is no longer so.
    pub(super) fn forget_allowed(&mut self) {
        let view = &mut self.prefs.allowed;
        view.seen.forget();
        view.folder = None;
        view.failed = None;
        view.not_added = None;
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

    /// Lets the person pick a folder that the AI may use too.
    fn add_folder(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add".into()),
        });
        let of = self.permissions_of().to_owned();
        cx.spawn(async move |this, cx| {
            let picked = match paths.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next().ok_or(None),
                Ok(Ok(None)) => Err(None),
                Ok(Err(_)) | Err(_) => Err(Some("the folder picker couldn't open on this system")),
            };
            this.update(cx, |this, cx| match picked {
                Ok(dir) => this.allow_folder(of, dir, cx),
                Err(why) => {
                    this.prefs.allowed.not_added = why.map(Into::into);
                    cx.notify();
                }
            })
        })
        .detach_and_log_err(cx);
    }

    /// Lets the AI use `dir` when it works in `of`.
    pub(crate) fn allow_folder(&mut self, of: String, dir: PathBuf, cx: &mut Context<Self>) {
        let files = self.prefs.allowed.files.clone();
        self.prefs.allowed.not_added = None;
        let done = cx.background_executor().spawn(async move { files.add_folder(&of, &dir) });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| {
                this.prefs.allowed.not_added = done.err();
                this.read_allowed(cx);
                cx.notify();
            })
        })
        .detach_and_log_err(cx);
    }

    pub(super) fn permissions_page(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let picker = div()
            .flex()
            .items_center()
            .gap(t.len(10.0))
            .child(small("For the folder", t).flex_none())
            .child(div().min_w_0().child(self.drop_down(Drop::Folder, t, cx)));
        let page = div().flex().flex_col().gap(t.len(20.0)).child(picker);
        let Some(seen) = self.prefs.allowed.seen.get() else {
            return page.child(small("Reading what you allowed\u{2026}", t));
        };
        let of = Path::new(self.permissions_of());
        let own = |group: &Group| matches!(&group.place, Place::Folder(f) if Path::new(f) == of);
        let mine = seen.groups.iter().enumerate().filter(|(_, group)| own(group) && group.counts);
        let (mut rules, mut folders) = (Vec::new(), Vec::new());
        let mut kept = None;
        for (nth, group) in mine {
            kept = Some(format!("{FOR_WHOM} They are kept in {}.", tilde(&group.file)));
            for (i, what) in group.what.iter().enumerate() {
                let to = if matches!(what, What::Rule(_)) { &mut rules } else { &mut folders };
                to.push(self.allowed_row((nth, i), group, what, t, cx));
            }
            rules.extend(group.problem.as_ref().map(|why| {
                padded(failure(format!("Couldn't read what is allowed here: {}", tilde(why)), t), t)
            }));
        }
        let nothing = |says: &'static str| padded(small(says, t), t);
        if rules.is_empty() {
            rules.push(nothing("Nothing yet. When the AI asks and you pick \u{201c}Always allow\u{201d}, it shows here."));
        }
        if folders.is_empty() {
            folders.push(nothing("None: the AI asks before it uses a file outside this folder."));
        }
        let add = self.press("add-folder", "Add a folder", Kind::Quiet, t, cx, |this, _, cx| this.add_folder(cx));
        folders.extend(self.prefs.allowed.not_added.as_ref().map(|why| {
            padded(failure(format!("That folder wasn't added: {}.", why.trim_end_matches('.')), t), t)
        }));
        let rules = card_of(Setting::Rules.title(), None, rules, t).child(small(kept.unwrap_or_else(|| FOR_WHOM.into()), t));
        let folders = card_of(Setting::Folders.title(), Some(div().child(add)), folders, t);
        let others = seen.groups.iter().filter(|group| !own(group) || !group.counts);
        // What is kept for another folder is a pick away.
        let others = others.filter(|group| !matches!(&group.place, Place::Folder(f) if Path::new(f) != of));
        page.child(self.spot_card(Setting::Rules, rules, t))
            .child(self.spot_card(Setting::Folders, folders, t))
            .children(others.map(|group| self.set_elsewhere(group, t)).collect::<Vec<_>>())
            .child(self.limits(seen, t, cx))
    }

    /// A file that is changed in some other way, and what it allows.
    fn set_elsewhere(&self, group: &Group, t: Type) -> Div {
        let (title, kept) = about(group);
        let rows = group.what.iter().map(|what| padded(rule(what, t), t));
        let problem = group.problem.as_ref().map(|why| {
            padded(failure(format!("Couldn't read what is allowed here: {}", tilde(why)), t), t)
        });
        card_of(title, None, rows.chain(problem), t).when(!group.what.is_empty(), |d| d.child(small(kept, t)))
    }

    /// The most the project allows, and whether anything may leave this computer.
    fn limits(&self, seen: &Seen, t: Type, cx: &mut Context<Self>) -> Div {
        let folder = PathBuf::from(self.permissions_of());
        let limit = seen.limit.as_ref().map(|limit| {
            let file = folder.join(&limit.file);
            let open = self.press("open-limit", "Open file", Kind::Quiet, t, cx, move |_, _, cx| cx.open_with_system(&file));
            let about = match &limit.broken {
                None => format!("Set in {} for everyone who works on it.", limit.file),
                Some(why) => format!("Until it is fixed, only {} is allowed here: {}.", limit.most.label(), why.trim_end_matches('.')),
            };
            self.spot(Setting::Limit, row(limit.why(), about, open, t), t)
        });
        let local_only = self.local_only_row(&seen.local_only, t);
        card_of(Setting::Limit.title(), None, limit.into_iter().chain([self.spot(Setting::LocalOnly, local_only, t)]), t)
    }

    fn local_only_row(&self, now: &LocalOnly, t: Type) -> Div {
        let (state, now) = match now {
            LocalOnly::On => ("On", "Nothing you write leaves this computer.".to_owned()),
            LocalOnly::AfterRestart => ("After a restart", "It is off now, and on once you start Turnout again.".to_owned()),
            LocalOnly::Kept(why) => ("On for now", format!("Nothing you write leaves this computer for now. {}.", why.trim_end_matches('.'))),
            LocalOnly::Off => ("Off", "Turnout can't switch it for you.".to_owned()),
        };
        let how = "To keep every message on this computer, put the line KAEL_LOCAL_ONLY=1 in config.env, in Kael's settings folder (see About), and start Turnout again. Every AI Kael can use is online, so none takes a turn while it is on.";
        let state = div().flex_none().text_color(Palette::text2()).child(state);
        padded(
            div()
                .flex()
                .items_center()
                .gap(t.len(16.0))
                .child(says(Setting::LocalOnly.title(), [small(now, t), small(how, t)], t))
                .child(state),
            t,
        )
    }

    fn allowed_row(&self, at: (usize, usize), group: &Group, what: &What, t: Type, cx: &mut Context<Self>) -> Div {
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
        let line = div().flex().items_center().gap(t.len(16.0)).min_h(t.control()).child(rule(what, t)).children(button);
        padded(div().flex().flex_col().gap(t.len(4.0)).child(line).children(why_not.map(|why| failure(why, t))), t)
    }
}

/// A rule in words, with what the file says under them.
fn rule(what: &What, t: Type) -> Div {
    let says = words(what);
    let (says, rule) = match what {
        What::Rule(rule) if *rule == says => (None, Some(says)),
        What::Rule(rule) => (Some(says), Some(rule.clone())),
        What::Folder(_) => (Some(says), None),
    };
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .children(says.map(|says| first_large(&says)))
        .children(rule.map(|rule| {
            div().font_family(face::MONO).text_size(t.mono()).text_color(Palette::muted()).child(rule)
        }))
}

/// Who goes by the rules. Every AI asks Kael before it acts, and Kael goes by the ones it would
/// write itself for each (see `ProviderId::asks_host_approvals`, which a test of
/// `turnout-core` holds this to). Any other rule is read by Claude Code alone.
const FOR_WHOM: &str = "Remove one, and the AI asks again from your next message on. What you picked counts for every AI. A wider rule, written by hand or by Claude Code, counts only for an AI that runs in Claude Code.";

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
        assert_eq!(first_large(&words(&What::Folder("/srv/data".into()))), "/srv/data");
    }
}
