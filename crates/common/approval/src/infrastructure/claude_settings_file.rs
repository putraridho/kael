//! Reading and writing the settings files Claude Code reads, and the rules already saved there.
//!
//! Claude Code reads `<project>/.claude/settings.local.json` itself, so "always allow"
//! and `/permissions` only have to keep that file right: merge into what is there (every
//! key this module does not know is kept), never write a file that could not be read
//! back, never duplicate a rule, replace the file atomically and keep it private (0600).

use std::path::{Path, PathBuf};

use crate::domain::always_plan::Always;
use crate::domain::grantable::Places;
use crate::domain::listing::{Listing, NewSettings, WaitingFolder};
use crate::domain::rule_policy::{rules_for, LocalSettingsOrigin};
use kael_shared::application::host::Host;
use crate::domain::settings_document::{local_settings_path, user_settings_path, List, SettingsError, LOCAL_SETTINGS};
use crate::infrastructure::settings_json::Settings;
use kael_shared::infrastructure::project_folders::{in_main_repository, main_repositories, real, up_to};
use kael_shared::infrastructure::system_host::SystemHost;

mod contents;
pub mod folders;
use folders::Whose;

/// Whether the local settings Claude Code reads in `project` may count as the person's own
/// (passed to it as a settings source, and read for remembered rules). It reads the ones of the
/// folder it runs in, of the repository's root and, in a worktree, of the main checkout, all as
/// one source, so each of them has to be the person's, with nothing in it that waits.
pub fn local_settings_trusted(host: &dyn Host, project: &Path) -> bool {
    are_the_persons(host, project) && read_in(host, project).iter().all(|folder| contents::new_in(host, folder).is_none())
}

/// Whether the local settings Claude Code reads in `project` are the person's own files, whatever
/// turned up in them since.
pub fn local_settings_are_the_persons(host: &dyn Host, project: &Path) -> bool {
    are_the_persons(host, project)
}

fn are_the_persons(host: &dyn Host, project: &Path) -> bool {
    let holders = read_in(host, project);
    let are = holders.iter().all(|folder| local_settings_of(host, folder));
    if are {
        holders.iter().for_each(|folder| contents::remember(host, folder));
    }
    are
}

/// To be called when git takes the local settings in `folder` for the person's. Where only a yes counted,
/// or Kael sees them for the first time, what is in them without a yes goes on waiting and what comes to
/// them counts. An error when Kael cannot remember what waits.
fn settle_as_the_persons(host: &dyn Host, folder: &Path) -> Result<(), SettingsError> {
    first_look(host, folder)?;
    if folders::Kept::read(host, folder).only_a_yes_counts() && settled_in(host, folder, folder, || Whose::Persons).is_ok() {
        contents::now_the_persons(host, folder);
    }
    Ok(())
}

/// See [`contents::first_seen`]. A file that is not there yet is the person's when it comes. A `.claude`
/// that cannot be entered may well hold one.
fn first_look(host: &dyn Host, folder: &Path) -> Result<(), SettingsError> {
    let kept = folders::Kept::read(host, folder);
    if kept.has_seen(LOCAL_SETTINGS) || kept.only_a_yes_counts() {
        return Ok(());
    }
    folders::forget_gone(host);
    match local_settings_path(folder).symlink_metadata() {
        Ok(_) => {}
        Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) && contents::was_not_read(&kept) => return Ok(()),
        Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => return folders::Kept::change(host, folder, |kept| kept.saw(LOCAL_SETTINGS)).1,
        Err(e) => {
            contents::saw_without_an_answer(host, folder);
            return Err(SettingsError(format!("{}: cannot look at it ({e})", local_settings_path(folder).display())));
        }
    }
    let main = in_main_repository(folder);
    if let Some(main) = main.as_deref().filter(|main| local_settings_of(host, main)) {
        contents::remember(host, main);
    }
    contents::first_seen(host, folder, &main.map(|main| folders::Kept::read(host, &main)).unwrap_or_default())
}

/// The folders whose local settings Claude Code reads in `project`: that one, and the others that
/// have some, or had the project's: [`whose_settings`] has to see that those are gone. Also the root of
/// the repository and, in a worktree, the main checkout when there are none: Claude Code saves what
/// the person allows there, and that comes after Kael's first look.
fn read_in(host: &dyn Host, project: &Path) -> Vec<PathBuf> {
    let project = &real(project);
    let folders = up_to(project, &[".git"]);
    let main = folders.last().map(|root| main_repositories(root)).unwrap_or_default();
    let is_saved_to = |folder: &&Path| Some(folder) == folders.last() || main.iter().any(|main| main == folder);
    let has_or_had_some = |folder: &&Path| local_settings_path(folder).symlink_metadata().is_ok() || folders::Kept::read(host, folder).only_a_yes_counts();
    let elsewhere = folders.iter().skip(1).copied().chain(main.iter().map(PathBuf::as_path)).filter(|folder| is_saved_to(folder) || has_or_had_some(folder));
    std::iter::once(project.as_path()).chain(elsewhere).map(Path::to_path_buf).collect()
}

