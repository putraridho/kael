//! Finding, adding and deleting a plugin for `/plugins`.
//!
//! A plugin is downloaded first, so that the person can read all that it runs, and then each
//! AI's own command installs it: it works outside Kael too, and Kael keeps no list of its own. The
//! person's yes is kept before that and only for what they read, so that a copy that came out
//! different stays off (see [`super::plugin_hold`]). Nothing of a plugin is run here.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::mcp_list::{Place, Provider};
use super::plugin_list::{mark_of, Held, Listed, Unpacked};

mod along;
mod change;
mod download;
mod kaels;
mod look;
mod marketplaces;
mod others;
mod own_command;
mod switch;
mod update;
#[cfg(test)]
mod tests;

pub use super::mcp_health_check::Stop;
pub use change::{add, can_be_another, delete, is_the_same, keeps};
pub use change::unreadable;
pub use download::Repo;
pub use kaels::{places, NAME as KAELS};
use download::Download;
pub use look::{folder_there, is_a_place, is_another_link, look_in, needed_by, read_again, read_offer, Found, ADDED, WHICH_LINKS};
pub use marketplaces::{all, Marketplaces};
pub use switch::{is_on, stays_as_it_is, turn};
pub use update::{is_the_one, read_newest, stays_at_its_version, update, ToUpdate, Update};

/// The AIs whose plugins Kael adds and deletes, through their own commands.
pub const ADDS_TO: [Provider; 4] = Provider::ALL;
/// Those that install a plugin only from a marketplace. The others take a repository or a folder.
pub const FROM_MARKETPLACES: [Provider; 2] = [Provider::Claude, Provider::Codex];
/// Antigravity's own manifest: a plugin without one is made for another AI.
const ANTIGRAVITYS: [&str; 2] = [".antigravity-plugin/plugin.json", "plugin.json"];

/// Where a marketplace is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    Repo(Repo),
    /// A folder of this computer.
    Folder(PathBuf),
    /// One that only this AI knows, and gets by itself.
    OnlyIn(Provider),
}

/// The plugins that a marketplace offers.
#[derive(Debug, Clone)]
pub struct Marketplace {
    pub name: String,
    pub origin: Origin,
    pub offers: Vec<Offer>,
}

/// Where the files of a plugin are.
#[derive(Debug, Clone, PartialEq)]
enum Source {
    Folder(PathBuf),
    Repo { repo: Repo, folder: Option<String> },
    /// Kael can't read it before it is installed, and why.
    Unseen(String),
}

/// A plugin that is not read yet.
#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    pub name: String,
    pub description: String,
    pub marketplace: String,
    origin: Origin,
    /// What the marketplace says of it.
    entry: Value,
    source: Source,
    /// The AIs that can read the marketplace and this kind of source.
    takers: Vec<Provider>,
}

impl Offer {
    pub fn id(&self) -> String {
        format!("{}@{}", self.name, self.marketplace)
    }

    /// Whether this AI can read its marketplace and get it from there.
    pub fn is_for(&self, provider: Provider) -> bool {
        self.takers.contains(&provider)
    }

    /// Where its marketplace is, or the plugin where Kael puts it into one of its own, as the person
    /// would write it: a marketplace can call itself anything. `None` where only an AI knows.
    pub fn place(&self) -> Option<String> {
        match (&self.origin, &self.source) {
            (Origin::Folder(own), Source::Repo { repo, folder }) if own.as_os_str().is_empty() => Some(shown(repo, folder.as_deref())),
            (Origin::Folder(own), Source::Folder(folder)) if own.as_os_str().is_empty() => Some(folder.display().to_string()),
            (_, Source::Repo { repo, folder }) if self.marketplace == kaels::NAME => Some(shown(repo, folder.as_deref())),
            (origin, _) => origin.shown(),
        }
    }

    /// The repository that its files come from, where its marketplace is somewhere else.
    pub fn files_from(&self) -> Option<String> {
        let Source::Repo { repo, folder } = &self.source else { return None };
        let is_there = self.marketplace == kaels::NAME || matches!(&self.origin, Origin::Folder(own) if own.as_os_str().is_empty()) || matches!(&self.origin, Origin::Repo(its) if Repo { at: None, ..its.clone() }.is(&Repo { at: None, ..repo.clone() }));
        (!is_there).then(|| shown(repo, folder.as_deref()))
    }
}

fn shown(repo: &Repo, folder: Option<&str>) -> String {
    folder.iter().fold(repo.shown(), |shown, folder| format!("{shown}, {folder}"))
}

