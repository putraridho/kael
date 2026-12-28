//! The MCP servers a project brings with it, and the person's yes to each one.
//!
//! A repository can hold a `.mcp.json` (Claude Code) or a `.codex/config.toml` (Codex), and a
//! server in it is a command that runs on the person's computer. So each one waits until the
//! person approves it, for either provider. A yes is kept with what the server runs: when a
//! `git pull` changes the entry, it waits again. So do the command rules it brings for Codex.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kael_shared::domain::sha256;
use serde_json::Value;

use super::codex::codex_plan::codex_home;
use approvals::Approvals;

mod approvals;
mod codex_rules;
mod files;
mod for_claude;
mod for_codex;
mod why;

pub(super) use approvals::forget_from;
pub use approvals::{approve, approve_by, approve_rules, forget, forget_by};
pub(super) use files::{own_text, settings, settings_text, settings_up_to, text_up_to};
pub use codex_rules::CodexRules;
pub(super) use for_claude::{claude_home, trust_in_claude, TrustInClaude, own_config_file as claude_config_file, scopes_of as claude_scopes};
pub use for_claude::{for_claude, ForClaude};
pub(super) use for_codex::plugins_of_the_project;
pub use for_codex::{for_codex, writable_roots, ForCodex, WritableRoots};
pub use why::Why;
pub(super) use for_codex::{is_off as codex_feature_is_off, own_config as own_codex_config, other_configs as other_codex_configs};

/// The file a project server is written in, which decides who reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProjectFile {
    /// `.mcp.json`: Claude Code, and what Kael runs through it.
    Shared,
    /// `.codex/config.toml`: Codex.
    Codex,
}

impl ProjectFile {
    /// Its path inside the folder that holds it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Shared => ".mcp.json",
            Self::Codex => ".codex/config.toml",
        }
    }
}

/// Whether the person said yes to a server or a file of rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Approval {
    /// Yes, to what it says now.
    Approved,
    /// Never asked.
    Waiting,
    /// Yes, but it has changed since.
    Changed,
}

/// A server of the project.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectServer {
    pub name: String,
    pub file: ProjectFile,
    /// The folder that holds the file: the project's, or one above it.
    pub folder: PathBuf,
    /// The entry as the provider reads it.
    pub entry: Value,
    pub approval: Approval,
    /// Who has a server of that name, which runs in place of the project's whatever its approval.
    pub taken_by: Option<Owner>,
}

/// Whose server a name is, when it is not the project's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Person,
    Kael,
}

/// Something of the project that a provider goes without, because of what Kael cannot hold back
/// by itself: a server that it cannot name, or Codex rules without a yes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptOut {
    /// What is missing: `Codex runs without …`.
    pub without: String,
    pub why: Why,
    /// What the person can do about it.
    pub fix: &'static str,
}

impl KeptOut {
    /// Whether the servers of the person's own plugins and of claude.ai are missing too.
    pub(super) fn plugins_too(&self) -> bool {
        self.without == for_claude::WITHOUT
    }
}

impl ProjectServer {
    fn hash(&self) -> String {
        sha256::hex(sorted(&self.entry).as_bytes())
    }

    /// What the approvals file knows the server by: folder, file and name.
    fn key(&self) -> Option<String> {
        key_of(&self.folder, self.file.name(), &self.name)
    }

    /// Whether it is written in `dir` itself, not in a folder above it.
    pub fn is_in(&self, dir: &Path) -> bool {
        self.folder == files::real(dir)
    }

    /// The server with what it runs: another one once its entry changes.
    pub fn version(&self) -> String {
        format!("{}\t{}\t{}\t{}", self.folder.display(), self.file.name(), Value::from(self.name.as_str()), self.hash())
    }
}

/// A line of the approvals file up to its hash.
fn key_of(folder: &Path, file: &str, name: &str) -> Option<String> {
    let folder = folder.to_str().filter(|p| !p.contains(['\t', '\n', '\r']))?;
    Some(format!("{folder}\t{file}\t{}", Value::from(name)))
}

/// `value` as JSON with every object's keys in order, so that the same entry reads the same
/// whatever order a file has it in and a build keeps.
pub(super) fn sorted(value: &Value) -> String {
    match value {
        Value::Object(map) => {
            let keys: BTreeMap<&String, &Value> = map.iter().collect();
            let pairs: Vec<String> = keys.into_iter().map(|(key, value)| format!("{}:{}", Value::from(key.as_str()), sorted(value))).collect();
            format!("{{{}}}", pairs.join(","))
        }
        Value::Array(values) => format!("[{}]", values.iter().map(sorted).collect::<Vec<_>>().join(",")),
        plain => plain.to_string(),
    }
}