/// What is in the person's local settings that Claude Code reads in `project` but may not be theirs: it
/// turned up after Codex worked there, or may have come with the project. It waits for their yes ([`trust_settings`]).
pub fn new_settings(host: &dyn Host, project: &Path) -> Vec<NewSettings> {
    let new = |folder: PathBuf| match whose_settings(host, &folder) {
        Whose::Persons => new_with_missing(host, &folder),
        Whose::Unknown if cannot_be_kept(host, &folder) => Some(contents::that_cannot_be_kept(host, &folder)),
        _ => None,
    };
    read_in(host, project).into_iter().filter_map(new).collect()
}

fn cannot_be_kept(host: &dyn Host, folder: &Path) -> bool {
    origin_of(host, folder, LOCAL_SETTINGS, SETTINGS_PATTERN) == LocalSettingsOrigin::Untracked && settle_as_the_persons(host, folder).is_err()
}

/// [`contents::new_in`], with the folders that wait but are not there: `/permissions dir` cannot add
/// them, and Claude Code runs without the file because of them.
fn new_with_missing(host: &dyn Host, holder: &Path) -> Option<NewSettings> {
    let new = contents::new_in(host, holder);
    let entries = load(&local_settings_path(holder)).map(|settings| settings.list(List::Directories)).unwrap_or_default();
    if entries.is_empty() || new.as_ref().is_some_and(|new| new.is_broken) {
        return new;
    }
    let _ = settled_in(host, holder, holder, || Whose::Persons);
    let home = host.home().map(PathBuf::from);
    let missing = folders::waiting_for_nothing(host, holder, entries, |entry| path_of(entry, holder, home.as_deref()));
    if missing.is_empty() {
        return new;
    }
    let mut new = new.unwrap_or_else(|| contents::nothing_new(host, holder, &folders::Kept::read(host, holder)));
    new.lines.extend(missing.iter().map(|entry| ("permissions.additionalDirectories, not on this computer".to_string(), entry.clone())));
    new.missing = missing;
    Some(new)
}

/// Keep the person's yes to what [`new_settings`] found.
pub fn trust_settings(new: &[NewSettings]) -> Result<(), SettingsError> {
    let home = SystemHost.home().map(PathBuf::from);
    new.iter().try_for_each(|new| {
        contents::trust(&SystemHost, new)?;
        folders::accept_missing(&SystemHost, &new.holder, new.missing.clone(), |entry| path_of(entry, &new.holder, home.as_deref()))
    })
}

/// Run `change`, with which Kael itself changes the local settings in `project`, so that it is not
/// taken for something new.
pub fn while_kael_writes<T>(project: &Path, change: impl FnOnce() -> T) -> T {
    let project = &real(project);
    let is_refused = || origin_of(&SystemHost, project, LOCAL_SETTINGS, SETTINGS_PATTERN) == LocalSettingsOrigin::OthersRepository;
    if whose_settings(&SystemHost, project) == Whose::Unknown || is_refused() {
        return change();
    }
    contents::while_kael_writes(&SystemHost, project, change)
}

/// Whether the local settings of this one folder are the person's own ([`origin_of`]). Outside a
/// git repository (or with no git program) a file shipped in a zip or tarball looks just like the
/// person's own. There it counts only once they said yes in Kael to something in it, or an earlier
/// Kael took it for theirs, and then only what has a yes ([`contents::count_only_a_yes`],
/// `domain::rule_policy::local_settings_trusted`). In a repository what is there at Kael's first look
/// waits, and the rest counts ([`contents::first_seen`]).
fn local_settings_of(host: &dyn Host, folder: &Path) -> bool {
    whose_settings(host, folder) == Whose::Persons
}

/// The local settings' name for git ([`committed`]).
const SETTINGS_PATTERN: &str = "*etting*.local.j*on";

