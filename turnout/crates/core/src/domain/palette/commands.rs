//! The commands: what the composer's "/" and ⌘K offer, and which of them can run now. Each entry
//! is something Turnout does itself, except Compact, Commit and Pull request, which run a turn
//! with jev-code's own prompts for `/compact`, `/commit` and `/pr`.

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
    /// Rename the session to the words after the command.
    Rename,
    /// Start a new chat.
    New,
    /// Pin or unpin the session.
    Pin,
    /// Archive the session.
    Archive,
    /// Open the model menu.
    Model,
    /// Open the effort menu.
    Effort,
    /// Turn helpers on or off.
    Orchestrate,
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
    /// Show or hide the panel of chats.
    Sessions,
    /// Show or hide the details pane.
    Details,
    /// Switch between dark and light.
    Theme,
    /// Open settings.
    Settings,
}

/// What the window is up to, as far as it decides which commands can run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct State {
    /// Something was asked in the chat.
    pub started: bool,
    /// It has an answer to copy.
    pub answered: bool,
    /// The store has it.
    pub saved: bool,
    /// A turn of it runs here, or waits for the person.
    pub busy: bool,
    /// A turn of it runs in another program.
    pub runs_elsewhere: bool,
    pub pinned: bool,
    /// How full it is is known.
    pub measured: bool,
    /// A turn was counted.
    pub spent: bool,
    /// It changed files that still differ.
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
    /// The light palette is in use.
    pub light: bool,
}

/// Why `action` can't run now, in words to show; `None` when it can.
#[must_use]
pub const fn unavailable(action: Action, now: &State) -> Option<&'static str> {
    const FIRST_TURN: &str = "The running turn has to end first.";
    let busy = now.busy || now.runs_elsewhere;
    Some(match action {
        Action::Compact if !now.started => "Nothing to compact yet.",
        Action::Compact | Action::Commit | Action::PullRequest if busy => FIRST_TURN,
        Action::Commit | Action::PullRequest if now.no_git => {
            "This folder isn't in a git repository."
        }
        Action::Context if !now.measured => "How full the chat is shows once a turn finishes.",
        Action::Cost if !now.spent => "Nothing spent yet in this chat.",
        Action::Copy if !now.answered => "There's no answer to copy yet.",
        Action::Export if !now.started => "There's nothing to save yet.",
        Action::Rename if now.runs_elsewhere => FIRST_TURN,
        Action::Pin if !now.saved => "You can pin a chat after its first turn.",
        Action::Archive if !now.saved => "You can archive a chat after its first turn.",
        Action::Archive if busy => "Stop the running turn before you archive.",
        Action::Why if !now.started => "No model was picked yet.",
        Action::Diff if !now.changed => "This chat changed no files.",
        Action::Undo if !now.undoable => "There's nothing to put back.",
        Action::Undo if busy => "Stop the running turn before you undo.",
        Action::Sessions | Action::Details | Action::Settings if now.in_settings => {
            "Settings are open."
        }
        _ => return None,
    })
}

/// The commands that can run now, in the menu's order, each saying what it would do now.
#[must_use]
pub fn offered(now: &State) -> Vec<Entry> {
    let can = ENTRIES.iter().filter(|e| unavailable(e.action, now).is_none());
    let hint = |e: &Entry| match e.action {
        // About having them on.
        Action::Orchestrate if now.helpers => "",
        _ => e.hint,
    };
    can.map(|e| Entry { label: e.label_now(now), hint: hint(e), ..*e }).collect()
}

/// A group of entries, in the order the menu shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// About this chat.
    Chat,
    /// The model and how it works.
    Model,
    /// Files the session changed.
    Changes,
    /// The app.
    App,
}

impl Group {
    /// Its heading.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Chat => "This chat",
            Self::Model => "Model",
            Self::Changes => "Changes",
            Self::App => "Turnout",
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
    /// Whether it asks the AI, changes files or takes the chat away, so that only its name finds
    /// it: a letter or two, or a word that happens to be in its label, must not bring it under
    /// Enter.
    pub careful: bool,
}

