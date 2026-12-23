//! Every command there is, as Cmd-K and "/" list them.

use super::commands::{Action, Entry, Group};
use crate::domain::session::Mode;

const fn entry(
    group: Group,
    action: Action,
    slug: &'static str,
    label: &'static str,
) -> Entry {
    Entry {
        action,
        slug,
        aliases: &[],
        label,
        hint: "",
        group,
        words: "",
        slash: true,
        careful: false,
    }
}

const fn mode(mode: Mode, slug: &'static str, label: &'static str) -> Entry {
    entry(Group::Mode, Action::Mode(mode), slug, label).words("permissions").only_cmd_k()
}

impl Entry {
    /// The same entry, also run by `names`.
    const fn aka(self, names: &'static [&'static str]) -> Self {
        Self { aliases: names, ..self }
    }

    const fn hint(self, hint: &'static str) -> Self {
        Self { hint, ..self }
    }

    const fn words(self, words: &'static str) -> Self {
        Self { words, ..self }
    }

    const fn careful(self) -> Self {
        Self { careful: true, ..self }
    }

    const fn only_cmd_k(self) -> Self {
        Self { slash: false, ..self }
    }
}

/// Every entry, grouped.
pub const ENTRIES: [Entry; 35] = [
    entry(Group::Chat, Action::Stop, "stop", "Stop the turn")
        .words("cancel interrupt end running")
        .careful(),
    entry(Group::Chat, Action::Compact, "compact", "Compact the chat")
        .hint("Summarize older turns to make room")
        .aka(&["summarize"])
        .careful(),
    entry(Group::Chat, Action::Context, "context", "How full the chat is")
        .words("room left"),
    entry(Group::Chat, Action::Cost, "cost", "Tokens and time used")
        .words("spent usage price"),
    entry(Group::Chat, Action::Copy, "copy", "Copy the last answer")
        .words("clipboard reply"),
    entry(Group::Chat, Action::Export, "export", "Save the chat as Markdown")
        .words("download file"),
    entry(Group::Chat, Action::Fork, "fork", "Fork this chat")
        .hint("Try something else from here")
        .aka(&["branch"])
        .words("duplicate split another way try"),
    entry(Group::Chat, Action::Rename, "rename", "Rename this chat")
        .words("name title"),
    entry(Group::Chat, Action::Pin, "pin", "Pin this chat")
        .aka(&["unpin"])
        .words("top favorite star"),
    entry(Group::Chat, Action::Archive, "archive", "Archive this chat")
        .words("close hide")
        .careful(),
    entry(Group::Chat, Action::Restore, "restore", "Restore this chat")
        .words("unarchive bring back"),
    entry(Group::Chat, Action::Delete, "delete", "Delete this chat")
        .words("remove trash")
        .careful()
        .only_cmd_k(),
    entry(Group::Mode, Action::Modes, "mode", "Change the mode")
        .words("permissions"),
    mode(Mode::Ask, "ask mode", "Ask mode"),
    mode(Mode::Edit, "edit mode", "Edit mode"),
    mode(Mode::Plan, "plan mode", "Plan mode"),
    mode(Mode::Auto, "full auto", "Full auto mode"),
    entry(Group::Model, Action::Model, "model", "Pin a model")
        .words("choose switch provider"),
    entry(Group::Model, Action::Effort, "effort", "How hard it thinks")
        .words("reasoning"),
    entry(Group::Model, Action::Orchestrate, "orchestrate", "Use helpers")
        .hint("Split big work across models")
        .aka(&["helpers"]),
    entry(Group::Model, Action::Why, "why", "Why this model"),
    entry(Group::Changes, Action::Diff, "diff", "Review what changed")
        .aka(&["changes"])
        .words("files edits"),
    entry(Group::Changes, Action::Undo, "undo", "Undo the last turn")
        .words("put files back revert rewind")
        .careful(),
    entry(Group::Changes, Action::Commit, "commit", "Commit the changes")
        .hint("In this repo's message style")
        .careful(),
    entry(Group::Changes, Action::PullRequest, "pr", "Open a pull request")
        .aka(&["pull"])
        .careful(),
    entry(Group::App, Action::New, "new", "New chat")
        .words("start create"),
    entry(Group::App, Action::Folder, "folder", "Open another folder")
        .words("project workspace directory"),
    entry(Group::App, Action::Archived, "archived", "Archived chats")
        .words("find old restore")
        .only_cmd_k(),
    entry(Group::App, Action::Sessions, "sessions", "Show the sessions panel")
        .words("sidebar left list close open toggle"),
    entry(Group::App, Action::List, "sessions list", "Go to the sessions list")
        .words("sidebar panel left chats keyboard focus")
        .only_cmd_k(),
    entry(Group::App, Action::Details, "details", "Show details")
        .words("sidebar right panel close open toggle"),
    entry(Group::App, Action::Theme, "theme", "Switch to light")
        .words("dark mode appearance color night"),
    entry(Group::App, Action::LargerText, "larger text", "Larger text")
        .words("bigger font size zoom in increase")
        .only_cmd_k(),
    entry(Group::App, Action::SmallerText, "smaller text", "Smaller text")
        .words("font size zoom out decrease")
        .only_cmd_k(),
    entry(Group::App, Action::Settings, "settings", "Settings")
        .words("preferences options"),
];