/// Whose the local settings in `folder` are, kept for what git says of them later: what is in the
/// project's, folders included, goes on waiting then. Git cannot look into a `.claude` that is gone,
/// which says nothing outside a repository.
fn whose_settings(host: &dyn Host, folder: &Path) -> Whose {
    use crate::domain::rule_policy::local_settings_trusted;
    let is_there = local_settings_path(folder).symlink_metadata().is_ok();
    if !is_there && !folders::Kept::read(host, folder).only_a_yes_counts() {
        if in_repository(folder) {
            let _ = first_look(host, folder);
        }
        return Whose::Persons;
    }
    let origin = origin_of(host, folder, LOCAL_SETTINGS, SETTINGS_PATTERN);
    match origin {
        LocalSettingsOrigin::Untracked if is_there || in_repository(folder) => {
            if settle_as_the_persons(host, folder).is_err() && is_there {
                return Whose::Unknown;
            }
        }
        _ => drop(seen_from(host, folder, origin)),
    }
    if is_there && matches!(origin, LocalSettingsOrigin::NoGit | LocalSettingsOrigin::Unsure | LocalSettingsOrigin::OthersRepository) && in_repository(folder) {
        contents::saw_without_an_answer(host, folder);
    }
    if is_there && matches!(origin, LocalSettingsOrigin::Tracked | LocalSettingsOrigin::OthersRepository) {
        let _ = settled_in(host, folder, folder, || Whose::Projects);
    }
    if !is_there {
        return Whose::Persons;
    }
    let written = || host.state_dir().is_some_and(|state| written_by_jev(&state, folder));
    let has_a_yes = || {
        let kept = folders::Kept::read(host, folder);
        kept.only_a_yes_counts() && (contents::has_a_yes(&kept) || written())
    };
    whose(origin, folder, local_settings_trusted(origin, has_a_yes))
}

/// To be called when Kael changes the local settings in `folder`, before it remembers what of them is
/// the person's. An error when it cannot remember that nothing else is.
fn settings_changed(host: &dyn Host, folder: &Path) -> Result<(), SettingsError> {
    seen_from(host, folder, origin_of(host, folder, LOCAL_SETTINGS, SETTINGS_PATTERN))
}

/// Have only a yes count in the local settings in `folder` when they are the project's, or in no
/// repository. In one with no git program to ask, they may well be the person's.
fn seen_from(host: &dyn Host, folder: &Path, origin: LocalSettingsOrigin) -> Result<(), SettingsError> {
    match origin {
        LocalSettingsOrigin::NoGit if in_repository(folder) => Ok(()),
        LocalSettingsOrigin::Tracked => contents::count_only_a_yes(host, folder, false),
        LocalSettingsOrigin::NoRepository | LocalSettingsOrigin::NoGit => contents::count_only_a_yes(host, folder, true),
        LocalSettingsOrigin::Untracked if local_settings_path(folder).symlink_metadata().is_ok() => settle_as_the_persons(host, folder),
        LocalSettingsOrigin::Untracked | LocalSettingsOrigin::OthersRepository | LocalSettingsOrigin::Unsure => Ok(()),
    }
}

fn in_repository(folder: &Path) -> bool {
    up_to(folder, &[".git"]).pop().is_some_and(|root| root.join(".git").exists())
}

/// A file counted as the project's only for want of an answer from git is not known to be: the
/// next time git may say that it is the person's.
fn whose(origin: LocalSettingsOrigin, folder: &Path, theirs: bool) -> Whose {
    match origin {
        _ if theirs => Whose::Persons,
        LocalSettingsOrigin::Unsure => Whose::Unknown,
        LocalSettingsOrigin::NoGit if in_repository(folder) => Whose::Unknown,
        _ => Whose::Projects,
    }
}

/// Whether `folder/.codex/config.toml` is one that the person keeps for themselves in a
/// repository, by the same signs as their local settings.
pub fn whose_codex_config(host: &dyn Host, folder: &Path) -> Whose {
    let origin = origin_of(host, folder, ".codex/config.toml", "config.toml");
    whose(origin, folder, origin == LocalSettingsOrigin::Untracked)
}

/// Where `file`, in a folder of `folder`, comes from. It is the project's when it is committed,
/// also as a link, or in a folder that installing packages fills, and when a committed link leads
/// somewhere that something else fills. `pattern`: see [`committed`].
fn origin_of(host: &dyn Host, folder: &Path, file: &str, pattern: &str) -> LocalSettingsOrigin {
    let (inside, name) = file.split_once('/').unwrap_or(("", file));
    let repository = |path: &Path| up_to(path, &[".git"]).pop().filter(|root| root.join(".git").exists()).map(Path::to_path_buf);
    let (named, holder) = (folder.join(inside), real(&folder.join(inside)));
    if holder.components().any(|part| part.as_os_str().eq_ignore_ascii_case("node_modules")) {
        return LocalSettingsOrigin::Tracked;
    }
    let same_repository = repository(&holder) == repository(folder);
    if named.is_symlink() || !same_repository {
        match committed(host, &named, inside) {
            LocalSettingsOrigin::Untracked if !same_repository => return LocalSettingsOrigin::Untracked,
            LocalSettingsOrigin::Tracked if named.is_symlink() && repository(&holder).is_some() && !is_a_projects(host, &holder) => return LocalSettingsOrigin::Tracked,
            _ => {}
        }
    }
    let file = holder.join(name);
    let leads_to = file.is_symlink().then(|| file.canonicalize().ok()).flatten().map(kael_shared::infrastructure::project_folders::plain);
    if leads_to.is_some_and(|there| is_brought_by_the_project(host, folder, &there)) {
        return LocalSettingsOrigin::Tracked;
    }
    committed(host, &file, pattern)
}

