//! The commands: what the composer's "/" and ⌘K offer, and which of them can run now. Each entry
//! is something Turnout does itself, except Compact, Commit and Pull request, which run a turn
//! with jev-code's own prompts for `/compact`, `/commit` and `/pr`. They are listed in
//! [`super::entries`].

use super::entries::ENTRIES;
use super::find::Words;
use super::rank::asked;
use crate::domain::session::Mode;
use crate::domain::settings::Setting;

/// What a command does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Summarise the chat and go on from the summary.
    Compact,
    /// Say how full the chat is.
    Context,
    /// Say what this session's turns spent.
    Cost,
    /// Copy the last answer.
    Copy,
    /// Save the chat as a Markdown file.
    Export,
    /// Go on in a copy of the chat.
    Fork,
    /// Rename the session to the words after the command.
    Rename,
    /// Start a new chat.
    New,
    /// Pin or unpin the session.
    Pin,
    /// Archive the session.
    Archive,
    /// Bring the archived session back into the list.
    Restore,
    /// Ask whether to delete the session.
    Delete,
    /// Stop the running turn.
    Stop,
    /// Work in this mode from the next turn on.
    Mode(Mode),
    /// Open the menu of modes.
    Modes,
    /// Open the model menu.
    Model,
    /// Open the effort menu.
    Effort,
    /// Turn helpers on or off.
    Orchestrate,
    /// Show every AI and whether it can take turns, in the details pane; or turn one on or off.
    Providers,
    /// Show how each turn's changes are checked.
    Check,
    /// Show why this model, in the details pane.
    Why,
    /// Show every changed file.
    Diff,
    /// Undo the last turn's edits.
    Undo,
    /// Have the agent commit the changes.
    Commit,
    /// Have the agent open a pull request.
    PullRequest,
    /// Pick another folder to work in.
    Folder,
    /// Show the archived chats.
    Archived,
    /// Show or hide the panel of chats.
    Sessions,
    /// Put the keyboard on the open chat in that panel.
    List,
    /// Show or hide the details pane.
    Details,
    /// Switch between dark and light.
    Theme,
    /// Make all text a step larger.
    LargerText,
    /// Make all text a step smaller.
    SmallerText,
    /// Open settings.
    Settings,
    /// Show what is always allowed, in settings.
    Allowed,
    /// Show how to keep every message on this computer, in settings.
    Privacy,
    /// Show every command and what it takes.
    Help,
    /// Open Settings at this.
    Setting(Setting),
}

/// What the window is up to, as far as it decides which commands can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct State {
    /// Something was asked in the chat.
    pub started: bool,
    /// It has a turn that no summary has yet.
    pub to_compact: bool,
    /// It has an answer to copy.
    pub answered: bool,
    /// The store has it.
    pub saved: bool,
    /// A turn of it runs here, or waits for the person.
    pub busy: bool,
    /// A turn of it runs in another program.
    pub runs_elsewhere: bool,
    pub pinned: bool,
    pub archived: bool,
    /// The mode the next turn works in.
    pub mode: Mode,
    /// The most its project allows, when it has a limit.
    pub limit: Option<Mode>,
    /// How full it is is known.
    pub measured: bool,
    /// A turn was counted.
    pub spent: bool,
    /// It changed files, as far as is known here. They may be as committed again.
    pub changed: bool,
    /// The last turn's edits can be put back.
    pub undoable: bool,
    /// Its folder is known not to be in git.
    pub no_git: bool,
    /// Helpers are on.
    pub helpers: bool,
    /// Settings show in place of the panels.
    pub in_settings: bool,
    pub sessions_shown: bool,
    pub details_shown: bool,
    /// Some chat is archived.
    pub any_archived: bool,
    /// The text is at its largest.
    pub largest: bool,
    /// The text is at its smallest.
    pub smallest: bool,
    /// The light palette is in use.
    pub light: bool,
}

