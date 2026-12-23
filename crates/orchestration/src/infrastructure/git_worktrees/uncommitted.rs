//! The main tree's uncommitted edits in a worktree that is only read. An editing worker starts
//! from the last commit, since its work is merged back; a reader is asked about the files as they
//! are now, so its copy has them too, and `git diff` there shows what it shows in the main tree.

use std::path::Path;

use anyhow::Result;

use super::dependencies::own_git_dir;
use super::runner::{git, git_with_index};

/// The file in the worktree's own git directory that names the tree it was given, which its
/// changes are told from.
const RECORD: &str = "kael-given-tree";

/// New files are copied up to this size each, and together: reading rarely needs a data set or a
/// build that nobody told git to ignore.
const LARGEST_NEW_FILE: u64 = 2 << 20;
const ALL_NEW_FILES: u64 = 64 << 20;

/// Bring the uncommitted edits and new files of `repo`, whose index is `index`, into `worktree`,
/// a fresh checkout of its `HEAD`. The index of `repo` is only read.
pub(super) fn bring(repo: &Path, index: &Path, worktree: &Path) -> Result<()> {
    let own = own_git_dir(worktree).ok_or_else(|| anyhow::anyhow!("the worktree has no git directory"))?;
    let scratch = own.join("kael-given-index");
    let given = tree_of(repo, index, &scratch);
    let _ = std::fs::remove_file(&scratch);
    let given = given?;
    git(worktree, &["read-tree", "-m", "-u", "HEAD", &given], None)?;
    git(worktree, &["reset", "-q"], None)?;
    std::fs::write(own.join(RECORD), given)?;
    Ok(())
}

/// The tree `worktree` was given, or `HEAD` when it is the last commit as it is.
pub(super) fn given_tree(worktree: &Path) -> String {
    own_git_dir(worktree)
        .and_then(|own| std::fs::read_to_string(own.join(RECORD)).ok())
        .unwrap_or_else(|| "HEAD".to_string())
}

/// The files of `repo` as they are now, as a tree object, built in the index file `scratch`.
fn tree_of(repo: &Path, index: &Path, scratch: &Path) -> Result<String> {
    std::fs::copy(index, scratch)?;
    git_with_index(repo, scratch, &["add", "-u"], None)?;
    let new = new_files(repo)?;
    if !new.is_empty() {
        let add = ["--literal-pathspecs", "add", "--pathspec-from-file=-", "--pathspec-file-nul"];
        git_with_index(repo, scratch, &add, Some(&new.join("\0")))?;
    }
    Ok(git_with_index(repo, scratch, &["write-tree"], None)?.trim().to_string())
}

/// The files git neither tracks nor ignores, without the big ones.
fn new_files(repo: &Path) -> Result<Vec<String>> {
    let listing = git(repo, &["ls-files", "--others", "--exclude-standard", "-z"], None)?;
    let mut room = ALL_NEW_FILES;
    let fits = |name: &&str| {
        let size = std::fs::symlink_metadata(repo.join(name)).ok().filter(|m| !m.is_dir()).map(|m| m.len());
        size.filter(|size| *size <= LARGEST_NEW_FILE.min(room)).is_some_and(|size| {
            room -= size;
            true
        })
    };
    Ok(listing.split('\0').filter(|name| !name.is_empty()).filter(fits).map(String::from).collect())
}
