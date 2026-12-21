//! The diff of the files a session changed, read from git in the session's folder.

use std::path::Path;
use std::process::Command;

use crate::domain::diff::{parse_unified, FileDiff};

/// What git says about the folder's changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Diffs {
    /// The diff of each changed file, in the order asked.
    Files(Vec<FileDiff>),
    /// The folder isn't in a git repository, so only the counts are known.
    NotGit,
}

/// The diff, against the last commit, of `paths` (absolute or relative to `folder`). New files
/// that git doesn't track yet come back whole, as added lines.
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
    if !rel.is_empty() {
        let mut args = vec!["diff", "--no-color", "--no-ext-diff", "-U3", "HEAD", "--"];
        args.extend(rel.iter().map(String::as_str));
        if let Ok(out) = git(&args) {
            found.extend(parse_unified(&String::from_utf8_lossy(&out.stdout)));
        }
    }
    for path in &rel {
        if found.iter().any(|f| &f.path == path) || !Path::new(folder).join(path).is_file() {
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
    let order = |f: &FileDiff| rel.iter().position(|p| p == &f.path).unwrap_or(usize::MAX);
    found.sort_by_key(order);
    Diffs::Files(found)
}

/// `path` relative to `folder` when it's inside it.
fn relative(folder: &str, path: &str) -> String {
    Path::new(path)
        .strip_prefix(folder)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_owned())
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

    #[test]
    fn paths_inside_the_folder_become_relative() {
        assert_eq!(relative("/p/parser", "/p/parser/src/x.rs"), "src/x.rs");
        assert_eq!(relative("/p/parser", "src/x.rs"), "src/x.rs");
    }
}
