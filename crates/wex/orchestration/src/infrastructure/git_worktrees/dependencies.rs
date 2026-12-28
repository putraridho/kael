//! A fresh worktree holds only tracked files, so a worker could not run the project's tests,
//! linter or type checker. The main tree's installed packages (`node_modules`) are linked in,
//! and the links are kept out of the worker's diff. When the main tree has none to link (a
//! fresh clone), the lockfile's install command runs offline in the worktree, and the worker
//! is told if that fails.

use std::path::{ Component, Path, PathBuf };

use super::runner::git;

/// The folder of installed packages, found anywhere in the tree where git ignores it. Each
/// gets a real folder of its own in the worktree, holding one link per entry.
const PACKAGE_DIR: &str = "node_modules";

/// Entries of a `node_modules` that tools write into (caches, build info): left out, so
/// each worker starts its own and never writes into the main tree's.
const WRITTEN_ENTRIES: [&str; 6] = [".cache", ".vite", ".vite-temp", ".vitest", ".eslintcache", ".tmp"];

/// The file in the worktree's own git directory that lists what was linked.
const RECORD: &str = "kael-linked-dependencies";
/// Its name before the rename, read in a worktree an older version set up.
const OLD_RECORD: &str = "jev-linked-dependencies";

/// Set the worktree's dependencies up: link the main tree's installed packages in, and when
/// there is nothing to link, install them from the lockfile, offline. Returns what to tell the
/// worker when the dependencies could not be set up at all (`None` when there is nothing to
/// say: they are linked, installed, or the project has no packages to install).
pub(super) fn setup(repo: &Path, worktree: &Path) -> Option<String> {
    if link(repo, worktree) {
        return empty_js_bins_note(repo, worktree);
    }
    let command = install_command(repo)?;
    match run_install(worktree, &command) {
        Ok(()) => None,
        Err(why) => Some(failed_note(&command, &why)),
    }
}

/// When a JavaScript project's mirrored `node_modules` has no `.bin` entries (for example,
/// dependencies live in a container or were only partially installed on the host), tell the
/// worker up front so it does not spend time on `npx`/`pnpm`/`node` workarounds.
fn empty_js_bins_note(repo: &Path, worktree: &Path) -> Option<String> {
    if !repo.join("package.json").is_file() || !worktree.join(PACKAGE_DIR).is_dir() {
        return None;
    }
    let bin = worktree.join(PACKAGE_DIR).join(".bin");
    let has_bins = std::fs::read_dir(&bin).ok().is_some_and(|mut entries| entries.next().is_some());
    (!has_bins).then(|| {
        "your worktree's `node_modules/.bin` has no installed binaries, so local JavaScript/TypeScript \
         checks (`vitest`, `eslint`, `prettier`, `tsc`, etc.) cannot run here; do not try to install \
         packages or work around missing binaries with `node`, and say in your report that checks could not run"
            .into()
    })
}

/// Link every git-ignored `node_modules` of `repo` into `worktree` at the same place, and
/// record the folders mirrored for [`linked`]. Best effort: a folder that cannot be linked is
/// skipped, and the worker is no worse off. When the record cannot be written the mirrored
/// folders are taken out again, so nothing unrecorded can reach the diff. Returns whether at
/// least one package folder was mirrored (so [`setup`] knows whether to install instead).
pub(super) fn link(repo: &Path, worktree: &Path) -> bool {
    let Ok(listing) = git(repo, &["ls-files", "--others", "--ignored", "--exclude-standard", "--directory", "-z"], None) else {
        return false;
    };
    let Ok(top) = worktree.canonicalize() else { return false };
    let mirrored: Vec<String> = package_dirs(&listing)
        .into_iter()
        .filter(|rel| inside_worktree(&top, &worktree.join(rel)))
        .filter(|rel| mirror_dir(repo, &top, &repo.join(rel), &worktree.join(rel)))
        .collect();
    if mirrored.is_empty() {
        return false;
    }
    let recorded = own_git_dir(worktree).is_some_and(|own| std::fs::write(own.join(RECORD), mirrored.join("\0")).is_ok());
    if !recorded {
        for rel in &mirrored {
            let _ = std::fs::remove_dir_all(worktree.join(rel));
        }
        return false;
    }
    true
}

