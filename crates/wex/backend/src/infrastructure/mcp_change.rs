//! Adding a server to one provider's settings and taking it out again, for all the person's
//! projects or for one. Claude Code rewrites its own config while it runs, so there its command
//! makes the change; other files are changed here. A change counts once it is read back. Must
//! not write a key into a file that a project shares.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::Duration;

use super::codex::codex_plan::codex_home;
use super::mcp_health_check::run_command;
pub use super::mcp_health_check::Stop;
use super::mcp_list::{Held, Listed, Place, Provider};
use super::grok::grok_cli::key_home::real_home;
use super::mcp_new_server::NewServer;
use super::mcp_project_file::{self, valid_name};
use super::mcp_project_servers::{self, claude_config_file, claude_scopes, real_dir, ProjectFile};
use super::mcp_provider_cli;
use super::{mcp_claude_approval, toml_tables};
use kael_shared::infrastructure::settings_file;

mod entries;

/// Claude Code waits for others to finish with its config.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The first Claude Code that reads an entry from a pipe.
const READS_A_PIPE: [u32; 3] = [2, 1, 327];

/// Why a change was not made, or not all of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub why: String,
    /// The file was changed all the same.
    pub changed: bool,
}

impl<T: Into<String>> From<T> for Failure {
    fn from(why: T) -> Self {
        Self { why: why.into(), changed: false }
    }
}

fn half(why: String) -> Failure {
    Failure { why, changed: true }
}

fn waits(why: String) -> Failure {
    half(format!("it is in the file, but waits for your yes: {why}"))
}

/// A server to add, and to what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adding {
    pub name: String,
    pub server: NewServer,
    pub place: Place,
    pub providers: Vec<Provider>,
}

impl Adding {
    /// Adds it to each of its providers: the file it is in then, or why it is not. One that fails
    /// leaves the others as they are.
    pub fn run(&self, dir: &Path, stop: &Stop) -> Vec<(Provider, Result<PathBuf, Failure>)> {
        self.providers.iter().map(|provider| (*provider, add(dir, &self.name, &self.server, *provider, self.place, stop))).collect()
    }
}

/// The providers there are, and the servers they have in the project `dir`.
#[derive(Debug, Clone, Default)]
pub struct Takers {
    pub dir: PathBuf,
    pub installed: Vec<Provider>,
    pub list: Vec<Listed>,
}

/// Why a provider cannot take a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    NotInstalled,
    /// It has one of this name.
    Taken { name: String, place: Place },
    Cannot(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotInstalled => write!(f, "not installed"),
            Self::Taken { name, place: Place::Everywhere } => write!(f, "already has {name} for all your projects"),
            Self::Taken { name, place: Place::Project } => write!(f, "already has {name} for this project"),
            Self::Taken { name, .. } => write!(f, "already has {name}"),
            Self::Cannot(why) => write!(f, "{why}"),
        }
    }
}

/// Those that cannot take a server, each with why.
pub type Refused = Vec<(Provider, Refusal)>;

/// `claude, codex: not installed`: each reason once, with those it holds for.
pub fn in_words(refused: &[(Provider, Refusal)]) -> Vec<String> {
    let mut reasons: Vec<(&Refusal, Vec<&str>)> = Vec::new();
    for (provider, why) in refused {
        match reasons.iter_mut().find(|(reason, _)| *reason == why) {
            Some((_, providers)) => providers.push(provider.name()),
            None => reasons.push((why, vec![provider.name()])),
        }
    }
    reasons.into_iter().map(|(why, providers)| format!("{}: {why}", providers.join(", "))).collect()
}

impl Takers {
    /// Why `provider` cannot take a server called `name` in `place`; `None` when it can. The
    /// `server` itself may not be known yet.
    pub fn refused(&self, provider: Provider, name: &str, server: Option<&NewServer>, place: Place) -> Option<Refusal> {
        if !self.installed.contains(&provider) {
            return Some(Refusal::NotInstalled);
        }
        if let Some(listed) = self.list.iter().find(|listed| listed.name == name && listed.by(provider).is_some()) {
            return Some(Refusal::Taken { name: name.into(), place: listed.place });
        }
        refused(&self.dir, name, server, provider, place).map(Refusal::Cannot)
    }

