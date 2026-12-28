//! Which folders besides its own a project's turns may use. A folder in a settings file counts by
//! itself only in one the person wrote; any other waits for their yes. Kael keeps, for each
//! project, the folders that got one and the entries it saw in a file that was not the person's:
//! those go on waiting when the file later looks like theirs (`git init` on an unpacked project, an
//! answer that Kael saved in it). Codex's commands can write these files without a question, so
//! what turns up in one after Codex began to work there is not taken for the person's either
//! ([`remember_before_codex`]), nor is what is in local settings that may have come with the project
//! ([`ONLY_A_YES_COUNTS`]), nor what was in the file when Kael first saw it ([`LOOKED_AT`]).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use kael_shared::application::host::Host;
use kael_shared::infrastructure::project_folders::{in_main_repository, real};
use kael_shared::infrastructure::settings_file;
use serde_json::{json, Value};

use crate::domain::listing::WaitingFolder;
use crate::domain::settings_document::{SettingsError, LOCAL_SETTINGS};

/// The folder in the state folder with a file for each project.
const KEPT_DIR: &str = "project-folders";

#[derive(Default, Clone, PartialEq)]
pub(super) struct Kept {
    /// Folders the person said yes to, with links resolved.
    given: BTreeSet<String>,
    /// `file<TAB>entry` of files that came with the project, and the same with the folder that the
    /// entry means. Also what else in the local settings may have come with it, as
    /// [`super::contents`] marks it.
    pub(super) brought: BTreeSet<String>,
    /// Folders that had a yes, or were the person's own, and that they took away.
    taken: BTreeSet<String>,
    /// `file<TAB>entry<TAB>place` of the person's own files, with the [`place`] that the entry
    /// means: what Kael saw there before Codex could write to them, and what it wrote itself. Also
    /// [`CODEX_WORKS_HERE`], once Codex could write here, [`ONLY_A_YES_COUNTS`], and what
    /// [`super::contents`] knows.
    pub(super) known: BTreeSet<String>,
}

const CODEX_WORKS_HERE: &str = "codex";

/// In [`Kept::known`] of a folder whose local settings were the project's when Kael saw them, or are
/// in no repository, where nobody can tell: only what the person said yes to in Kael counts, whoever
/// wrote the file last. It goes at the next look once git takes the file for the person's.
pub(super) const ONLY_A_YES_COUNTS: &str = "only a yes";

/// In [`Kept::known`] of a folder that Kael saw in no repository.
pub(super) const IN_NO_REPOSITORY: &str = "in no repository";

/// Before the name of a file in [`Kept::known`]: Kael has seen it in a repository that does not have it
/// committed, or that there was none. Only what comes to it after that is the person's for sure: a
/// download can bring its own `.git`, and git then says the same of a file that came with it.
const LOOKED_AT: &str = "looked at\t";

/// Before a [`mark`] in [`Kept::known`]: the person said yes to an entry that led to no folder. It says
/// nothing of a folder that is there later.
const LEADS_NOWHERE: &str = "nowhere\t";

/// `file<TAB>name`, how [`Kept`] has an entry or the folder it means.
fn mark(file: &str, name: &str) -> String {
    format!("{file}\t{name}")
}

/// The place `path` is or would be: with links resolved, as far as it exists.
pub(super) fn place(path: &Path) -> PathBuf {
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
    fn known(&self, file: &str) -> String {
        format!("{}\t{}", mark(file, &self.entry), self.place.to_string_lossy())
    }

    /// Whether `known` is of this entry, whatever it meant then.
    fn is_same(&self, known: &str, file: &str) -> bool {
        known.starts_with(&format!("{}\t", mark(file, &self.entry)))
    }

    /// Whether it is as Kael knew it: a folder that is there has to be the one it was.
    fn is_known(&self, kept: &Kept, file: &str) -> bool {
        kept.known.iter().any(|known| if self.is_folder { means(known, file, &self.place) } else { self.is_same(known, file) })
    }
}

/// Whether `known` is of an entry of `file` that means `place`.
fn means(known: &str, file: &str, place: &Path) -> bool {
    known.starts_with(&mark(file, "")) && known.ends_with(&format!("\t{}", place.to_string_lossy()))
}

pub(super) fn kept_file(host: &dyn Host, project: &Path) -> Option<PathBuf> {
    let name = kael_shared::domain::sha256::hex(real(project).as_os_str().as_encoded_bytes());
    Some(host.state_dir()?.join(KEPT_DIR).join(format!("{}.json", &name[..32])))
}

