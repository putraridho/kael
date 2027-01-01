//! Which files a `kael-grep` search reads, and what it has to say about the ones it does not.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output};

use super::glob::Globs;
use super::{format_path, GrepOptions};

const SKIP_DIRS: &[&str] = &[".git", "target", "node_modules"];

/// The files to search. `errors` name what could not be looked at, and `notes` what was left out.
pub(super) struct Listing {
    pub(super) files: BTreeSet<PathBuf>,
    pub(super) errors: Vec<String>,
    pub(super) notes: Vec<String>,
    globs: Globs,
    /// The searched folders that git leaves ignored files out of, and where each is for the globs.
    filtered: Vec<(PathBuf, String)>,
}

impl Listing {
    /// Name what git ignores and the globs let in. A folder that is ignored whole is named when
    /// nothing `matched`, and otherwise only when a glob asks for it.
    pub(super) fn ignored(&self, matched: bool) -> Option<String> {
        if matched && !self.globs.include_some() {
            return None;
        }
        let mut names = BTreeSet::new();
        for (root, base) in &self.filtered {
            for (path, is_folder) in ignored_by_git(root) {
                let inner = slashed(path.strip_prefix(root).unwrap_or(&path));
                let fits = match is_folder {
                    true if matched => self.globs.ask_for(base, &inner),
                    true => self.globs.may_fit_in(base, &inner),
                    false => self.globs.allow(base, &inner),
                };
                if fits {
                    names.insert(format_path(&path));
                }
            }
        }
        (!names.is_empty()).then(|| format!("ignored, so not searched (name one, or use --no-ignore): {}", some_of(&names)))
    }
}

/// What one searched folder holds. `links` are never followed: they can lead back to where they are, or
/// out of the folder. `closed` are the folders that the search stays out of: other git repositories
/// and, outside git, the hidden and built ones.
#[derive(Debug, Default)]
pub(super) struct Found {
    pub(super) files: Vec<PathBuf>,
    pub(super) links: Vec<PathBuf>,
    pub(super) closed: Vec<PathBuf>,
    pub(super) errors: Vec<String>,
    /// Whether ignored files were left out by git.
    pub(super) filtered: bool,
}

impl Found {
    /// Put `path` where it belongs, or hand it back when it is a folder. What is gone by now, and
    /// what is neither a file nor a folder, is left out.
    fn add(&mut self, path: PathBuf) -> Option<PathBuf> {
        match fs::symlink_metadata(&path).map(|kind| kind.file_type()) {
            Ok(kind) if kind.is_dir() => return Some(path),
            Ok(kind) if kind.is_symlink() => self.links.push(path),
            Ok(kind) if kind.is_file() => self.files.push(path),
            Err(e) if e.kind() != io::ErrorKind::NotFound => self.errors.push(format!("{}: {e}", path.display())),
            _ => {}
        }
        None
    }
}

/// List the files to search for `opts`. Globs with a slash start at `cwd`, or at the searched folder
/// when that is outside `cwd`.
pub(super) fn collect_files(opts: &GrepOptions, cwd: &Path) -> Result<Listing, String> {
    let globs = Globs::parse(&opts.globs)?;
    let mut listing = Listing { files: BTreeSet::new(), errors: Vec::new(), notes: Vec::new(), globs, filtered: Vec::new() };
    let globs = &listing.globs;
    let mut left_out = BTreeSet::new();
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
        if found.files.is_empty() && found.errors.is_empty() && found.closed.is_empty() && found.links.is_empty() {
            let why = if opts.no_ignore { "it is empty" } else { "it is empty or all of it is ignored (--no-ignore searches ignored files too)" };
            listing.notes.push(format!("{}: nothing to search, {why}", root.display()));
        }
        listing.errors.extend(found.errors);
        let base = slashed(&base);
        let inner = |path: &Path| slashed(path.strip_prefix(root).unwrap_or(path));
        let mut held = BTreeSet::new();
        for file in found.files {
            let name = inner(&file);
            if globs.allow(&base, &name) {
                listing.files.insert(file);
            } else {
                ruled_out = true;
            }
            held.insert(name);
        }
        let links = found.links.iter().filter(|link| leads_away(link, root, &held, globs, &base, &inner(link)));
        let closed = found.closed.iter().filter(|folder| globs.may_fit_in(&base, &inner(folder)) && !holds_some(&held, &inner(folder)));
        left_out.extend(links.chain(closed).map(|path| format_path(path)));
        if found.filtered {
            listing.filtered.push((root.clone(), base));
        }
    }
    if !left_out.is_empty() {
        listing.notes.push(format!("not searched, name one to search it: {}", some_of(&left_out)));
    }
    if listing.files.is_empty() && listing.errors.is_empty() {
        let why = if ruled_out { ": no file fits the -g globs (one with a slash starts at the current folder, and ignored files need --no-ignore)" } else { "" };
        listing.errors.push(format!("no files were searched{why}"));
    }
    Ok(listing)
}

pub(super) fn some_of(names: &BTreeSet<String>) -> String {
    const NAMED: usize = 3;
    let named: Vec<&str> = names.iter().take(NAMED).map(String::as_str).collect();
    let more = names.len().saturating_sub(NAMED);
    let more = if more > 0 { format!(" and {more} more") } else { String::new() };
    format!("{}{more}", named.join(", "))
}

