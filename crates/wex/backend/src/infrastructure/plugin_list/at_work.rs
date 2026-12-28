//! What an AI has for all projects while a plugin command of its own is at work, kept until Kael looked at
//! what came of it. Where Kael ends before that, or a turn starts meanwhile, what is new waits for a yes.

use std::collections::BTreeMap;
use std::fs::{File, TryLockError};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use serde_json::{json, Value};

use super::switches;
use crate::infrastructure::mcp_change::files::same_file;
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::settings;
use kael_shared::domain::utc;

const FOLDER: &str = "plugins-at-work";
/// Beside each file of [`FOLDER`]. Locked while its Kael lives.
const LOCK: &str = "lock";
/// How long commands can go on that nobody waits for any more: Kael gives each of the two that an add takes four
/// minutes.
const GOES_ON: Duration = Duration::from_secs(600);

/// Where a plugin stands for all projects.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::infrastructure) struct Stand {
    pub version: Option<String>,
    pub is_on: bool,
    /// When it was installed, in seconds, where that is known.
    since: Option<u64>,
}

impl Stand {
    fn is_installed(&self) -> bool {
        self.version.is_some()
    }
}

/// Each plugin that the person's own settings or the list of what is installed names.
#[derive(Debug, Default)]
pub(in crate::infrastructure) struct Standing(BTreeMap<String, Stand>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::infrastructure) enum Kind {
    Came,
    /// It was there, and the person had it off.
    TurnedOn,
    /// The person had it on, and it wasn't there.
    Fetched,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::infrastructure) struct Change {
    pub id: String,
    pub kind: Kind,
}

impl Standing {
    /// `files`: the two of Claude Code's, its settings and the list of what is installed. An older one has
    /// one install for each plugin in that list, without a list around it.
    pub fn read(files: &[Value]) -> Self {
        let [settings, installed] = files else { return Self::default() };
        let mut all: BTreeMap<String, Stand> = switches(settings).into_iter().map(|(id, is_on)| (id, Stand { is_on, ..Stand::default() })).collect();
        let is_for_all = |install: &&Value| install.is_object() && !install["projectPath"].is_string();
        for (id, installs) in installed["plugins"].as_object().into_iter().flatten() {
            let install = installs.as_array().map_or_else(|| Some(installs).filter(is_for_all), |installs| installs.iter().find(is_for_all));
            if let Some(install) = install {
                let stand = all.entry(id.clone()).or_default();
                stand.version = Some(install["version"].as_str().unwrap_or_default().into());
                stand.since = install["installedAt"].as_str().and_then(utc::parse_utc);
            }
        }
        Self(all)
    }

    pub fn names(&self, id: &str) -> bool {
        self.0.contains_key(id)
    }

    pub fn of(&self, id: &str) -> Stand {
        self.0.get(id).cloned().unwrap_or_default()
    }

    /// The plugins that are there or on now and weren't before.
    pub fn new_since(&self, before: &Self) -> Vec<Change> {
        let changed = self.0.iter().filter_map(|(id, now)| {
            let was = before.of(id);
            let kind = match () {
                () if now.is_installed() && !was.is_installed() => if was.is_on { Kind::Fetched } else { Kind::Came },
                () if now.is_on && !was.is_on => Kind::TurnedOn,
                () => return None,
            };
            Some(Change { id: id.clone(), kind })
        });
        changed.collect()
    }
}

/// While this lives, whatever is new in Claude Code waits for a yes.
pub(in crate::infrastructure) struct AtWork {
    at: PathBuf,
    _lock: File,
}

impl AtWork {
    /// `files`: those of [`Standing::read`], and what they say `before` the command.
    pub fn start(user: &Path, files: &[PathBuf], before: &Standing) -> Result<Self, String> {
        let folder = user.join(FOLDER);
        let stands: serde_json::Map<String, Value> = before.0.iter().map(|(id, stand)| (id.clone(), json!([stand.version, stand.is_on]))).collect();
        let text = json!({ "files": files, "before": stands }).to_string();
        let cant = |at: &Path, why: std::io::Error| format!("{}: {why}", at.display());
        std::fs::create_dir_all(&folder).map_err(|why| cant(&folder, why))?;
        let (at, lock) = a_new_one(&folder).map_err(|why| cant(&folder, why))?;
        let started = Self { at, _lock: lock };
        let _ = started._lock.lock();
        written(&started.at, &text).map_err(|why| cant(&started.at, why))?;
        Ok(started)
    }
}

