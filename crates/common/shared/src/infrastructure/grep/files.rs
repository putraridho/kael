//! Which files a `kael-grep` search reads, and what it has to say about the ones it does not.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output};

use super::glob::Globs;
use super::{format_path, GrepOptions};

const SKIP_DIRS: &[&str] = &[".git", "target", "node_modules"];

/// The files to search. `errors` name what could not be looked at, and `notes` what was left out.
#[derive(Debug, Default)]
pub(super) struct Listing {
    pub(super) files: BTreeSet<PathBuf>,
    pub(super) errors: Vec<String>,
    pub(super) notes: Vec<String>,
}

/// What one searched folder holds. `closed` are the folders in it that the search stays out of:
/// links to folders and other git repositories.
#[derive(Debug, Default)]
pub(super) struct Found {
    pub(super) files: Vec<PathBuf>,
    pub(super) closed: Vec<PathBuf>,
    pub(super) errors: Vec<String>,
}

/// List the files to search for `opts`. Globs with a slash start at `cwd`, or at the searched folder
/// when that is outside `cwd`.
pub(super) fn collect_files(opts: &GrepOptions, cwd: &Path) -> Result<Listing, String> {
    let globs = Globs::parse(&opts.globs)?;
    let mut listing = Listing::default();
    let mut closed = BTreeSet::new();
    let mut ruled_out = false;
    for root in &opts.paths {
        let kind = match fs::metadata(root) {
            Ok(kind) => kind,
            Err(e) => {
                listing.errors.push(format!("{}: {e}", root.display()));
                continue;
            }
        };
        let base = place(root, cwd);
        if kind.is_file() {
            let name = root.file_name().map(slashed).unwrap_or_default();
            if globs.allow(&base.parent().map(slashed).unwrap_or_default(), &name) {
                listing.files.insert(root.clone());
            } else {
                ruled_out = true;
            }
            continue;
        }
        if !kind.is_dir() {
            listing.errors.push(format!("{}: not a file or a folder", root.display()));
            continue;
        }
        let found = if opts.no_ignore { walk(root, true) } else { git_ls_files(root).unwrap_or_else(|| walk(root, false)) };
        if found.files.is_empty() && found.errors.is_empty() && found.closed.is_empty() {
            let why = if opts.no_ignore { "it is empty" } else { "it is empty or all of it is ignored (--no-ignore searches ignored files too)" };
            listing.notes.push(format!("{}: nothing to search, {why}", root.display()));
        }
        listing.errors.extend(found.errors);
        let base = slashed(&base);
        let inner = |path: &Path| slashed(path.strip_prefix(root).unwrap_or(path));
        for file in found.files {
            if globs.allow(&base, &inner(&file)) {
                listing.files.insert(file);
            } else {
                ruled_out = true;
            }
        }
        closed.extend(found.closed.into_iter().filter(|folder| !globs.excludes_folder(&base, &inner(folder)) && !leads_into(folder, root)));
    }
    if !closed.is_empty() {
        listing.notes.push(left_out(&closed));
    }
    if listing.files.is_empty() && listing.errors.is_empty() {
        let why = if ruled_out { ": no file fits the -g globs (one with a slash starts at the current folder, and ignored files need --no-ignore)" } else { "" };
        listing.errors.push(format!("no files were searched{why}"));
    }
    Ok(listing)
}

fn left_out(closed: &BTreeSet<PathBuf>) -> String {
    const NAMED: usize = 3;
    let names: Vec<String> = closed.iter().take(NAMED).map(|folder| format_path(folder)).collect();
    let more = closed.len().saturating_sub(NAMED);
    let more = if more > 0 { format!(" and {more} more") } else { String::new() };
    format!("not searched, as they are links or other git repositories (name one to search it): {}{more}", names.join(", "))
}

/// Whether the link `folder` leads back into `root`, which is searched anyway.
fn leads_into(folder: &Path, root: &Path) -> bool {
    folder.is_symlink() && matches!((fs::canonicalize(folder), fs::canonicalize(root)), (Ok(to), Ok(root)) if to.starts_with(&root))
}

fn slashed(path: impl AsRef<Path>) -> String {
    let parts: Vec<_> = path.as_ref().components().filter(|part| *part != Component::CurDir).map(|part| part.as_os_str().to_string_lossy()).collect();
    parts.join("/")
}

/// Where `root` is below `cwd`; empty for `cwd` itself and for a place outside it.
pub(super) fn place(root: &Path, cwd: &Path) -> PathBuf {
    let below = |path: PathBuf, cwd: PathBuf| path.strip_prefix(cwd).map(Path::to_path_buf).ok();
    below(tidy(&cwd.join(root)), tidy(cwd))
        .or_else(|| below(fs::canonicalize(root).ok()?, fs::canonicalize(cwd).ok()?))
        .unwrap_or_default()
}

/// `path` without its `.` and `..` parts, going by the names alone.
fn tidy(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

/// Run git in `dir`. A repository can name a program of its own as its file monitor, so that is off.
fn git(dir: &Path, args: &[&str]) -> Option<Output> {
    let out = Command::new("git").args(["-c", "core.fsmonitor=false", "-C"]).arg(dir).args(args).output().ok()?;
    out.status.success().then_some(out)
}

/// The files that git tracks or would track under `dir`, or `None` outside a repository. In a folder
/// that is itself ignored, those are all files: whoever names it wants them.
pub(super) fn git_ls_files(dir: &Path) -> Option<Found> {
    let prefix = String::from_utf8(git(dir, &["rev-parse", "--show-prefix"])?.stdout).ok()?;
    let prefix = prefix.trim_end_matches(['\n', '\r']).trim_end_matches('/');
    let ignored = !prefix.is_empty() && git(dir, &["check-ignore", "-q", "--", &format!(":(top){prefix}")]).is_some();
    let mut args = vec!["ls-files", "-z", "--cached", "--others"];
    if !ignored {
        args.push("--exclude-standard");
    }
    let out = git(dir, &args)?;
    let mut found = Found::default();
    for entry in out.stdout.split(|b| *b == 0).filter(|entry| !entry.is_empty()) {
        let name = path_from_bytes(entry);
        let full = if dir == Path::new(".") { name } else { dir.join(name) };
        if full.is_file() {
            found.files.push(full);
        } else if full.is_dir() {
            found.closed.push(full);
        }
    }
    Some(found)
}

#[cfg(unix)]
fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

#[cfg(not(unix))]
fn path_from_bytes(bytes: &[u8]) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(bytes).as_ref())
}

pub(super) fn walk(dir: &Path, no_ignore: bool) -> Found {
    let mut found = Found::default();
    walk_dir(dir, no_ignore, &mut found);
    found
}

/// Links to folders are never followed: they can lead back to where they are, or out of `dir`.
fn walk_dir(dir: &Path, no_ignore: bool, found: &mut Found) {
    let children: io::Result<Vec<_>> = fs::read_dir(dir).and_then(Iterator::collect);
    let mut children = match children {
        Ok(children) => children,
        Err(e) => return found.errors.push(format!("{}: {e}", dir.display())),
    };
    children.sort_by_key(fs::DirEntry::path);
    for child in children {
        let path = child.path();
        if path.is_file() {
            found.files.push(path);
            continue;
        }
        let name = child.file_name();
        let name = name.to_string_lossy();
        if !path.is_dir() || (!no_ignore && (SKIP_DIRS.contains(&name.as_ref()) || name.starts_with('.'))) {
            continue;
        }
        if path.is_symlink() {
            found.closed.push(path);
        } else {
            walk_dir(&path, no_ignore, found);
        }
    }
}
