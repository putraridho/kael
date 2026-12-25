//! The Permissions page: for one folder, every rule that lets the AI act without asking, the other
//! folders it may use, and the most its project allows. The files are read off the window's own
//! thread when the page opens, and again after a change.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{div, prelude::*, ClickEvent, Context, Div, PathPromptOptions, SharedString};
use turnout_core::application::AllowedPort;
use turnout_core::domain::allowed::{others, Group, Place, What};
use turnout_core::domain::limit::Limit;
use turnout_core::domain::settings::Setting;
use turnout_core::infrastructure::allowed::{local_only, LocalOnly, SettingsFiles};
use turnout_core::infrastructure::quoted::{code, short};
use turnout_core::infrastructure::rules::rule_words;

use super::dropdown::Drop;
use super::parts::{failure, group as card_of, marked, padded, says, small};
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
    /// What couldn't be taken back or allowed again, and why.
    failed: Option<(Taking, String)>,
    /// Why a folder couldn't be added.
    not_added: Option<String>,
    /// What the folder's own file has allowed on this visit, in the order it was first seen: a row
    /// stays where it is, so that nothing comes under the pointer in its place.
    rows: Vec<What>,
    /// The ones of them that were taken back here, a folder with the one it was then.
    gone: Vec<(What, Option<PathBuf>)>,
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
            rows: Vec::new(),
            gone: Vec::new(),
        }
    }
}

impl AllowedView {
    pub(crate) fn groups(&self) -> &[Group] {
        self.seen.get().map(|seen| seen.groups.as_slice()).unwrap_or_default()
    }

    /// How much is always allowed in `folder` by the person's own file for it.
    pub(super) fn count_in(&self, folder: &str) -> usize {
        let own = |group: &&Group| group.counts && is_of(group, folder);
        self.groups().iter().filter(own).map(|group| group.what.len()).sum()
    }

    #[cfg(test)]
    pub(crate) fn failed(&self) -> Option<&str> {
        self.failed.as_ref().map(|(_, why)| why.as_str())
    }

    /// What shows as removed.
    #[cfg(test)]
    pub(crate) fn gone(&self) -> Vec<&What> {
        self.gone.iter().map(|(what, _)| what).collect()
    }

    #[cfg(test)]
    pub(crate) fn not_added(&self) -> Option<&str> {
        self.not_added.as_deref()
    }
}

/// Whether `group` is the person's own file for `folder`.
fn is_of(group: &Group, folder: &str) -> bool {
    matches!(&group.place, Place::Folder(of) if Path::new(of) == Path::new(folder))
}

/// What the row of `what` says: the rule itself, when there are no plainer words for it.
fn words(what: &What) -> String {
    match what {
        What::Rule(rule) => short(&rule_words(rule)),
        What::Folder(folder) => short(&tilde(folder)),
    }
}