/// A plugin that was read, and can be added as it is.
#[derive(Debug, Clone)]
pub struct ToAdd {
    pub offer: Offer,
    /// What each AI would have of it, or why it can't take it.
    pub of: Vec<(Provider, Result<Unpacked, String>)>,
    /// What Grok would have of it, which uses what is added to Claude Code, where it would start
    /// something else than Claude Code does.
    pub groks: Option<Unpacked>,
    /// What else there is to know before the yes, each a sentence, and of which AI where it is of one.
    notes: Vec<(Option<Provider>, String)>,
    folder: PathBuf,
    /// That of its files as they were when it was read; `None` when they can't all be read.
    mark: Option<String>,
    /// It is in no marketplace, so Kael puts it in one of its own.
    is_bare: bool,
    /// Keeps the files there.
    _files: Arc<Vec<Download>>,
}

impl ToAdd {
    /// What else there is to know before the yes where the person has `providers`, each a sentence.
    pub fn notes(&self, providers: &[Provider]) -> Vec<String> {
        let other_name = |provider: Provider| self.of.iter().find(|(of, _)| *of == provider).filter(|_| providers.contains(&provider))?.1.as_ref().ok()?.own_name.clone().filter(|own| *own != self.offer.name);
        let names = match (other_name(Provider::Antigravity), other_name(Provider::Grok)) {
            (Some(one), Some(other)) if one == other => vec![format!("In Antigravity and Grok it is called {one}.")],
            (one, other) => [("Antigravity", one), ("Grok", other)].into_iter().filter_map(|(name, own)| Some(format!("In {name} it is called {}.", own?))).collect(),
        };
        let is_there = |of: &Option<Provider>| of.is_none_or(|of| providers.contains(&of));
        names.into_iter().chain(self.notes.iter().filter(|(of, _)| is_there(of)).map(|(_, note)| note.clone())).collect()
    }

    pub fn note(&mut self, of: Option<Provider>, note: String) {
        self.notes.push((of, note));
    }

    /// The AIs that can take it.
    pub fn takers(&self) -> impl Iterator<Item = Provider> + '_ {
        self.of.iter().filter(|(_, of)| of.is_ok()).map(|(provider, _)| *provider)
    }

    /// A mark of it with all its files and what its marketplace says of it: another one once anything
    /// of that changes.
    pub fn version(&self) -> String {
        format!("{} {:?} {:?} {:?} {}", self.offer.id(), self.offer.origin, self.offer.source, self.mark, self.offer.entry)
    }

    /// Whether one of the AIs has it already in `listed`, by what that AI calls it.
    pub fn is_in(&self, listed: &Listed) -> bool {
        listed.place == Place::Everywhere && listed.held.iter().any(|held| self.is_called_as(held))
    }

    /// Whether the AI of `held` calls it that.
    pub fn is_called_as(&self, held: &Held) -> bool {
        held.id == self.offer.id() || !held.through_claude && held.id == self.id_in(held.provider)
    }

    /// Whether its files are still the ones that the person read.
    fn is_as_read(&self) -> bool {
        self.mark.is_some() && mark(&self.folder) == self.mark
    }

    /// What `provider` calls it.
    fn id_in(&self, provider: Provider) -> String {
        let own_name = || self.of(provider).ok().and_then(|of| of.own_name.clone()).unwrap_or_else(|| self.offer.name.clone());
        if FROM_MARKETPLACES.contains(&provider) { self.offer.id() } else { own_name() }
    }

    fn of(&self, provider: Provider) -> Result<&Unpacked, String> {
        let (_, of) = self.of.iter().find(|(of, _)| *of == provider).ok_or("Kael can't add it there")?;
        of.as_ref().map_err(Clone::clone)
    }
}

const STOPPED: &str = "you stopped it";
/// Why Kael changes nothing in Grok where that has the plugin through Claude Code.
const GOES_WITH_CLAUDES: &str = "it uses Claude Code's, so it goes with that one";
/// What is said when the files of a plugin are others now than the ones that the person read.
pub const CHANGED_SINCE: &str = "its files changed since you read them";
/// The time that is given to look at all of a plugin, or to compare it.
const PATIENCE: Duration = Duration::from_secs(10);

fn mark(folder: &Path) -> Option<String> {
    mark_of(folder, Instant::now() + PATIENCE)
}

/// Whether the plugin in `folder` was made for Antigravity.
fn is_antigravitys(folder: &Path) -> bool {
    ANTIGRAVITYS.iter().any(|file| folder.join(file).is_file())
}

/// The path of a file or folder below another one, by its words alone.
fn is_below(path: &Path) -> bool {
    use std::path::Component;
    path.components().all(|part| matches!(part, Component::Normal(_) | Component::CurDir))
}

/// Whether Claude Code and Codex can have a plugin or a marketplace of this name.
/// <https://code.claude.com/docs/en/plugins/marketplace-reference.md>
fn is_a_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric()) && name.len() <= 100 && !name.contains("..") && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}