impl Kept {
    pub(super) fn read(host: &dyn Host, project: &Path) -> Self {
        Self::parse(&kept_file(host, project).and_then(|file| host.read_text(&file).ok()).unwrap_or_default())
    }

    fn parse(text: &str) -> Self {
        Self::from(&serde_json::from_str(text).unwrap_or_default())
    }

    fn from(kept: &Value) -> Self {
        let list = |name: &str| kept[name].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect();
        Self { given: list("given"), brought: list("brought"), taken: list("taken"), known: list("known") }
    }

    /// Change what is kept for `project`, taking turns with another Kael. Returns it as it is then,
    /// also when it could not be saved.
    pub(super) fn change(host: &dyn Host, project: &Path, change: impl Fn(&mut Self)) -> (Self, Result<(), SettingsError>) {
        let before = Self::read(host, project);
        let mut kept = before.clone();
        change(&mut kept);
        if kept == before {
            return (kept, Ok(()));
        }
        let Some(file) = kept_file(host, project) else { return (kept, Err(SettingsError("there is no state folder to keep it in".into()))) };
        let saved = settings_file::update(&file, true, |text| {
            kept = Self::parse(text);
            change(&mut kept);
            Ok(json!({ "project": real(project).to_string_lossy(), "given": kept.given, "brought": kept.brought, "taken": kept.taken, "known": kept.known }).to_string())
        });
        (kept, saved.map_err(SettingsError))
    }

    /// Have `known` say this of `file`, and as before of any other. An entry that leads nowhere
    /// for now keeps the place it had.
    fn knows(&mut self, file: &str, entries: &[&Entry]) {
        let missing = |known: &str| entries.iter().any(|entry| !entry.is_folder && entry.is_same(known, file));
        self.known.retain(|known| !known.starts_with(&mark(file, "")) || missing(known));
        for entry in entries {
            if entry.is_folder || !self.known.iter().any(|known| entry.is_same(known, file)) {
                self.known.insert(entry.known(file));
            }
        }
    }

    /// See [`LOOKED_AT`].
    pub(super) fn has_seen(&self, file: &str) -> bool {
        self.known.contains(&format!("{LOOKED_AT}{file}"))
    }

    pub(super) fn saw(&mut self, file: &str) {
        self.known.insert(format!("{LOOKED_AT}{file}"));
    }

    /// The folders that the person has in the local settings.
    pub(super) fn places(&self) -> impl Iterator<Item = &String> {
        self.known.iter().filter(|known| known.starts_with(&mark(LOCAL_SETTINGS, "")))
    }

    /// See [`ONLY_A_YES_COUNTS`].
    pub(super) fn only_a_yes_counts(&self) -> bool {
        self.known.contains(ONLY_A_YES_COUNTS)
    }

    /// Whether the person said yes to `entry` of the local settings, which leads to no folder.
    fn may_lead_nowhere(&self, entry: &str) -> bool {
        self.known.contains(&format!("{LEADS_NOWHERE}{}", mark(LOCAL_SETTINGS, entry)))
    }

    /// Whether it holds an answer of the person's, or something that has to go on waiting for one also
    /// when the project was away. In a worktree of a repository that has the file committed, git says
    /// so again.
    fn has_to_stay(&self) -> bool {
        let waits = !self.brought.is_empty() && !self.only_a_yes_counts();
        waits || !self.given.is_empty() || !self.taken.is_empty() || self.known.contains(IN_NO_REPOSITORY) || super::contents::has_a_yes(self)
    }

    /// Forget the places of the folders in the local settings.
    pub(super) fn forget_places(&mut self) {
        self.known.retain(|known| !known.starts_with(&mark(LOCAL_SETTINGS, "")));
    }

    /// Whether `folder` got a yes. One that has become a link to another place is not the folder
    /// the yes was to, and never comes here: `folder` has its links resolved.
    fn gives(&self, folder: &Path) -> bool {
        folder.to_str().is_some_and(|folder| self.given.contains(folder))
    }

