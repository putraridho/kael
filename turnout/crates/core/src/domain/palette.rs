//! The command menu: what the composer's "/" and ⌘K offer. Each entry is something Turnout
//! does itself, except Compact, Commit and Pull request, which run a turn with jev-code's own
//! prompts for `/compact`, `/commit` and `/pr`.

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
    /// Open settings.
    Settings,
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

    /// Whether the words `arg` typed after its name are for it: the new title, or words of what
    /// it says ("new chat"). Others are searched for: "commit message style" commits nothing.
    #[must_use]
    pub fn means(&self, arg: &str) -> bool {
        let label = self.label.to_lowercase();
        let mut words = arg.split_whitespace();
        self.action == Action::Rename
            || words.all(|w| label.split(' ').any(|l| l == w.to_lowercase()))
    }

    /// Its slug and aliases.
    fn names(&self) -> impl Iterator<Item = &'static str> {
        std::iter::once(self.slug).chain(self.aliases.iter().copied())
    }
}

/// Every entry, grouped.
pub const ENTRIES: [Entry; 18] = [
    entry(
        Action::Compact,
        "compact",
        "Compact the chat",
        "Summarize older turns to make room",
        Group::Chat,
    ),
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
    entry(Action::New, "new", "Start a new chat", "", Group::Chat),
    entry(
        Action::Pin,
        "pin",
        "Pin or unpin this chat",
        "",
        Group::Chat,
    ),
    entry(
        Action::Archive,
        "archive",
        "Archive this chat",
        "",
        Group::Chat,
    ),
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
    ),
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
    ),
    entry(
        Action::Commit,
        "commit",
        "Commit the changes",
        "In this repo's message style",
        Group::Changes,
    ),
    entry(
        Action::PullRequest,
        "pr",
        "Open a pull request",
        "",
        Group::Changes,
    ),
    entry(Action::Settings, "settings", "Settings", "", Group::App),
];

/// What the composer's text asks of the menu: `None` when the text isn't a command; otherwise
/// the entries that match, in menu order, and the words typed after the command.
#[must_use]
pub fn matching(text: &str) -> Option<(Vec<Entry>, &str)> {
    let rest = text.strip_prefix('/')?;
    let (word, arg) = match rest.split_once(char::is_whitespace) {
        Some((w, a)) => (w, a.trim()),
        None => (rest, ""),
    };
    let word = word.to_lowercase();
    let typed_arg = rest.contains(char::is_whitespace);
    let found = ENTRIES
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

    fn slugs(text: &str) -> Vec<&'static str> {
        matching(text)
            .map(|(e, _)| e.iter().map(|e| e.slug).collect())
            .unwrap_or_default()
    }

    #[test]
    fn only_a_slash_opens_it() {
        assert!(matching("hello /undo").is_none());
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
        let (found, arg) = matching("/rename  Router retries ").unwrap_or_default();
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
        assert_eq!(named("/the"), None);
        assert_eq!(named("/pull"), None);
        assert_eq!(slugs("/pull"), vec!["pr"]);
    }

    #[test]
    fn words_that_are_not_for_a_command_are_searched_for() {
        let means = |text: &str| {
            let (found, arg) = matching(text).unwrap_or_default();
            found.first().map(|e| e.means(arg))
        };
        assert_eq!(means("/commit"), Some(true));
        assert_eq!(means("/new chat"), Some(true));
        assert_eq!(means("/commit the changes"), Some(true));
        assert_eq!(means("/commit message style"), Some(false));
        assert_eq!(means("/rename Message style"), Some(true));
    }

    #[test]
    fn changes_opens_the_changes_view() {
        assert_eq!(named("/changes"), Some("diff"));
        assert_eq!(named("/chan"), Some("diff"));
        // "Commit the changes" still shows for the word, to pick by hand.
        assert_eq!(slugs("/changes"), vec!["diff", "commit"]);
    }
}