    /// Those of `wanted` that can take `server`, and why the others can't. An error, with what to
    /// do about it, when none can.
    pub fn split(&self, wanted: &[Provider], name: &str, server: &NewServer, place: Place) -> Result<(Vec<Provider>, Refused), String> {
        let (mut can, mut cannot) = (Vec::new(), Vec::new());
        for provider in wanted {
            match self.refused(*provider, name, Some(server), place) {
                None => can.push(*provider),
                Some(why) => cannot.push((*provider, why)),
            }
        }
        if can.is_empty() { Err(Self::advice(&cannot)) } else { Ok((can, cannot)) }
    }

    pub fn advice(refused: &[(Provider, Refusal)]) -> String {
        let taken = refused.iter().any(|(_, why)| matches!(why, Refusal::Taken { .. }));
        format!("{}{}", in_words(refused).join(", "), if taken { ". Delete it first, or give this one another name" } else { "" })
    }
}

/// The file that `provider` reads the person's own servers from.
fn own_file(provider: Provider) -> Option<PathBuf> {
    let variable = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let home = variable("HOME").map(PathBuf::from);
    match provider {
        Provider::Claude => claude_config_file(),
        Provider::Codex => codex_home().map(|home| home.join("config.toml")),
        Provider::Antigravity => home.map(|home| home.join(".gemini/config/mcp_config.json")),
        Provider::Grok => real_home(&variable, home.as_deref()).map(|home| home.join("config.toml")),
    }
}

/// Why `provider` cannot keep such a server in `place`; `None` when it can.
fn refused(dir: &Path, name: &str, server: Option<&NewServer>, provider: Provider, place: Place) -> Option<String> {
    if mcp_project_servers::kaels_own(name) {
        return Some(format!("can't call it {name}: Kael gives that name to servers of its own"));
    }
    if provider == Provider::Grok && !name.is_empty() && (!name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') || name.ends_with('_') || name.contains("__")) {
        return Some("needs a name that starts with a letter, with no __ in it and no _ at its end".into());
    }
    if provider == Provider::Claude {
        return None;
    }
    let is_home = || std::env::var_os("HOME").is_some_and(|home| real_dir(Path::new(&home)) == real_dir(dir));
    let is_own = || own_file(provider).is_some_and(|own| real_dir(&own) == real_dir(&dir.join(provider.project_file())));
    if place == Place::Project && (is_own() || provider == Provider::Antigravity && is_home()) {
        return Some("this folder's settings are the ones for all your projects: save it for those".into());
    }
    let server = server?;
    if place == Place::Project && server.private() {
        return Some("its file for one project is shared in git, so a key can't go there".into());
    }
    match provider {
        Provider::Codex => entries::of_codex(server).err(),
        Provider::Antigravity => entries::of_antigravity(server).err(),
        Provider::Claude | Provider::Grok => None,
    }
}

/// Adds `server` as `name` to `provider`, for every project of the person's or for the one in
/// `dir`. The file it is in then.
pub fn add(dir: &Path, name: &str, server: &NewServer, provider: Provider, place: Place, stop: &Stop) -> Result<PathBuf, Failure> {
    if stop.load(Ordering::Relaxed) {
        return Err("you stopped it".into());
    }
    if !valid_name(name) {
        return Err(format!("`{name}` is not a usable name (letters, digits, - and _)").into());
    }
    if let Some(why) = refused(dir, name, Some(server), provider, place) {
        return Err(why.into());
    }
    let mut written = vec![dir.join(provider.project_file())];
    if provider == Provider::Claude {
        written.push(mcp_claude_approval::path(dir));
    }
    if let Some(link) = written.iter().find(|file| place == Place::Project && !server.private() && leads_out(file, dir)) {
        return Err(format!("{} is behind a link that leads out of the project: change it by hand", link.display()).into());
    }
    match (provider, place) {
        (Provider::Claude, Place::Project) if !server.private() => {
            let user = mcp_project_servers::user_dir(dir);
            let (file, waiting) = mcp_provider_cli::add_to_project(dir, name, server, user.as_deref())?;
            waiting.map_or(Ok(file), |why| Err(waits(why)))
        }
        (Provider::Claude, _) => add_to_claude(dir, name, server, if place == Place::Project { "local" } else { "user" }, stop),
        (Provider::Codex, Place::Project) => {
            let before = mcp_project_servers::read(dir, &[]);
            if let Some(out) = before.kept_out.get(&ProjectFile::Codex) {
                return Err(format!("it goes without this project's settings now: {}", out.why).into());
            }
            let user = mcp_project_servers::user_dir(dir).ok_or("there is no folder to keep your yes in")?;
            let file = dir.join(ProjectFile::Codex.name());
            put_table(&file, false, name, &entries::of_codex(server)?)?;
            mcp_provider_cli::approved(&user, dir, name, ProjectFile::Codex, &before.servers).map_err(waits)?;
            Ok(file)
        }
        _ => {
            let own = own_file(provider).ok_or("there is no home folder")?;
            let file = if place == Place::Project { dir.join(provider.project_file()) } else { own.clone() };
            match provider {
                Provider::Antigravity => {
                    can_keep_all(&file)?;
                    mcp_project_file::put(&file, place != Place::Project, name, entries::of_antigravity(server)?)?;
                }
                Provider::Grok => {
                    put_table(&file, place != Place::Project, name, &entries::of_grok(server))?;
                    switched_on_in_grok(&own, name).map_err(|why| half(format!("it is in the file, but still switched off: {why}")))?;
                }
                Provider::Claude | Provider::Codex => put_table(&file, true, name, &entries::of_codex(server)?)?,
            }
            Ok(file)
        }
    }
}