/// The servers a project's files hold.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProjectServers {
    pub servers: Vec<ProjectServer>,
    /// The command rules it brings for Codex.
    pub codex_rules: Vec<CodexRules>,
    /// What the reader of each file goes without.
    pub kept_out: BTreeMap<ProjectFile, KeptOut>,
}

impl ProjectServers {
    /// Those written in `file`, one for each name.
    pub fn of(&self, file: ProjectFile) -> impl Iterator<Item = &ProjectServer> {
        self.servers.iter().filter(move |s| s.file == file)
    }

    /// Those that a yes would start and that have none as they are now.
    pub fn waiting(&self) -> impl Iterator<Item = &ProjectServer> {
        self.servers.iter().filter(|s| s.approval != Approval::Approved && s.taken_by.is_none())
    }

    /// The files of rules that have no yes as they are now.
    pub fn waiting_rules(&self) -> impl Iterator<Item = &CodexRules> {
        self.codex_rules.iter().filter(|r| r.approval != Approval::Approved)
    }

    /// Whether the provider that reads `file` may do so by itself: all it would start has a yes.
    pub fn settled_for(&self, file: ProjectFile) -> bool {
        !self.kept_out.contains_key(&file) && self.of(file).all(|s| s.approval == Approval::Approved)
    }

