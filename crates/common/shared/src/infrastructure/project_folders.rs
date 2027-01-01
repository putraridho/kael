//! The folders around the one a turn runs in, as git and the providers see them. Must not run
//! git or read what the project holds.

use std::path::{Component, Path, PathBuf};

/// `dir` as a provider sees the folder it runs in: links resolved, and on Windows without the
/// `\\?\` in front.
pub fn real(dir: &Path) -> PathBuf {
    plain(std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf()))
}

pub fn plain(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(p) if !p.starts_with("UNC") => PathBuf::from(p),
        _ => path,
    }
}

/// `dir` and the folders above it, the nearest first.
pub fn upwards(dir: &Path) -> impl Iterator<Item = &Path> {
    dir.ancestors().filter(|d| !d.as_os_str().is_empty())
}

/// `dir` and the folders above it up to the nearest one with one of `markers` in it; `dir` alone
/// when there is none. A marker is a file or a folder: Claude Code and git go past a `.git` that is
/// something else, such as a pipe.
pub fn up_to<'a>(dir: &'a Path, markers: &[&str]) -> Vec<&'a Path> {
    let folders: Vec<&Path> = upwards(dir).collect();
    let root = folders.iter().position(|d| markers.iter().any(|m| is_marker(&d.join(m)))).unwrap_or(0);
    folders.into_iter().take(root + 1).collect()
}

fn is_marker(path: &Path) -> bool {
    path.metadata().is_ok_and(|there| there.is_dir() || there.is_file())
}

/// For a worktree, whose `.git` is a file that points to `<repository>/.git/worktrees/<name>`,
/// the repository's folder. Links and `..` in the pointer are resolved first.
pub fn main_repository(root: &Path) -> Option<PathBuf> {
    repository_of(&worktree_folder(root)?)
}

/// The repository that has a worktree's folder `entry`.
fn repository_of(entry: &Path) -> Option<PathBuf> {
    let worktrees = entry.parent()?;
    let git = worktrees.parent()?;
    (worktrees.ends_with("worktrees") && git.ends_with(".git")).then(|| git.parent().map(Path::to_path_buf)).flatten()
}

/// The folder that Claude Code takes for a worktree's `root` when it looks up whether it is trusted: the
/// repository's, or that of a repository without a checkout itself, which a submodule's is too. The repository has to know the
/// worktree, and links in the pointer stay as they are.
///
/// FOUND with claude 2.1.358 and 2.1.260 (2026-12-26).
pub fn trusted_repository(root: &Path) -> Option<PathBuf> {
    let entry = without_dots(&pointer(root)?);
    let said = |name: &str| std::fs::read_to_string(entry.join(name)).ok().map(|text| without_dots(&entry.join(text.trim())));
    let (git, back) = (said("commondir")?, said("gitdir")?);
    let knows_it = entry.parent() == Some(git.join("worktrees").as_path()) && real(&back) == real(root).join(".git");
    let folder = if git.ends_with(".git") { git.parent()?.to_path_buf() } else { git };
    knows_it.then_some(folder)
}

/// `path` with its `..` taken out, wherever links in it lead.
fn without_dots(path: &Path) -> PathBuf {
    path.components().fold(PathBuf::new(), |mut path, part| {
        match part {
            Component::ParentDir => drop(path.pop()),
            Component::CurDir => {}
            part => path.push(part),
        }
        path
    })
}

/// The folders that a provider may take for [`main_repository`]: that one, and the one that the pointer names
/// as it is written, without looking where links in it lead, which is how Claude Code reads it.
///
/// VERIFIED against Claude Code 2.1.358 (2026-12-26): it reads the local settings of the folder as written,
/// and of none that is only named so after links are resolved.
pub fn main_repositories(root: &Path) -> Vec<PathBuf> {
    let as_written = || repository_of(&without_dots(&pointer(root)?));
    let mut found: Vec<PathBuf> = main_repository(root).into_iter().collect();
    found.extend(as_written().map(|main| real(&main)).filter(|main| !found.contains(main)));
    found
}

/// [`main_repository`], only when the repository knows the worktree too. A `.git` file alone
/// proves nothing: a downloaded folder can bring one that names somebody else's repository.
pub fn known_main_repository(root: &Path) -> Option<PathBuf> {
    let back = std::fs::read_to_string(worktree_folder(root)?.join("gitdir")).ok()?;
    (real(Path::new(back.trim()).parent()?) == real(root)).then(|| main_repository(root)).flatten()
}

/// The checkout that `folder` is in, a worktree's own.
pub fn checkout(folder: &Path) -> Option<&Path> {
    upwards(folder).find(|d| is_marker(&d.join(".git")))
}

/// The folder in the main repository that `folder`, in one of its worktrees, is a copy of.
pub fn in_main_repository(folder: &Path) -> Option<PathBuf> {
    let root = checkout(folder)?;
    let main = known_main_repository(root)?;
    let below = folder.strip_prefix(root).ok()?;
    Some(if below.as_os_str().is_empty() { main } else { main.join(below) })
}

fn worktree_folder(root: &Path) -> Option<PathBuf> {
    Some(plain(std::fs::canonicalize(pointer(root)?).ok()?))
}