/// Why `action` can't run now, in words to show; `None` when it can.
#[must_use]
pub fn unavailable(action: Action, now: &State) -> Option<&'static str> {
    const FIRST_TURN: &str = "The running turn has to end first.";
    let busy = now.busy || now.runs_elsewhere;
    Some(match action {
        Action::Compact if !now.started => "Nothing to compact yet.",
        Action::Compact if !now.to_compact && !busy => "Nothing new to compact yet.",
        Action::Compact | Action::Commit | Action::PullRequest if busy => FIRST_TURN,
        Action::Commit | Action::PullRequest if now.no_git => {
            "This folder isn't in a git repository."
        }
        Action::Context if !now.measured => "How full the chat is shows once a turn finishes.",
        Action::Cost if !now.spent => "Nothing spent yet in this chat.",
        Action::Copy if !now.answered => "There's no answer to copy yet.",
        Action::Export if !now.started => "There's nothing to save yet.",
        Action::Fork if !now.saved => "You can fork a chat after its first turn.",
        Action::Rename if now.runs_elsewhere => FIRST_TURN,
        Action::Pin if !now.saved => "You can pin a chat after its first turn.",
        Action::Archive if !now.saved => "You can archive a chat after its first turn.",
        Action::Archive if now.archived => "It is archived already.",
        Action::Archive if busy => "Stop the running turn before you archive.",
        Action::Restore if !now.archived => "It isn't archived.",
        Action::Delete if !now.saved => "You can delete a chat after its first turn.",
        Action::Delete if busy => "Stop the running turn before you delete.",
        Action::Stop if now.runs_elsewhere => "Stop it where it runs.",
        Action::Stop if !now.busy => "No turn is running.",
        Action::Mode(mode) if now.mode == mode => "That mode is on.",
        Action::Mode(mode) if now.limit.is_some_and(|most| mode.leave() > most.leave()) => "This project's team.json doesn't allow that mode.",
        Action::Archived if !now.any_archived => "No chat is archived.",
        Action::LargerText if now.largest => "The text is at its largest.",
        Action::SmallerText if now.smallest => "The text is at its smallest.",
        Action::Why if !now.started => "No model was picked yet.",
        Action::Diff if !now.changed => "No file changes are known for this chat.",
        Action::Undo if !now.undoable => "There's nothing to put back.",
        Action::Undo if busy => "Stop the running turn before you undo.",
        Action::Sessions | Action::Details | Action::Settings if now.in_settings => {
            "Settings are open."
        }
        _ => return None,
    })
}

/// Why the command that `query` is for can't run now, in words to show: the one it fits best.
#[must_use]
pub fn why_not(query: &str, now: &State) -> Option<&'static str> {
    let words = Words::of(query);
    let refused = |e: &Entry| Some((asked(e, &words)?, unavailable(e.action, now)?));
    let refused = ENTRIES.iter().filter(|_| !words.is_empty()).filter_map(refused);
    refused.min_by_key(|(asked, _)| *asked).map(|(_, why)| why)
}

/// Why none of the commands that `text` could mean can run now, in words to show: the first one's.
/// `None` when there is no such command, or one of them can. It means one by the start of its
/// name, or by a whole word of its label.
#[must_use]
pub fn none_yet(text: &str, now: &State) -> Option<&'static str> {
    let (mut meant, _) = matching(text, &ENTRIES)?;
    let word = text.trim().strip_prefix('/')?.to_lowercase();
    meant.retain(|e| {
        e.names().any(|n| n.starts_with(&word)) || e.label.to_lowercase().split(' ').any(|w| w == word)
    });
    let why: Option<Vec<_>> = meant.iter().map(|e| unavailable(e.action, now)).collect();
    why?.first().copied()
}

/// Every command "/" has, in the menu's order.
pub fn with_slash() -> impl Iterator<Item = &'static Entry> {
    ENTRIES.iter().filter(|e| e.slash)
}

