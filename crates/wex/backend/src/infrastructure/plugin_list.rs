//! Every plugin that a provider has, as `/plugins` lists it: one [`Listed`] for each name in one
//! place, with every provider that has it there, what the plugin holds and which of that the
//! provider leaves out. Only reads files: nothing of a plugin is started, and no provider is run.

use std::path::PathBuf;

use super::mcp_list::{Place, Provider};

mod market;
mod parts;
mod read;
#[cfg(test)]
mod tests;

pub use parts::{Hook, Other, Parts, Server};
pub use read::{read, Read, Sources};

/// How a plugin stands with a provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    On,
    /// It is there, and nothing that Kael can read says whether it is on.
    Installed,
    Off,
    /// It, or a part of it, waits for the person: what for, and what to do.
    NeedsYes(String),
    /// It is on, and something else goes before it: what does.
    Unused(String),
    /// It can't work as it is.
    Broken(String),
}

/// A provider's copy of a plugin.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub provider: Provider,
    pub state: State,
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
    /// It comes from a marketplace that is a folder of this computer, so the person can have
    /// written it, with keys of theirs in it.
    pub is_from_here: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Files {
    pub folder: PathBuf,
    pub parts: Parts,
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

    pub fn needs_you(&self) -> bool {
        self.held.iter().any(|held| matches!(held.state, State::NeedsYes(_)))
    }
}
