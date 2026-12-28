//! Getting the files of a git repository, or of one folder in it, to read them.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

use kael_shared::infrastructure::jsonl_log::state_dir;

use super::{is_below, Stop, PATIENCE, STOPPED};
use crate::infrastructure::mcp_health_check::run_command;

/// Claude Code gives a clone as long.
const TIMEOUT: Duration = Duration::from_secs(120);
/// The most bytes of a download: a small one can unpack to a full disk.
const MOST_BYTES: u64 = 512 * 1024 * 1024;
const LOOK: Duration = Duration::from_millis(25);
/// A download that is left behind by a Kael that was killed goes after this.
const OLD: Duration = Duration::from_secs(24 * 60 * 60);

/// A repository, and the branch, tag or commit of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    pub url: String,
    pub at: Option<String>,
}

impl Repo {
    pub fn on_github(name: &str) -> Self {
        Self { url: format!("https://github.com/{}.git", name.strip_suffix(".git").unwrap_or(name)), at: None }
    }

    /// The repository that `text` names, as `owner/repo`, `owner/repo@branch` or an address, which
    /// can end in `#branch`.
    pub fn read(text: &str) -> Option<Self> {
        let text = text.trim();
        let (address, at) = text.split_once('#').map_or((text, None), |(address, at)| (address, Some(at)));
        let without_name = address.strip_prefix("https://").and_then(|rest| rest.split_once('@')).filter(|(name, _)| !name.contains(['/', ':'])).map(|(_, rest)| format!("https://{rest}"));
        let address = without_name.as_deref().unwrap_or(address);
        let repo = match address.split_once('@') {
            Some((name, at)) if is_on_github(name) => Self { at: Some(at.into()), ..Self::on_github(name) },
            _ if is_on_github(address) => Self { at: at.map(str::to_string), ..Self::on_github(address) },
            _ => Self { url: address.into(), at: at.map(str::to_string) },
        };
        repo.is_plain().then_some(repo)
    }

    pub fn at(self, at: Option<&str>) -> Self {
        Self { at: at.map(str::to_string).or(self.at), ..self }
    }

    /// Whether git can be given it: nothing in it is an option, another program or a login.
    pub fn is_plain(&self) -> bool {
        let is_odd = |c: char| c.is_whitespace() || c.is_control();
        let address = |rest: &str| !rest.starts_with(['/', '-', '.']) && rest.contains('/');
        let url = match self.url.split_once("://") {
            Some(("https", rest)) => address(rest) && !rest.split('/').next().unwrap_or_default().contains('@'),
            Some(("ssh", rest)) => address(rest) && !rest.split_once('@').is_some_and(|(name, _)| name.contains(':')),
            Some(("file", rest)) => cfg!(test) && rest.starts_with('/'),
            Some(_) => false,
            None => self.url.split_once(':').is_some_and(|(host, path)| (host.contains('@') || path.ends_with(".git")) && !host.is_empty() && !host.starts_with('-') && !host.contains("@-") && !host.contains('/') && !path.is_empty() && !path.starts_with('-')),
        };
        let at = self.at.as_ref().is_none_or(|at| !at.is_empty() && !at.starts_with(['-', '+', '/']) && !at.contains("..") && at.chars().all(|c| c.is_ascii_alphanumeric() || "._/-@+".contains(c)));
        url && at && !self.url.contains(is_odd)
    }

    /// `owner/repo` for one on GitHub.
    pub fn github_name(&self) -> Option<&str> {
        let name = self.url.strip_prefix("https://github.com/").or_else(|| self.url.strip_prefix("git@github.com:")).or_else(|| self.url.strip_prefix("ssh://git@github.com/"))?;
        Some(name.trim_end_matches('/')).map(|name| name.strip_suffix(".git").unwrap_or(name)).filter(|name| is_on_github(name))
    }

    /// Whether both are the same repository at the same place in it, however they are written:
    /// `https://host/a/b.git`, `ssh://git@host/a/b` and `git@host:a/b` are.
    pub fn is(&self, other: &Self) -> bool {
        let plain = |repo: &Self| match repo.github_name() {
            Some(name) => format!("github.com/{}", name.to_lowercase()),
            None => {
                let (scheme, rest) = repo.url.split_once("://").unwrap_or(("", &repo.url));
                let rest = rest.split_once('@').filter(|(user, _)| !user.contains('/')).map_or(rest, |(_, rest)| rest);
                let (host, path) = rest.split_once(if scheme.is_empty() { ':' } else { '/' }).unwrap_or((rest, ""));
                format!("{}/{}", host.to_lowercase(), path.trim_matches('/').trim_end_matches(".git"))
            }
        };
        plain(self) == plain(other) && self.at == other.at
    }