/// `setting` as Cmd-K has it.
const fn to_setting(setting: Setting) -> Entry {
    Entry {
        action: Action::Setting(setting),
        slug: setting.title(),
        aliases: &[],
        label: setting.in_full(),
        hint: "",
        group: Group::Settings,
        words: setting.words(),
        takes: "",
        slash: false,
        careful: false,
    }
}

/// The commands that can run now, in the menu's order, each saying what it would do now, and then
/// what Settings has.
#[must_use]
pub fn offered(now: &State) -> Vec<Entry> {
    let can = ENTRIES.iter().filter(|e| unavailable(e.action, now).is_none());
    let hint = |e: &Entry| match e.action {
        // About having them on.
        Action::Orchestrate if now.helpers => "",
        _ => e.hint,
    };
    can.map(|e| Entry {
        label: e.label_now(now),
        hint: hint(e),
        careful: e.careful || matches!(e.action, Action::Mode(m) if m.leave() > now.mode.leave()),
        ..*e
    })
    .chain(Setting::ALL.iter().map(|setting| to_setting(*setting)))
    .collect()
}

/// A group of entries, in the order the menu shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// About this chat.
    Chat,
    /// What it may do without asking.
    Mode,
    /// The model and how it works.
    Model,
    /// Files the session changed.
    Changes,
    /// The app.
    App,
    /// What Settings has.
    Settings,
}

impl Group {
    /// Its heading.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Chat => "This chat",
            Self::Mode => "Mode",
            Self::Model => "Model",
            Self::Changes => "Changes",
            Self::App => "Turnout",
            Self::Settings => "Settings",
        }
    }
}

/// One line of the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// What it does.
    pub action: Action,
    /// The word after "/".
    pub slug: &'static str,
    /// Other names that run it, typed after "/" like the slug.
    pub aliases: &'static [&'static str],
    /// What it says.
    pub label: &'static str,
    /// Muted words after the label.
    pub hint: &'static str,
    /// Its group.
    pub group: Group,
    /// Words that find it in Cmd-K besides the ones it shows.
    pub words: &'static str,
    /// What may be typed after its name in the message box, to follow "takes"; empty when nothing
    /// may. [`super::typed`] reads it.
    pub takes: &'static str,
    /// Whether "/" has it too.
    pub slash: bool,
    /// Whether it asks the AI, changes files, lets the AI do more or takes the chat away, so that
    /// Cmd-K never has it under Enter unless all of its name is typed, or the person goes to it.
    pub careful: bool,
}

