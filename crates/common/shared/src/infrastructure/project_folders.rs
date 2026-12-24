//! The folders around the one a turn runs in, as git and the providers see them. Must not run
//! git or read what the project holds.

use std::path::{Path, PathBuf};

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
/// when there is none.
pub fn up_to<'a>(dir: &'a Path, markers: &[&str]) -> Vec<&'a Path> {
    let folders: Vec<&Path> = upwards(dir).collect();
    let root = folders.iter().position(|d| markers.iter().any(|m| d.join(m).exists())).unwrap_or(0);
    folders.into_iter().take(root + 1).collect()
}

/// For a worktree, whose `.git` is a file that points to `<repository>/.git/worktrees/<name>`,
/// the repository's folder. Links and `..` in the pointer are resolved first.
pub fn main_repository(root: &Path) -> Option<PathBuf> {
    let worktrees = worktree_folder(root)?.parent()?.to_path_buf();
    let git = worktrees.parent()?;
    (worktrees.ends_with("worktrees") && git.ends_with(".git")).then(|| git.parent().map(Path::to_path_buf)).flatten()
}

/// [`main_repository`], only when the repository knows the worktree too. A `.git` file alone
/// proves nothing: a downloaded folder can bring one that names somebody else's repository.
pub fn known_main_repository(root: &Path) -> Option<PathBuf> {
    let back = std::fs::read_to_string(worktree_folder(root)?.join("gitdir")).ok()?;
    (real(Path::new(back.trim()).parent()?) == real(root)).then(|| main_repository(root)).flatten()
}

/// The folder in the main repository that `folder`, in one of its worktrees, is a copy of.
pub fn in_main_repository(folder: &Path) -> Option<PathBuf> {
    let root = upwards(folder).find(|d| d.join(".git").exists())?;
    let main = known_main_repository(root)?;
    let below = folder.strip_prefix(root).ok()?;
    Some(if below.as_os_str().is_empty() { main } else { main.join(below) })
}

fn worktree_folder(root: &Path) -> Option<PathBuf> {
    let pointer = root.join(".git");
    if !pointer.is_file() {
        return None;
    }
    Some(plain(std::fs::canonicalize(root.join(std::fs::read_to_string(&pointer).ok()?.strip_prefix("gitdir:")?.trim())).ok()?))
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
        assert_eq!(up_to(&root.join("main/a/b"), &[".git"]).len(), 3);
        assert_eq!(up_to(&root.join("main/a/b"), &[]).len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }
}