/// Whether any of the files `held` is in `folder`.
fn holds_some(held: &BTreeSet<String>, folder: &str) -> bool {
    let start = if folder.is_empty() { String::new() } else { format!("{folder}/") };
    held.range(start.clone()..).next().is_some_and(|name| name.starts_with(&start))
}

/// Whether the globs let the link `inner` in, and what it leads to is not among the files `held` in
/// `root`, which are searched under their own names.
fn leads_away(link: &Path, root: &Path, held: &BTreeSet<String>, globs: &Globs, base: &str, inner: &str) -> bool {
    let kind = match fs::metadata(link) {
        Ok(kind) => kind,
        Err(e) => return e.kind() != io::ErrorKind::NotFound && globs.allow(base, inner),
    };
    let target = match (fs::canonicalize(link), fs::canonicalize(root)) {
        (Ok(target), Ok(root)) => target.strip_prefix(root).map(slashed).ok(),
        _ => None,
    };
    if kind.is_dir() {
        return globs.may_fit_in(base, inner) && !target.is_some_and(|folder| holds_some(held, &folder));
    }
    kind.is_file() && globs.allow(base, inner) && !target.is_some_and(|file| held.contains(&file) && globs.allow(base, &file))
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

/// Run git in `dir`. A repository's own settings can name programs, one that watches its files and one
/// that fetches what it lacks, so neither is used.
fn git(dir: &Path, args: &[&str]) -> Option<Output> {
    let mut command = Command::new("git");
    command.args(["-c", "core.fsmonitor=false", "-C"]).arg(dir).args(args).env("LC_ALL", "C");
    command.env("GIT_NO_LAZY_FETCH", "1").env("GIT_ALLOW_PROTOCOL", "none");
    command.output().ok().filter(|out| out.status.success())
}

/// The paths that git printed, without those that would lead out of `dir`: git's index can name a
/// file behind a folder that is a link by now, or, in a repository made to do harm, a step up.
fn listed(dir: &Path, out: &Output) -> Vec<PathBuf> {
    let full = |name: &Path| if dir == Path::new(".") { name.to_path_buf() } else { dir.join(name) };
    let mut links: HashMap<PathBuf, bool> = HashMap::new();
    let mut stays_in = |name: &Path| {
        name.components().all(|part| matches!(part, Component::Normal(_)))
            && name.ancestors().skip(1).filter(|folder| !folder.as_os_str().is_empty()).all(|folder| {
                !*links.entry(folder.to_path_buf()).or_insert_with(|| full(folder).is_symlink())
            })
    };
    let names = out.stdout.split(|b| *b == 0).filter(|entry| !entry.is_empty()).map(path_from_bytes);
    names.filter(|name| stays_in(name)).map(|name| full(&name)).collect()
}

/// The files that git tracks or would track under `dir`, or `None` outside a repository. In a folder
/// that is itself ignored, those are all files: whoever names it wants them.
pub(super) fn git_ls_files(dir: &Path) -> Option<Found> {
    let prefix = String::from_utf8(git(dir, &["rev-parse", "--show-prefix"])?.stdout).ok()?;
    let prefix = prefix.trim_end_matches(['\n', '\r']).trim_end_matches('/');
    let ignored = !prefix.is_empty() && git(dir, &["check-ignore", "--no-index", "-q", "--", &format!(":(top){prefix}")]).is_some();
    let mut args = vec!["ls-files", "-z", "--cached", "--others"];
    if !ignored {
        args.push("--exclude-standard");
    }
    let out = git(dir, &args)?;
    let mut found = Found { filtered: !ignored, ..Found::default() };
    let warnings = String::from_utf8_lossy(&out.stderr);
    found.errors.extend(warnings.lines().filter(|line| line.contains("could not open directory")).map(|line| format!("git: {line}")));
    for path in listed(dir, &out) {
        let folder = found.add(path);
        found.closed.extend(folder);
    }
    Some(found)
}

/// What git ignores under `dir`, and whether each is a folder or a link to one: a folder that is ignored whole stands for
/// all that is in it.
fn ignored_by_git(dir: &Path) -> Vec<(PathBuf, bool)> {
    let out = git(dir, &["ls-files", "-z", "--others", "--ignored", "--exclude-standard", "--directory"]);
    let paths = out.map(|out| listed(dir, &out)).unwrap_or_default();
    let with_kind = |path: PathBuf| {
        let is_folder = path.is_dir();
        (path, is_folder)
    };
    paths.into_iter().map(with_kind).collect()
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

fn walk_dir(dir: &Path, no_ignore: bool, found: &mut Found) {
    let children: io::Result<Vec<_>> = fs::read_dir(dir).and_then(Iterator::collect);
    let mut children = match children {
        Ok(children) => children,
        Err(e) => return found.errors.push(format!("{}: {e}", dir.display())),
    };
    children.sort_by_key(fs::DirEntry::path);
    for child in children {
        let Some(folder) = found.add(child.path()) else { continue };
        let name = child.file_name();
        let name = name.to_string_lossy();
        if no_ignore || !(SKIP_DIRS.contains(&name.as_ref()) || name.starts_with('.')) {
            walk_dir(&folder, no_ignore, found);
        } else if name != ".git" {
            found.closed.push(folder);
        }
    }
}