/// The lockfile's install command, offline and frozen so it cannot reach the network or change
/// the resolved versions; `None` when the project has no JavaScript lockfile to install from.
fn install_command(repo: &Path) -> Option<String> {
    if !repo.join("package.json").is_file() {
        return None;
    }
    if repo.join("pnpm-lock.yaml").is_file() {
        Some("pnpm install --frozen-lockfile --offline".into())
    } else if repo.join("yarn.lock").is_file() {
        Some("yarn install --frozen-lockfile --offline".into())
    } else if repo.join("package-lock.json").is_file() {
        Some("npm ci --offline".into())
    } else {
        None
    }
}

/// Run `command` in the worktree through the shell; `Err` is the tail of its output when it
/// could not be run or failed.
fn run_install(worktree: &Path, command: &str) -> Result<(), String> {
    let out = kael_shared::infrastructure::platform::shell_merged(command)
        .current_dir(worktree)
        .env("CI", "true")
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let text = String::from_utf8_lossy(&out.stdout);
        Err(text.trim().chars().rev().take(300).collect::<String>().chars().rev().collect())
    }
}

/// What to tell the worker before its brief when dependency setup failed: it cannot run the
/// project's checks, so it must not claim the work is verified.
fn failed_note(command: &str, why: &str) -> String {
    format!(
        "your worktree has no installed dependencies (`{command}` failed: {why}), so you cannot run \
         the project's tests or checks; say that in your report instead of claiming the work is verified"
    )
}

/// What [`link`] put in `worktree`, relative to its top. The diff puts these back to `HEAD` in
/// the index: a link is not a folder to git, so a `node_modules/` ignore rule does not always
/// cover it.
pub(super) fn linked(worktree: &Path) -> Vec<String> {
    let Some(record) = own_git_dir(worktree).and_then(|d| std::fs::read_to_string(d.join(RECORD)).or_else(|_| std::fs::read_to_string(d.join(OLD_RECORD))).ok()) else {
        return Vec::new();
    };
    record
        .split('\0')
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// Whether the folder `target` would be made in really is inside the worktree `top`: a
/// symlinked folder tracked in `HEAD` could otherwise lead outside it.
fn inside_worktree(top: &Path, target: &Path) -> bool {
    target.parent().and_then(|p| p.canonicalize().ok()).is_some_and(|parent| parent.starts_with(top))
}

/// The ignored `node_modules` folders of a `git ls-files --directory -z` listing, as paths
/// relative to the top of the tree.
fn package_dirs(listing: &str) -> Vec<String> {
    listing
        .split('\0')
        .filter_map(|entry| entry.strip_suffix('/'))
        .filter(|rel| {
            let path = Path::new(rel);
            path.components().all(|c| matches!(c, Component::Normal(_))) && path.file_name().is_some_and(|n| n == PACKAGE_DIR)
        })
        .map(str::to_string)
        .collect()
}

/// Give `target` (in the worktree) the entries of `source` (the same folder of the main
/// tree), as long as the parent exists in the worktree and nothing is at `target` yet (a
/// `node_modules` tracked in `HEAD` is left alone). Whether `target` was made. A
/// scope folder (`@types`) and `.bin` are mirrored the same way, one level down, so their
/// workspace links resolve in the worktree too.
fn mirror_dir(repo: &Path, worktree: &Path, source: &Path, target: &Path) -> bool {
    let parent_is_dir = target.parent().is_some_and(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()));
    if !parent_is_dir || std::fs::symlink_metadata(target).is_ok() {
        return false;
    }
    let Ok(entries) = std::fs::read_dir(source) else { return false };
    if std::fs::create_dir(target).is_err() {
        return false;
    }
    for entry in entries.flatten() {
        let name = entry.file_name();
        if WRITTEN_ENTRIES.iter().any(|w| name == *w) {
            continue;
        }
        let from = entry.path();
        let to = target.join(&name);
        let scope = name.to_str().is_some_and(|n| n.starts_with('@') || n == ".bin");
        let real_dir = std::fs::symlink_metadata(&from).is_ok_and(|m| m.is_dir());
        if scope && real_dir {
            mirror_dir(repo, worktree, &from, &to);
        } else {
            link_entry(repo, worktree, &from, &to);
        }
    }
    true
}

/// Preserve links within the repository layout, rebasing absolute targets onto the
/// worktree. Ordinary package files and external links are shared with the main checkout.
fn link_entry(repo: &Path, worktree: &Path, from: &Path, to: &Path) {
    let destination = std::fs::read_link(from).ok().and_then(|target| {
        if target.is_absolute() {
            let canon_repo = canonicalize_path(repo);
            let canon_target = canonicalize_path(&target);
            if !stays_inside(&canon_repo, &canon_target) {
                return None;
            }
            let relative = canon_target.strip_prefix(&canon_repo).ok()?;
            let normalized = normalize_relative(relative)?;
            return Some(strip_verbatim(worktree).join(normalized));
        }
        from.parent().filter(|dir| stays_inside(repo, &dir.join(&target))).map(|_| target)
    });
    symlink(destination.as_deref().unwrap_or(from), to, is_dir_entry(from));
}

