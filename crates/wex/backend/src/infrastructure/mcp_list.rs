//! Every MCP server that a provider has, as `/mcp` lists it: one [`Listed`] for each name in one
//! place, with every provider that holds it there, the file it is written in and how that
//! provider sees it. Must not start a server; [`super::mcp_health_check::check_listed`] asks the
//! providers.

use std::path::{Path, PathBuf};

use super::mcp_change::files::by_hand;
use super::mcp_project_servers::{folders_of_the_repository, real_dir};
use super::mcp_server::McpHealth;

mod read;
#[cfg(test)]
mod tests;

pub use read::{a_plugin_brings, read, read_without_plugins, Read};

/// A provider that takes MCP servers, in the order they are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Provider {
    Claude,
    Codex,
    Antigravity,
    Grok,
}

impl Provider {
    pub const ALL: [Self; 4] = [Self::Claude, Self::Codex, Self::Antigravity, Self::Grok];

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Antigravity => "antigravity",
            Self::Grok => "grok",
        }
    }

    /// The provider that the person calls `word`: by its name or its command.
    pub fn named(word: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|provider| provider.name() == word || provider.command().1 == word)
    }

    /// The file in a project that it reads servers from. It is shared in git.
    pub fn project_file(self) -> &'static str {
        match self {
            Self::Claude => ".mcp.json",
            Self::Codex => ".codex/config.toml",
            Self::Antigravity => ".agents/mcp_config.json",
            Self::Grok => ".grok/config.toml",
        }
    }

    /// The variable that names its command, and the command without it.
    pub fn command(self) -> (&'static str, &'static str) {
        match self {
            Self::Claude => ("CLAUDE_BIN", "claude"),
            Self::Codex => ("CODEX_BIN", "codex"),
            Self::Antigravity => ("AGY_BIN", "agy"),
            Self::Grok => ("GROK_BIN", "grok"),
        }
    }
}

/// Where a server works.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    /// In every project of the person.
    Everywhere,
    /// Only in this one.
    Project,
    /// Brought by something else, which is where it is turned off.
    Plugin,
    ClaudeAi,
    Kael,
}

impl Place {
    /// Whether it is written in a settings file that the person or the project keeps.
    pub fn is_a_file(self) -> bool {
        matches!(self, Self::Everywhere | Self::Project)
    }
}

/// A provider's entry for a server.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub provider: Provider,
    /// The file it is written in; `None` for one that no file of the person's holds.
    pub file: Option<PathBuf>,
    /// Its command or address, with what looks like a key hidden.
    pub target: String,
    /// It is reached over the network, where a sign-in may be needed.
    pub remote: bool,
    pub health: McpHealth,
    /// The names of its environment values and headers, which can be keys.
    pub values: Vec<String>,
    /// Why the provider goes without it, though it is there.
    pub hidden: Option<&'static str>,
}

impl Held {
    /// Kael keeps its plugin off, as while it waits for a yes.
    pub fn is_of_a_plugin_that_is_off(&self) -> bool {
        self.hidden == Some(read::OF_ONE_THAT_IS_OFF)
    }
}

/// A server in one place.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub name: String,
    pub place: Place,
    /// In the order of [`Provider::ALL`], one for each provider.
    pub held: Vec<Held>,
    /// What brings it, where that is a plugin.
    pub brought: Option<Brought>,
}

/// The plugin that brings a server. The name of the row can't be taken apart to know it: each of the two
/// can have a `:` in it, and Claude Code can call the plugin something else than `/plugins`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Brought {
    /// The plugin's name, as `/plugins` lists it.
    pub plugin: String,
    /// The server's own name in it.
    pub server: String,
}

impl Listed {
    pub fn by(&self, provider: Provider) -> Option<&Held> {
        self.held.iter().find(|held| held.provider == provider)
    }

    /// What `provider` calls it: only Claude Code puts the plugin before the name.
    /// FOUND with codex 0.180.0 (2026-12-26).
    pub fn name_in(&self, provider: Provider) -> &str {
        if provider == Provider::Claude { &self.name } else { self.own_name() }
    }