    /// `why` and what to do about it; the first reason stands.
    fn keep_out(&mut self, file: ProjectFile, why: Option<(Why, &'static str)>) {
        let without = match file {
            ProjectFile::Shared => "Claude runs without some of this project's MCP servers",
            ProjectFile::Codex => "Codex runs without this project's .codex settings and AGENTS.md",
        };
        if let Some((why, fix)) = why {
            self.kept_out.entry(file).or_insert(KeptOut { without: without.into(), why, fix });
        }
    }
}

const FIX_FILE: &str = "Fix the file and they come back";

type Entries = serde_json::Map<String, Value>;

/// The servers of a `.mcp.json`; an empty file has none.
fn shared_entries(text: &str) -> Result<Entries, String> {
    if text.trim().is_empty() {
        return Ok(Entries::new());
    }
    let root: Value = serde_json::from_str(text).map_err(|e| format!("is not valid JSON (line {}, column {})", e.line(), e.column()))?;
    match root.get("mcpServers") {
        Some(Value::Object(servers)) if servers.values().all(Value::is_object) => Ok(servers.clone()),
        None if root.is_object() => Ok(Entries::new()),
        _ => Err("does not list its servers in a way Kael can read".into()),
    }
}

fn codex_entries(root: &toml::Table) -> Result<Entries, String> {
    match root.get("mcp_servers").map(serde_json::to_value) {
        None => Ok(Entries::new()),
        Some(Ok(Value::Object(servers))) if servers.values().all(Value::is_object) => Ok(servers),
        _ => Err("does not list its servers in a way Kael can read".into()),
    }
}

/// The servers of the project in `dir`, with the approvals kept in `user` (nothing is approved
/// without it).
pub fn read_by(user: Option<&Path>, dir: &Path) -> ProjectServers {
    read_with(user, &files::real(dir), &Person::from_env(dir))
}

/// The person's own servers, which no project's takes the place of.
struct Person {
    /// The names Claude Code has. Its config can be large, so it is read only for a project that
    /// brings a server.
    claude: Box<dyn Fn() -> BTreeSet<String>>,
    /// Their whole Codex config.
    codex: toml::Table,
}

impl Person {
    fn from_env(dir: &Path) -> Self {
        let dir = dir.to_path_buf();
        Self { claude: Box::new(move || for_claude::own_servers(&dir).into_iter().map(|(name, _)| name).collect()), codex: for_codex::own_config() }
    }
}

fn owner(name: &str, theirs: bool) -> Option<Owner> {
    if kaels_own(name) { Some(Owner::Kael) } else { theirs.then_some(Owner::Person) }
}

fn read_with(user: Option<&Path>, dir: &Path, person: &Person) -> ProjectServers {
    let approvals = user.map(Approvals::read).unwrap_or_default();
    let mut found = ProjectServers::default();
    read_shared(&mut found, dir, &approvals, person);
    read_codex(&mut found, dir, &approvals, person);
    found
}

/// Claude Code reads `.mcp.json` in every folder above; a nearer folder's server hides one of
/// the same name further up.
fn read_shared(found: &mut ProjectServers, dir: &Path, approvals: &Approvals, person: &Person) {
    let file = ProjectFile::Shared;
    for folder in files::upwards(dir) {
        let path = folder.join(file.name());
        let entries = match files::text(&path) {
            Ok(None) => continue,
            Ok(Some(text)) => shared_entries(&text).map_err(|why| Why::of(&path, why)),
            Err(why) => Err(why),
        };
        let entries = match entries {
            Ok(entries) => entries,
            Err(why) => {
                found.keep_out(file, Some((why, FIX_FILE)));
                continue;
            }
        };
        let whole = approvals.of_whole_file(folder, entries.len());
        for (name, entry) in entries {
            if found.of(file).any(|s| s.name == name) {
                continue;
            }
            let mut server = ProjectServer { name, file, folder: folder.to_path_buf(), entry, approval: Approval::Approved, taken_by: None };
            if !whole {
                server.approval = approvals.of(&server);
            }
            found.servers.push(server);
        }
    }
    if !found.servers.is_empty() {
        let own = (person.claude)();
        found.servers.iter_mut().for_each(|s| s.taken_by = owner(&s.name, own.contains(&s.name)));
    }
}

/// Codex reads its file in every folder from the project's root down to `dir` (not the person's
/// own `~/.codex/config.toml`, when the project is their home folder) and puts a nearer one over
/// the others key by key, so one server can be written in several files. It counts as written in
/// the nearest.
fn read_codex(found: &mut ProjectServers, dir: &Path, approvals: &Approvals, person: &Person) {
    let file = ProjectFile::Codex;
    let own = codex_home().map(|home| files::real(&home));
    let mut merged: BTreeMap<String, (PathBuf, Value)> = BTreeMap::new();
    for folder in files::up_to(dir, &for_codex::root_markers(&person.codex)).into_iter().rev() {
        if own.as_ref() == Some(&files::real(&folder.join(".codex"))) {
            continue;
        }
        match codex_rules::in_folder(folder, approvals) {
            Ok(rules) => found.codex_rules.extend(rules),
            Err(why) => found.keep_out(file, Some((why, FIX_FILE))),
        }
        let path = folder.join(file.name());
        let config = files::text(&path).and_then(|text| text.unwrap_or_default().parse::<toml::Table>().map_err(|_| Why::of(&path, "is not valid TOML")));
        let entries = config.and_then(|config| {
            found.keep_out(file, for_codex::servers_besides(folder, &config));
            codex_entries(&config).map_err(|why| Why::of(&path, why))
        });
        match entries {
            Err(why) => found.keep_out(file, Some((why, FIX_FILE))),
            Ok(entries) => {
                for (name, entry) in entries {
                    let server = merged.entry(name).or_insert((PathBuf::new(), Value::Null));
                    server.0 = folder.to_path_buf();
                    for_codex::merge(&mut server.1, entry);
                }
            }
        }
    }
    found.keep_out(file, codex_rules::wait(&found.codex_rules));
    for (name, (folder, entry)) in merged {
        let taken_by = owner(&name, for_codex::own_server(&person.codex, &name).is_some());
        let mut server = ProjectServer { name, file, folder, entry, approval: Approval::Waiting, taken_by };
        server.approval = approvals.of(&server);
        found.keep_out(file, for_codex::cannot_be_replaced(&server, &person.codex));
        found.servers.push(server);
    }
}

/// The person's Kael folder, where approvals are kept.
pub(in crate::infrastructure) fn user_dir(dir: &Path) -> Option<PathBuf> {
    kael_approval::application::extensions::Places::from_env(dir).user
}

/// [`read_by`] with the person's own approvals, and with what Claude Code goes without on a turn
/// in `dir` that has the folders `added`: their settings can bring servers, and so can the
/// project's once the person lets Claude Code read them (`/hooks trust`).
pub fn read(dir: &Path, added: &[PathBuf]) -> ProjectServers {
    read_for(user_dir(dir).as_deref(), dir, added)
}

/// The same with the person's Kael folder given.
pub fn read_for(user: Option<&Path>, dir: &Path, added: &[PathBuf]) -> ProjectServers {
    let mut found = read_by(user, dir);
    let plugins = super::plugin_hold::Holds::of(dir, added);
    let reads_settings = plugins.unclear.is_empty() && kael_approval::application::extension_hooks::trust::project_settings_trusted(dir);
    if let Some(out) = for_claude::left_out(&found, &files::real(dir), added, reads_settings, &plugins.claude) {
        found.kept_out.insert(ProjectFile::Shared, out);
    }
    found
}

/// Whether a server of the project gives way to one of the person's, so that a provider asked in
/// the project could mean either by the name.
pub fn one_is_taken(project: &ProjectServers, file: ProjectFile) -> bool {
    project.of(file).any(|s| s.taken_by == Some(Owner::Person))
}

/// `dir` and the folders above it up to the repository's root, the nearest first.
pub(super) fn folders_of_the_repository(dir: &Path) -> Vec<PathBuf> {
    files::up_to(&files::real(dir), &[".git"]).into_iter().map(Path::to_path_buf).collect()
}

/// Whether `dir` and `other` are in one repository: its main folder, a worktree of it or any folder below
/// those. `Some(false)` where only one of the ways in which a worktree can name its repository says so.
pub(super) fn are_in_one_repository(dir: &Path, other: &Path) -> Option<bool> {
    let roots = [dir, other].map(|dir| folders_of_the_repository(dir).pop().unwrap_or_else(|| real_dir(dir)));
    let share = |more: fn(&Path) -> Vec<PathBuf>| {
        let [one, two] = roots.each_ref().map(|root| more(root).into_iter().chain([root.clone()]).collect::<Vec<_>>());
        one.iter().any(|root| two.contains(root))
    };
    match () {
        () if share(|root| files::in_main_repository(root).into_iter().collect()) => Some(true),
        () if share(|root| files::main_repositories(root).into_iter().chain(files::trusted_repository(root)).map(|main| real_dir(&main)).collect()) => Some(false),
        () => None,
    }
}

/// A folder outside the project in `dir`, where a provider's command finds nothing of the
/// project's: Kael's own, or the one for temporary files. `None` when both are in the project.
pub fn outside(dir: &Path) -> Option<PathBuf> {
    let project = files::real(dir);
    let own = user_dir(dir).map(|user| user.join("mcp-check"));
    let folders = own.into_iter().chain([std::env::temp_dir()]);
    folders.filter(|folder| std::fs::create_dir_all(folder).is_ok()).map(|folder| files::real(&folder)).find(|folder| !folder.starts_with(&project))
}

/// Whether Claude Code may read the project outside a turn, to list and connect to servers: all
/// it would start then has a yes. It reads every settings file there, also one that a turn is
/// kept from.
pub fn claude_may_list(dir: &Path) -> bool {
    use kael_approval::infrastructure::claude_settings_file::local_settings_trusted;
    let holds = super::plugin_hold::Holds::of(dir, &[]);
    read(dir, &[]).settled_for(ProjectFile::Shared) && !holds.holds_back_from_claude() && for_claude::servers_besides(&files::real(dir), &holds.claude).is_none() && local_settings_trusted(&kael_shared::infrastructure::system_host::SystemHost, dir)
}

/// Names a project's server never gets: Kael attaches its own servers under them, and lets some
/// of their tools run without a question. A tool is `mcp__<server>__<tool>`, so a server named
/// `kael__x` could pass for a tool of `kael`.
const KAELS_OWN: [&str; 5] = ["kael", "kaelplan", "kael-mail", "jev", super::ask_mcp::SERVER];

pub(in crate::infrastructure) fn kaels_own(name: &str) -> bool {
    KAELS_OWN.iter().any(|own| name == *own || name.strip_prefix(own).is_some_and(|rest| rest.starts_with("__")))
}

/// `dir` with links resolved. Codex reads the project files of the folders above the one it is
/// told, as they are spelled, so it is told the one whose files were read here.
pub fn real_dir(dir: &Path) -> PathBuf {
    files::real(dir)
}

/// Each folder under which Claude Code's config may have a server for `dir` alone:
/// [`repository_keys`], and `dir` itself.
pub(super) fn folder_keys(dir: &Path) -> Vec<String> {
    let mut keys = repository_keys(dir);
    keys.push(dir.to_string_lossy().into_owned());
    keys
}

/// The folder under which Claude Code keeps what the person set for `dir` alone: the repository's
/// root, for a worktree the main checkout too; each as given and with links resolved.
pub(super) fn repository_keys(dir: &Path) -> Vec<String> {
    let mut keys = Vec::new();
    for start in [files::real(dir), files::plain(dir.to_path_buf())] {
        let root = files::up_to(&start, &[".git"]).pop().map(Path::to_path_buf);
        let main = root.as_deref().and_then(files::main_repository);
        keys.extend(root.into_iter().chain(main).flat_map(|folder| spelled(&folder)));
    }
    keys
}

/// `folder` as Claude Code's config can have it.
fn spelled(folder: &Path) -> [String; 2] {
    let folder = folder.to_string_lossy().into_owned();
    [folder.replace('\\', if cfg!(windows) { "/" } else { "\\" }), folder]
}

/// Every folder under which a provider keeps what the person decided about `dir`, spelled as
/// given and with links resolved: `dir`, those above it up to the repository's root, and for a
/// worktree the root of the repository it belongs to; the nearest first.
fn trust_keys(dir: &Path) -> Vec<String> {
    let mut keys = Vec::new();
    for start in [files::real(dir), files::plain(dir.to_path_buf())] {
        let folders = files::up_to(&start, &[".git"]);
        let main = folders.last().and_then(|root| files::main_repository(root));
        for folder in folders.into_iter().chain(main.as_deref()) {
            let folder = folder.to_string_lossy();
            let spelled = [folder.to_string(), folder.to_ascii_lowercase(), folder.replace('\\', "/")];
            for key in spelled.into_iter().take(if cfg!(windows) { 3 } else { 1 }) {
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
        }
    }
    keys
}

#[cfg(test)]
mod tests;
