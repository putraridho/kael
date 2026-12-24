//! Finding the Rust files to measure: a root folder, or a glob such as `crates/*/*/src`.

use std::path::{Component, Path, PathBuf};

/// A path as Python's `pathlib` writes it: no `.` components, and `.` for the empty path.
pub(super) fn normalise(path: &str) -> PathBuf {
    let kept: PathBuf = Path::new(path).components().filter(|c| *c != Component::CurDir).collect();
    if kept.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        kept
    }
}

/// Whether `name` matches the shell pattern (`*`, `?`, `[...]`, `[!...]`).
fn matches(pattern: &[char], name: &[char]) -> bool {
    match pattern.first() {
        None => name.is_empty(),
        Some('*') => (0..=name.len()).any(|k| matches(&pattern[1..], &name[k..])),
        Some('?') => !name.is_empty() && matches(&pattern[1..], &name[1..]),
        Some('[') => {
            let Some(close) = pattern[2.min(pattern.len())..].iter().position(|&c| c == ']').map(|p| p + 2) else {
                return name.first() == Some(&'[') && matches(&pattern[1..], &name[1..]);
            };
            let Some(&c) = name.first() else { return false };
            let (negated, set) = match pattern[1] {
                '!' | '^' => (true, &pattern[2..close]),
                _ => (false, &pattern[1..close]),
            };
            let mut hit = false;
            let mut k = 0;
            while k < set.len() {
                if k + 2 < set.len() && set[k + 1] == '-' {
                    hit |= set[k] <= c && c <= set[k + 2];
                    k += 3;
                } else {
                    hit |= set[k] == c;
                    k += 1;
                }
            }
            hit != negated && matches(&pattern[close + 1..], &name[1..])
        }
        Some(&p) => name.first() == Some(&p) && matches(&pattern[1..], &name[1..]),
    }
}

/// The paths a glob relative to the current folder names, sorted.
pub(super) fn glob(pattern: &str) -> Vec<PathBuf> {
    let mut found = vec![PathBuf::new()];
    for part in pattern.split('/').filter(|p| !p.is_empty() && *p != ".") {
        let mut next = Vec::new();
        for base in &found {
            if part.contains(['*', '?', '[']) {
                let dir = if base.as_os_str().is_empty() { Path::new(".") } else { base.as_path() };
                let pattern: Vec<char> = part.chars().collect();
                let Ok(entries) = std::fs::read_dir(dir) else { continue };
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let chars: Vec<char> = name.chars().collect();
                    if matches(&pattern, &chars) {
                        next.push(base.join(name));
                    }
                }
            } else if base.join(part).exists() {
                next.push(base.join(part));
            }
        }
        found = next;
    }
    found.sort();
    found
}

fn walk(read: &Path, shown: &Path, root_dirs: &[String], out: &mut Vec<(PathBuf, String)>) {
    let Ok(entries) = std::fs::read_dir(read) else { return };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(kind) = entry.file_type() else { continue };
        let shown_path = shown.join(&name);
        if kind.is_dir() {
            if !kind.is_symlink() {
                let mut dirs = root_dirs.to_vec();
                dirs.push(name);
                walk(&entry.path(), &shown_path, &dirs, out);
            }
        } else if name.ends_with(".rs") && entry.path().is_file() {
            let test_only = name.ends_with("_tests.rs") || root_dirs.iter().any(|d| d == "tests");
            if !test_only {
                out.push((entry.path(), shown_path.to_string_lossy().into_owned()));
            }
        }
    }
}

/// Every `*.rs` under `root` (sorted by path) except test-only files: `*_tests.rs` and anything
/// under a folder named `tests`. Each comes with the path to show for it.
pub(super) fn rust_files(root: &Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let shown = if root == Path::new(".") { PathBuf::new() } else { root.to_path_buf() };
    walk(root, &shown, &[], &mut out);
    out.sort_by(|a, b| Path::new(&a.1).cmp(Path::new(&b.1)));
    out
}