fn is_dir_entry(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
        path.is_dir() || std::fs::symlink_metadata(path).is_ok_and(|m| (m.file_attributes() & FILE_ATTRIBUTE_DIRECTORY) != 0)
    }
    #[cfg(not(windows))]
    path.is_dir()
}

#[cfg(windows)]
fn strip_verbatim(path: &Path) -> PathBuf {
    use std::ffi::OsString;
    use std::path::Prefix;

    let mut comps = path.components();
    let Some(Component::Prefix(prefix)) = comps.next() else {
        return path.to_path_buf();
    };
    match prefix.kind() {
        Prefix::VerbatimDisk(drive) => {
            let mut out = OsString::from(format!("{}:", drive as char));
            out.push(comps.as_path().as_os_str());
            PathBuf::from(out)
        }
        Prefix::VerbatimUNC(server, share) => {
            let mut out = OsString::from(r"\\");
            out.push(server);
            out.push(r"\");
            out.push(share);
            out.push(comps.as_path().as_os_str());
            PathBuf::from(out)
        }
        _ => path.to_path_buf(),
    }
}

#[cfg(not(windows))]
fn strip_verbatim(path: &Path) -> PathBuf {
    path.to_path_buf()
}

fn normalize_relative(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::Normal(seg) => out.push(seg),
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// Resolve symlinks along `path` (such as `/var` -> `/private/var` on macOS), falling back to
/// canonicalizing the deepest existing ancestor when the target does not exist yet.
fn canonicalize_path(path: &Path) -> PathBuf {
    let clean = strip_verbatim(path);
    if let Ok(canon) = clean.canonicalize() {
        return strip_verbatim(&canon);
    }
    let mut tail = Vec::new();
    let mut comps = clean.components();
    while let Some(seg) = comps.next_back() {
        if matches!(seg, Component::RootDir | Component::Prefix(_)) {
            break;
        }
        tail.push(seg);
        if let Ok(canon) = comps.as_path().canonicalize() {
            return tail.into_iter().rev().fold(strip_verbatim(&canon), |mut acc, seg| {
                acc.push(seg.as_os_str());
                acc
            });
        }
    }
    clean
}

/// Whether `path`, with `.` and `..` worked out by text alone, stays inside `repo` at every step.
fn stays_inside(repo: &Path, path: &Path) -> bool {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                if !out.pop() || !out.starts_with(repo) {
                    return false;
                }
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out.starts_with(repo) && out != repo
}

#[cfg(unix)]
fn symlink(source: &Path, target: &Path, _is_dir: bool) {
    let _ = std::os::unix::fs::symlink(source, target);
}

#[cfg(windows)]
fn symlink(source: &Path, target: &Path, is_dir: bool) {
    let _ = if is_dir { std::os::windows::fs::symlink_dir(source, target) } else { std::os::windows::fs::symlink_file(source, target) };
}

/// The worktree's private git directory (`.git/worktrees/<id>` of the main repository).
fn own_git_dir(worktree: &Path) -> Option<PathBuf> {
    git(worktree, &["rev-parse", "--absolute-git-dir"], None)
        .ok()
        .map(|d| PathBuf::from(d.trim()))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use kael_testkit::temp_folder::Dir;

    #[cfg(unix)]
    use super::{canonicalize_path, link_entry};
    use super::{empty_js_bins_note, failed_note, install_command, package_dirs, run_install, setup, stays_inside};

    #[test]
    fn only_ignored_package_folders_are_picked() {
        let listing = "node_modules/\0packages/a/node_modules/\0.venv/\0dist/\0.env\0../node_modules/\0build/node_modules.txt\0";
        assert_eq!(package_dirs(listing), ["node_modules", "packages/a/node_modules"]);
    }

    #[test]
    fn a_relative_link_is_kept_only_while_it_stays_in_the_repository() {
        let repo = Path::new("/r");
        assert!(stays_inside(repo, Path::new("/r/node_modules/@s/../../packages/a")));
        assert!(!stays_inside(repo, Path::new("/r/node_modules/../../elsewhere")));
        assert!(!stays_inside(repo, Path::new("/r/node_modules/../..")));
        let named = Path::new("/state/worktrees/myrepo");
        assert!(!stays_inside(named, Path::new("/state/worktrees/myrepo/node_modules/../../myrepo/packages/a")));
    }

    #[cfg(unix)]
    #[test]
    fn escape_attempts_and_broken_parent_symlinks_are_handled_safely() {
        let d = Dir::new();
        let root = d.path().canonicalize().unwrap();
        let repo = root.join("myrepo");
        let worktree = root.join("w1-1");
        std::fs::create_dir_all(repo.join("node_modules")).unwrap();
        std::fs::create_dir_all(repo.join("packages/a")).unwrap();
        std::fs::create_dir_all(worktree.join("node_modules")).unwrap();
        std::fs::create_dir_all(worktree.join("packages/a")).unwrap();

        let escape = repo.join("node_modules/escape");
        std::os::unix::fs::symlink("../../myrepo/packages/a", &escape).unwrap();
        let out_escape = worktree.join("node_modules/escape");
        link_entry(&repo, &worktree, &escape, &out_escape);
        assert_eq!(std::fs::read_link(&out_escape).unwrap(), escape);

        let alias = root.join("alias");
        std::os::unix::fs::symlink(&repo, &alias).unwrap();
        assert_eq!(canonicalize_path(&alias.join("missing/..")), repo.join("missing/.."));

        let broken_parent = repo.join("node_modules/broken_parent");
        std::os::unix::fs::symlink(alias.join("missing/.."), &broken_parent).unwrap();
        let out_broken = worktree.join("node_modules/broken_parent");
        link_entry(&repo, &worktree, &broken_parent, &out_broken);
        assert_eq!(std::fs::read_link(&out_broken).unwrap(), broken_parent);

        let broken_inner = repo.join("node_modules/broken_inner");
        std::os::unix::fs::symlink(alias.join("packages/missing/../a"), &broken_inner).unwrap();
        let out_inner = worktree.join("node_modules/broken_inner");
        link_entry(&repo, &worktree, &broken_inner, &out_inner);
        assert_eq!(std::fs::read_link(&out_inner).unwrap(), worktree.join("packages/a"));
    }

    #[test]
    fn the_offline_install_follows_the_lockfile() {
        let d = Dir::new();
        assert_eq!(install_command(d.path()), None, "no package.json");
        d.write("package.json", "{}");
        assert_eq!(install_command(d.path()), None, "a lockfile is required to install frozen/offline");
        d.write("package-lock.json", "");
        assert_eq!(install_command(d.path()).as_deref(), Some("npm ci --offline"));
        d.write("yarn.lock", "");
        assert_eq!(install_command(d.path()).as_deref(), Some("yarn install --frozen-lockfile --offline"));
        d.write("pnpm-lock.yaml", "");
        assert_eq!(install_command(d.path()).as_deref(), Some("pnpm install --frozen-lockfile --offline"));
    }

    #[test]
    fn a_failed_install_is_reported_to_the_worker() {
        let d = Dir::new();
        let cmd = if cfg!(windows) { "echo boom 1>&2& exit 3" } else { "echo boom >&2; exit 3" };
        let why = run_install(d.path(), cmd).unwrap_err();
        assert!(why.contains("boom"), "{why}");
        let note = failed_note("pnpm install", &why);
        assert!(note.contains("pnpm install") && note.contains("cannot run") && note.contains("report"), "{note}");
    }

    #[test]
    fn a_project_without_a_javascript_lockfile_says_nothing() {
        let d = Dir::new();
        d.write("package.json", "{}");
        assert_eq!(setup(d.path(), d.path()), None);
    }

    #[test]
    fn an_empty_or_missing_node_modules_bin_warns_the_worker() {
        let d = Dir::new();
        d.write("node_modules/pkg/index.js", "");
        assert_eq!(empty_js_bins_note(d.path(), d.path()), None, "not a JS project without package.json");

        d.write("package.json", "{}");
        let missing = empty_js_bins_note(d.path(), d.path()).expect("missing .bin warns");
        assert!(missing.contains("node_modules/.bin") && missing.contains("cannot run"), "{missing}");

        std::fs::create_dir_all(d.path().join("node_modules/.bin")).unwrap();
        let empty = empty_js_bins_note(d.path(), d.path()).expect("empty .bin warns");
        assert!(empty.contains("node_modules/.bin"), "{empty}");

        d.write("node_modules/.bin/vitest", "#!/bin/sh\n");
        assert_eq!(empty_js_bins_note(d.path(), d.path()), None, "populated .bin says nothing");
    }
}
