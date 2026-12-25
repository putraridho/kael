//! What the person said yes to in a plugin, kept in their Kael folder: all that it ran at the
//! time, so that it waits again once that changes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kael_shared::infrastructure::project_folders::in_main_repository;
use kael_shared::infrastructure::settings_file;
use serde_json::Value;

use super::Files;
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::folders_of_the_repository;

/// `where<TAB>provider<TAB>"id"<TAB>mark of what it runs`, a line for each yes. `where` is a
/// project's folder, or `*` for every project.
fn file(user: &Path) -> PathBuf {
    user.join("plugins-approved")
}

const EVERYWHERE: &str = "*";

/// Whether the yes to a plugin is for one project, because its files turn the plugin on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum For {
    ThisProject,
    Everywhere,
}

/// A yes to a plugin as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Yes {
    key: String,
    mark: String,
}

impl Yes {
    /// The plugin with all that it runs: another one once that changes.
    pub fn version(&self) -> String {
        format!("{}\t{}", self.key, self.mark)
    }
}

/// What became of a yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Answer {
    Never,
    Yes,
    /// It was for something else.
    Changed,
}

/// The yeses that count in a project.
#[derive(Debug, Clone, Default)]
pub struct Yeses {
    given: BTreeMap<String, String>,
    /// The project's folder, that of its repository. A yes given in the repository holds in its
    /// worktrees too, where Kael's workers run.
    folders: Vec<String>,
}

fn line(at: &str, provider: Provider, id: &str) -> String {
    format!("{at}\t{}\t{}", provider.name(), Value::from(id))
}

fn read(text: &str) -> BTreeMap<String, String> {
    text.lines().filter_map(|line| line.rsplit_once('\t')).map(|(key, mark)| (key.to_string(), mark.to_string())).collect()
}

impl Yeses {
    pub fn of(user: Option<&Path>, dir: &Path) -> Self {
        let root = folders_of_the_repository(dir).pop();
        let main = root.as_deref().and_then(in_main_repository);
        let spelled = |folder: PathBuf| folder.to_str().filter(|folder| !folder.contains(['\t', '\n', '\r'])).map(str::to_string);
        Self { given: user.and_then(|user| std::fs::read_to_string(file(user)).ok()).map(|text| read(&text)).unwrap_or_default(), folders: root.into_iter().chain(main).filter_map(spelled).collect() }
    }

    pub fn is_empty(&self) -> bool {
        self.given.is_empty()
    }

    fn places(&self, given_for: For) -> impl Iterator<Item = &str> {
        let (folders, everywhere) = match given_for {
            For::ThisProject => (self.folders.as_slice(), None),
            For::Everywhere => (&[][..], Some(EVERYWHERE)),
        };
        folders.iter().map(String::as_str).chain(everywhere)
    }

    pub(super) fn answer(&self, given_for: For, provider: Provider, id: &str, files: Option<&Files>) -> Answer {
        let given: Vec<&String> = self.places(given_for).filter_map(|at| self.given.get(&line(at, provider, id))).collect();
        let now = files.filter(|files| files.parts.unread.is_empty()).map(|files| files.parts.mark());
        match () {
            () if given.is_empty() => Answer::Never,
            () if given.iter().any(|mark| Some(*mark) == now.as_ref()) => Answer::Yes,
            () => Answer::Changed,
        }
    }

    /// The yes to a plugin with these files; `None` when it can't be told what it runs, or the
    /// folder's name cannot be kept.
    pub fn to(&self, given_for: For, provider: Provider, id: &str, files: Option<&Files>) -> Option<Yes> {
        let parts = &files?.parts;
        let at = self.places(given_for).next()?;
        parts.unread.is_empty().then(|| Yes { key: line(at, provider, id), mark: parts.mark() })
    }

    /// The ids of the provider's plugins that ever got a yes that counts here.
    pub fn ids(&self, provider: Provider) -> impl Iterator<Item = String> + '_ {
        let places = self.places(For::ThisProject).chain(self.places(For::Everywhere));
        places.flat_map(move |at| {
            let start = format!("{at}\t{}\t", provider.name());
            self.given.keys().filter_map(move |key| serde_json::from_str(key.strip_prefix(&start)?).ok())
        })
    }
}

/// Keep `yeses`, also while another Kael does.
pub fn keep(user: &Path, yeses: &[Yes]) -> Result<(), String> {
    settings_file::update(&file(user), true, |text| {
        let mut given = read(text);
        given.extend(yeses.iter().map(|yes| (yes.key.clone(), yes.mark.clone())));
        Ok(given.iter().map(|(key, mark)| format!("{key}\t{mark}\n")).collect())
    })
    .map_err(|why| format!("could not keep your yes: {why}"))
}
