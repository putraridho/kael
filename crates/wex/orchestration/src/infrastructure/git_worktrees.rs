//! Real git worktrees for workers: `git worktree add --detach`, the diff of a worker's
//! changes, and applying or reversing a patch on the main tree without leaving it half
//! changed. The only door to git the delegator has.

use std::path::{ Path, PathBuf };

use anyhow::{ Context, Result };

use crate::application::ports::{Created, Worktrees};

mod apply;
mod dependencies;
mod inside;
mod runner;
mod snapshot;
#[cfg(test)]
mod tests;

use apply::Direction;
use inside::checked_inside;
use runner::git;

/// A commit of the main tree as it is now, for a worker to start from: `HEAD` plus every
/// uncommitted edit and every untracked file git does not ignore, so an editing worker sees the
/// work in progress. It is written with a throwaway index and is on no branch, so the person's
/// index, branches and stash are untouched. `HEAD` itself when nothing is uncommitted. A
/// worker's diff is taken against this commit, so it holds only the worker's own changes and
/// applies on top of the same uncommitted edits in the main tree.
fn working_tree_commit(repo: &Path) -> Result<String> {
    if git(repo, &["status", "--porcelain", "--untracked-files=normal"], None)?.trim().is_empty() {
        return Ok("HEAD".to_string());
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let index = std::env::temp_dir().join(format!("kael-worker-index-{}-{stamp}", std::process::id()));
    let index_text = index.to_string_lossy().into_owned();
    let envs = [
        ("GIT_INDEX_FILE", index_text.as_str()),
        ("GIT_AUTHOR_NAME", "kael"),
        ("GIT_AUTHOR_EMAIL", "kael@localhost"),
        ("GIT_COMMITTER_NAME", "kael"),
        ("GIT_COMMITTER_EMAIL", "kael@localhost"),
    ];
    let made = (|| {
        runner::git_env(repo, &["read-tree", "HEAD"], None, &envs)?;
        runner::git_env(repo, &["add", "-A"], None, &envs)?;
        let tree = runner::git_env(repo, &["write-tree"], None, &envs)?;
        let commit = runner::git_env(
            repo,
            &["commit-tree", tree.trim(), "-p", "HEAD", "-m", "kael: uncommitted work, for a worker to start from"],
            None,
            &envs,
        )?;
        Ok(commit.trim().to_string())
    })();
    let _ = std::fs::remove_file(&index);
    made
}

/// Real worktrees: `git worktree add --detach <root>/<id> <commit>`, the commit being the main
/// tree with its uncommitted work ([`working_tree_commit`]). Detached, so no branch is created
/// and nothing is left behind once the worktree is removed.
pub struct GitWorktrees {
    /// The top level of the repository: workers start there, and merges apply there.
    repo: PathBuf,
    root: PathBuf,
    /// The main tree's index file, found on the first apply (`index_path`).
    index: std::sync::OnceLock<PathBuf>,
}

impl GitWorktrees {
    /// `dir` is any directory inside the repository; worktrees go under `root`
    /// (`<state dir>/worktrees`).
    pub fn new(dir: &Path, root: PathBuf) -> Result<Self> {
        let top = git(dir, &["rev-parse", "--show-toplevel"], None).with_context(||
            format!(
                "{} is not inside a git repository, so workers cannot get worktrees",
                dir.display()
            )
        )?;
        Ok(Self { repo: PathBuf::from(top.trim()), root, index: std::sync::OnceLock::new() })
    }

    /// Git reads its notes of every worktree when it makes one, and gives up on those that another
    /// `git worktree add` is just writing, so it is asked again.
    /// FOUND with git 2.43.0 (2026-12-26): "failed to read .git/worktrees/<id>/commondir: Success".
    fn add(&self, path: &Path, commit: &str) -> Result<()> {
        const TRIES: usize = 20;
        let add = || git(&self.repo, &["worktree", "add", "--detach", &path.to_string_lossy(), commit], None).map(|_| ());
        let is_half_written = |why: &anyhow::Error| why.to_string().contains("/commondir");
        for _ in 1..TRIES {
            match add() {
                Err(why) if is_half_written(&why) => std::thread::sleep(std::time::Duration::from_millis(50)),
                done => return done,
            }
        }
        add()
    }
}

impl Worktrees for GitWorktrees {
    fn repo(&self) -> PathBuf {
        self.repo.clone()
    }

    fn root(&self) -> PathBuf {
        self.root.clone()
    }

    /// The checkout, then the main tree's installed dependencies linked in (see
    /// [`dependencies::setup`]) so the worker can run the project's checks.
    fn create(&self, id: &str) -> Result<Created> {
        let path = self.root.join(id);
        std::fs
            ::create_dir_all(&self.root)
            .with_context(|| format!("create {}", self.root.display()))?;
        let base = working_tree_commit(&self.repo).unwrap_or_else(|_| "HEAD".to_string());
        self.add(&path, &base)?;
        let dependency_note = dependencies::setup(&self.repo, &path);
        Ok(Created { path, dependency_note })
    }

    /// Cut from the commit `of` was cut from, not from the main tree's `HEAD`, which the planner
    /// may have moved since: the changes always go on.
    fn copy(&self, id: &str, of: &Path) -> Result<Created> {
        let patch = self.diff(of)?;
        let base = git(of, &["rev-parse", "HEAD"], None)?;
        let path = self.root.join(id);
        std::fs::create_dir_all(&self.root).with_context(|| format!("create {}", self.root.display()))?;
        self.add(&path, base.trim())?;
        if !patch.trim().is_empty() {
            if let Err(e) = git(&path, &["apply", "--index", "--whitespace=nowarn", "-"], Some(&patch)) {
                let _ = self.remove(&path);
                return Err(e.context("the worker's changes could not be copied"));
            }
        }
        let dependency_note = dependencies::setup(&self.repo, &path);
        Ok(Created { path, dependency_note })
    }

    /// `git add -A` first so files the worker created show up, then the linked dependencies
    /// back to `HEAD` in the index (`reset`, which never stages a deletion); `--binary` so the
    /// patch applies for binary files too.
    fn diff(&self, path: &Path) -> Result<String> {
        git(path, &["add", "-A"], None)?;
        let linked = dependencies::linked(path);
        if !linked.is_empty() {
            let mut reset = vec!["--literal-pathspecs", "reset", "-q", "HEAD", "--"];
            reset.extend(linked.iter().map(String::as_str));
            git(path, &reset, None)?;
        }
        git(path, &["diff", "--cached", "--binary", "--no-ext-diff", "--no-textconv", "HEAD"], None)
    }

    fn apply(&self, patch: &str) -> Result<()> {
        self.apply_patch(patch, Direction::Forward)
    }

    /// The same as a merge, in reverse: a 3-way merge's hunks carry the planner's text as
    /// context, so taking them back out needs the 3-way step too.
    fn unapply(&self, patch: &str) -> Result<()> {
        self.apply_patch(patch, Direction::Reverse).context(
            "the merged changes cannot be taken back out cleanly"
        )
    }

    /// `git worktree remove`, and when git will not (the checkout belongs to another
    /// repository, or git's record of it is gone) the directory itself. The path comes from
    /// a saved record, so it is trusted only after [`checked_inside`] proves it is a real
    /// entry strictly inside `root`; nothing else is ever deleted or handed to git.
    /// A worker that was just stopped may still be ending the command it ran there, which would
    /// write the folder back, so that is waited for.
    fn remove(&self, path: &Path) -> Result<()> {
        let inside = checked_inside(&self.root, path)?;
        kael_backend::wait_until_stops_ended();
        match git(&self.repo, &["worktree", "remove", "--force", &path.to_string_lossy()], None) {
            Ok(_) => Ok(()),
            Err(_) if !inside.exists() => Ok(()),
            Err(_) =>
                std::fs
                    ::remove_dir_all(&inside)
                    .with_context(|| format!("remove {}", path.display())),
        }
    }

    fn prune(&self, repo: &Path) -> Result<()> {
        git(repo, &["worktree", "prune"], None).map(|_| ())
    }

    /// The newest write among the files `git status` lists as changed or new, the linked
    /// dependencies left out. Read-only: nothing is staged.
    fn last_change_ms(&self, path: &Path) -> Option<u64> {
        let status = git(path, &["status", "--porcelain", "-z", "--untracked-files=all", "--no-renames"], None).ok()?;
        let linked = dependencies::linked(path);
        status
            .split('\0')
            .filter_map(|entry| entry.get(3..))
            .map(|file| file.trim_end_matches('/'))
            .filter(|file| !file.is_empty())
            .filter(|file| !linked.iter().any(|l| Path::new(file).starts_with(Path::new(l.trim_end_matches('/')))))
            .filter_map(|file| std::fs::metadata(path.join(file)).and_then(|m| m.modified()).ok())
            .filter_map(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .max()
    }
}