/// Where the `.git` file in `root` points to. Claude Code also takes one that git does not, with something
/// blank or a byte order mark in front, and reads what is no UTF-8 as U+FFFD, which another folder can have
/// in its name. U+0085 is a part of the name for Claude Code and git, but blank for Rust.
fn pointer(root: &Path) -> Option<PathBuf> {
    let file = root.join(".git");
    let blank = |c: char| c.is_whitespace() && c != '\u{85}' || c == '\u{feff}';
    let bytes = file.is_file().then(|| std::fs::read(&file).ok()).flatten()?;
    let text = String::from_utf8_lossy(&bytes);
    Some(root.join(text.trim_matches(blank).strip_prefix("gitdir:")?.trim_matches(blank)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worktree_belongs_to_the_repository_it_points_into() {
        let root = real(&std::env::temp_dir()).join(format!("kael-project-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let write = |path: &str, text: String| {
            std::fs::create_dir_all(root.join(path).parent().unwrap()).unwrap();
            std::fs::write(root.join(path), text).unwrap();
        };
        std::fs::create_dir_all(root.join("main/.git/modules/m")).unwrap();
        write("main/.git/worktrees/one/gitdir", format!("{}\n", root.join("tree/.git").display()));
        write("tree/.git", format!("gitdir: {}\n", root.join("main/.git/worktrees/one").display()));
        write("claims/.git", format!("gitdir: {}\n", root.join("main/.git/worktrees/one").display()));
        write("through/fake/one", String::new());
        write("through/.git", format!("gitdir: {}\n", root.join("main/.git/../../through/fake").display()));
        write("module/.git", format!("gitdir: {}\n", root.join("main/.git/modules/m").display()));
        let main = Some(root.join("main"));
        assert_eq!((main_repository(&root.join("tree")), known_main_repository(&root.join("tree"))), (main.clone(), main.clone()));
        assert_eq!((main_repository(&root.join("claims")), known_main_repository(&root.join("claims"))), (main, None));
        for other in ["through", "module", "main"] {
            assert_eq!(main_repository(&root.join(other)), None, "{other}");
        }
        let knows = |git: &str, tree: &str| {
            write(&format!("{git}/worktrees/{tree}/gitdir"), format!("{}\n", root.join(tree).join(".git").display()));
            write(&format!("{git}/worktrees/{tree}/commondir"), "../..\n".into());
            write(&format!("{tree}/.git"), format!("gitdir: {}\n", root.join(git).join("worktrees").join(tree).display()));
        };
        let trusted = |tree: &str| trusted_repository(&root.join(tree));
        assert_eq!((trusted("tree"), trusted("claims"), trusted("module"), trusted("main")), (None, None, None, None), "nothing there says which repository it is of");
        for (git, tree, its) in [("main/.git", "plain", "main"), ("bare", "of-bare", "bare"), ("main/.git/modules/m", "of-module", "main/.git/modules/m")] {
            knows(git, tree);
            assert_eq!(trusted(tree), Some(root.join(its)));
        }
        std::fs::rename(root.join("of-bare"), root.join("moved")).unwrap();
        assert_eq!(trusted("moved"), None, "git doesn't know that it is there");
        knows("bare", "relative");
        write("relative/.git", "gitdir: ../bare/worktrees/relative\n".into());
        assert_eq!(trusted("relative"), Some(root.join("bare")));
        write("bare/worktrees/relative/commondir", "../../../main/.git\n".into());
        assert_eq!(trusted("relative"), None, "it says that it is another one's");
        #[cfg(unix)]
        {
            knows("bare", "by-link");
            std::os::unix::fs::symlink(root.join("bare"), root.join("link")).unwrap();
            write("by-link/.git", format!("gitdir: {}\n", root.join("link/worktrees/by-link").display()));
            assert_eq!(trusted("by-link"), Some(root.join("link")), "as the pointer is written");
        }
        assert_eq!(up_to(&root.join("main/a/b"), &[".git"]).len(), 3);
        write("blank/.git", format!("\u{feff}\n gitdir:{}", root.join("main/.git/worktrees/one").display()));
        assert_eq!(main_repositories(&root.join("blank")), [root.join("main")]);
        #[cfg(unix)]
        {
            std::fs::create_dir_all(root.join("shown")).unwrap();
            std::os::unix::fs::symlink(root.join("main/.git"), root.join("shown/.git")).unwrap();
            write("linked/.git", "gitdir: ../shown/.git/worktrees/one\n".into());
            assert_eq!(main_repositories(&root.join("linked")), [root.join("main"), root.join("shown")]);
        }
        std::fs::create_dir_all(root.join("main/.git/worktrees/\u{fffd}")).unwrap();
        std::fs::create_dir_all(root.join("bytes")).unwrap();
        std::fs::write(root.join("bytes/.git"), b"gitdir: ../main/.git/worktrees/\xff\n").unwrap();
        assert_eq!(main_repositories(&root.join("bytes")), [root.join("main")]);
        std::fs::create_dir_all(root.join("main/.git/worktrees/\u{85}")).unwrap();
        write("next-line/.git", "gitdir: ../main/.git/worktrees/\u{85}\n".into());
        assert_eq!(main_repositories(&root.join("next-line")), [root.join("main")]);
        #[cfg(unix)]
        {
            std::fs::create_dir_all(root.join("main/pipe")).unwrap();
            assert!(std::process::Command::new("mkfifo").arg(root.join("main/pipe/.git")).status().unwrap().success());
            assert_eq!(up_to(&root.join("main/pipe"), &[".git"]), [root.join("main/pipe"), root.join("main")]);
        }
        assert_eq!(up_to(&root.join("main/a/b"), &[]).len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }
}
