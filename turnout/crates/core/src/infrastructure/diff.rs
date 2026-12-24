//! The diff of the files a session changed, read from git in the session's folder.

use std::path::Path;
use std::process::Command;

use crate::domain::diff::{parse_unified, FileDiff};
use crate::domain::paths::relative;

/// What git says about the folder's changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Diffs {
    /// What git has to say about them.
    Files {
        /// The diff of each changed file, in the order asked.
        changed: Vec<FileDiff>,
        /// The files that lie outside the folder's repository, relative to the folder: git knows nothing of
        /// them, and no commit here has them.
        outside: Vec<String>,
    },
    /// The folder isn't in a git repository, so only the counts are known.
    NotGit,
    /// Git couldn't read the changes, so only the counts are known.
    Unread,
}

/// The diff, against the last commit, of `paths` (absolute or relative to `folder`). Files
/// that git doesn't track yet come back whole, as added lines; a tracked file that is as it was
/// committed has no diff and is left out, and so is a file outside the repository that is gone.
pub fn diffs(folder: &str, paths: &[String]) -> Diffs {
    let git = |args: &[&str]| {
        Command::new("git")
            .arg("--literal-pathspecs")
            .arg("-C")
            .arg(folder)
            .args(args)
            .output()
    };
    let top = match git(&["rev-parse", "--show-toplevel"]) {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).trim_end().to_owned(),
        _ => return Diffs::NotGit,
    };
    // Git refuses every path when one lies outside the repository, so those go apart first.
    let (rel, mut outside): (Vec<String>, Vec<String>) = paths
        .iter()
        .map(|p| relative(folder, p))
        .partition(|p| lies_in(Path::new(&top), &Path::new(folder).join(p)));
    outside.retain(|p| Path::new(folder).join(p).is_file());
    let mut found: Vec<FileDiff> = Vec::new();
    if rel.is_empty() {
        return Diffs::Files { changed: found, outside };
    }
    let mut args = vec!["diff", "--no-color", "--no-ext-diff", "-U3", "HEAD", "--"];
    args.extend(rel.iter().map(String::as_str));
    let mut tracked: Vec<String> = Vec::new();
    match git(&args) {
        Ok(out) if out.status.success() => {
            found.extend(parse_unified(&String::from_utf8_lossy(&out.stdout)));
            let mut ask = vec!["ls-files", "-z", "--"];
            ask.extend(rel.iter().map(String::as_str));
            match git(&ask) {
                Ok(out) if out.status.success() => {
                    let names = String::from_utf8_lossy(&out.stdout);
                    tracked.extend(names.split('\0').filter(|p| !p.is_empty()).map(str::to_owned));
                }
                // Unknown which files git tracks: call none of them new.
                _ => return Diffs::Unread,
            }
        }
        // Before the first commit there is nothing to compare with, and every file is new.
        _ if git(&["rev-parse", "-q", "--verify", "HEAD"]).is_ok_and(|out| !out.status.success()) => {}
        _ => return Diffs::Unread,
    }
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
    Diffs::Files { changed: sorted(found, &rel), outside }
}

/// Whether git counts `file` to the repository at `top`: by the folder it is really in, for a
/// link on the way may lead out of it.
fn lies_in(top: &Path, file: &Path) -> bool {
    let real = |path: &Path| path.ancestors().find_map(|p| p.canonicalize().ok());
    match (top.canonicalize(), file.parent().and_then(real)) {
        (Ok(top), Some(folder)) => folder.starts_with(top),
        _ => true,
    }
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
        let Diffs::Files { changed: files, .. } = diffs(&folder, &asked) else {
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
        assert!(matches!(diffs(&folder, &asked), Diffs::Files { changed, .. } if changed.len() == 1));
        let _ = std::fs::write(at.join("a.txt"), "one\ntwo\nthree\n");
        assert_eq!(diffs(&folder, &asked), Diffs::Files { changed: vec![], outside: vec![] });
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_file_outside_the_repository_hides_none_of_the_ones_in_it() {
        let Some(folder) = repo("outside") else { return };
        let at = Path::new(&folder);
        let _ = std::fs::write(at.join("a.txt"), "one\nTWO\nthree\n");
        let _ = std::fs::write(at.join("c.txt"), "fresh\n");
        let note = format!("{folder}-note.md");
        let _ = std::fs::write(&note, "a note\n");
        let gone = format!("{folder}-gone.md");
        let asked = [note.clone(), "a.txt".to_owned(), gone, "c.txt".to_owned()];
        let Diffs::Files { changed, outside } = diffs(&folder, &asked) else {
            panic!("the folder is a repository");
        };
        let seen: Vec<&str> = changed.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(seen, ["a.txt", "c.txt"]);
        assert_eq!(outside, std::slice::from_ref(&note), "the one that is gone is left out");
        // Alone, it is still one that changed.
        let alone = diffs(&folder, std::slice::from_ref(&note));
        assert_eq!(alone, Diffs::Files { changed: vec![], outside: vec![note.clone()] });
        let _ = std::fs::remove_file(&note);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_behind_a_link_out_of_the_repository_lies_outside() {
        let Some(folder) = repo("link") else { return };
        let at = Path::new(&folder);
        let docs = format!("{folder}-docs");
        let _ = std::fs::create_dir_all(&docs);
        let _ = std::os::unix::fs::symlink(&docs, at.join("docs"));
        let _ = std::fs::write(at.join("docs/note.md"), "a note\n");
        let _ = std::fs::write(at.join("a.txt"), "one\nTWO\nthree\n");
        // The folder itself may be reached through a link.
        let project = format!("{folder}-project");
        let _ = std::os::unix::fs::symlink(&folder, &project);
        let asked = [format!("{project}/docs/note.md"), format!("{project}/a.txt")];
        let Diffs::Files { changed, outside } = diffs(&project, &asked) else {
            panic!("the folder is a repository");
        };
        let seen: Vec<&str> = changed.iter().map(|f| f.path.as_str()).collect();
        assert_eq!((seen, outside), (vec!["a.txt"], vec!["docs/note.md".to_owned()]));
        for left in [&project, &docs] {
            let _ = std::fs::remove_file(left).or_else(|_| std::fs::remove_dir_all(left));
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn changes_git_cannot_read_are_not_called_none() {
        let Some(folder) = repo("unread") else { return };
        let at = Path::new(&folder);
        let _ = std::fs::write(at.join("a.txt"), "one\nTWO\nthree\n");
        let _ = std::fs::write(at.join(".git/index"), "not an index");
        assert_eq!(diffs(&folder, &["a.txt".to_owned()]), Diffs::Unread);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn before_the_first_commit_a_file_is_new() {
        let Some(folder) = repo("unborn") else { return };
        let at = Path::new(&folder);
        let _ = std::fs::remove_dir_all(at.join(".git"));
        let git = |args: &[&str]| Command::new("git").arg("-C").arg(&folder).args(args).output();
        let _ = (git(&["init", "-q"]), git(&["add", "b.txt"]));
        let Diffs::Files { changed, outside } = diffs(&folder, &["a.txt".to_owned(), "b.txt".to_owned()]) else {
            panic!("the folder is a repository");
        };
        let seen: Vec<(&str, bool)> = changed.iter().map(|f| (f.path.as_str(), f.new_file)).collect();
        assert_eq!((seen, outside.len()), (vec![("a.txt", true), ("b.txt", true)], 0), "also one that is added");
        let _ = std::fs::remove_dir_all(&folder);
    }
}
