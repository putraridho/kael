//! Which folders besides its own a project's turns may use. A folder in a settings file counts by
//! itself only in one the person wrote; any other waits for their yes. Kael keeps, for each
//! project, the folders that got one and the entries it saw in a file that was not the person's:
//! those go on waiting when the file later looks like theirs (`git init` on an unpacked project, an
//! answer that Kael saved in it). Codex's commands can write these files without a question, so
//! what turns up in one after Codex began to work there is not taken for the person's either
//! ([`remember_before_codex`]).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use kael_shared::application::host::Host;
use kael_shared::infrastructure::project_folders::{in_main_repository, real};
use serde_json::{json, Value};

use crate::domain::listing::WaitingFolder;
use crate::domain::settings_document::{SettingsError, LOCAL_SETTINGS};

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
    /// `file<TAB>entry` of the person's own files, and the same with the [`place`] that the entry
    /// means: what Kael saw there before Codex could write to them, and what it wrote itself. Also
    /// [`CODEX_WORKS_HERE`], once Codex could write here.
    known: BTreeSet<String>,
}

const CODEX_WORKS_HERE: &str = "codex";

/// `file<TAB>name`, how [`Kept`] has an entry or the folder it means.
fn mark(file: &str, name: &str) -> String {
    format!("{file}\t{name}")
}

/// The place `path` is or would be: with links resolved, as far as it exists.
fn place(path: &Path) -> PathBuf {
    match (path.canonicalize(), path.parent(), path.file_name()) {
        (Ok(there), ..) => real(&there),
        (Err(_), Some(parent), Some(name)) => place(parent).join(name),
        _ => path.to_path_buf(),
    }
}

/// An entry of a settings file, with the folder it means.
struct Entry {
    entry: String,
    place: PathBuf,
    is_folder: bool,
}

impl Entry {
    fn all(entries: Vec<String>, path_of: impl Fn(&str) -> PathBuf) -> Vec<Self> {
        entries.into_iter().map(|entry| (place(&path_of(&entry)), entry)).map(|(place, entry)| Self { is_folder: place.is_dir(), entry, place }).collect()
    }

    fn folder(&self) -> Option<&Path> {
        self.is_folder.then_some(&self.place)
    }

    /// How [`Kept::brought`] has it.
    fn brought(&self, file: &str) -> impl Iterator<Item = String> {
        let folder = self.folder().and_then(Path::to_str).map(|folder| mark(file, folder));
        std::iter::once(mark(file, &self.entry)).chain(folder)
    }

    /// How [`Kept::known`] has it.
    fn known(&self, file: &str) -> [String; 2] {
        [mark(file, &self.entry), mark(file, &self.place.to_string_lossy())]
    }

    /// Whether it is as Kael knew it: a folder that is there has to be the one it was.
    fn is_known(&self, kept: &Kept, file: &str) -> bool {
        let [entry, place] = self.known(file);
        kept.known.contains(&place) || !self.is_folder && kept.known.contains(&entry)
    }
}

pub(super) fn kept_file(host: &dyn Host, project: &Path) -> Option<PathBuf> {
    let name = kael_shared::domain::sha256::hex(real(project).as_os_str().as_encoded_bytes());
    Some(host.state_dir()?.join(KEPT_DIR).join(format!("{}.json", &name[..32])))
}

impl Kept {
    fn read(host: &dyn Host, project: &Path) -> Self {
        let text = kept_file(host, project).and_then(|file| host.read_text(&file).ok()).unwrap_or_default();
        let kept: Value = serde_json::from_str(&text).unwrap_or_default();
        let list = |name: &str| kept[name].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
        Self { given: list("given"), brought: list("brought"), taken: list("taken"), known: list("known") }
    }

    fn write(&self, host: &dyn Host, project: &Path) -> Result<(), SettingsError> {
        let file = kept_file(host, project).ok_or_else(|| SettingsError("there is no state folder to keep it in".into()))?;
        let text = json!({ "project": real(project).to_string_lossy(), "given": self.given, "brought": self.brought, "taken": self.taken, "known": self.known }).to_string();
        host.write_private(&file, &text).map_err(|e| SettingsError(format!("{}: cannot write it ({e})", file.display())))
    }

    /// Change what is kept as it is now: another Kael may have changed it a moment ago. Nothing is
    /// lost for long when it cannot be written, since the files are looked at again on each turn.
    fn change(host: &dyn Host, project: &Path, change: impl FnOnce(&mut Self)) -> Self {
        let mut kept = Self::read(host, project);
        let before = (kept.brought.clone(), kept.known.clone());
        change(&mut kept);
        if before != (kept.brought.clone(), kept.known.clone()) {
            let _ = kept.write(host, project);
        }
        kept
    }

