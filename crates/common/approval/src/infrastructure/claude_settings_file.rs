//! Reading and writing the settings files Claude Code reads, and the rules already saved there.
//!
//! Claude Code reads `<project>/.claude/settings.local.json` itself, so "always allow"
//! and `/permissions` only have to keep that file right: merge into what is there (every
//! key this module does not know is kept), never write a file that could not be read
//! back, never duplicate a rule, replace the file atomically and keep it private (0600).

use std::path::{Path, PathBuf};

use crate::domain::always_plan::Always;
use crate::domain::grantable::Places;
use crate::domain::listing::{Listing, WaitingFolder};
use crate::domain::rule_policy::rules_for;
use kael_shared::application::host::Host;
use crate::domain::settings_document::{local_settings_path, user_settings_path, List, SettingsError, LOCAL_SETTINGS};
use crate::infrastructure::settings_json::Settings;
use kael_shared::infrastructure::project_folders::{main_repository, real, up_to};
use kael_shared::infrastructure::system_host::SystemHost;

mod given_folders;

/// Whether the local settings Claude Code reads in `project` may count as the person's own
/// (passed to it as a settings source, and read for remembered rules). It reads the ones of the
/// folder it runs in, of the repository's root and, in a worktree, of the main checkout, all as
/// one source, so each of them has to be the person's.
pub fn local_settings_trusted(host: &dyn Host, project: &Path) -> bool {
    let project = &real(project);
    let folders = up_to(project, &[".git"]);
    let main = folders.last().and_then(|root| main_repository(root));
    let elsewhere = folders.iter().skip(1).copied().chain(main.as_deref()).filter(|folder| local_settings_path(folder).symlink_metadata().is_ok());
    std::iter::once(project.as_path()).chain(elsewhere).all(|folder| local_settings_of(host, folder))
}

/// Whether the local settings of this one folder are the person's own ([`origin_of`]). Outside a
/// git repository (or with no git program) only when Kael wrote the file as it is now, since a file
/// shipped in a zip or tarball looks just like the person's own there
/// (`domain::rule_policy::local_settings_trusted`).
fn local_settings_of(host: &dyn Host, folder: &Path) -> bool {
    use crate::domain::rule_policy::local_settings_trusted;
    local_settings_path(folder).symlink_metadata().is_err()
        || local_settings_trusted(origin_of(host, folder, LOCAL_SETTINGS, "*etting*.local.j*on"), || host.state_dir().is_some_and(|state| written_by_jev(&state, folder)))
}

/// Whether `folder/.codex/config.toml` is one that the person keeps for themselves in a
/// repository, by the same signs as their local settings.
pub fn own_codex_config(host: &dyn Host, folder: &Path) -> bool {
    origin_of(host, folder, ".codex/config.toml", "config.toml") == crate::domain::rule_policy::LocalSettingsOrigin::Untracked
}

/// Where `file`, in a folder of `folder`, comes from. It is the project's when it is committed,
/// also as a link, or in a folder that installing packages fills, and when a committed link leads
/// somewhere that something else fills. `pattern`: see [`committed`].
fn origin_of(host: &dyn Host, folder: &Path, file: &str, pattern: &str) -> crate::domain::rule_policy::LocalSettingsOrigin {
    use crate::domain::rule_policy::LocalSettingsOrigin;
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
    committed(host, &holder.join(name), pattern)
}