const fn entry(
    action: Action,
    slug: &'static str,
    label: &'static str,
    hint: &'static str,
    group: Group,
) -> Entry {
    Entry {
        action,
        slug,
        label,
        hint,
        group,
        aliases: &[],
        careful: false,
    }
}

impl Entry {
    /// The same entry, also run by `names`.
    const fn aka(self, names: &'static [&'static str]) -> Self {
        Self {
            aliases: names,
            ..self
        }
    }

    const fn careful(self) -> Self {
        Self {
            careful: true,
            ..self
        }
    }

    /// What it says it would do now.
    const fn label_now(&self, now: &State) -> &'static str {
        match self.action {
            Action::Pin if now.pinned => "Unpin this chat",
            Action::Orchestrate if now.helpers => "Turn helpers off",
            Action::Sessions if now.sessions_shown => "Hide the sessions panel",
            Action::Details if now.details_shown => "Hide details",
            Action::Theme if now.light => "Switch to dark",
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
            Action::Rename => "lets you change its name",
            Action::New => "starts one in this folder",
            Action::Pin => "does it here and in Kael",
            Action::Archive => "takes it off the list; it waits under Archived",
            Action::Model | Action::Effort => "shows the choices",
            Action::Orchestrate => "changes it from the next turn on",
            Action::Why => "shows it in Details",
            Action::Diff => "shows the changed files",
            Action::Undo => "puts back the files the last turn changed",
            Action::Commit | Action::PullRequest => "asks the AI to do it",
            Action::Folder => "lets you pick one",
            Action::Sessions | Action::Details if self.label.starts_with("Hide") => "hides it",
            Action::Sessions | Action::Details => "shows it",
            Action::Theme => "changes it for every window",
            Action::Settings => "opens them",
        }
    }

    /// Its slug and aliases.
    pub fn names(&self) -> impl Iterator<Item = &'static str> {
        std::iter::once(self.slug).chain(self.aliases.iter().copied())
    }
}

/// Every entry, grouped.
pub const ENTRIES: [Entry; 22] = [
    entry(
        Action::Compact,
        "compact",
        "Compact the chat",
        "Summarize older turns to make room",
        Group::Chat,
    )
    .aka(&["summarize"])
    .careful(),
    entry(
        Action::Context,
        "context",
        "How full the chat is",
        "",
        Group::Chat,
    ),
    entry(
        Action::Cost,
        "cost",
        "Tokens and time used",
        "",
        Group::Chat,
    ),
    entry(
        Action::Copy,
        "copy",
        "Copy the last answer",
        "",
        Group::Chat,
    ),
    entry(
        Action::Export,
        "export",
        "Save the chat as Markdown",
        "",
        Group::Chat,
    ),
    entry(
        Action::Rename,
        "rename",
        "Rename this chat",
        "",
        Group::Chat,
    ),
    entry(
        Action::Pin,
        "pin",
        "Pin this chat",
        "",
        Group::Chat,
    )
    .aka(&["unpin"]),
    entry(
        Action::Archive,
        "archive",
        "Archive this chat",
        "",
        Group::Chat,
    )
    .careful(),
    entry(Action::Model, "model", "Pin a model", "", Group::Model),
    entry(
        Action::Effort,
        "effort",
        "How hard it thinks",
        "",
        Group::Model,
    ),
    entry(
        Action::Orchestrate,
        "orchestrate",
        "Use helpers",
        "Split big work across models",
        Group::Model,
    )
    .aka(&["helpers"]),
    entry(Action::Why, "why", "Why this model", "", Group::Model),
    entry(
        Action::Diff,
        "diff",
        "Review what changed",
        "",
        Group::Changes,
    )
    .aka(&["changes"]),
    entry(
        Action::Undo,
        "undo",
        "Undo the last turn",
        "",
        Group::Changes,
    )
    .careful(),
    entry(
        Action::Commit,
        "commit",
        "Commit the changes",
        "In this repo's message style",
        Group::Changes,
    )
    .careful(),
    entry(
        Action::PullRequest,
        "pr",
        "Open a pull request",
        "",
        Group::Changes,
    )
    .aka(&["pull"])
    .careful(),
    entry(Action::New, "new", "New chat", "", Group::App),
    entry(Action::Folder, "folder", "Open another folder", "", Group::App),
    entry(
        Action::Sessions,
        "sessions",
        "Show the sessions panel",
        "",
        Group::App,
    ),
    entry(Action::Details, "details", "Show details", "", Group::App),
    entry(Action::Theme, "theme", "Switch to light", "", Group::App),
    entry(Action::Settings, "settings", "Settings", "", Group::App),
];

