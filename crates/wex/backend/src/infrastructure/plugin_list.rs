//! Every plugin that a provider has, as `/plugins` lists it: one [`Listed`] for each name in one
//! place, with every provider that has it there, what the plugin holds and which of that the
//! provider leaves out. Only reads files: nothing of a plugin is started, and no provider is run.

use std::path::{Path, PathBuf};

use super::mcp_list::{Place, Provider};

mod parts;
mod read;
#[cfg(test)]
mod tests;

pub use parts::{Command, Other, Parts};
pub use read::{read, Read, Sources};

/// How a plugin stands with a provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    On,
    /// It is there, and the provider doesn't say whether it is on.
    Installed,
    Off,
    /// It, or a part of it, waits for the person: what for, and what to do.
    NeedsYes(String),
    /// It can't work as it is.
    Broken(String),
}

/// A provider's copy of a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub provider: Provider,
    pub state: State,
    /// What the provider calls it: `name@marketplace` where it has one.
    pub id: String,
    /// The marketplace it came from.
    pub from: Option<String>,
    pub version: String,
    pub folder: Option<PathBuf>,
    /// The parts of it that this provider doesn't take, each in a few words.
    pub without: Vec<String>,
    /// Grok has no copy of its own: it loads Claude's.
    pub through_claude: bool,
}

/// A plugin in one place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub name: String,
    pub place: Place,
    pub description: String,
    /// What the first copy of it that can be read holds.
    pub parts: Parts,
    /// In the order of [`Provider::ALL`], at most one for each provider; none for a pack of
    /// Kael's own, which works with all of them.
    pub held: Vec<Held>,
    /// What Kael knows of its own pack.
    pub pack: Option<Pack>,
}

/// A pack that Kael installed itself (`kael ext install`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pack {
    pub version: String,
    pub folder: PathBuf,
    /// Its files that are not as they were installed.
    pub changed: Vec<String>,
}

impl Listed {
    pub fn by(&self, provider: Provider) -> Option<&Held> {
        self.held.iter().find(|held| held.provider == provider)
    }

    /// The first copy that needs the person.
    pub fn waiting(&self) -> Option<&Held> {
        self.held.iter().find(|held| matches!(held.state, State::NeedsYes(_)))
    }

    pub fn is_off(&self) -> bool {
        !self.held.is_empty() && self.held.iter().all(|held| held.state == State::Off)
    }
}

/// The folder of `folder` that `path` of a manifest names, unless it leads out of it.
fn inside(folder: &Path, path: &str) -> Option<PathBuf> {
    let plain = |part| matches!(part, std::path::Component::Normal(_) | std::path::Component::CurDir);
    let path = Path::new(path);
    path.components().all(plain).then(|| folder.join(path))
}