/// Whether `there`, which a link of the person's in `folder` leads to, is a file that changes with the
/// project: one in the repository, or in the one it is a worktree of, that is committed there or in a
/// repository inside it, or that installing packages brings.
fn is_brought_by_the_project(host: &dyn Host, folder: &Path, there: &Path) -> bool {
    let Some(root) = up_to(folder, &[".git"]).pop().filter(|root| root.join(".git").exists()) else { return false };
    let Some(below) = std::iter::once(real(root)).chain(main_repositories(root)).find_map(|root| there.strip_prefix(root).ok()) else { return false };
    let name = there.file_name().unwrap_or_default().to_string_lossy().replace(['\\', '*', '?', '['], "?");
    below.components().any(|part| part.as_os_str().eq_ignore_ascii_case("node_modules")) || committed(host, there, &name) == LocalSettingsOrigin::Tracked
}

/// Whether `path` is committed to the repository its folder is in, as the entry it is: a link
/// is one itself. `pattern` matches its name in any letter case (`s` can also be written `ſ`).
/// Not a no either when git failed in a way that could be the repository's doing (a folder owned
/// by someone else, "dubious ownership", a damaged index, committed files that pass for a
/// repository).
fn committed(host: &dyn Host, path: &Path, pattern: &str) -> LocalSettingsOrigin {
    use crate::domain::rule_policy::local_settings_origin;
    let Some(folder) = path.parent() else { return LocalSettingsOrigin::Tracked };
    match git_in(host, folder, &["ls-files", "-z", "--", &format!(":(top,icase,glob)**/{pattern}")]) {
        Ok(out) => {
            let mut listed = out.stdout.split(|b| *b == 0).filter(|path| !path.is_empty()).map(|path| folder.join(String::from_utf8_lossy(path).as_ref()));
            local_settings_origin(out.status.code(), listed.any(|listed| same_entry(&listed, path)), &String::from_utf8_lossy(&out.stderr))
        }
        Err(_) => LocalSettingsOrigin::NoGit,
    }
}

/// Whether `folder` is a part of its repository, with something committed in it, and not one that
/// is ignored there, which something else fills. Its parent is asked about that: from inside it
/// a pattern for what it holds (`.claude/*`) would count too.
fn is_a_projects(host: &dyn Host, folder: &Path) -> bool {
    let holds_committed = || git_in(host, folder, &["ls-files", "-z", "--", "."]).is_ok_and(|out| out.status.success() && !out.stdout.is_empty());
    let ignored = || {
        let (Some(parent), Some(name)) = (folder.parent(), folder.file_name()) else { return false };
        let name = Path::new(".").join(name).to_string_lossy().into_owned();
        !folder.join(".git").exists() && !git_in(host, parent, &["check-ignore", "-q", "--no-index", "--", &name]).is_ok_and(|out| out.status.code() == Some(1))
    };
    holds_committed() && !ignored()
}

fn git_in(host: &dyn Host, folder: &Path, args: &[&str]) -> std::io::Result<std::process::Output> {
    std::process::Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(host.no_repo_programs(folder))
        .args(["-c", "safe.bareRepository=explicit"])
        .args(args)
        .env("LC_ALL", "C")
        .env_remove("GIT_LITERAL_PATHSPECS")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
}

/// Whether two paths name the same entry on disk, a link being one itself. The names alone do
/// not say so: on a disk that ignores case, a clone puts `pkg/.claude` into a folder `Pkg`.
fn same_entry(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    let id = |path: &Path| std::fs::symlink_metadata(path).ok().map(|m| (std::os::unix::fs::MetadataExt::dev(&m), std::os::unix::fs::MetadataExt::ino(&m)));
    #[cfg(not(unix))]
    let id = |path: &Path| Some((path.symlink_metadata().ok()?.is_symlink(), path.parent()?.canonicalize().ok()?, path.canonicalize().ok()));
    id(a).is_some_and(|a| Some(a) == id(b))
}

/// The folder in the state folder that remembers, one small file per project, the hash of
/// the local settings Kael last wrote there: `path<TAB>sha256`. One file per project, so
/// two sessions in different projects never overwrite each other's entry.
const WRITTEN_DIR: &str = "local-settings-written";

/// The project as it is remembered: its real path when it has one.
fn project_key(project: &Path) -> PathBuf {
    project.canonicalize().unwrap_or_else(|_| project.to_path_buf())
}

/// The entry for `project`: its file, and the line it holds when the settings are `bytes`.
fn written_entry(state: &Path, project: &Path, bytes: &[u8]) -> (PathBuf, String) {
    let key = project_key(project).display().to_string();
    let file = state.join(WRITTEN_DIR).join(&kael_shared::domain::sha256::hex(key.as_bytes())[..32]);
    (file, format!("{key}\t{}", kael_shared::domain::sha256::hex(bytes)))
}