impl Entry {
    /// What it says it would do now.
    const fn label_now(&self, now: &State) -> &'static str {
        match self.action {
            Action::Pin if now.pinned => "Unpin this chat",
            Action::Orchestrate if now.helpers => "Turn helpers off",
            Action::Sessions if now.sessions_shown => "Hide the sessions panel",
            Action::Details if now.details_shown => "Hide details",
            Action::Theme if now.light => "Switch to dark",
            Action::Theme => "Switch to light",
            _ => self.label,
        }
    }

    /// What Enter does to it, in a few words after "Enter ".
    #[must_use]
    pub fn does(&self) -> &'static str {
        match self.action {
            Action::Compact => "has the AI sum up the older turns to make room",
            Action::Context => "says how full the chat is",
            Action::Cost => "says what this chat's turns took",
            Action::Copy => "copies it",
            Action::Export => "saves it in your Downloads folder",
            Action::Fork => "opens the copy; this chat and your files stay as they are",
            Action::Rename => "lets you change its name",
            Action::New => "starts one in this folder",
            Action::Pin => "does it here and in Kael",
            Action::Archive => "takes it off the list; it waits under Archived",
            Action::Restore => "puts it back in the list",
            Action::Delete => "asks you once before it goes",
            Action::Stop => "ends it now",
            Action::Mode(Mode::Ask) => "has the AI ask before every change",
            Action::Mode(Mode::Edit) => "lets the AI change files, and ask before some commands",
            Action::Mode(Mode::Plan) => "has the AI plan only, and change nothing",
            Action::Mode(Mode::Auto) => "lets the AI run everything, and ask only about protected files",
            Action::Modes | Action::Model | Action::Effort | Action::Check => "shows the choices",
            Action::Orchestrate => "changes it from the next turn on",
            Action::Why => "shows it in Details",
            Action::Providers => "shows them in Details",
            Action::Diff => "shows the changed files",
            Action::Undo => "puts back the files the last turn changed",
            Action::Commit | Action::PullRequest => "asks the AI to do it",
            Action::Folder => "lets you pick one",
            Action::Archived => "shows them in the sessions panel",
            Action::List => "puts the keyboard there; the arrows move in it",
            Action::Sessions | Action::Details if self.label.starts_with("Hide") => "hides it",
            Action::Sessions | Action::Details => "shows it",
            Action::Theme | Action::LargerText | Action::SmallerText => {
                "changes it for every window"
            }
            Action::Settings => "opens them",
            Action::Allowed => "shows it in Settings",
            Action::Privacy => "shows how, in Settings",
            Action::Help => "shows them all",
            Action::Setting(_) => "opens Settings there",
        }
    }

    /// Its slug and aliases.
    pub fn names(&self) -> impl Iterator<Item = &'static str> {
        std::iter::once(self.slug).chain(self.aliases.iter().copied())
    }
}

/// What the composer's text asks of the menu: `None` when the text isn't a command; otherwise
/// the entries of `offered` that match, in their order, and the words typed after the command.
#[must_use]
pub fn matching<'a>(text: &'a str, offered: &[Entry]) -> Option<(Vec<Entry>, &'a str)> {
    let rest = text.trim_start().strip_prefix('/')?;
    let (word, arg) = match rest.split_once(char::is_whitespace) {
        Some((w, a)) => (w, a.trim()),
        None => (rest, ""),
    };
    let word = word.to_lowercase();
    let typed_arg = rest.contains(char::is_whitespace);
    let found = offered
        .iter()
        .filter(|e| e.slash)
        .filter(|e| {
            if typed_arg {
                e.names().any(|n| n == word)
            } else {
                e.names().any(|n| n.starts_with(&word))
                    || e.label.to_lowercase().contains(&word)
            }
        })
        .copied()
        .collect();
    Some((found, arg))
}

/// The entry whose whole name (slug or alias) `text` starts with, words after it or not.
#[must_use]
pub fn by_whole_name(text: &str) -> Option<Entry> {
    let rest = text.trim_start().strip_prefix('/')?;
    let word = rest.split(char::is_whitespace).next()?.to_lowercase();
    with_slash().find(|e| e.names().any(|n| n == word)).copied()
}

