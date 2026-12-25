//! What the person said yes to in a plugin, kept in their Kael folder: all that it ran at the
//! time, so that it waits again once that changes.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use kael_shared::infrastructure::project_folders::in_main_repository;
use kael_shared::infrastructure::settings_file;
use serde_json::Value;

use super::Files;
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::{folders_of_the_repository, real_dir};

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
    pub given_for: For,
}

impl Yes {
    /// The plugin with all that it runs: another one once that changes.
    pub fn version(&self) -> String {
        format!("{}\t{}", self.key, self.mark)
    }
}

/// What became of a yes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Answer {
    Never,
    Yes(Yes),
    /// It was for something else.
    Changed,
}

/// Each yes ever given, so that two copies of a plugin, or two branches of a project, each keep
/// theirs.
type Given = BTreeSet<(String, String)>;

/// The yeses that count in a project.
#[derive(Debug, Clone, Default)]
pub struct Yeses {
    given: Given,
    /// The project's folder, that of its repository. A yes given in the repository holds in its
    /// worktrees too, where Kael's workers run.
    folders: Vec<String>,
    /// The folder that is worked in, for a plugin that lies in it: the same one below another
    /// folder of the repository has files of its own.
    here: Vec<String>,
}

fn key(at: &str, provider: Provider, id: &str) -> String {
    format!("{at}\t{}\t{}", provider.name(), Value::from(id))
}

fn read(text: &str) -> Given {
    text.lines().filter_map(|line| line.rsplit_once('\t')).map(|(key, mark)| (key.to_string(), mark.to_string())).collect()
}

/// `folder` as the file has it, and the one in the main repository that it is a copy of.
fn spelled(folder: Option<PathBuf>) -> Vec<String> {
    let main = folder.as_deref().and_then(in_main_repository);
    let plain = |folder: PathBuf| folder.to_str().filter(|folder| !folder.contains(['\t', '\n', '\r'])).map(str::to_string);
    folder.into_iter().chain(main).filter_map(plain).collect()
}

impl Yeses {
    pub fn of(user: Option<&Path>, dir: &Path) -> Self {
        let given = user.and_then(|user| std::fs::read_to_string(file(user)).ok()).map(|text| read(&text)).unwrap_or_default();
        Self { given, folders: spelled(folders_of_the_repository(dir).pop()), here: spelled(Some(real_dir(dir))) }
    }

    /// Where a yes to the plugin can be kept. One that is a folder of the project itself has no
    /// marketplace in its id, or `skills-dir`.
    fn places(&self, given_for: For, id: &str) -> impl Iterator<Item = &str> {
        let lies_here = !id.contains('@') || id.ends_with("@skills-dir");
        let (folders, everywhere) = match given_for {
            For::ThisProject => (if lies_here { &self.here } else { &self.folders }.as_slice(), None),
            For::Everywhere => (&[][..], Some(EVERYWHERE)),
        };
        folders.iter().map(String::as_str).chain(everywhere)
    }

    pub(super) fn answer(&self, given_for: For, provider: Provider, id: &str, files: Option<&Files>) -> Answer {
        let keys: Vec<String> = self.places(given_for, id).map(|at| key(at, provider, id)).collect();
        let mark = files.filter(|files| files.parts.unread.is_empty()).map(|files| files.parts.mark());
        let to_this = mark.and_then(|mark| keys.iter().map(|key| (key.clone(), mark.clone())).find(|yes| self.given.contains(yes)));
        match to_this {
            Some((key, mark)) => Answer::Yes(Yes { key, mark, given_for }),
            None if self.given.iter().any(|(known, _)| keys.contains(known)) => Answer::Changed,
            None => Answer::Never,
        }
    }

    /// The yes to a plugin with these files; `None` when it can't be told what it runs, or the
    /// folder's name cannot be kept.
    pub fn to(&self, given_for: For, provider: Provider, id: &str, files: Option<&Files>) -> Option<Yes> {
        let parts = &files?.parts;
        let at = self.places(given_for, id).next()?;
        parts.unread.is_empty().then(|| Yes { key: key(at, provider, id), mark: parts.mark(), given_for })
    }

    /// The ids of the provider's plugins that ever got a yes that counts here.
    pub fn ids(&self, provider: Provider) -> BTreeSet<String> {
        let places = || self.folders.iter().chain(&self.here).map(String::as_str).chain([EVERYWHERE]);
        let id_in = |known: &String| places().find_map(|at| serde_json::from_str(known.strip_prefix(at)?.strip_prefix('\t')?.strip_prefix(provider.name())?.strip_prefix('\t')?).ok());
        self.given.iter().filter_map(|(known, _)| id_in(known)).collect()
    }
}

/// Change the yeses, also while another Kael does.
fn change(user: &Path, edit: impl FnOnce(&mut Given)) -> Result<(), String> {
    settings_file::update(&file(user), true, |text| {
        let mut given = read(text);
        edit(&mut given);
        Ok(given.iter().map(|(key, mark)| format!("{key}\t{mark}\n")).collect())
    })
}

pub fn keep(user: &Path, yes: &Yes) -> Result<(), String> {
    change(user, |given| given.extend([(yes.key.clone(), yes.mark.clone())]))
}

/// Take back every yes to the plugin of `yes`, also those to what it ran before.
pub fn take_back(user: &Path, yes: &Yes) -> Result<(), String> {
    change(user, |given| given.retain(|(key, _)| *key != yes.key))
}
