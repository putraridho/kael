//! A plugin that is only a folder yet: what a provider would have of it once it is installed.

use std::path::Path;

use serde_json::Value;

use super::left_out::without;
use super::parts::{self, Manifest};
use super::Files;
use crate::infrastructure::mcp_list::Provider;

#[derive(Debug, Clone, PartialEq)]
pub struct Unpacked {
    /// What the plugin calls itself, when it does.
    pub own_name: Option<String>,
    pub description: String,
    pub version: String,
    pub files: Files,
    /// See [`super::Held::without`].
    pub without: Vec<String>,
    /// The plugins it can't work without, and the settings that it asks for.
    pub needs: Vec<String>,
    pub asks_for: Vec<String>,
}

impl Unpacked {
    /// The plugin in `folder`, with what its marketplace says of it. A plugin without a manifest
    /// has that as its manifest.
    /// FOUND with codex 0.180.0 (2026-12-25): next to a manifest, Codex leaves it out.
    pub(in crate::infrastructure) fn read(folder: &Path, entry: &Value, provider: Provider) -> Self {
        let own = Manifest::of(folder, provider);
        let own_name = own.name.clone();
        let manifest = match provider {
            Provider::Codex if own.is_there() => own,
            Provider::Codex => Manifest::from(entry.clone()),
            _ => own.with(Some(entry), folder),
        };
        let files = Files { folder: folder.into(), parts: parts::of(folder, &manifest, provider) };
        Self { own_name, without: without(provider, &files, &manifest), needs: manifest.needs(), asks_for: manifest.asks_for(), description: manifest.description, version: manifest.version, files }
    }

    /// A mark of all that it runs.
    pub(in crate::infrastructure) fn version_of_all(&self) -> String {
        self.files.parts.mark()
    }

    /// Whether there is a plugin in `folder`: a manifest, or a part of one.
    pub(in crate::infrastructure) fn is_in(folder: &Path) -> bool {
        let parts = ["skills", "commands", "agents", "hooks", ".mcp.json", "SKILL.md"];
        Provider::ALL.into_iter().any(|provider| Manifest::of(folder, provider).is_there()) || parts.iter().any(|part| folder.join(part).exists())
    }
}