    /// Its name without that of the plugin that brings it.
    pub fn own_name(&self) -> &str {
        self.brought.as_ref().map_or(&self.name, |brought| &brought.server)
    }

    /// What most needs the person of what its providers say; off only where it is off in all.
    pub fn health(&self) -> &McpHealth {
        self.held.iter().filter(|held| held.hidden.is_none()).map(|held| &held.health).max_by_key(|h| (**h != McpHealth::Disabled, h.urgency())).unwrap_or(&McpHealth::Unknown)
    }

    /// The command or address of the first provider that has it.
    pub fn target(&self) -> &str {
        self.held.first().map_or("", |held| &held.target)
    }

    /// The providers that can sign in to it.
    pub fn logins(&self) -> Vec<Provider> {
        let can = |held: &&Held| held.remote && held.hidden.is_none() && matches!(held.provider, Provider::Claude | Provider::Codex) && held.health != McpHealth::NeedsApproval;
        if self.place == Place::ClaudeAi { Vec::new() } else { self.held.iter().filter(can).map(|held| held.provider).collect() }
    }

    /// Whether Kael can take `held` out of the file it is in: one of the person's, or the
    /// project's in `dir` or a folder above it in the same repository, unless it has what Kael
    /// can't keep.
    pub fn can_remove(&self, held: &Held, dir: &Path) -> bool {
        let Some(file) = held.file.as_deref().filter(|_| self.place.is_a_file()) else { return false };
        let project = held.provider.project_file();
        let shared = self.place == Place::Project && file.ends_with(project);
        let near = || std::iter::once(dir.to_path_buf()).chain(folders_of_the_repository(dir)).any(|folder| folder.join(project) == file);
        (!shared || near()) && by_hand(held.provider, file, !shared).is_none()
    }
}

/// What a provider said when it was asked about its servers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Of { provider: Provider, name: String, place: Place, health: McpHealth },
    /// It could not say, or not of all of them.
    None { provider: Provider, why: String },
    /// It answered, and has no server of this name any more.
    Gone { provider: Provider, name: String, place: Place },
}

const GONE: &str = "Claude doesn't list it any more. It was probably removed on claude.ai";
const PLUGINS_GONE: &str = "Claude leaves it out, as it does with one that is the same as another, lacks a setting or isn't allowed";

/// Put `answer` where it was awaited. A server that waits for a yes or is off was not asked about.
pub fn take_in(list: &mut [Listed], answer: &Answer) {
    let (from, health, only) = match answer {
        Answer::Of { provider, name, place, health } => (*provider, health.clone(), Some((name, *place))),
        Answer::Gone { provider, name, place } => (*provider, McpHealth::Unknown, Some((name, *place))),
        Answer::None { provider, .. } => (*provider, McpHealth::Unknown, None),
    };
    let about = |listed: &&mut Listed| only.is_none_or(|(name, place)| listed.name == *name && listed.place == place);
    let is_a_plugins = matches!(answer, Answer::Gone { place: Place::Plugin, .. });
    let held = list.iter_mut().filter(about).flat_map(|listed| &mut listed.held);
    for held in held.filter(|held| held.provider == from && held.health == McpHealth::Checking) {
        held.health = health.clone();
        if matches!(answer, Answer::Gone { .. }) {
            held.hidden = held.hidden.or(Some(if is_a_plugins { PLUGINS_GONE } else { GONE }));
        }
    }
}

/// `file` as the person would write it: from `dir`, or from their home folder.
pub fn shown_file(file: &Path, dir: &Path, home: Option<&Path>) -> String {
    let inside = |folder: &Path| file.strip_prefix(folder).or_else(|_| file.strip_prefix(real_dir(folder))).map(Path::to_path_buf).ok();
    match (inside(dir), home.and_then(inside)) {
        (Some(inside), _) => inside.display().to_string().replace('\\', "/"),
        (_, Some(inside)) => format!("~/{}", inside.display().to_string().replace('\\', "/")),
        _ => file.display().to_string(),
    }
}