/// The entry Enter runs for the composer's text without an arrow or a click: one whose name
/// (slug or alias) is the typed word, or the only one whose name starts with it. A match on a
/// label or hint alone is never run this way, so words like "changes" can't start a commit;
/// such entries stay in the menu to pick by arrow or click.
#[must_use]
pub fn by_name(text: &str) -> Option<Entry> {
    if let Some(exact) = by_whole_name(text) {
        return Some(exact);
    }
    let start = text.trim_start().strip_prefix('/')?.to_lowercase();
    if start.is_empty() || start.contains(char::is_whitespace) {
        return None;
    }
    let mut starts = with_slash().filter(|e| e.names().any(|n| n.starts_with(&start)));
    match (starts.next(), starts.next()) {
        (Some(only), None) => Some(*only),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chat in which everything can be done.
    fn full() -> State {
        State {
            started: true,
            to_compact: true,
            answered: true,
            saved: true,
            measured: true,
            spent: true,
            changed: true,
            undoable: true,
            any_archived: true,
            ..State::default()
        }
    }

    /// What it offers, but for what only makes sense at other times.
    const OTHER_TIMES: [Action; 3] = [Action::Stop, Action::Restore, Action::Mode(Mode::Ask)];

    fn slugs(text: &str) -> Vec<&'static str> {
        matching(text, &offered(&full()))
            .map(|(e, _)| e.iter().map(|e| e.slug).collect())
            .unwrap_or_default()
    }

    /// The slugs that `full` offers and `now` doesn't.
    fn gone(now: State) -> Vec<&'static str> {
        let now = offered(&now);
        let all = offered(&full());
        let gone = all.iter().filter(|e| !now.iter().any(|n| n.action == e.action));
        gone.map(|e| e.slug).collect()
    }

    #[test]
    fn an_empty_chat_offers_nothing_that_needs_one() {
        let missing = ENTRIES.iter().filter(|e| !offered(&full()).iter().any(|o| o.action == e.action));
        assert!(missing.map(|e| e.action).eq(OTHER_TIMES));
        assert_eq!(
            gone(State::default()),
            ["compact", "context", "cost", "copy", "export", "fork", "pin", "archive", "delete", "why", "diff", "undo", "archived"]
        );
    }

    #[test]
    fn what_a_running_turn_would_spoil_waits_for_it() {
        let here = State { busy: true, ..full() };
        assert_eq!(gone(here), ["compact", "archive", "delete", "undo", "commit", "pr"]);
        assert_eq!(unavailable(Action::Stop, &here), None);
        let there = State { runs_elsewhere: true, ..full() };
        assert_eq!(gone(there), ["compact", "rename", "archive", "delete", "undo", "commit", "pr"]);
        assert_eq!(unavailable(Action::Stop, &there), Some("Stop it where it runs."));
    }

    #[test]
    fn it_is_said_why_the_command_that_is_meant_cannot_run() {
        let running = State { busy: true, ..full() };
        let delete = Some("Stop the running turn before you delete.");
        for query in ["delete", "del", "delete this chat", "trash"] {
            assert_eq!(why_not(query, &running), delete, "{query}");
        }
        assert_eq!(why_not("compact", &running), Some("The running turn has to end first."));
        assert_eq!(why_not("delete", &full()), None, "it can");
        assert_eq!(why_not("zebra", &running), None);
        assert_eq!(why_not("", &running), None);
    }

    #[test]
    fn what_has_no_place_now_is_not_offered() {
        assert_eq!(gone(State { no_git: true, ..full() }), ["commit", "pr"]);
        assert_eq!(gone(State { to_compact: false, ..full() }), ["compact"]);
        let settings = State { in_settings: true, ..full() };
        assert_eq!(gone(settings), ["sessions", "details", "settings"]);
        assert_eq!(
            unavailable(Action::Copy, &State::default()),
            Some("There's no answer to copy yet.")
        );
    }

    #[test]
    fn an_archived_chat_is_restored_and_not_archived_again() {
        let now = State { archived: true, ..full() };
        assert_eq!(gone(now), ["archive"]);
        assert_eq!(unavailable(Action::Restore, &now), None);
    }

    #[test]
    fn letting_the_ai_do_more_is_a_careful_thing_and_less_is_not() {
        let careful = |mode: Mode| -> Vec<&str> {
            let all = offered(&State { mode, ..full() });
            let modes = all.iter().filter(|e| matches!(e.action, Action::Mode(_)));
            assert_eq!(modes.clone().count(), 3, "not the one that is on");
            modes.filter(|e| e.careful).map(|e| e.label).collect()
        };
        assert_eq!(careful(Mode::Plan), ["Ask mode", "Edit mode", "Full auto mode"]);
        assert_eq!(careful(Mode::Ask), ["Edit mode", "Full auto mode"]);
        assert_eq!(careful(Mode::Edit), ["Full auto mode"]);
        assert!(careful(Mode::Auto).is_empty());
    }

    #[test]
    fn a_switch_says_what_it_would_do_now() {
        let labels = |now: &State| {
            let all = offered(now);
            let of = |a| all.iter().find(|e| e.action == a).map_or("", |e| e.label);
            [Action::Pin, Action::Sessions, Action::Details, Action::Theme].map(of)
        };
        assert_eq!(
            labels(&full()),
            ["Pin this chat", "Show the sessions panel", "Show details", "Switch to light"]
        );
        let on = State { pinned: true, sessions_shown: true, details_shown: true, light: true, ..full() };
        assert_eq!(
            labels(&on),
            ["Unpin this chat", "Hide the sessions panel", "Hide details", "Switch to dark"]
        );
    }

    #[test]
    fn no_name_runs_two_commands() {
        let mut names: Vec<_> = ENTRIES.iter().flat_map(Entry::names).collect();
        names.sort_unstable();
        let all = names.len();
        names.dedup();
        assert_eq!(names.len(), all);
    }

    #[test]
    fn only_a_slash_opens_it() {
        assert!(matching("hello /undo", &ENTRIES).is_none());
        let slash = |all: &[Entry]| all.iter().filter(|e| e.slash).count();
        assert_eq!(slugs("/").len(), slash(&offered(&full())));
        assert_eq!(named("/delete"), None, "it goes to the AI, as before");
    }

    #[test]
    fn filters_by_command_or_words() {
        assert_eq!(slugs("/und"), vec!["undo"]);
        assert_eq!(slugs("/changed"), vec!["diff"]);
        assert_eq!(slugs("/MOD"), vec!["mode", "model", "why"]);
    }

    #[test]
    fn words_after_the_command_are_its_argument() {
        let (found, arg) = matching("/rename  Router retries ", &ENTRIES).unwrap_or_default();
        assert_eq!(
            found.iter().map(|e| e.slug).collect::<Vec<_>>(),
            vec!["rename"]
        );
        assert_eq!(arg, "Router retries");
        assert!(slugs("/re name").is_empty());
        assert_eq!(slugs(" /undo"), vec!["undo"], "a space in front changes nothing");
    }

    fn named(text: &str) -> Option<&'static str> {
        by_name(text).map(|e| e.slug)
    }

    #[test]
    fn enter_runs_only_a_named_command() {
        // A whole name, or the only name that starts so.
        assert_eq!(named("/commit"), Some("commit"));
        assert_eq!(named("/und"), Some("undo"));
        assert_eq!(named("/rename Router"), Some("rename"));
        // Several names start so: nothing runs until one is picked.
        assert_eq!(named("/co"), None);
        assert_eq!(named("/"), None);
        // A label or hint word alone never runs a command, least of all one that asks the AI.
        assert_eq!(named("/help"), Some("help"), "and not the one that turns helpers off");
        assert_eq!(named("/clear"), Some("new"), "as in the terminal");
        assert_eq!(named("/last"), None);
        assert_eq!(named("/request"), None);
        assert_eq!(slugs("/request"), vec!["pr"]);
    }

    #[test]
    fn what_cannot_run_yet_is_still_known() {
        let running = State { busy: true, ..full() };
        assert_eq!(none_yet("/commit", &running), Some("The running turn has to end first."));
        assert_eq!(none_yet("/request", &running), Some("The running turn has to end first."));
        assert_eq!(none_yet("/request", &full()), None, "it can");
        assert_eq!(none_yet("/zebra", &running), None);
        assert_eq!(none_yet("/q", &running), None, "a letter in \"request\" is no name");
    }

    #[test]
    fn changes_opens_the_changes_view() {
        assert_eq!(named("/changes"), Some("diff"));
        assert_eq!(named("/chan"), Some("diff"));
        // "Commit the changes" still shows for the word, to pick by hand.
        assert_eq!(slugs("/changes"), vec!["diff", "commit"]);
    }
}