fn put_table(file: &Path, own: bool, name: &str, entry: &serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    change(file, own, |text| toml_tables::put(text, "mcp_servers", name, entry))
}

/// Grok keeps the names of the servers it has switched off in the person's settings, and one that
/// was off before stays off.
fn switched_on_in_grok(own: &Path, name: &str) -> Result<(), String> {
    const OFF: &str = "disabled_mcp_servers";
    let text = mcp_project_servers::settings_text(own, true)?.unwrap_or_default();
    if toml_tables::without(&text, OFF, name)? == text { Ok(()) } else { change(own, true, |text| toml_tables::without(text, OFF, name)) }
}

/// Antigravity's file may have comments, which would be lost.
fn can_keep_all(file: &Path) -> Result<(), String> {
    let text = mcp_project_servers::settings_text(file, true)?.unwrap_or_default();
    let is_json = |text: &str| serde_json::from_str::<serde_json::Value>(text).is_ok();
    if is_json(&text) || !is_json(&super::mcp_new_server::without_comments(&text)) { Ok(()) } else { Err(format!("{} has comments, which Kael can't keep: change it by hand", file.display())) }
}

/// Takes the server `name`, as `held` in `place`, out of its provider's settings.
pub fn remove(dir: &Path, name: &str, held: &Held, place: Place, stop: &Stop) -> Result<(), Failure> {
    if stop.load(Ordering::Relaxed) {
        return Err("you stopped it".into());
    }
    let file = held.file.as_deref().ok_or("it is not in a file of yours")?;
    let is_shared = place == Place::Project && file.ends_with(held.provider.project_file());
    let folder = is_shared.then(|| file.ancestors().nth(Path::new(held.provider.project_file()).components().count())).flatten();
    if folder.is_some_and(|folder| leads_out(file, folder)) {
        return Err("it is behind a link that leads out of the project: change it by hand".into());
    }
    match (held.provider, folder) {
        (Provider::Claude, Some(folder)) => {
            mcp_project_file::remove(folder, name)?;
        }
        (Provider::Claude, None) => {
            let scope = if place == Place::Project { "local" } else { "user" };
            let mut command = claude(dir, name)?;
            command.args(["mcp", "remove", name, "--scope", scope]);
            let done = run(command, None, stop);
            let unread = || std::fs::read(file).is_ok_and(|text| serde_json::from_slice::<serde_json::Value>(&text).is_err());
            if claude_scopes(dir, name).contains(&scope) || done.is_err() && unread() {
                done?;
                return Err(format!("claude says it is gone, but it is still in {}", file.display()).into());
            }
        }
        (Provider::Antigravity, _) => {
            can_keep_all(file)?;
            mcp_project_file::take(file, folder.is_none(), name)?;
        }
        (Provider::Codex | Provider::Grok, _) => change(file, folder.is_none(), |text| toml_tables::take(text, "mcp_servers", name))?,
    }
    let shared = [ProjectFile::Shared, ProjectFile::Codex].into_iter().find(|shared| shared.name() == held.provider.project_file());
    let (Some(folder), Some(shared)) = (folder, shared) else { return Ok(()) };
    let claudes = shared == ProjectFile::Shared && !leads_out(&mcp_claude_approval::path(folder), folder);
    let forgotten = if claudes { mcp_claude_approval::forget(folder, name) } else { Ok(()) };
    forgotten.and(mcp_project_servers::forget_from(folder, name, shared)).map_err(|e| half(format!("it is out of the file, but your yes to it could not be taken back: {e}")))
}

