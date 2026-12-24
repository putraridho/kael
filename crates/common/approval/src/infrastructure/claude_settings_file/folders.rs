//! Which folders besides its own a project's turns may use. A folder in a settings file counts by
//! itself only in one the person wrote; any other waits for their yes. Kael keeps, for each
//! project, the folders that got one and the entries it saw in a file that was not the person's:
//! those go on waiting when the file later looks like theirs (`git init` on an unpacked project, an
//! answer that Kael saved in it).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use kael_shared::application::host::Host;
use kael_shared::infrastructure::project_folders::{in_main_repository, real};
use serde_json::{json, Value};

use crate::domain::listing::WaitingFolder;
use crate::domain::settings_document::SettingsError;

/// The folder in the state folder with a file for each project.
const KEPT_DIR: &str = "project-folders";

#[derive(Default)]
struct Kept {
    /// Folders the person said yes to, with links resolved.
    given: BTreeSet<String>,
    /// `file<TAB>entry` of files that came with the project, and the same with the folder that the
    /// entry means.
    brought: BTreeSet<String>,
    /// Folders that had a yes, or were the person's own, and that they took away.
    taken: BTreeSet<String>,
}

fn kept_file(host: &dyn Host, project: &Path) -> Option<PathBuf> {
    let name = kael_shared::domain::sha256::hex(real(project).as_os_str().as_encoded_bytes());
    Some(host.state_dir()?.join(KEPT_DIR).join(format!("{}.json", &name[..32])))
}

impl Kept {
    fn read(host: &dyn Host, project: &Path) -> Self {
        let text = kept_file(host, project).and_then(|file| host.read_text(&file).ok()).unwrap_or_default();
        let kept: Value = serde_json::from_str(&text).unwrap_or_default();
        let list = |name: &str| kept[name].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
        Self { given: list("given"), brought: list("brought"), taken: list("taken") }
    }

    fn write(&self, host: &dyn Host, project: &Path) -> Result<(), SettingsError> {
        let file = kept_file(host, project).ok_or_else(|| SettingsError("there is no state folder to keep it in".into()))?;
        let text = json!({ "project": real(project).to_string_lossy(), "given": self.given, "brought": self.brought, "taken": self.taken }).to_string();
        host.write_private(&file, &text).map_err(|e| SettingsError(format!("{}: cannot write it ({e})", file.display())))
    }

    /// Whether `folder` got a yes. One that has become a link to another place is not the folder
    /// the yes was to, and never comes here: `folder` has its links resolved.
    fn gives(&self, folder: &Path) -> bool {
        folder.to_str().is_some_and(|folder| self.given.contains(folder))
    }
}

/// Whose a settings file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whose {
    Persons,
    Projects,
    /// Git gave no answer: nothing in it counts for now, and nothing is kept of that.
    Unknown,
}

/// A settings file that names folders.
pub struct Named<'a> {
    /// The project whose turns would use them, and whose yes counts.
    pub project: &'a Path,
    /// The folder that has the file, which `file` starts from.
    pub holder: &'a Path,
    pub file: &'static str,
    pub entries: Vec<String>,
}

/// What becomes of the folders of a [`Named`] file.
#[derive(Debug, Default)]
pub struct Settled {
    /// The person's own entries, as they are.
    pub own: Vec<String>,
    /// Those of the project's that got a yes.
    pub given: Vec<PathBuf>,
    pub waiting: Vec<WaitingFolder>,
}

/// `whose` the file is now is asked only when that matters. `resolve` gives the folder an entry
/// means, if there is one. A yes in a repository holds in its worktrees.
pub fn settle(host: &dyn Host, named: Named<'_>, whose: impl FnOnce() -> Whose, resolve: impl Fn(&str) -> Option<PathBuf>) -> Settled {
    let mut settled = Settled::default();
    if named.entries.is_empty() {
        return settled;
    }
    let entries: Vec<(String, Option<PathBuf>)> = named.entries.into_iter().map(|entry| (resolve(&entry).map(|folder| real(&folder)), entry)).map(|(folder, entry)| (entry, folder)).collect();
    let marks = |(entry, folder): &(String, Option<PathBuf>)| [Some(entry.as_str()), folder.as_ref().and_then(|f| f.to_str())].into_iter().flatten().map(|name| format!("{}\t{name}", named.file)).collect::<Vec<_>>();
    let mut there = Kept::read(host, named.holder);
    let mut waits: Vec<bool> = entries.iter().map(|entry| marks(entry).iter().any(|mark| there.brought.contains(mark))).collect();
    if waits.contains(&false) {
        let whose = whose();
        if whose != Whose::Persons {
            waits.fill(true);
        }
        if whose == Whose::Projects {
            there.brought.extend(entries.iter().flat_map(marks));
            let _ = there.write(host, named.holder);
        }
    }
    let (kept, project) = (Kept::read(host, named.project), real(named.project));
    let main = in_main_repository(&project).map(|main| Kept::read(host, &main)).unwrap_or_default();
    for ((entry, folder), waits) in entries.into_iter().zip(waits) {
        match folder {
            _ if !waits => settled.own.push(entry),
            Some(folder) if kept.gives(&folder) || main.gives(&folder) => settled.given.push(folder),
            Some(folder) if is_plainly_inside(&folder, &project) => {}
            folder => settled.waiting.push(WaitingFolder { entry, folder, file: named.file }),
        }
    }
    settled
}

/// Whether the model may use `folder` anyway, as a part of the project: not one below a hidden
/// folder (`.git`, `.codex`), which a provider can keep from it.
fn is_plainly_inside(folder: &Path, project: &Path) -> bool {
    folder.strip_prefix(project).is_ok_and(|below| !below.components().any(|part| part.as_os_str().to_string_lossy().starts_with('.')))
}

/// The folders that got a yes for `project` and are still there.
pub(super) fn given(host: &dyn Host, project: &Path) -> Vec<PathBuf> {
    Kept::read(host, project).given.into_iter().map(PathBuf::from).filter(|folder| folder.canonicalize().is_ok_and(|now| real(&now) == *folder)).collect()
}

/// The folders the person took away.
pub(super) fn taken_back(host: &dyn Host, project: &Path) -> Vec<PathBuf> {
    Kept::read(host, project).taken.into_iter().map(PathBuf::from).collect()
}

fn name_of(folder: &Path) -> Result<&str, SettingsError> {
    folder.to_str().ok_or_else(|| SettingsError(format!("{}: its name cannot be saved", folder.display())))
}

/// Keep the yes to `folder`. False when it had one.
pub(super) fn give(host: &dyn Host, project: &Path, folder: &Path) -> Result<bool, SettingsError> {
    let mut kept = Kept::read(host, project);
    let new = kept.given.insert(name_of(folder)?.to_string());
    if kept.taken.remove(name_of(folder)?) || new {
        kept.write(host, project)?;
    }
    Ok(new)
}

/// Take the yes to `folder` back, in the repository of a worktree too. False when it had none;
/// `was_own`: it was in the person's own settings.
pub(super) fn take(host: &dyn Host, project: &Path, folder: &Path, was_own: bool) -> Result<bool, SettingsError> {
    let main = in_main_repository(&real(project));
    let mut had_one = false;
    for project in std::iter::once(project).chain(main.as_deref()) {
        let mut kept = Kept::read(host, project);
        let had = kept.given.remove(name_of(folder)?);
        if had || was_own {
            kept.taken.insert(name_of(folder)?.to_string());
            kept.write(host, project)?;
        }
        had_one |= had;
    }
    Ok(had_one)
}
