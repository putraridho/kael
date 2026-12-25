//! Every plugin that a provider has, as `/plugins` lists it: one [`Listed`] for each name in one
//! place, with every provider that has it there, what the plugin holds and which of that the
//! provider leaves out. Only reads files: nothing of a plugin is started, and no provider is run.

use std::path::PathBuf;

use super::mcp_list::{Place, Provider};

mod parts;
mod read;
#[cfg(test)]
mod tests;
mod yes;

pub use parts::{Hook, Other, Parts, Program, Server};
pub(in crate::infrastructure) use read::in_skills;
pub use read::{read, Read, Sources};
pub use yes::{keep, For, Yes, Yeses};

/// How a plugin stands with a provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    On,
    /// It is there, and nothing that Kael can read says whether it is on.
    Installed,
    Off,
    /// It, or a part of it, waits for the person: what for, and what to do.
    NeedsYes(String),
    /// It can't work as it is.
    Broken(String),
}

/// What waits for the person's yes in a provider's copy of a plugin.
#[derive(Debug, Clone, PartialEq)]
pub struct Waits {
    pub why: Why,
    /// The yes to all that it runs now; `None` when Kael can't read all of that.
    pub yes: Option<Yes>,
    /// The hooks that Codex wants a yes to as well.
    pub hooks: Vec<CodexHook>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// A file of the project turns it on.
    Project,
    /// It runs something else than when the person said yes.
    Changed,
    /// Codex runs its hooks only after a yes.
    Hooks,
    /// Antigravity runs what a project brings, and nothing can hold it back.
    Unheld,
}

/// A hook as Codex's config names it, and its command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexHook {
    pub key: String,
    pub command: String,
}

/// A provider's copy of a plugin.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub provider: Provider,
    pub state: State,
    pub waits: Option<Waits>,
    /// What the provider calls it: `name@marketplace` where it has one.
    pub id: String,
    /// The marketplace it came from.
    pub from: Option<String>,
    pub version: String,
    /// Its folder and what is in it, when its files are there.
    pub files: Option<Files>,
    /// The parts of it that this provider doesn't take, each in a few words.
    pub without: Vec<String>,
    /// Grok has no copy of its own: it loads Claude's.
    pub through_claude: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Files {
    pub folder: PathBuf,
    pub parts: Parts,
}

impl Held {
    pub fn can_have_a_yes(&self) -> bool {
        self.waits.as_ref().is_some_and(|waits| waits.yes.is_some())
    }

    /// Whether Kael keeps it from the provider's turns.
    pub fn is_held_back(&self) -> bool {
        self.waits.as_ref().is_some_and(|waits| matches!(waits.why, Why::Project | Why::Changed))
    }
}

/// A plugin in one place.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub name: String,
    pub place: Place,
    pub description: String,
    /// In the order of [`Provider::ALL`], at most one for each provider; none for a pack of
    /// Kael's own, which works with all of them.
    pub held: Vec<Held>,
    /// What Kael knows of its own pack.
    pub pack: Option<Pack>,
}

/// A pack that Kael installed itself (`kael ext install`).
#[derive(Debug, Clone, PartialEq)]
pub struct Pack {
    pub version: String,
    pub files: Files,
    /// Its files that are not as they were installed.
    pub changed: Vec<String>,
}

impl Listed {
    pub fn by(&self, provider: Provider) -> Option<&Held> {
        self.held.iter().find(|held| held.provider == provider)
    }

    /// Whether something of it waits for the person. One that they turned off themselves
    /// doesn't, though they can still say yes to it.
    pub fn needs_you(&self) -> bool {
        self.held.iter().any(|held| matches!(held.state, State::NeedsYes(_)) || held.can_have_a_yes() && held.state != State::Off)
    }

    /// Whether the person can say yes to it in Kael.
    pub fn can_have_a_yes(&self) -> bool {
        self.held.iter().any(Held::can_have_a_yes)
    }
}
