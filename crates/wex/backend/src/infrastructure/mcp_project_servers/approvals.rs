//! The person's yes to a project's servers, kept in their Kael folder.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kael_shared::domain::sha256;
use kael_shared::infrastructure::settings_file;

use super::{files, key_of, Approval, CodexRules, ProjectFile, ProjectServer};

/// The approvals file: `folder<TAB>file<TAB>"name"<TAB>sha256 of the entry`, a line per server
/// and per file of Codex rules.
fn servers_file(user: &Path) -> PathBuf {
    user.join("mcp-approved-servers")
}

/// The file of Kael 1.70 and older: `folder<TAB>sha256 of its .mcp.json`, for the whole file.
fn whole_files(user: &Path) -> PathBuf {
    user.join("mcp-approved-projects")
}

#[derive(Default)]
pub(super) struct Approvals {
    servers: BTreeMap<String, String>,
    whole: BTreeSet<String>,
}

impl Approvals {
    fn servers(text: &str) -> BTreeMap<String, String> {
        text.lines().filter_map(|l| l.rsplit_once('\t')).map(|(k, h)| (k.to_string(), h.to_string())).collect()
    }

    pub(super) fn read(user: &Path) -> Self {
        let lines = |path: PathBuf| std::fs::read_to_string(path).unwrap_or_default();
        Self {
            servers: Self::servers(&lines(servers_file(user))),
            whole: lines(whole_files(user)).lines().map(str::to_string).collect(),
        }
    }

    /// Whether `server` has a yes. One given in the repository holds in its worktrees, where
    /// Kael's workers run, for the same entry in the same place.
    pub(super) fn of(&self, server: &ProjectServer) -> Approval {
        self.given(&server.folder, |folder| key_of(folder, server.file.name(), &server.name), &server.hash())
    }

    /// [`Approvals::of`] for a file of rules.
    pub(super) fn of_rules(&self, rules: &CodexRules) -> Approval {
        self.given(&rules.folder, |folder| rules.key_in(folder), &rules.hash())
    }

    fn given(&self, folder: &Path, key_in: impl Fn(&Path) -> Option<String>, now: &str) -> Approval {
        let in_main = files::in_main_repository(folder);
        let given: Vec<&String> = [Some(folder), in_main.as_deref()].into_iter().flatten().filter_map(|f| self.servers.get(&key_in(f)?)).collect();
        if given.iter().any(|hash| *hash == now) {
            Approval::Approved
        } else if given.is_empty() {
            Approval::Waiting
        } else {
            Approval::Changed
        }
    }

    /// The older yes: to the whole `.mcp.json` as it still is. Only for a file of one server,
    /// since Kael could give it to the others too without showing them.
    pub(super) fn of_whole_file(&self, folder: &Path, servers: usize) -> bool {
        servers == 1
            && !self.whole.is_empty()
            && kael_shared::application::file_of_anybody::read(&folder.join(ProjectFile::Shared.name())).is_ok_and(|bytes| {
                let line = format!("{}\t{}", folder.display(), sha256::hex(&bytes));
                self.whole.contains(&line) || self.whole.contains(&format!(r"\\?\{line}"))
            })
    }

    /// Changes the servers that have a yes, also while another Kael does.
    fn change(user: &Path, edit: impl FnOnce(&mut BTreeMap<String, String>)) -> Result<(), String> {
        settings_file::update(&servers_file(user), true, |text| {
            let mut servers = Self::servers(text);
            edit(&mut servers);
            Ok(servers.iter().map(|(key, hash)| format!("{key}\t{hash}\n")).collect())
        })
        .map_err(|e| format!("could not save the approval: {e}"))
    }
}

/// Say yes to `servers` as they are here.
pub fn approve_by<'a>(user: &Path, servers: impl IntoIterator<Item = &'a ProjectServer>) -> Result<(), String> {
    give(user, servers.into_iter().map(|server| (server.key(), server.hash())))
}

/// Say yes to `rules` as they are here.
pub fn approve_rules(user: &Path, rules: &[CodexRules]) -> Result<(), String> {
    give(user, rules.iter().map(|r| (r.key_in(&r.folder), r.hash())))
}

fn give(user: &Path, given: impl Iterator<Item = (Option<String>, String)>) -> Result<(), String> {
    let given = given.map(|(key, hash)| Ok((key.ok_or("the folder's path cannot be stored")?, hash))).collect::<Result<Vec<_>, String>>()?;
    Approvals::change(user, |servers| servers.extend(given))
}

/// [`approve_by`] in the person's own approvals.
pub fn approve<'a>(dir: &Path, servers: impl IntoIterator<Item = &'a ProjectServer>) -> Result<(), String> {
    approve_by(&super::user_dir(dir).ok_or("no user folder to keep the approval in")?, servers)
}

/// Take back the yes to the server `name` of `dir`'s own `.mcp.json`, once it is removed: if it
/// ever comes back, it is asked about again.
pub fn forget(dir: &Path, name: &str) -> Result<(), String> {
    forget_from(dir, name, ProjectFile::Shared)
}

/// [`forget`] for a server of `file`.
pub(in crate::infrastructure) fn forget_from(dir: &Path, name: &str, file: ProjectFile) -> Result<(), String> {
    super::user_dir(dir).map_or(Ok(()), |user| forget_in(&user, dir, name, file))
}

/// [`forget`] for `.mcp.json`, with the approvals kept in `user`.
pub fn forget_by(user: &Path, dir: &Path, name: &str) -> Result<(), String> {
    forget_in(user, dir, name, ProjectFile::Shared)
}

fn forget_in(user: &Path, dir: &Path, name: &str, file: ProjectFile) -> Result<(), String> {
    if file == ProjectFile::Shared {
        forget_whole_file(user, &files::real(dir))?;
    }
    let gone = ProjectServer { name: name.to_string(), file, folder: files::real(dir), entry: Default::default(), approval: Approval::Waiting, taken_by: None };
    let Some(key) = gone.key().filter(|key| Approvals::read(user).servers.contains_key(key)) else { return Ok(()) };
    Approvals::change(user, |servers| {
        servers.remove(&key);
    })
}

/// Takes back the older yes to the whole `.mcp.json` of `folder`.
fn forget_whole_file(user: &Path, folder: &Path) -> Result<(), String> {
    let of_it = |line: &str| line.rsplit_once('\t').is_some_and(|(of, _)| Path::new(of.strip_prefix(r"\\?\").unwrap_or(of)) == folder);
    let file = whole_files(user);
    if !std::fs::read_to_string(&file).is_ok_and(|text| text.lines().any(of_it)) {
        return Ok(());
    }
    settings_file::update(&file, true, |text| Ok(text.lines().filter(|line| !of_it(line)).map(|line| format!("{line}\n")).collect())).map_err(|e| format!("could not save the approval: {e}"))
}