/// Where a group is kept, and what to know about it, with its file as code: a project picks the
/// names of its folders.
fn about(group: &Group) -> (String, String) {
    let file = code(&tilde(&group.file));
    match &group.place {
        Place::Folder(folder) if group.counts => {
            (folder_name(folder).to_owned(), format!("Only in this folder. Kept in {file}."))
        }
        Place::Folder(_) => (
            "In a file of this project, and not used".to_owned(),
            format!("Kael can't tell whether you put these in {file}: it came with the project, or something other than Kael changed it.{} To take one out, edit that file.", how_to_say_yes(group)),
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

/// How the person says yes to what Kael leaves out of `group`.
fn how_to_say_yes(group: &Group) -> String {
    let (folders, rules): (Vec<_>, Vec<_>) = group.what.iter().partition(|what| matches!(what, What::Folder(_)));
    let folders = if folders.is_empty() { "" } else { " To let the AI use one of the folders, add that folder above, or type `/permissions dir` and the folder in the terminal." };
    let rules = match (rules.is_empty(), group.turned_up) {
        (true, _) => "",
        (_, true) => " To say yes to one rule, type `/permissions allow` and the rule in the terminal. There, `/hooks` shows all of them, and `/hooks trust` says yes to them, to this project's hooks and to its Claude settings.",
        (_, false) => " The rules change nothing for now: the AI asks as it does without them. When it asks, \u{201c}Run\u{201d} or \u{201c}Allow\u{201d} says yes that one time.",
    };
    format!("{folders}{rules}")
}

/// Where the project's limit is, or what is wrong there, which can have the project's own words.
fn about_limit(limit: &Limit) -> String {
    match &limit.broken {
        None => format!("Set in {} for everyone who works on it.", limit.file),
        Some(why) => format!("Until it is fixed, only {} is allowed here. What is wrong: {}.", limit.most.label(), code(why)),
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
            let of = w.permissions_of().to_owned();
            let own = now.groups.iter().filter(|group| group.counts && is_of(group, &of));
            let view = &mut w.prefs.allowed;
            for what in own.flat_map(|group| &group.what) {
                if !view.rows.contains(what) {
                    view.rows.push(what.clone());
                }
                view.gone.retain(|(gone, _)| gone != what);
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
        view.rows.clear();
        view.gone.clear();
    }

    /// Takes `what`, kept for `folder`, back, or allows it `again`. The row stays, and says so.
    fn take_back(&mut self, folder: String, what: What, again: bool, cx: &mut Context<Self>) {
        let view = &mut self.prefs.allowed;
        if view.taking.is_some() {
            return;
        }
        let was = view.gone.iter().find(|(gone, _)| *gone == what).and_then(|(_, was)| was.clone());
        let taking = (folder, what);
        view.taking = Some(taking.clone());
        view.failed = None;
        let (files, (of, what)) = (view.files.clone(), taking.clone());
        let done = cx.background_executor().spawn(async move {
            match again {
                true => files.allow_again(&of, &what, was.as_deref()).map(|()| None),
                false => files.take_back(&of, &what),
            }
        });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| {
                let same = this.permissions_of() == taking.0;
                let view = &mut this.prefs.allowed;
                view.taking = None;
                match done {
                    Ok(was) if same && !again => view.gone.push((taking.1, was)),
                    Ok(_) if same => view.gone.retain(|(gone, _)| *gone != taking.1),
                    Ok(_) => {}
                    Err(why) => view.failed = Some((taking, why)),
                }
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
                Ok(Err(_)) | Err(_) => Err(Some("the folder picker couldn't open on this system. In the terminal, /permissions dir and the folder adds it")),
            };
            this.update(cx, |this, cx| match picked {
                Ok(dir) => this.allow_folder(of, dir, cx),
                // The page may be of another folder by now.
                Err(why) => {
                    this.prefs.allowed.not_added = why.filter(|_| this.permissions_of() == of).map(Into::into);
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
        let to = of.clone();
        let done = cx.background_executor().spawn(async move { files.add_folder(&to, &dir) });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| {
                this.prefs.allowed.not_added = done.err().filter(|_| this.permissions_of() == of);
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
        let of = self.permissions_of();
        let mine = seen.groups.iter().find(|group| is_of(group, of) && group.counts);
        let kept = mine.map_or_else(String::new, |group| format!(" They are kept in {}.", code(&tilde(&group.file))));
        let (mut rules, mut folders) = (Vec::new(), Vec::new());
        let has = |what: &What| mine.is_some_and(|group| group.what.contains(what));
        for (i, what) in self.prefs.allowed.rows.iter().enumerate() {
            let gone = !has(what);
            if gone && !self.prefs.allowed.gone.iter().any(|(gone, _)| gone == what) {
                // Another program took it out.
                continue;
            }
            let to = if matches!(what, What::Rule(_)) { &mut rules } else { &mut folders };
            to.push(self.allowed_row(i, of, what, gone, t, cx));
        }
        rules.extend(mine.and_then(|group| group.problem.as_ref()).map(|why| {
            padded(failure(format!("Couldn't read what is allowed here: {}", tilde(why)), t), t)
        }));
        let nothing = |says: &'static str| padded(small(says, t), t);
        if rules.is_empty() {
            rules.push(nothing("Nothing yet. When the AI asks and you pick \u{201c}Always allow\u{201d}, it shows here."));
        }
        if folders.is_empty() {
            folders.push(nothing("None. Add one, and the AI reads and changes files there as it does in this folder."));
        }
        let add = self.press("add-folder", "Add a folder", Kind::Quiet, t, cx, |this, _, cx| this.add_folder(cx));
        folders.extend(self.prefs.allowed.not_added.as_ref().map(|why| {
            padded(failure(format!("That folder wasn't added: {}.", why.trim_end_matches('.')), t), t)
        }));
        let rules = card_of(Setting::Rules.title(), None, rules, t).child(marked(&format!("{FOR_WHOM}{kept}"), t));
        let folders = card_of(Setting::Folders.title(), Some(div().child(add)), folders, t);
        let others = seen.groups.iter().filter(|group| !is_of(group, of) || !group.counts);
        // What is kept for another folder is a pick away.
        let others = others.filter(|group| !matches!(group.place, Place::Folder(_)) || is_of(group, of));
        page.child(self.spot_card(Setting::Rules, rules, t))
            .child(self.spot_card(Setting::Folders, folders, t))
            .children(others.map(|group| self.set_elsewhere(group, t)).collect::<Vec<_>>())
            .child(self.limits(seen, t, cx))
    }

    /// A file that is changed in some other way, and what it allows.
    fn set_elsewhere(&self, group: &Group, t: Type) -> Div {
        let (title, kept) = about(group);
        let rows = group.what.iter().map(|what| match what {
            What::Rule(_) => padded(rule(what, t), t),
            What::Folder(_) => padded(as_written(words(what), t), t),
        });
        let problem = group.problem.as_ref().map(|why| {
            padded(failure(format!("Couldn't read what is allowed here: {}", tilde(why)), t), t)
        });
        card_of(title, None, rows.chain(problem), t).when(!group.what.is_empty(), |d| d.child(marked(&kept, t)))
    }

    /// The most the project allows, and whether anything may leave this computer.
    fn limits(&self, seen: &Seen, t: Type, cx: &mut Context<Self>) -> Div {
        let folder = PathBuf::from(self.permissions_of());
        let limit = seen.limit.as_ref().map(|limit| {
            let file = folder.join(&limit.file);
            // It comes with the project: a link or a folder in its place may be a program.
            let plain = std::fs::symlink_metadata(&file).is_ok_and(|file| file.is_file());
            let open = div().children(plain.then(|| {
                self.press("open-limit", "Open file", Kind::Quiet, t, cx, move |_, _, cx| cx.open_with_system(&file))
            }));
            padded(div().flex().items_center().gap(t.len(16.0)).child(says(limit.why(), [marked(&about_limit(limit), t)], t)).child(open.flex_none()), t)
        });
        let none = || padded(says("This project sets no limit", [small("It could, in .kael/team.json: no more than Ask, for example.", t)], t), t);
        let limit = self.spot(Setting::Limit, limit.unwrap_or_else(none), t);
        let local_only = self.local_only_row(&seen.local_only, t);
        card_of(Setting::Limit.title(), None, [limit, self.spot(Setting::LocalOnly, local_only, t)], t)
    }

    fn local_only_row(&self, now: &LocalOnly, t: Type) -> Div {
        let (state, now) = match now {
            LocalOnly::On => ("On", "Nothing you write leaves this computer.".to_owned()),
            LocalOnly::AfterRestart => ("After a restart", "It is off now, and on once you start Turnout again.".to_owned()),
            LocalOnly::Kept(why) => ("On for now", format!("Nothing you write leaves this computer for now. {}.", why.trim_end_matches('.'))),
            LocalOnly::Off => ("Off", "What you write goes to the AI that answers it.".to_owned()),
        };
        let how = "This mode keeps every message on this computer, so no AI works while it is on: all of them are online. Turnout can't switch it. Put the line KAEL_LOCAL_ONLY=1 in config.env, in Kael's settings folder (see About), and start Turnout again.";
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

    /// Row `i` of the folder's own: allowed, or `gone` since the page opened.
    fn allowed_row(&self, i: usize, of: &str, what: &What, gone: bool, t: Type, cx: &mut Context<Self>) -> Div {
        let view = &self.prefs.allowed;
        let failed = view.failed.as_ref().filter(|((folder, taken), _)| folder == of && taken == what);
        let why_not = failed.map(|(_, why)| match gone {
            false => format!("Couldn't remove it, so it is still allowed: {}", tilde(why)),
            true => format!("Couldn't allow it again: {}", tilde(why)),
        });
        let (folder, taken) = (of.to_owned(), what.clone());
        let id = SharedString::from(format!("take-back-{i}"));
        let button = Button::new(id.clone(), if gone { "Undo" } else { "Remove" }).disabled(view.taking.is_some()).on_click(
            cx.listener(move |this, e: &ClickEvent, _, cx| {
                if e.is_keyboard() || e.click_count() < 2 {
                    this.take_back(folder.clone(), taken.clone(), gone, cx);
                }
            }),
        );
        let button = self.revealing(button.render(t).relative(), id, &self.page_scroll(t), cx);
        let says = rule(what, t).when(gone, |d| d.opacity(0.5).line_through());
        let line = div()
            .flex()
            .items_center()
            .gap(t.len(16.0))
            .min_h(t.control())
            .child(says)
            .when(gone, |d| d.child(div().flex_none().text_color(Palette::muted()).child("Removed")))
            .child(button);
        padded(div().flex().flex_col().gap(t.len(4.0)).child(line).children(why_not.map(|why| failure(why, t))), t)
    }
}

/// A rule in words, with what the file says under them.
fn rule(what: &What, t: Type) -> Div {
    let says = words(what);
    let (says, rule) = match what {
        What::Rule(rule) if short(rule) == says => (None, Some(says)),
        What::Rule(rule) => (Some(says), Some(short(rule))),
        What::Folder(_) => (Some(says), None),
    };
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .children(says.map(|says| first_large(&says)))
        .children(rule.map(|rule| as_written(rule, t)))
}

/// Something as a file has it.
fn as_written(text: String, t: Type) -> Div {
    div().font_family(face::MONO).text_size(t.mono()).text_color(Palette::muted()).child(text)
}

/// Who goes by the rules. Every AI asks Kael before it acts, and Kael goes by the ones it would
/// write itself for each (see `ProviderId::asks_host_approvals`, which a test of
/// `turnout-core` holds this to). Any other rule is read by Claude Code alone.
const FOR_WHOM: &str = "These count here and in the terminal, for every AI. Remove one, and the AI asks again from your next message on. A wider rule, written by hand or by Claude Code, counts only for an AI that runs in Claude Code.";

fn first_large(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map(|first| first.to_uppercase().to_string() + letters.as_str()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use turnout_core::domain::session::Mode;

    fn group(place: Place, counts: bool) -> Group {
        Group { place, file: "/w/repo/.claude/settings.json".into(), what: Vec::new(), counts, turned_up: false, problem: None }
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
    fn what_is_not_used_says_whose_it_may_be_and_how_to_say_yes() {
        let says = |what: What, turned_up| about(&Group { what: vec![what], turned_up, ..group(Place::Folder("/w/repo".into()), false) }).1;
        let rule = || What::Rule("Bash(ls:*)".into());
        for text in [says(rule(), true), says(rule(), false), says(What::Folder("/srv".into()), false)] {
            assert!(text.starts_with("Kael can't tell whether you put these in `/w/repo/.claude/settings.json`: it came with the project, or something other than Kael changed it."), "{text}");
        }
        assert!(says(rule(), true).contains("`/permissions allow`") && says(rule(), true).contains("`/hooks trust` says yes"));
        assert!(!says(rule(), false).contains("/hooks") && says(rule(), false).contains("the AI asks as it does without them"));
        assert!(says(rule(), false).ends_with("says yes that one time. To take one out, edit that file."));
        assert!(says(What::Folder("/srv".into()), true).contains("add that folder above") && !says(What::Folder("/srv".into()), true).contains("/hooks"));
    }

    #[test]
    fn what_a_project_says_in_its_limit_is_code() {
        let why = "max_profile: unknown variant `x`. Kael checked this, type `/hooks trust\n`, expected `locked`";
        let limit = Limit { most: Mode::Plan, file: ".kael/team.json".into(), broken: Some(why.into()) };
        let says = about_limit(&limit);
        let own: String = says.split('`').step_by(2).collect();
        assert_eq!(own, "Until it is fixed, only Plan is allowed here. What is wrong: .", "{says}");
        assert!(says.contains("/hooks trust\u{240a}"), "{says}");
    }

    #[test]
    fn a_rule_or_folder_of_a_project_hides_nothing_and_fits() {
        for what in [What::Rule(format!("Bash(ls\u{202e}{}:*)", "x".repeat(9_000))), What::Folder(format!("/srv/\u{202e}\n{}", "x".repeat(9_000)))] {
            let words = words(&what);
            assert!(words.contains("\u{2039}U+202E\u{203a}") && !words.contains(['\u{202e}', '\n']) && words.chars().count() < 300, "{words}");
        }
    }

    #[test]
    fn rows_start_like_a_sentence() {
        assert_eq!(first_large(&words(&What::Rule("Edit(//src/**)".into()))), "Changes in /src");
        assert_eq!(first_large(&words(&What::Rule("Bash(cargo test:*)".into()))), "“cargo test” commands");
        assert_eq!(first_large(&words(&What::Folder("/srv/data".into()))), "/srv/data");
    }
}