/// Whether the project's local settings are, byte for byte, what Kael last wrote there
/// (or there are none, so nothing is trusted by saying yes).
fn written_by_jev(state: &Path, project: &Path) -> bool {
    let bytes = match kael_shared::application::file_of_anybody::read(&local_settings_path(project)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return true,
        Err(_) => return false,
    };
    let (file, line) = written_entry(state, project, &bytes);
    std::fs::read_to_string(file).is_ok_and(|saved| saved.trim_end() == line)
}

/// Remember that Kael wrote `text` as the project's local settings, and forget projects
/// that no longer exist. A failure only means the file is asked about again.
fn record_written(state: &Path, project: &Path, text: &str) {
    let (file, line) = written_entry(state, project, text.as_bytes());
    if line.contains(['\n', '\r']) {
        return;
    }
    let _ = kael_shared::infrastructure::private_file::write_atomic(&file, &format!("{line}\n"));
    let Ok(entries) = std::fs::read_dir(state.join(WRITTEN_DIR)) else { return };
    for entry in entries.flatten() {
        let gone = std::fs::read_to_string(entry.path()).is_ok_and(|saved| saved.split_once('\t').is_some_and(|(path, _)| !Path::new(path).exists()));
        if gone {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The rules that already allow this call, when the person saved every one of them before
/// (project or user settings): the call is then allowed without asking again. Claude Code
/// matches rules itself too, but not always the way Kael derives them (a `timeout 900`
/// in front, a chain), so a call it still asks about is checked here. A call asked about
/// because of a path outside the allowed folders is never answered from rules alone.
pub fn remembered(host: &dyn Host, tool: &str, input: &crate::domain::tool_input::ToolInput, blocked_path: Option<&str>, places: &Places) -> Option<Vec<String>> {
    let theirs = are_the_persons(host, &places.project);
    remembered_among(tool, input, blocked_path, places, contents::rules_in_use(host, &real(&places.project), theirs))
}

fn remembered_among(tool: &str, input: &crate::domain::tool_input::ToolInput, blocked_path: Option<&str>, places: &Places, mut allowed: Vec<String>) -> Option<Vec<String>> {
    if blocked_path.is_some() {
        return None;
    }
    let rules = rules_for(tool, input, None, places).ok()?;
    if let Some(home) = &places.home {
        allowed.extend(load(&user_settings_path(home)).map(|s| s.list(List::Allow)).unwrap_or_default());
    }
    (!rules.is_empty() && rules.iter().all(|r| allowed.contains(r))).then_some(rules)
}

/// Claude Code's `plansDirectory`: the project's local settings before its shared ones before the
/// person's, each only where Claude Code is told to read it.
pub fn plans_directory(host: &dyn Host, project: &Path, home: Option<&Path>) -> Option<String> {
    let set_in = |file: PathBuf| load(&file).ok()?.text("plansDirectory");
    let shared = || crate::application::extension_hooks::trust::project_settings_trusted(project).then(|| set_in(project.join(".claude").join("settings.json"))).flatten();
    set_in(local_settings_path(project)).filter(|_| local_settings_trusted(host, project)).or_else(shared).or_else(|| set_in(user_settings_path(home?)))
}

/// Save what `always` says into the project's local settings: the rule and the folder in ONE
/// write, so either both are there afterwards or neither is (a rule without its folder would
/// be asked about again; a folder without its rule is more than was approved). A file that is not
/// the person's gets the rule alone. Kael keeps the yes to the folder itself too, after that. False
/// when everything was already there.
pub fn save_always(project: &Path, always: &Always) -> Result<bool, SettingsError> {
    let theirs = local_settings_of(&SystemHost, &real(project));
    let saved = update(project, |settings| {
        #[allow(clippy::unnecessary_fold)] // `any` would stop at the first rule already there.
        let rule_added = always.rules.iter().fold(false, |added, rule| settings.add(List::Allow, rule) || added);
        let folder_added = always.folder.as_deref().filter(|_| theirs).is_some_and(|dir| settings.add(List::Directories, &dir.to_string_lossy()));
        rule_added || folder_added
    })?;
    let saved = contents::wrote(&SystemHost, &real(project), &always.rules, true)? || saved;
    match always.folder.as_deref() {
        Some(folder) => Ok(give(project, &real(folder))? || saved),
        None => Ok(saved),
    }
}

/// Read a settings file: a missing file is an empty document, a file that cannot be read
/// or parsed is an error (and is never replaced).
pub fn load(path: &Path) -> Result<Settings, SettingsError> {
    match kael_shared::application::file_of_anybody::read_to_string(path) {
        Ok(text) if text.trim().is_empty() => Ok(Settings::empty()),
        Ok(text) => Settings::parse(text.trim_start_matches('\u{feff}'), path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::empty()),
        Err(e) => Err(SettingsError(format!("{}: cannot read it ({e})", path.display()))),
    }
}

/// Write `text` to `path` through a private temporary file in the same folder and a
/// rename, so a reader (Claude Code) sees the old file or the new one, never half of it.
fn write_private_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static WRITE_SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().map_or_else(|| "settings".into(), |n| n.to_string_lossy().into_owned());
    let seq = WRITE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".{name}.{}.{seq}.tmp", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let result = (|| {
        let mut file = options.open(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Load the project's local settings, apply `edit`, and write the file back only when `edit`
/// changed something, remembering what was written (see [`local_settings_trusted`]) and, before,
/// what in it may have come with the project: that does not count from then on because Kael wrote to
/// the file. Returns whether it did.
fn update(project: &Path, edit: impl FnOnce(&mut Settings) -> bool) -> Result<bool, SettingsError> {
    static SETTINGS_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = SETTINGS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = local_settings_path(project);
    let mut settings = load(&path)?;
    let folder = &real(project);
    let is_new = path.symlink_metadata().is_err();
    if !is_new {
        settings_changed(&SystemHost, folder)?;
    } else if !in_repository(folder) {
        contents::count_only_a_yes(&SystemHost, folder, true)?;
    } else {
        first_look(&SystemHost, folder)?;
    }
    settled(&SystemHost, project);
    let before = settings.clone();
    if !edit(&mut settings) {
        return Ok(false);
    }
    let besides = |a: &Settings, b: &Settings, list| a.list(list).into_iter().filter(|entry| !b.list(list).contains(entry)).collect::<Vec<_>>();
    let added = besides(&settings, &before, List::Directories);
    let removed = besides(&before, &settings, List::Allow);
    let text = settings.to_text();
    write_private_atomic(&path, &text).map_err(|e| SettingsError(format!("{}: cannot write it ({e})", path.display())))?;
    if is_new {
        settings_changed(&SystemHost, folder)?;
    }
    if let Some(state) = kael_shared::infrastructure::jsonl_log::state_dir() {
        record_written(&state, project, &text);
    }
    contents::wrote(&SystemHost, folder, &removed, false)?;
    if !added.is_empty() {
        let home = SystemHost.home();
        folders::wrote(&SystemHost, project, added, |entry| path_of(entry, project, home.as_deref().map(Path::new)));
    }
    Ok(true)
}

/// Add an allow rule to the project's local settings. False when it was already there.
pub fn add_allow_rule(project: &Path, rule: &str) -> Result<bool, SettingsError> {
    let added = update(project, |s| s.add(List::Allow, rule))?;
    Ok(contents::wrote(&SystemHost, &real(project), &[rule.into()], true)? || added)
}

/// Remove an allow rule from the project's local settings. False when it was not there.
pub fn remove_allow_rule(project: &Path, rule: &str) -> Result<bool, SettingsError> {
    update(project, |s| s.remove(List::Allow, rule))
}

/// What becomes of the folders in the local settings of `project`.
fn settled(host: &dyn Host, project: &Path) -> folders::Settled {
    settled_in(host, project, project, || whose_settings(host, &real(project))).unwrap_or_default()
}

/// What becomes of those in the settings of `holder` on a turn in `project`; `whose`: see
/// [`folders::settle`]. An error when the file cannot be read.
fn settled_in(host: &dyn Host, project: &Path, holder: &Path, whose: impl FnOnce() -> Whose) -> Result<folders::Settled, SettingsError> {
    let entries = load(&local_settings_path(holder))?.list(List::Directories);
    let home = host.home().map(PathBuf::from);
    Ok(folders::settle(host, folders::Named { project, holder, file: LOCAL_SETTINGS, entries }, whose, |entry| path_of(entry, holder, home.as_deref())))
}

/// To be called before Codex starts with `writable`, the folders that its commands may write to
/// without a question. They can then write the local settings there and in the folders below, so
/// a folder that turns up in such a file later waits for the person's yes ([`folders::settle`]).
pub fn before_codex_writes(host: &dyn Host, writable: &[PathBuf]) {
    let home = host.home().map(PathBuf::from);
    let holders: Vec<PathBuf> = writable.iter().filter(|folder| folder.is_dir()).map(|folder| real(folder)).collect();
    let named = |holder: &PathBuf| load(&local_settings_path(holder)).map(|settings| settings.list(List::Directories)).ok();
    let mut entries: Vec<Option<Vec<String>>> = holders.iter().map(named).collect();
    for (holder, entries) in holders.iter().zip(&mut entries) {
        let named = folders::Named { project: holder, holder, file: LOCAL_SETTINGS, entries: entries.clone().unwrap_or_default() };
        folders::settle(host, named, || whose_settings(host, holder), |entry| path_of(entry, holder, home.as_deref()));
        match whose_settings(host, holder) {
            Whose::Persons => contents::remember(host, holder),
            Whose::Unknown => *entries = None,
            Whose::Projects => {}
        }
    }
    for (holder, entries) in holders.iter().zip(entries) {
        contents::remember_before_codex(host, holder);
        folders::remember_before_codex(host, holder, entries, |entry| path_of(entry, holder, home.as_deref()));
    }
}

/// The folders besides `project` its turns may use, and those of its local settings that wait. Also the
/// ones that wait in the person's settings of the repository's root or the main checkout: Claude Code
/// runs without those files because of them.
fn project_folders(host: &dyn Host, project: &Path) -> (Vec<PathBuf>, Vec<WaitingFolder>) {
    let settled = settled(host, project);
    let mut given: Vec<PathBuf> = settled.own.iter().map(PathBuf::from).collect();
    for folder in settled.given.into_iter().chain(folders::given(host, project)) {
        if !given.iter().any(|known| real(&project.join(known)) == folder) {
            given.push(folder);
        }
    }
    let mut waiting = settled.waiting;
    for holder in read_in(host, project).into_iter().skip(1).filter(|holder| local_settings_of(host, holder)) {
        let elsewhere = settled_in(host, project, &holder, || Whose::Persons).unwrap_or_default().waiting;
        let new: Vec<WaitingFolder> = elsewhere.into_iter().filter(|w| w.folder.is_some() && !waiting.iter().any(|known| known.folder == w.folder)).collect();
        waiting.extend(new);
    }
    (given, waiting)
}

/// Whether Claude Code may read the local settings in `project` as the person's
/// ([`local_settings_trusted`]): not while a folder waits in one of the files it would read, since
/// it would use that folder too, nor when Kael cannot tell what one of them holds.
pub fn claude_may_read_local(host: &dyn Host, project: &Path) -> bool {
    let project = &real(project);
    let folders = up_to(project, &[".git"]);
    let main = folders.last().map(|root| main_repositories(root)).unwrap_or_default();
    let trusted = local_settings_trusted(host, project);
    let whose = |holder: &Path| if trusted { Whose::Persons } else { whose_settings(host, holder) };
    let waits = |holder: &Path| !settled_in(host, project, holder, || whose(holder)).is_ok_and(|settled| settled.waiting.is_empty());
    let waiting = folders.into_iter().chain(main.iter().map(PathBuf::as_path)).filter(|holder| waits(holder)).count();
    trusted && waiting == 0
}

/// Folders that a turn in `project` must not have: those that wait in its local settings and those
/// the person took back.
pub fn folders_held_back(host: &dyn Host, project: &Path) -> Vec<PathBuf> {
    settled(host, project).waiting.into_iter().filter_map(|w| w.folder).chain(folders::taken_back(host, project)).collect()
}

/// Give the project an additional directory, which its turns may then read and edit. False when it
/// already had a yes. Local settings of the person's get it too, for Claude Code by itself.
pub fn add_directory(project: &Path, dir: &Path) -> Result<bool, SettingsError> {
    let saved = local_settings_of(&SystemHost, &real(project)) && update(project, |s| s.add(List::Directories, &dir.to_string_lossy()))?;
    Ok(give(project, &real(dir))? || saved)
}

/// Keep the yes to `folder` for `project`, and where it waits in the person's settings of the repository's
/// root or the main checkout: like one to the other settings there, it holds for Kael's workers too.
fn give(project: &Path, folder: &Path) -> Result<bool, SettingsError> {
    let given = folders::give(&SystemHost, project, folder)?;
    for holder in read_in(&SystemHost, project).into_iter().skip(1).filter(|holder| local_settings_of(&SystemHost, holder)) {
        let settled = settled_in(&SystemHost, &holder, &holder, || Whose::Persons).unwrap_or_default();
        if settled.waiting.iter().any(|waiting| waiting.folder.as_deref() == Some(folder)) {
            folders::give(&SystemHost, &holder, folder)?;
        }
    }
    Ok(given)
}

/// Take an additional directory away, `dir` as the settings have it or as the folder it is. False
/// when the project does not have it. Settings that are not the person's stay as they are; theirs
/// lose the entry, also one that waited. Settings that cannot be read are no reason to keep a yes.
pub fn remove_directory(project: &Path, dir: &str) -> Result<bool, SettingsError> {
    let home = SystemHost.home();
    let folder = |entry: &str| folders::place(&path_of(entry, project, home.as_deref().map(Path::new)));
    let gone = folder(dir);
    let from_file = || {
        let named = load(&local_settings_path(project))?.list(List::Directories);
        let entries: Vec<String> = named.into_iter().filter(|entry| entry == dir || folder(entry) == gone).collect();
        Ok(!entries.is_empty() && update(project, |s| entries.iter().filter(|entry| s.remove(List::Directories, entry)).count() > 0)?)
    };
    let changed = if local_settings_of(&SystemHost, &real(project)) { from_file() } else { Ok(false) };
    let was_own = *changed.as_ref().unwrap_or(&false);
    let mut removed = was_own;
    for folder in [gone.as_path(), Path::new(dir)] {
        removed |= folders::take(&SystemHost, project, folder, was_own)?;
    }
    if removed { Ok(true) } else { changed }
}

/// The folder a `/permissions dir` argument names: `~` and a relative path resolved, and it
/// has to exist as a folder, so a typo is not saved as a rule that never matches.
pub fn resolve_dir(arg: &str, project: &Path, home: Option<&Path>) -> Result<PathBuf, String> {
    let path = path_of(arg, project, home);
    let dir = path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))?;
    if dir.is_dir() {
        Ok(dir)
    } else {
        Err(format!("{} is not a folder", dir.display()))
    }
}

/// The path that `arg` means, `~` and a relative one resolved.
fn path_of(arg: &str, project: &Path, home: Option<&Path>) -> PathBuf {
    let arg = arg.trim();
    match (arg.strip_prefix("~/"), arg, home) {
        (Some(rest), _, Some(home)) => home.join(rest),
        (None, "~", Some(home)) => home.to_path_buf(),
        _ => project.join(arg),
    }
}

/// The project's rules and folders and, read-only, the user-level allow list.
pub fn listing(project: &Path, home: Option<&Path>) -> Listing {
    let local_path = local_settings_path(project);
    let mut problems = Vec::new();
    let mut read = |path: &Path| match load(path) {
        Ok(s) => s,
        Err(e) => {
            problems.push(e.0);
            Settings::empty()
        }
    };
    let local = read(&local_path);
    let (given, waiting) = project_folders(&SystemHost, project);
    let in_use = contents::rules_in_use(&SystemHost, &real(project), are_the_persons(&SystemHost, project));
    let user_path = home.map(user_settings_path);
    let user = user_path.as_deref().map(&mut read).unwrap_or_else(Settings::empty);
    Listing {
        allow: local.list(List::Allow),
        new_rules: local.list(List::Allow).into_iter().filter(|rule| !in_use.contains(rule)).collect(),
        directories: given.iter().map(|folder| folder.to_string_lossy().into_owned()).collect(),
        waiting,
        user_allow: user.list(List::Allow),
        local_path,
        user_path,
        problems,
    }
}

/// The settings files Claude Code reads, as the approval ports see them.
pub struct ClaudeSettingsFiles {
    /// Git's safety options for the "is the local file committed?" check.
    pub host: std::sync::Arc<dyn Host>,
    /// The folders that other files of the project ask for.
    pub asked_elsewhere: fn(&Path) -> Vec<WaitingFolder>,
}

impl crate::application::ports::RememberedRules for ClaudeSettingsFiles {
    fn remembered(&self, tool: &str, input: &crate::domain::tool_input::ToolInput, blocked_path: Option<&str>, places: &Places) -> Option<Vec<String>> {
        remembered(&*self.host, tool, input, blocked_path, places)
    }

    fn allows_by_rule(&self, tool: &str, command: Option<&str>, places: &Places) -> bool {
        let theirs = are_the_persons(&*self.host, &places.project);
        let mut allowed = contents::rules_in_use(&*self.host, &real(&places.project), theirs);
        if let Some(home) = &places.home {
            allowed.extend(load(&user_settings_path(home)).map(|s| s.list(List::Allow)).unwrap_or_default());
        }
        crate::domain::permission_rule::allowed_by(&allowed, tool, command)
    }

    fn save_always(&self, project: &Path, always: &Always) -> Result<bool, SettingsError> {
        save_always(project, always)
    }

    fn folders(&self, project: &Path) -> (Vec<PathBuf>, Vec<WaitingFolder>) {
        let (given, mut waiting) = project_folders(&*self.host, project);
        let is_given = |folder: &PathBuf| given.iter().any(|given| real(&project.join(given)) == *folder);
        for asked in (self.asked_elsewhere)(project) {
            if asked.folder.as_ref().is_none_or(|folder| !is_given(folder) && !waiting.iter().any(|w| w.folder.as_ref() == Some(folder))) {
                waiting.push(asked);
            }
        }
        (given, waiting)
    }

    fn new_settings(&self, project: &Path) -> Vec<NewSettings> {
        new_settings(&*self.host, project)
    }

    fn plans_directory(&self, project: &Path, home: Option<&Path>) -> Option<String> {
        plans_directory(&*self.host, project, home)
    }
}

impl crate::application::ports::PermissionsEditor for ClaudeSettingsFiles {
    fn add_allow_rule(&self, project: &Path, rule: &str) -> Result<bool, SettingsError> {
        add_allow_rule(project, rule)
    }

    fn remove_allow_rule(&self, project: &Path, rule: &str) -> Result<bool, SettingsError> {
        remove_allow_rule(project, rule)
    }

    fn add_directory(&self, project: &Path, dir: &Path) -> Result<bool, SettingsError> {
        add_directory(project, dir)
    }

    fn listing(&self, project: &Path, home: Option<&Path>) -> Listing {
        listing(project, home)
    }
}

#[cfg(test)]
mod tests;
