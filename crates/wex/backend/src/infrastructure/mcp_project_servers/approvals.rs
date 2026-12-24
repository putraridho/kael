//! The person's yes to a project's servers, kept in their Kael folder.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kael_shared::domain::sha256;
use kael_shared::infrastructure::private_file;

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
    pub(super) fn read(user: &Path) -> Self {
        let lines = |path: PathBuf| std::fs::read_to_string(path).unwrap_or_default();
        Self {
            servers: lines(servers_file(user)).lines().filter_map(|l| l.rsplit_once('\t')).map(|(k, h)| (k.to_string(), h.to_string())).collect(),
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
        let in_main = main_folder(folder);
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
            && std::fs::read(folder.join(ProjectFile::Shared.name())).is_ok_and(|bytes| {
                let line = format!("{}\t{}", folder.display(), sha256::hex(&bytes));
                self.whole.contains(&line) || self.whole.contains(&format!(r"\\?\{line}"))
            })
    }

    fn write(&self, user: &Path) -> Result<(), String> {
        let text: String = self.servers.iter().map(|(key, hash)| format!("{key}\t{hash}\n")).collect();
        private_file::write_atomic(&servers_file(user), &text).map_err(|e| format!("could not save the approval: {e}"))
    }
}

/// The folder of the main repository that `folder`, in one of its worktrees, is a copy of.
fn main_folder(folder: &Path) -> Option<PathBuf> {
    let root = files::upwards(folder).find(|d| d.join(".git").exists())?;
    let main = files::known_main_repository(root)?;
    let below = folder.strip_prefix(root).ok()?;
    Some(if below.as_os_str().is_empty() { main } else { main.join(below) })
}

/// Say yes to `servers` as they are here.
pub fn approve_by<'a>(user: &Path, servers: impl IntoIterator<Item = &'a ProjectServer>) -> Result<(), String> {
    add(user, servers.into_iter().map(|s| (s.key(), s.hash())))
}

/// Say yes to `rules` as they are here.
pub fn approve_rules(user: &Path, rules: &[CodexRules]) -> Result<(), String> {
    add(user, rules.iter().map(|r| (r.key_in(&r.folder), r.hash())))
}

fn add(user: &Path, given: impl Iterator<Item = (Option<String>, String)>) -> Result<(), String> {
    let mut approvals = Approvals::read(user);
    for (key, hash) in given {
        approvals.servers.insert(key.ok_or("the folder's path cannot be stored")?, hash);
    }
    approvals.write(user)
}

/// [`approve_by`] in the person's own approvals.
pub fn approve<'a>(dir: &Path, servers: impl IntoIterator<Item = &'a ProjectServer>) -> Result<(), String> {
    approve_by(&super::user_dir(dir).ok_or("no user folder to keep the approval in")?, servers)
}

/// Take back the yes to the server `name` of `dir`'s own `.mcp.json`, once it is removed: if it
/// ever comes back, it is asked about again.
pub fn forget(dir: &Path, name: &str) -> Result<(), String> {
    super::user_dir(dir).map_or(Ok(()), |user| forget_by(&user, dir, name))
}

/// [`forget`] with the approvals kept in `user`.
pub fn forget_by(user: &Path, dir: &Path, name: &str) -> Result<(), String> {
    let gone = ProjectServer { name: name.to_string(), file: ProjectFile::Shared, folder: files::real(dir), entry: Default::default(), approval: Approval::Waiting, taken_by: None };
    let mut approvals = Approvals::read(user);
    match gone.key().and_then(|key| approvals.servers.remove(&key)) {
        Some(_) => approvals.write(user),
        None => Ok(()),
    }
}