    /// As the person would write it.
    pub fn shown(&self) -> String {
        let name = self.github_name().unwrap_or(&self.url);
        self.at.as_ref().map_or_else(|| name.to_string(), |at| format!("{name}@{at}"))
    }

    fn command(folder: &Path, words: &[&str]) -> Command {
        let mut git = Command::new("git");
        git.arg("-C").arg(folder).args(["-c", "core.hooksPath=/dev/null", "-c", "core.fsmonitor=false", "-c", "protocol.ext.allow=never", "-c", "submodule.recurse=false"]).args(words);
        git.env("GIT_TERMINAL_PROMPT", "0");
        git.env("GIT_ASKPASS", "").env("GCM_INTERACTIVE", "never");
        if !has_own_ssh() {
            git.env("GIT_SSH_COMMAND", "ssh -oBatchMode=yes");
        }
        for variable in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_OBJECT_DIRECTORY", "GIT_COMMON_DIR"] {
            git.env_remove(variable);
        }
        git
    }

    /// The files under `paths` as they are now, or all of them, without what the repository was
    /// before; and the commit.
    pub(super) fn download(&self, paths: &[&str], stop: &Stop) -> Result<(Download, String), String> {
        self.download_in(TIMEOUT, paths, stop)
    }

    pub(super) fn download_in(&self, patience: Duration, paths: &[&str], stop: &Stop) -> Result<(Download, String), String> {
        let is_odd = |path: &&str| !is_below(Path::new(path)) || path.contains(['*', '?', '[', '!', '\\', '\n']);
        if !self.is_plain() || paths.iter().any(is_odd) {
            return Err(format!("Kael can't read {}", self.shown()));
        }
        let into = Download::new()?;
        let commit = within(into.path(), MOST_BYTES, stop, |stop| self.get(into.path(), patience, paths, stop))?;
        Ok((into, commit))
    }

    /// Whether the name of its place is that of a branch and also that of a tag of another commit.
    pub(super) fn is_named_twice(&self) -> bool {
        let (Some(at), Ok(folder)) = (self.at.as_ref().filter(|_| self.is_plain()), Download::new()) else { return false };
        let [branch, tag] = [format!("refs/heads/{at}"), format!("refs/tags/{at}")];
        let its_commit = format!("{tag}^{{}}");
        let said = run_command(Self::command(folder.path(), &["ls-remote", &self.url, &branch, &tag, &its_commit]), None, PATIENCE, &Stop::default(), |_| {}).unwrap_or_default();
        let of = |name: &str| said.lines().filter_map(|line| line.split_once('\t')).find(|(_, its)| *its == name).map(|(commit, _)| commit);
        of(&branch).zip(of(&its_commit).or_else(|| of(&tag))).is_some_and(|(branch, tag)| branch != tag)
    }

    fn get(&self, into: &Path, patience: Duration, paths: &[&str], stop: &Stop) -> Result<String, String> {
        let git = |words: &[&str]| run_command(Self::command(into, words), None, patience, stop, |_| {}).map_err(|failure| failure.why);
        let fetched = |why: String| {
            if stop.load(Ordering::Relaxed) {
                return STOPPED.to_string();
            }
            if why.contains("was not found") {
                return "git is not installed, and Kael needs it to download a plugin".to_string();
            }
            let hint = self.github_name().filter(|_| self.url.starts_with("https:") && why.contains("could not read Username")).map(|name| format!(". It isn't there, or it is private: then name it as git@github.com:{name}.git"));
            let what = match why.split_once("` failed: ") {
                Some((_, said)) => said.trim_start_matches("fatal: ").to_string(),
                None if why.contains("` took longer than") => format!("there was no answer in {} seconds", patience.as_secs()),
                None => why,
            };
            format!("couldn't download {}: {what}{}", self.shown(), hint.unwrap_or_default())
        };
        git(&["init", "-q"]).map_err(fetched)?;
        git(&["remote", "add", "origin", &self.url])?;
        git(&["fetch", "-q", "--depth", "1", "--filter=blob:none", "--no-tags", "origin", self.at.as_deref().unwrap_or("HEAD")]).map_err(fetched)?;
        if !paths.is_empty() {
            let anchored: Vec<String> = paths.iter().map(|path| format!("/{}", path.trim_start_matches("./").trim_matches('/'))).collect();
            git(&[vec!["sparse-checkout", "set", "--no-cone"], anchored.iter().map(String::as_str).collect()].concat())?;
        }
        git(&["-c", "advice.detachedHead=false", "checkout", "-q", "--detach", "FETCH_HEAD"]).map_err(fetched)?;
        git(&["rev-parse", "HEAD"]).map(|commit| commit.trim().to_string())
    }
}