/// What the composer's text asks of the menu: `None` when the text isn't a command; otherwise
/// the entries of `offered` that match, in their order, and the words typed after the command.
#[must_use]
pub fn matching<'a>(text: &'a str, offered: &[Entry]) -> Option<(Vec<Entry>, &'a str)> {
    let rest = text.strip_prefix('/')?;
    let (word, arg) = match rest.split_once(char::is_whitespace) {
        Some((w, a)) => (w, a.trim()),
        None => (rest, ""),
    };
    let word = word.to_lowercase();
    let typed_arg = rest.contains(char::is_whitespace);
    let found = offered
        .iter()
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

/// The entry Enter runs for the composer's text without an arrow or a click: one whose name
/// (slug or alias) is the typed word, or the only one whose name starts with it. A match on a
/// label or hint alone is never run this way, so words like "changes" can't start a commit;
/// such entries stay in the menu to pick by arrow or click.
#[must_use]
pub fn by_name(text: &str) -> Option<Entry> {
    let rest = text.strip_prefix('/')?;
    let word = rest
        .split_once(char::is_whitespace)
        .map_or(rest, |(w, _)| w)
        .to_lowercase();
    if word.is_empty() {
        return None;
    }
    if let Some(exact) = ENTRIES.iter().find(|e| e.names().any(|n| n == word)) {
        return Some(*exact);
    }
    if rest.contains(char::is_whitespace) {
        return None;
    }
    let mut starts = ENTRIES
        .iter()
        .filter(|e| e.names().any(|n| n.starts_with(&word)));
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
            answered: true,
            saved: true,
            measured: true,
            spent: true,
            changed: true,
            undoable: true,
            ..State::default()
        }
    }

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
        assert_eq!(offered(&full()).len(), ENTRIES.len());
        assert_eq!(
            gone(State::default()),
            ["compact", "context", "cost", "copy", "export", "pin", "archive", "why", "diff", "undo"]
        );
    }

    #[test]
    fn what_a_running_turn_would_spoil_waits_for_it() {
        let here = State { busy: true, ..full() };
        assert_eq!(gone(here), ["compact", "archive", "undo", "commit", "pr"]);
        let there = State { runs_elsewhere: true, ..full() };
        assert_eq!(gone(there), ["compact", "rename", "archive", "undo", "commit", "pr"]);
    }

    #[test]
    fn what_has_no_place_now_is_not_offered() {
        assert_eq!(gone(State { no_git: true, ..full() }), ["commit", "pr"]);
        let settings = State { in_settings: true, ..full() };
        assert_eq!(gone(settings), ["sessions", "details", "settings"]);
        assert_eq!(
            unavailable(Action::Copy, &State::default()),
            Some("There's no answer to copy yet.")
        );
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
        assert_eq!(slugs("/").len(), ENTRIES.len());
    }

    #[test]
    fn filters_by_command_or_words() {
        assert_eq!(slugs("/und"), vec!["undo"]);
        assert_eq!(slugs("/changed"), vec!["diff"]);
        assert_eq!(slugs("/MOD"), vec!["model", "why"]);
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
        assert_eq!(named("/last"), None);
        assert_eq!(named("/request"), None);
        assert_eq!(slugs("/request"), vec!["pr"]);
    }

    #[test]
    fn changes_opens_the_changes_view() {
        assert_eq!(named("/changes"), Some("diff"));
        assert_eq!(named("/chan"), Some("diff"));
        // "Commit the changes" still shows for the word, to pick by hand.
        assert_eq!(slugs("/changes"), vec!["diff", "commit"]);
    }
}
