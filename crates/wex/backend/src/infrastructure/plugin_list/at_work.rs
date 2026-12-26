//! What an AI has for all projects while a plugin command of its own is at work, kept until Kael looked at
//! what came of it. Where Kael ends before that, or a turn starts meanwhile, what is new waits for a yes.

use std::collections::BTreeMap;
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde_json::{json, Value};

use super::switches;
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::settings;

const FOLDER: &str = "plugins-at-work";
/// Beside each file of [`FOLDER`]. Locked while its Kael lives.
const LOCK: &str = "lock";
/// How long a command can go on that nobody waits for any more.
const GOES_ON: Duration = Duration::from_secs(300);

/// Where a plugin stands for all projects.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::infrastructure) struct Stand {
    pub version: Option<String>,
    pub is_on: bool,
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
        let mut all: BTreeMap<String, Stand> = switches(settings).into_iter().map(|(id, is_on)| (id, Stand { version: None, is_on })).collect();
        let is_for_all = |install: &&Value| install.is_object() && !install["projectPath"].is_string();
        for (id, installs) in installed["plugins"].as_object().into_iter().flatten() {
            let install = installs.as_array().map_or_else(|| Some(installs).filter(is_for_all), |installs| installs.iter().find(is_for_all));
            if let Some(install) = install {
                all.entry(id.clone()).or_default().version = Some(install["version"].as_str().unwrap_or_default().into());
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
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let folder = user.join(FOLDER);
        let at = folder.join(format!("{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let stands: serde_json::Map<String, Value> = before.0.iter().map(|(id, stand)| (id.clone(), json!([stand.version, stand.is_on]))).collect();
        let text = json!({ "files": files, "before": stands }).to_string();
        let start = || {
            std::fs::create_dir_all(&folder)?;
            let lock = File::create(at.with_extension(LOCK))?;
            let _ = lock.lock();
            std::fs::write(&at, text)?;
            Ok(lock)
        };
        let lock = start().map_err(|why: std::io::Error| format!("{}: {why}", at.display()))?;
        Ok(Self { at, _lock: lock })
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

/// What is new since a command started of which nobody looked at what came of it.
pub(super) struct Left {
    at: PathBuf,
    pub new: Vec<(Provider, String)>,
    /// Its Kael is gone and the command with it, so nobody will.
    pub is_over: bool,
}

impl Left {
    pub fn all(user: &Path) -> Vec<Self> {
        let files = std::fs::read_dir(user.join(FOLDER)).into_iter().flatten().flatten().map(|entry| entry.path());
        files.filter(|at| at.extension().is_none()).filter_map(Self::read).collect()
    }

    fn read(at: PathBuf) -> Option<Self> {
        let said: Value = serde_json::from_str(&std::fs::read_to_string(&at).ok()?).unwrap_or_default();
        let is_gone = match File::open(at.with_extension(LOCK)) {
            Ok(lock) => !matches!(lock.try_lock(), Err(TryLockError::WouldBlock)),
            Err(_) if at.exists() => true,
            Err(_) => return None,
        };
        let is_over = is_gone && at.metadata().and_then(|file| file.modified()).is_ok_and(|started| started.elapsed().is_ok_and(|ago| ago > GOES_ON));
        let before = said["before"].as_object().into_iter().flatten().map(|(id, stand)| (id.clone(), Stand { version: stand[0].as_str().map(str::to_string), is_on: stand[1] == true })).collect();
        let files = said["files"].as_array().into_iter().flatten().filter_map(Value::as_str);
        let now = files.map(|file| settings(Path::new(file), true).map(Option::unwrap_or_default)).collect::<Result<Vec<Value>, String>>().ok()?;
        let new = Standing::read(&now).new_since(&Standing(before)).into_iter().filter(|change| change.kind != Kind::Fetched);
        Some(Self { at, new: new.map(|change| (Provider::Claude, change.id)).collect(), is_over })
    }

    /// Forget it, once what is new is kept.
    pub fn done(&self) {
        clear(&self.at);
    }
}
