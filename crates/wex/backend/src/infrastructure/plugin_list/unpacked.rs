//! A plugin that is only a folder yet: what a provider would have of it once it is installed.

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::copies::made;
use super::left_out::without;
use super::parts::{self, Manifest};
use super::{Files, Whole};
use crate::infrastructure::mcp_list::Provider;

/// The time that is given to look at all of it.
const PATIENCE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq)]
pub struct Unpacked {
    /// What the plugin calls itself, when it does.
    pub own_name: Option<String>,
    pub description: String,
    pub version: String,
    pub files: Files,
    /// See [`super::Held::without`].
    pub without: Vec<String>,
    /// The provider would find nothing to use in it.
    pub is_nothing: bool,
    /// The plugins it can't work without, and the settings that it asks for.
    pub needs: Vec<String>,
    pub asks_for: Vec<String>,
    /// It is off until the person turns it on.
    pub starts_off: bool,
    /// Why the provider would load nothing of it.
    pub refused: Option<&'static str>,
}

impl Unpacked {
    /// The plugin in `folder`, with what its marketplace says of it. Codex copies no links, and clears away
    /// what a plugin has in the folder for the skills that it makes of commands.
    /// FOUND with codex 0.150.0 and 0.180.0 (2026-12-26).
    pub(in crate::infrastructure) fn read(folder: &Path, entry: &Value, provider: Provider) -> Self {
        let own = Manifest::of(folder, provider);
        let own_name = own.name.clone();
        let mut manifest = if provider == Provider::Codex { own.or_from(entry) } else { own.with(Some(entry)) };
        let end = Instant::now() + PATIENCE;
        let with_links = (provider == Provider::Codex).then(|| parts::of(folder, &manifest, provider));
        manifest.loses_links = with_links.is_some();
        let mut files = Files { folder: folder.into(), parts: parts::of(folder, &manifest, provider), whole: Whole::of(manifest.says(), None) };
        files.look_at_all(end);
        let has_links = with_links.is_some_and(|linked| linked.count() > files.parts.count());
        let cleared = if provider == Provider::Codex { files.parts.without_skills_in(&made(Path::new(""))) } else { 0 };
        let mut left = without(provider, &files, &manifest, end);
        left.parts.extend((cleared > 0).then(|| format!("{cleared} skill{}", if cleared == 1 { "" } else { "s" })));
        left.parts.extend(has_links.then(|| "what is a link".to_string()));
        Self {
            own_name,
            without: left.parts,
            is_nothing: left.is_all,
            needs: manifest.comes_with(entry),
            asks_for: manifest.asks_for(),
            refused: manifest.refused_by(provider),
            starts_off: manifest.starts_off,
            description: manifest.description,
            version: manifest.version,
            files,
        }
    }

    /// The plugin in `folder`, made for Claude Code, as Antigravity turns it into one of its own: with
    /// what it starts, but without what only its marketplace says.
    /// <https://antigravity.google/docs/migration/claude-code/>
    pub(in crate::infrastructure) fn made_into_antigravitys(folder: &Path) -> Self {
        let mut claudes = Self::read(folder, &Value::Null, Provider::Claude);
        claudes.files.parts.unread.extend(parts::agents_that_bring_more(folder, &Manifest::of(folder, Provider::Claude), Provider::Claude));
        let mut without = without(Provider::Antigravity, &claudes.files, &Manifest::default(), Instant::now() + PATIENCE).parts;
        let is_theme = |other: &parts::Other| other.kind == parts::THEMES;
        without.extend(claudes.files.parts.others.iter().filter(|other| is_theme(other)).map(|other| other.kind.to_string()));
        claudes.files.parts.others.retain(|other| !is_theme(other));
        let is_nothing = !without.is_empty() && claudes.files.parts.are_nothing_to(Provider::Antigravity);
        Self { without, is_nothing, needs: Vec::new(), ..claudes }
    }

    /// What the manifest of the plugin in `folder` says of its name and its version.
    pub(in crate::infrastructure) fn name_and_version(folder: &Path, provider: Provider) -> (String, String) {
        let manifest = Manifest::of(folder, provider);
        (manifest.name_in(folder), manifest.version)
    }

    /// The plugins that the one in `folder` says that it needs in Claude Code.
    pub(in crate::infrastructure) fn needs_of(folder: &Path) -> Vec<String> {
        Manifest::of(folder, Provider::Claude).needs().into_iter().map(|(id, _)| id).collect()
    }

    pub(in crate::infrastructure) fn description_in(folder: &Path, provider: Provider) -> String {
        Manifest::of(folder, provider).description
    }

    /// Whether there is a plugin in `folder`: a manifest, or a part of one.
    pub(in crate::infrastructure) fn is_in(folder: &Path) -> bool {
        let parts = ["skills", "commands", "agents", "hooks", ".mcp.json", "SKILL.md"];
        Provider::ALL.into_iter().any(|provider| Manifest::of(folder, provider).is_there) || parts.iter().any(|part| folder.join(part).exists())
    }
}