/// A name in `folder` that no other has, with its lock: in a container each Kael has the same process id.
fn a_new_one(folder: &Path) -> std::io::Result<(PathBuf, File)> {
    let mut names = (0..).map(|count| folder.join(format!("{}-{count}", std::process::id()))).filter(|at| at.symlink_metadata().is_err());
    loop {
        let at = names.next().unwrap_or_default();
        match File::create_new(at.with_extension(LOCK)) {
            Err(why) if why.kind() == std::io::ErrorKind::AlreadyExists => {}
            lock => return lock.map(|lock| (at, lock)),
        }
    }
}

/// `text` in a new file at `at`, there also after a power cut.
fn written(at: &Path, text: &str) -> std::io::Result<()> {
    let mut file = File::create_new(at)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    #[cfg(unix)]
    at.parent().map_or(Ok(()), |folder| File::open(folder)?.sync_all())?;
    Ok(())
}

/// What a record says of `stand`; `None` where another Kael wrote that in another way.
fn read_stand(stand: &Value) -> Option<Stand> {
    match stand.as_array()?.as_slice() {
        [version, Value::Bool(is_on)] if version.is_null() || version.is_string() => Some(Stand { version: version.as_str().map(str::to_string), is_on: *is_on, since: None }),
        _ => None,
    }
}

impl Drop for AtWork {
    fn drop(&mut self) {
        clear(&self.at);
    }
}

fn clear(at: &Path) {
    let _ = std::fs::remove_file(at);
    let _ = std::fs::remove_file(at.with_extension(LOCK));
}

/// Take out a `lock` whose Kael ended before there was a record.
fn clear_alone(lock: &Path) {
    let is_old = lock.metadata().and_then(|file| file.modified()).is_ok_and(|at| at.elapsed().unwrap_or_else(|ahead| ahead.duration()) > GOES_ON);
    if is_old && !lock.with_extension("").exists() && File::open(lock).is_ok_and(|file| file.try_lock().is_ok()) {
        let _ = std::fs::remove_file(lock);
    }
}

/// What is new since a command started of which nobody looked at what came of it.
pub(super) struct Left {
    at: PathBuf,
    pub new: Vec<(Provider, String)>,
    /// Its Kael is gone and the command with it, so nobody will.
    pub is_over: bool,
}

impl Left {
    /// `files`: those of the Claude Code that counts here, or none where nobody knows them. What a command
    /// does in another one is left for the Kael that has that.
    pub fn all(user: &Path, files: &[PathBuf]) -> Vec<Self> {
        let there = std::fs::read_dir(user.join(FOLDER)).into_iter().flatten().flatten().map(|entry| entry.path());
        let (records, locks): (Vec<PathBuf>, Vec<PathBuf>) = there.partition(|at| at.extension().is_none());
        locks.iter().for_each(|lock| clear_alone(lock));
        records.into_iter().filter_map(|at| Self::read(at, files)).collect()
    }

    fn read(at: PathBuf, known: &[PathBuf]) -> Option<Self> {
        let said: Value = serde_json::from_str(&std::fs::read_to_string(&at).ok()?).unwrap_or_default();
        let its: Vec<&Path> = said["files"].as_array().into_iter().flatten().filter_map(Value::as_str).map(Path::new).collect();
        if !known.is_empty() && !its.is_empty() && !its.iter().any(|file| known.iter().any(|known| same_file(file, known))) {
            return None;
        }
        let is_gone = match File::open(at.with_extension(LOCK)) {
            Ok(lock) => !matches!(lock.try_lock_shared(), Err(TryLockError::WouldBlock)),
            Err(_) if at.exists() => true,
            Err(_) => return None,
        };
        let started = at.metadata().and_then(|file| file.modified()).ok()?;
        let is_over = is_gone && started.elapsed().unwrap_or_else(|ahead| ahead.duration()) > GOES_ON;
        let before = said["before"].as_object().and_then(|all| all.iter().map(|(id, stand)| Some((id.clone(), read_stand(stand)?))).collect::<Option<BTreeMap<_, _>>>());
        let Some(before) = before.map(Standing) else { return Some(Self { at, new: Vec::new(), is_over }) };
        let ended = started.duration_since(UNIX_EPOCH).unwrap_or_default() + GOES_ON;
        let now = its.iter().map(|file| settings(file, true).map(Option::unwrap_or_default).map_err(|why| why.to_string())).collect::<Result<Vec<Value>, String>>().ok()?;
        let now = Standing::read(&now);
        let is_the_persons = |id: &str| is_gone && now.of(id).since.is_some_and(|since| since > ended.as_secs());
        let new = now.new_since(&before).into_iter().filter(|change| change.kind != Kind::Fetched && !(change.kind == Kind::Came && is_the_persons(&change.id)));
        Some(Self { at, new: new.map(|change| (Provider::Claude, change.id)).collect(), is_over })
    }

    /// Forget it, once what is new is kept.
    pub fn done(&self) {
        clear(&self.at);
    }
}