    /// Whether the person took `folder` away here.
    fn took(&self, folder: &Path) -> bool {
        folder.to_str().is_some_and(|folder| self.taken.contains(folder))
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

/// `whose` the file is now is asked only when that matters, and whether only a yes counts is known for
/// sure from then on, so what waits is looked at again. What a file besides the local settings names
/// when Kael first sees it waits also when git takes it for the person's ([`LOOKED_AT`]). `path_of` gives
/// the path an entry means. A yes in a repository holds in its worktrees, and one where the file is in the
/// folders below, unless the person took the folder away there. In the local settings, a folder inside the
/// one that has them needs none.
pub fn settle(host: &dyn Host, named: Named<'_>, whose: impl FnOnce() -> Whose, path_of: impl Fn(&str) -> PathBuf) -> Settled {
    let mut settled = Settled::default();
    if named.entries.is_empty() {
        if named.file != LOCAL_SETTINGS && super::in_repository(&real(named.holder)) {
            let _ = Kept::change(host, named.holder, |kept| kept.saw(named.file));
        }
        return settled;
    }
    let (file, entries) = (named.file, Entry::all(named.entries, path_of));
    let look = || {
        let mut there = Kept::read(host, named.holder);
        if only_known_counts(host, &there, named.holder, file) {
            let new: Vec<String> = entries.iter().filter(|entry| !entry.is_known(&there, file)).flat_map(|entry| entry.brought(file)).collect();
            there = Kept::change(host, named.holder, |kept| kept.brought.extend(new.iter().cloned())).0;
        }
        let waits: Vec<bool> = entries.iter().map(|entry| entry.brought(file).any(|mark| there.brought.contains(&mark))).collect();
        (there, waits)
    };
    let (mut there, mut waits) = look();
    if waits.contains(&false) {
        let whose = whose();
        (there, waits) = look();
        if whose != Whose::Persons {
            waits.fill(true);
        } else if file != LOCAL_SETTINGS && !there.has_seen(file) {
            let main = in_main_repository(&real(named.holder)).map(|main| Kept::read(host, &main)).unwrap_or_default();
            waits.iter_mut().zip(&entries).for_each(|(waits, entry)| *waits |= !entry.is_known(&main, file) && !entry.is_known(&there, file));
        }
        let waiting: Vec<String> = entries.iter().zip(&waits).filter(|(_, waits)| **waits).flat_map(|(entry, _)| entry.brought(file)).collect();
        let own: Vec<&Entry> = entries.iter().zip(&waits).filter(|(_, waits)| !**waits).map(|(entry, _)| entry).collect();
        let _ = match whose {
            Whose::Persons => Kept::change(host, named.holder, |kept| {
                if file != LOCAL_SETTINGS && !kept.has_seen(file) {
                    kept.brought.extend(waiting.iter().cloned());
                    kept.saw(file);
                }
                if !only_known_counts(host, kept, named.holder, file) {
                    kept.knows(file, &own);
                }
            }),
            Whose::Projects => Kept::change(host, named.holder, |kept| kept.brought.extend(entries.iter().flat_map(|entry| entry.brought(file)))),
            Whose::Unknown => (there.clone(), Ok(())),
        };
    }
    let (kept, project, holder) = (Kept::read(host, named.project), real(named.project), real(named.holder));
    let main = in_main_repository(&project).map(|main| Kept::read(host, &main)).unwrap_or_default();
    for (entry, waits) in entries.into_iter().zip(waits) {
        let folder = entry.folder().map(Path::to_path_buf);
        match folder {
            _ if !waits => settled.own.push(entry.entry),
            Some(folder) if kept.gives(&folder) || main.gives(&folder) || there.gives(&folder) && !kept.took(&folder) => settled.given.push(folder),
            Some(folder) if is_plainly_inside(&folder, &project) || file == LOCAL_SETTINGS && is_plainly_inside(&folder, &holder) => {}
            None if file == LOCAL_SETTINGS && there.may_lead_nowhere(&entry.entry) => {}
            folder => settled.waiting.push(WaitingFolder { entry: entry.entry, folder, holder: holder.to_path_buf(), file }),
        }
    }
    settled
}

/// Whether the person's settings in `file` count only as far as Kael knows them, since something else
/// may have written the rest.
pub(super) fn only_known_counts(host: &dyn Host, there: &Kept, holder: &Path, file: &str) -> bool {
    file == LOCAL_SETTINGS && there.only_a_yes_counts() || codex_could_write(host, there, holder, file)
}

/// The entries among `entries` of the local settings in `holder` that wait and lead to no folder on
/// this computer, so there is none that `/permissions dir` could add.
pub(super) fn waiting_for_nothing(host: &dyn Host, holder: &Path, entries: Vec<String>, path_of: impl Fn(&str) -> PathBuf) -> Vec<String> {
    let kept = Kept::read(host, holder);
    Entry::all(entries, path_of).into_iter().filter(|entry| !entry.is_folder && kept.brought.contains(&mark(LOCAL_SETTINGS, &entry.entry)) && !kept.may_lead_nowhere(&entry.entry)).map(|entry| entry.entry).collect()
}

/// Keep the person's yes to have `entries` in the file while they lead to no folder. A folder that is
/// there by now or later waits.
pub(super) fn accept_missing(host: &dyn Host, holder: &Path, entries: Vec<String>, path_of: impl Fn(&str) -> PathBuf) -> Result<(), SettingsError> {
    let entries: Vec<Entry> = Entry::all(entries, path_of).into_iter().filter(|entry| !entry.is_folder).collect();
    Kept::change(host, holder, |kept| kept.known.extend(entries.iter().map(|entry| format!("{LEADS_NOWHERE}{}", mark(LOCAL_SETTINGS, &entry.entry))))).1
}

/// Whether a command that Codex ran could have written the file: in a folder where it worked, or
/// one below. Its sandbox keeps `.codex` from it in the folder itself, but not further down.
pub(super) fn codex_could_write(host: &dyn Host, there: &Kept, holder: &Path, file: &str) -> bool {
    let works_here = |kept: &Kept| kept.known.contains(CODEX_WORKS_HERE);
    file == LOCAL_SETTINGS && works_here(there) || real(holder).ancestors().skip(1).any(|above| works_here(&Kept::read(host, above)))
}

/// Remember what the local settings in `holder` name before Codex can write there: any other
/// folder that turns up in the file waits, unless Kael wrote it. `entries` as for [`settle`],
/// which has looked at the same ones before; none when the file cannot be read, which leaves
/// what was known.
pub(super) fn remember_before_codex(host: &dyn Host, holder: &Path, entries: Option<Vec<String>>, path_of: impl Fn(&str) -> PathBuf) {
    let entries = entries.map(|entries| Entry::all(entries, path_of));
    let is_new = !Kept::read(host, holder).known.contains(CODEX_WORKS_HERE);
    let _ = Kept::change(host, holder, |kept| {
        if let Some(entries) = &entries {
            let own: Vec<&Entry> = entries.iter().filter(|entry| !entry.brought(LOCAL_SETTINGS).any(|mark| kept.brought.contains(&mark))).collect();
            kept.knows(LOCAL_SETTINGS, &own);
        }
        kept.known.insert(CODEX_WORKS_HERE.into());
    });
    if is_new {
        forget_gone(host);
    }
}

/// Remove the files of projects that no longer exist, such as a worker's folder, unless they have
/// something that [`Kept::has_to_stay`]. When the folder around one is gone too, its disk may only be
/// away, and then what counted there stays.
pub(super) fn forget_gone(host: &dyn Host) {
    let Some(files) = host.state_dir().and_then(|state| std::fs::read_dir(state.join(KEPT_DIR)).ok()) else { return };
    for file in files.flatten().map(|file| file.path()) {
        let kept: Value = host.read_text(&file).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
        let stays = |project: &Path| {
            let (kept, is_away) = (Kept::from(&kept), !project.parent().is_some_and(Path::exists));
            kept.has_to_stay() || is_away && (super::contents::has_theirs(&kept) || kept.places().next().is_some())
        };
        if kept["project"].as_str().map(Path::new).is_some_and(|project| !project.exists() && !stays(project)) {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// Remember that Kael itself wrote `entries` into the local settings in `project`.
pub(super) fn wrote(host: &dyn Host, project: &Path, entries: Vec<String>, path_of: impl Fn(&str) -> PathBuf) {
    let entries = Entry::all(entries, path_of);
    let _ = Kept::change(host, project, |kept| kept.known.extend(entries.iter().map(|entry| entry.known(LOCAL_SETTINGS))));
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
    let name = name_of(folder)?;
    let had_one = Kept::read(host, project).given.contains(name);
    Kept::change(host, project, |kept| {
        kept.given.insert(name.into());
        kept.taken.remove(name);
    })
    .1?;
    Ok(!had_one)
}

/// Take the yes to `folder` back, in the repository of a worktree too. False when it had none;
/// `was_own`: it was in the person's own settings.
pub(super) fn take(host: &dyn Host, project: &Path, folder: &Path, was_own: bool) -> Result<bool, SettingsError> {
    let (name, main) = (name_of(folder)?, in_main_repository(&real(project)));
    let _ = Kept::change(host, project, |kept| kept.known.retain(|known| !means(known, LOCAL_SETTINGS, folder)));
    let mut had_one = false;
    for project in std::iter::once(project).chain(main.as_deref()) {
        let had = Kept::read(host, project).given.contains(name);
        if had || was_own {
            Kept::change(host, project, |kept| {
                kept.given.remove(name);
                kept.taken.insert(name.into());
            })
            .1?;
        }
        had_one |= had;
    }
    Ok(had_one)
}
