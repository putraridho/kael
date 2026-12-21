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
    /// Start a new session.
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
        "Rename this session",
        "",
        Group::Chat,
    ),
    entry(Action::New, "new", "Start a new session", "", Group::Chat),
    entry(
        Action::Pin,
        "pin",
        "Pin or unpin this session",
        "",
        Group::Chat,
    ),
    entry(
        Action::Archive,
        "archive",
        "Archive this session",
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
    ),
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
                e.slug == word
            } else {
                e.slug.starts_with(&word) || e.label.to_lowercase().contains(&word)
            }
        })
        .copied()
        .collect();
    Some((found, arg))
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
}