/// Whether `path` is committed to the repository its folder is in, as the entry it is: a link
/// is one itself. `pattern` matches its name in any letter case (`s` can also be written `ſ`).
/// Also yes when git failed in a way that could be the repository's doing (a folder owned by
/// someone else, "dubious ownership", a damaged index, committed files that pass for a
/// repository).
fn committed(host: &dyn Host, path: &Path, pattern: &str) -> crate::domain::rule_policy::LocalSettingsOrigin {
    use crate::domain::rule_policy::{local_settings_origin, LocalSettingsOrigin};
    let Some(folder) = path.parent() else { return LocalSettingsOrigin::Tracked };
    match git_in(host, folder, &["ls-files", "-z", "--", &format!(":(top,icase,glob)**/{pattern}")]) {
        Ok(out) => {
            let mut listed = out.stdout.split(|b| *b == 0).filter(|path| !path.is_empty()).map(|path| folder.join(String::from_utf8_lossy(path).as_ref()));
            local_settings_origin(out.status.code(), listed.any(|listed| same_entry(&listed, path)), &String::from_utf8_lossy(&out.stderr))
        }
        Err(_) => LocalSettingsOrigin::NoRepository,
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
    let bytes = match std::fs::read(local_settings_path(project)) {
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
    remembered_with_local_trust(tool, input, blocked_path, places, local_settings_trusted(host, &places.project))
}

fn remembered_with_local_trust(tool: &str, input: &crate::domain::tool_input::ToolInput, blocked_path: Option<&str>, places: &Places, local_trusted: bool) -> Option<Vec<String>> {
    if blocked_path.is_some() {
        return None;
    }
    let rules = rules_for(tool, input, None, places).ok()?;
    let mut allowed = if local_trusted {
        load(&local_settings_path(&places.project)).map(|s| s.list(List::Allow)).unwrap_or_default()
    } else {
        Vec::new()
    };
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
/// be asked about again; a folder without its rule is more than was approved). Where that file is
/// not the person's, the folder goes to their own list instead, after the rule. False when
/// everything was already there.
pub fn save_always(project: &Path, always: &Always) -> Result<bool, SettingsError> {
    let theirs = local_settings_of(&SystemHost, &real(project));
    let saved = update(project, |settings| {
        #[allow(clippy::unnecessary_fold)] // `any` would stop at the first rule already there.
        let rule_added = always.rules.iter().fold(false, |added, rule| settings.add(List::Allow, rule) || added);
        let folder_added = always.folder.as_deref().filter(|_| theirs).is_some_and(|dir| settings.add(List::Directories, &dir.to_string_lossy()));
        rule_added || folder_added
    })?;
    match always.folder.as_deref().filter(|_| !theirs) {
        Some(folder) => Ok(given_folders::set(given_folders::user_dir(project).as_deref(), project, &real(folder), true)? || saved),
        None => Ok(saved),
    }
}

/// Read a settings file: a missing file is an empty document, a file that cannot be read
/// or parsed is an error (and is never replaced).
pub fn load(path: &Path) -> Result<Settings, SettingsError> {
    match std::fs::read_to_string(path) {
        Ok(text) if text.trim().is_empty() => Ok(Settings::empty()),
        Ok(text) => Settings::parse(&text, path),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::empty()),
        Err(e) => Err(SettingsError(format!("{}: cannot read it ({e})", path.display()))),
    }
}

/// Write `text` to `path` through a private temporary file in the same folder and a
/// rename, so a reader (Claude Code) sees the old file or the new one, never half of it.
fn write_private_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().map_or_else(|| "settings".into(), |n| n.to_string_lossy().into_owned());
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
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
/// changed something, remembering what was written (see [`local_settings_trusted`]): not when the
/// file came with the project and asks for a folder that waits, since Claude Code, told to read
/// the file, would use that folder too. Returns whether it did.
fn update(project: &Path, edit: impl FnOnce(&mut Settings) -> bool) -> Result<bool, SettingsError> {
    let path = local_settings_path(project);
    let theirs = local_settings_of(&SystemHost, &real(project));
    let mut settings = load(&path)?;
    if !edit(&mut settings) {
        return Ok(false);
    }
    let text = settings.to_text();
    write_private_atomic(&path, &text).map_err(|e| SettingsError(format!("{}: cannot write it ({e})", path.display())))?;
    let waits = || !Folders::of(&settings.list(List::Directories), false, given_folders::user_dir(project).as_deref(), project, SystemHost.home().as_deref()).waiting.is_empty();
    if let Some(state) = kael_shared::infrastructure::jsonl_log::state_dir().filter(|_| theirs || !waits()) {
        record_written(&state, project, &text);
    }
    Ok(true)
}

/// Add an allow rule to the project's local settings. False when it was already there.
pub fn add_allow_rule(project: &Path, rule: &str) -> Result<bool, SettingsError> {
    update(project, |s| s.add(List::Allow, rule))
}

/// Remove an allow rule from the project's local settings. False when it was not there.
pub fn remove_allow_rule(project: &Path, rule: &str) -> Result<bool, SettingsError> {
    update(project, |s| s.remove(List::Allow, rule))
}

/// The folders besides `project` its turns may use.
struct Folders {
    given: Vec<PathBuf>,
    waiting: Vec<WaitingFolder>,
}

impl Folders {
    /// From the `entries` of its local settings, which count by themselves only when the file is
    /// the person's (`theirs`), and what they gave it otherwise (kept in `user`).
    fn of(entries: &[String], theirs: bool, user: Option<&Path>, project: &Path, home: Option<&str>) -> Self {
        let mut given: Vec<PathBuf> = if theirs { entries.iter().map(PathBuf::from).collect() } else { Vec::new() };
        for folder in given_folders::of(user, project) {
            if !given.iter().any(|known| real(known) == folder) {
                given.push(folder);
            }
        }
        let mut waiting = Vec::new();
        for entry in entries.iter().filter(|_| !theirs) {
            let folder = resolve_dir(entry, project, home.map(Path::new)).ok().map(|folder| real(&folder));
            match folder {
                Some(folder) if given.contains(&folder) => {}
                Some(folder) if given_folders::in_the_repository(user, project, &folder) => given.push(folder),
                folder => waiting.push(WaitingFolder { entry: entry.clone(), folder, file: LOCAL_SETTINGS }),
            }
        }
        Self { given, waiting }
    }

    fn read(host: &dyn Host, project: &Path) -> Self {
        let entries = load(&local_settings_path(project)).map(|s| s.list(List::Directories)).unwrap_or_default();
        let theirs = entries.is_empty() || local_settings_of(host, &real(project));
        Self::of(&entries, theirs, given_folders::user_dir(project).as_deref(), project, host.home().as_deref())
    }
}

/// Give the project an additional directory, which its turns may then read and edit: in its local
/// settings, or in the person's own list where that file is not theirs. False when it already
/// had it.
pub fn add_directory(project: &Path, dir: &Path) -> Result<bool, SettingsError> {
    if local_settings_of(&SystemHost, &real(project)) {
        update(project, |s| s.add(List::Directories, &dir.to_string_lossy()))
    } else {
        given_folders::set(given_folders::user_dir(project).as_deref(), project, &real(dir), true)
    }
}

/// Take an additional directory away, `dir` as the settings have it or as the folder it is. False
/// when the project does not have it.
pub fn remove_directory(project: &Path, dir: &str) -> Result<bool, SettingsError> {
    let home = SystemHost.home();
    let folder = |entry: &str| resolve_dir(entry, project, home.as_deref().map(Path::new)).map_or_else(|_| PathBuf::from(entry), |folder| real(&folder));
    let gone = folder(dir);
    let removed = update(project, |s| {
        let entries: Vec<String> = s.list(List::Directories).into_iter().filter(|entry| entry == dir || folder(entry) == gone).collect();
        entries.iter().filter(|entry| s.remove(List::Directories, entry)).count() > 0
    })?;
    Ok(given_folders::set(given_folders::user_dir(project).as_deref(), project, &gone, false)? || removed)
}

/// The folder a `/permissions dir` argument names: `~` and a relative path resolved, and it
/// has to exist as a folder, so a typo is not saved as a rule that never matches.
pub fn resolve_dir(arg: &str, project: &Path, home: Option<&Path>) -> Result<PathBuf, String> {
    let arg = arg.trim();
    let path = match (arg.strip_prefix("~/"), arg, home) {
        (Some(rest), _, Some(home)) => home.join(rest),
        (None, "~", Some(home)) => home.to_path_buf(),
        _ => project.join(arg),
    };
    let dir = path.canonicalize().map_err(|e| format!("{}: {e}", path.display()))?;
    if dir.is_dir() {
        Ok(dir)
    } else {
        Err(format!("{} is not a folder", dir.display()))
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
    let folders = Folders::read(&SystemHost, project);
    let user_path = home.map(user_settings_path);
    let user = user_path.as_deref().map(&mut read).unwrap_or_else(Settings::empty);
    Listing {
        allow: local.list(List::Allow),
        directories: folders.given.iter().map(|folder| folder.to_string_lossy().into_owned()).collect(),
        waiting: folders.waiting,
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

    fn save_always(&self, project: &Path, always: &Always) -> Result<bool, SettingsError> {
        save_always(project, always)
    }

    fn extra_directories(&self, project: &Path) -> Vec<PathBuf> {
        Folders::read(&*self.host, project).given
    }

    fn folders_waiting(&self, project: &Path) -> Vec<WaitingFolder> {
        let Folders { given, mut waiting } = Folders::read(&*self.host, project);
        for asked in (self.asked_elsewhere)(project) {
            let known = |folder: &PathBuf| given.iter().any(|g| real(g) == *folder) || waiting.iter().any(|w| w.folder.as_ref() == Some(folder));
            if !asked.folder.as_ref().is_some_and(known) {
                waiting.push(asked);
            }
        }
        waiting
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
