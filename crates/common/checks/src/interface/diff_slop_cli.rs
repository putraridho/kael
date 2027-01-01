//! Command-line check for `kael check diff-slop [dir]`.

use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

use crate::domain::diff_slop::{extract_free_fn_names, format_findings, scan_duplicate_helpers, scan_unified_diff, DiffScope};

use super::Outcome;

/// Runs `git diff HEAD` in `project` (or `[dir]`) and checks for slop tells, test weakening,
/// thin single-use wrappers, and duplicate helper functions against sibling files.
pub fn run(args: &[String], project: &Path, program: &str) -> Outcome {
    let dir = match args {
        [] => project,
        [path] if !path.starts_with('-') => Path::new(path),
        _ => return Outcome::usage(format!("usage: {program} [dir]\n")),
    };
    let output = match Command::new("git").args(["diff", "HEAD"]).current_dir(dir).output() {
        Ok(out) => out,
        Err(e) => return Outcome::failed(format!("could not run git diff: {e}\n")),
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Outcome::failed(format!("git diff HEAD failed: {stderr}\n"));
    }
    let diff = String::from_utf8_lossy(&output.stdout);
    if diff.trim().is_empty() {
        return Outcome::ok("no diff to scan\n".into());
    }
    let mut findings = scan_unified_diff(&diff, &DiffScope::default());
    let existing = sibling_fn_names(dir, &diff);
    findings.extend(scan_duplicate_helpers(&diff, &existing));
    if findings.is_empty() {
        Outcome::ok("no diff slop found\n".into())
    } else {
        Outcome::failed(format!("{}\n", format_findings(&findings)))
    }
}

fn sibling_fn_names(root: &Path, diff: &str) -> BTreeSet<String> {
    let mut touched = BTreeSet::new();
    let mut dirs = BTreeSet::new();
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("+++ ") {
            let rel = rest.strip_prefix("b/").unwrap_or(rest);
            if rel != "/dev/null" {
                touched.insert(rel.to_string());
                let parent = Path::new(rel).parent().unwrap_or_else(|| Path::new(""));
                dirs.insert(root.join(parent));
            }
        }
    }
    let mut names = BTreeSet::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            if touched.contains(&rel) {
                continue;
            }
            if let Ok(src) = std::fs::read_to_string(&path) {
                names.extend(extract_free_fn_names(&src, &rel));
            }
        }
    }
    names
}
