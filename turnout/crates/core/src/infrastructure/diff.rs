//! The diff of the files a session changed, read from git in the session's folder.

use std::path::Path;
use std::process::Command;

use crate::domain::diff::{parse_unified, FileDiff};
use crate::domain::paths::relative;

/// What git says about the folder's changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Diffs {
    /// The diff of each changed file, in the order asked.
    Files(Vec<FileDiff>),
    /// The folder isn't in a git repository, so only the counts are known.
    NotGit,
}

/// The diff, against the last commit, of `paths` (absolute or relative to `folder`). Files
/// that git doesn't track yet come back whole, as added lines; a tracked file that is as it was
/// committed has no diff and is left out.
pub fn diffs(folder: &str, paths: &[String]) -> Diffs {
    let git = |args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(folder)
            .args(args)
            .output()
    };
    match git(&["rev-parse", "--is-inside-work-tree"]) {
        Ok(out) if out.status.success() => {}
        _ => return Diffs::NotGit,
    }
    let rel: Vec<String> = paths.iter().map(|p| relative(folder, p)).collect();
    let mut found: Vec<FileDiff> = Vec::new();
    if rel.is_empty() {
        return Diffs::Files(found);
    }
    let mut args = vec!["diff", "--no-color", "--no-ext-diff", "-U3", "HEAD", "--"];
    args.extend(rel.iter().map(String::as_str));
    if let Ok(out) = git(&args) {
        found.extend(parse_unified(&String::from_utf8_lossy(&out.stdout)));
    }
    let mut ask = vec!["ls-files", "-z", "--"];
    ask.extend(rel.iter().map(String::as_str));
    let tracked: Vec<String> = match git(&ask) {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout)
            .split('\0')
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .collect(),
        // Unknown which files git tracks: call none of them new.
        _ => return Diffs::Files(sorted(found, &rel)),
    };
    for path in &rel {
        let known = found.iter().any(|f| &f.path == path) || tracked.contains(path);
        if known || !Path::new(folder).join(path).is_file() {
            continue;
        }
        if let Ok(out) = git(&[
            "diff",
            "--no-color",
            "--no-ext-diff",
            "--no-index",
            "--",
            "/dev/null",
            path,
        ]) {
            let mut files = parse_unified(&String::from_utf8_lossy(&out.stdout));
            for f in &mut files {
                f.path = path.clone();
                f.new_file = true;
            }
            found.extend(files);
        }
    }
    Diffs::Files(sorted(found, &rel))
}

/// `found` in the order the paths were asked.
fn sorted(mut found: Vec<FileDiff>, rel: &[String]) -> Vec<FileDiff> {
    found.sort_by_key(|f| rel.iter().position(|p| p == &f.path).unwrap_or(usize::MAX));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_outside_git_says_so() {
        let dir = std::env::temp_dir().join(format!("turnout-nogit-{}", std::process::id()));
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let folder = dir.to_string_lossy().into_owned();
        // The temp dir may itself sit in a repository on some machines; only check when it doesn't.
        let inside = Command::new("git")
            .arg("-C")
            .arg(&folder)
            .args(["rev-parse", "--is-inside-work-tree"])
            .output();
        if !inside.is_ok_and(|o| o.status.success()) {
            assert_eq!(diffs(&folder, &["a.rs".into()]), Diffs::NotGit);
        }
        let _ = std::fs::remove_dir(&dir);
    }

    /// A fresh repository with `a.txt` and `b.txt` committed, or `None` where git can't run.
    fn repo(name: &str) -> Option<String> {
        let dir = std::env::temp_dir().join(format!("turnout-diff-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).ok()?;
        let folder = dir.to_string_lossy().into_owned();
        let git = |args: &[&str]| {
            Command::new("git")
                .arg("-C")
                .arg(&folder)
                .args(["-c", "user.email=t@t", "-c", "user.name=t"])
                .args(args)
                .output()
                .is_ok_and(|o| o.status.success())
        };
        std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").ok()?;
        std::fs::write(dir.join("b.txt"), "same\n").ok()?;
        (git(&["init", "-q"]) && git(&["add", "."]) && git(&["commit", "-qm", "init"])).then_some(folder)
    }

    #[test]
    fn only_files_git_does_not_track_are_new() {
        let Some(folder) = repo("new") else { return };
        let at = Path::new(&folder);
        let _ = std::fs::write(at.join("a.txt"), "one\nTWO\nthree\n");
        let _ = std::fs::write(at.join("c.txt"), "fresh\nfile\n");
        let asked = [format!("{folder}/a.txt"), "b.txt".to_owned(), "c.txt".to_owned()];
        let Diffs::Files(files) = diffs(&folder, &asked) else {
            panic!("the folder is a repository");
        };
        let seen: Vec<(&str, bool, u32, u32)> = files
            .iter()
            .map(|f| (f.path.as_str(), f.new_file, f.added, f.removed))
            .collect();
        // b.txt is tracked and as committed: not new, and no diff at all.
        assert_eq!(seen, [("a.txt", false, 1, 1), ("c.txt", true, 2, 0)]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_file_put_back_as_committed_drops_out() {
        let Some(folder) = repo("back") else { return };
        let at = Path::new(&folder);
        let _ = std::fs::write(at.join("a.txt"), "one\nTWO\nthree\n");
        let asked = ["a.txt".to_owned()];
        assert!(matches!(diffs(&folder, &asked), Diffs::Files(f) if f.len() == 1));
        let _ = std::fs::write(at.join("a.txt"), "one\ntwo\nthree\n");
        assert_eq!(diffs(&folder, &asked), Diffs::Files(vec![]));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