/// Whether the person or this computer sets the command that git uses for ssh: a key can be in it. What a
/// repository says doesn't count.
fn has_own_ssh() -> bool {
    static HAS: OnceLock<bool> = OnceLock::new();
    let is_set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    *HAS.get_or_init(|| is_set("GIT_SSH_COMMAND") || is_set("GIT_SSH") || ssh_is_configured())
}

pub(super) fn ssh_is_configured() -> bool {
    let says = |whose: &str| Command::new("git").args(["config", whose, "--includes", "--get", "core.sshCommand"]).output().is_ok_and(|said| said.status.success() && !said.stdout.is_empty());
    says("--global") || says("--system")
}

/// How many bytes the files in `folder` have.
fn size(folder: &Path) -> u64 {
    let (mut left, mut size) = (vec![folder.to_path_buf()], 0);
    while let Some(at) = left.pop() {
        for (at, about) in std::fs::read_dir(at).into_iter().flatten().flatten().filter_map(|entry| Some((entry.path(), entry.metadata().ok()?))) {
            if about.is_dir() { left.push(at) } else { size += about.len() }
        }
    }
    size
}

/// Do `work`, and stop it once `folder` is larger than `most` or the person stops it.
pub(super) fn within<T>(folder: &Path, most: u64, stop: &Stop, work: impl FnOnce(&Stop) -> Result<T, String>) -> Result<T, String> {
    let (its, is_done, is_large) = (Stop::default(), AtomicBool::new(false), AtomicBool::new(false));
    std::thread::scope(|scope| {
        scope.spawn(|| {
            for round in 0u32.. {
                if is_done.load(Ordering::Relaxed) {
                    return;
                }
                if round % 8 == 7 && size(folder) > most {
                    is_large.store(true, Ordering::Relaxed);
                }
                if stop.load(Ordering::Relaxed) || is_large.load(Ordering::Relaxed) {
                    its.store(true, Ordering::Relaxed);
                    return;
                }
                std::thread::sleep(LOOK);
            }
        });
        let worked = work(&its);
        is_done.store(true, Ordering::Relaxed);
        if is_large.load(Ordering::Relaxed) || worked.is_ok() && size(folder) > most { Err(format!("it is larger than {} MB", most / 1024 / 1024)) } else { worked }
    })
}

/// `owner/repo`, as GitHub names them.
fn is_on_github(name: &str) -> bool {
    let is_name = |part: &str| part.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.') && part.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) && !matches!(part, "." | "..");
    name.split_once('/').is_some_and(|(owner, repo)| is_name(owner) && !owner.starts_with('.') && is_name(repo))
}

/// A folder of Kael's own for the files of one download, which goes with this.
#[derive(Debug)]
pub(super) struct Download(PathBuf);

static NEXT: AtomicU32 = AtomicU32::new(0);

impl Download {
    pub fn new() -> Result<Self, String> {
        let all = state_dir().ok_or("there is no folder to download to")?.join("plugin-downloads");
        std::fs::create_dir_all(&all).map_err(|e| format!("{}: {e}", all.display()))?;
        let is_old = |folder: &std::fs::DirEntry| folder.metadata().and_then(|about| about.modified()).is_ok_and(|at| SystemTime::now().duration_since(at).is_ok_and(|age| age > OLD));
        for left in std::fs::read_dir(&all).into_iter().flatten().flatten().filter(is_old) {
            let _ = std::fs::remove_dir_all(left.path());
        }
        let since = SystemTime::UNIX_EPOCH.elapsed().map_or(0, |since| since.as_nanos());
        let folder = all.join(format!("{}-{}-{since}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        Ok(Self(folder))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Download {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