/// The git repository that `file` is in, links followed: a key in it could be committed.
pub fn repository_of(file: &Path) -> Option<PathBuf> {
    let real = real_dir(file);
    real.ancestors().skip(1).find(|folder| folder.join(".git").exists()).map(Path::to_path_buf)
}

/// Claude's command, for the server `name`.
fn claude(dir: &Path, name: &str) -> Result<Command, String> {
    let bin = mcp_provider_cli::provider_bin(super::mcp_discovery::McpScope::Claude).ok_or("there is no claude command")?;
    mcp_provider_cli::plain_name(&bin, name)?;
    let mut command = Command::new(bin);
    command.current_dir(dir);
    Ok(command)
}

fn run(command: Command, input: Option<String>, stop: &Stop) -> Result<String, String> {
    run_command(command, input, TIMEOUT, stop, |_| {}).map_err(|failure| failure.why)
}

/// A server with a key goes through a pipe, because others on the computer can read a command
/// line. Only a Claude Code that is known to be too old for that gets it in its arguments.
fn add_to_claude(dir: &Path, name: &str, server: &NewServer, scope: &str, stop: &Stop) -> Result<PathBuf, Failure> {
    let file = claude_config_file().ok_or("there is no home folder")?;
    if claude_scopes(dir, name).contains(&scope) {
        return Err(format!("`{name}` is already in {}", file.display()).into());
    }
    let done = if server.private() && reads_a_pipe(dir, name, stop)? {
        let mut piped = claude(dir, name)?;
        piped.args(["mcp", "add-json", name, "-", "--scope", scope]);
        run(piped, Some(serde_json::to_string(&server.to_json()).map_err(|e| e.to_string())?), stop)
    } else {
        run(mcp_provider_cli::claude_command(dir, name, server, scope)?, None, stop)
    };
    match (done, claude_scopes(dir, name).contains(&scope)) {
        (_, true) => Ok(file),
        (Err(why), false) => Err(without_values(why, server).into()),
        (Ok(_), false) => Err(format!("claude says it is saved, but it is not in {}", file.display()).into()),
    }
}

fn reads_a_pipe(dir: &Path, name: &str, stop: &Stop) -> Result<bool, String> {
    let mut command = claude(dir, name)?;
    command.arg("--version");
    Ok(version(&run(command, None, stop)?).is_none_or(|version| version >= READS_A_PIPE))
}

/// The version in what `claude --version` prints: `2.1.357 (Claude Code)`.
fn version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split_whitespace().next()?.split('.').map(|part| part.parse().ok());
    Some([parts.next()??, parts.next()??, parts.next()??])
}

/// What a command said, without the keys it was given, which it may repeat.
fn without_values(mut said: String, server: &NewServer) -> String {
    for (name, value) in server.values().iter().filter(|(_, value)| !value.is_empty() && entries::variable(value).is_none()) {
        for between in ["=", ": "] {
            said = said.replace(&format!("{name}{between}{value}"), &format!("{name}{between}••••"));
        }
        if value.len() > 3 {
            said = said.replace(value.as_str(), "••••");
        }
    }
    said
}

/// Changes a settings file with `new`. The `own` file of the person stays readable by them only,
/// and a link to it stays a link.
fn change(file: &Path, own: bool, new: impl FnOnce(&str) -> Result<String, String>) -> Result<(), String> {
    mcp_project_servers::settings_text(file, own)?;
    settings_file::update(file, own, |text| new(text).map_err(|why| format!("{}: {why}", file.display())))
}

/// Whether what there is of `file` is outside `project`: a repo can come with a link to a file
/// of the person's.
fn leads_out(file: &Path, project: &Path) -> bool {
    let there = file.ancestors().find(|path| path.symlink_metadata().is_ok());
    !there.is_some_and(|there| there.canonicalize().is_ok() && real_dir(there).starts_with(real_dir(project)))
}

#[cfg(test)]
mod tests;