    /// Have `known` say this of `file`, and as before of any other.
    fn knows<'a>(&mut self, file: &str, entries: impl Iterator<Item = &'a Entry>) {
        let of_file = mark(file, "");
        self.known.retain(|known| !known.starts_with(&of_file));
        self.known.extend(entries.flat_map(|entry| entry.known(file)));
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

/// `whose` the file is now is asked only when that matters. `path_of` gives the path an entry
/// means. A yes in a repository holds in its worktrees.
pub fn settle(host: &dyn Host, named: Named<'_>, whose: impl FnOnce() -> Whose, path_of: impl Fn(&str) -> PathBuf) -> Settled {
    let mut settled = Settled::default();
    if named.entries.is_empty() {
        return settled;
    }
    let (file, entries) = (named.file, Entry::all(named.entries, path_of));
    let mut there = Kept::read(host, named.holder);
    if codex_could_write(host, &there, named.holder, file) {
        let new: Vec<String> = entries.iter().filter(|entry| !entry.is_known(&there, file)).flat_map(|entry| entry.brought(file)).collect();
        there = Kept::change(host, named.holder, |kept| kept.brought.extend(new));
    }
    let mut waits: Vec<bool> = entries.iter().map(|entry| entry.brought(file).any(|mark| there.brought.contains(&mark))).collect();
    if waits.contains(&false) {
        let whose = whose();
        if whose != Whose::Persons {
            waits.fill(true);
        }
        let own = entries.iter().zip(&waits).filter(|(_, waits)| !**waits).map(|(entry, _)| entry);
        match whose {
            Whose::Persons => drop(Kept::change(host, named.holder, |kept| {
                if !codex_could_write(host, kept, named.holder, file) {
                    kept.knows(file, own);
                }
            })),
            Whose::Projects => drop(Kept::change(host, named.holder, |kept| kept.brought.extend(entries.iter().flat_map(|entry| entry.brought(file))))),
            Whose::Unknown => {}
        }
    }
    let (kept, project) = (Kept::read(host, named.project), real(named.project));
    let main = in_main_repository(&project).map(|main| Kept::read(host, &main)).unwrap_or_default();
    for (entry, waits) in entries.into_iter().zip(waits) {
        let folder = entry.folder().map(Path::to_path_buf);
        match folder {
            _ if !waits => settled.own.push(entry.entry),
            Some(folder) if kept.gives(&folder) || main.gives(&folder) => settled.given.push(folder),
            Some(folder) if is_plainly_inside(&folder, &project) => {}
            folder => settled.waiting.push(WaitingFolder { entry: entry.entry, folder, file }),
        }
    }
    settled
}

/// Whether a command that Codex ran could have written the file: in a folder where it worked, or
/// one below. Its sandbox keeps `.codex` from it in the folder itself, but not further down.
fn codex_could_write(host: &dyn Host, there: &Kept, holder: &Path, file: &str) -> bool {
    let works_here = |kept: &Kept| kept.known.contains(CODEX_WORKS_HERE);
    file == LOCAL_SETTINGS && works_here(there) || real(holder).ancestors().skip(1).any(|above| works_here(&Kept::read(host, above)))
}

/// Remember what the local settings in `holder` name before Codex can write there: any other
/// folder that turns up in the file waits, unless Kael wrote it. `entries` as for [`settle`],
/// which has looked at the same ones before; none when the file cannot be read, which leaves
/// what was known.
pub(super) fn remember_before_codex(host: &dyn Host, holder: &Path, entries: Option<Vec<String>>, path_of: impl Fn(&str) -> PathBuf) {
    let entries = entries.map(|entries| Entry::all(entries, path_of));
    let is_new = kept_file(host, holder).is_some_and(|file| !file.exists());
    Kept::change(host, holder, |kept| {
        if let Some(entries) = &entries {
            let brought = kept.brought.clone();
            kept.knows(LOCAL_SETTINGS, entries.iter().filter(|entry| !entry.brought(LOCAL_SETTINGS).any(|mark| brought.contains(&mark))));
        }
        kept.known.insert(CODEX_WORKS_HERE.into());
    });
    if is_new {
        forget_gone(host);
    }
}

/// Remove the files of projects that no longer exist, such as a worker's folder, unless they have
/// an answer of the person's or a folder that waits.
fn forget_gone(host: &dyn Host) {
    let Some(files) = host.state_dir().and_then(|state| std::fs::read_dir(state.join(KEPT_DIR)).ok()) else { return };
    for file in files.flatten().map(|file| file.path()) {
        let kept: Value = host.read_text(&file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        let empty = ["given", "brought", "taken"].iter().all(|name| kept[name].as_array().is_some_and(Vec::is_empty));
        if empty && kept["project"].as_str().is_some_and(|project| !Path::new(project).exists()) {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// Remember that Kael itself wrote `entries` into the local settings in `project`.
pub(super) fn wrote(host: &dyn Host, project: &Path, entries: Vec<String>, path_of: impl Fn(&str) -> PathBuf) {
    let entries = Entry::all(entries, path_of);
    Kept::change(host, project, |kept| kept.known.extend(entries.iter().flat_map(|entry| entry.known(LOCAL_SETTINGS))));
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
    let known = mark(LOCAL_SETTINGS, name_of(folder)?);
    Kept::change(host, project, |kept| {
        kept.known.remove(&known);
    });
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
