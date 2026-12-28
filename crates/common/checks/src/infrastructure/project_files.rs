//! The files the checks read and the one they rewrite.

use std::path::{Path, PathBuf};

/// The folders whose Rust files the comment policy reads.
pub const RUST_DIRS: [&str; 3] = ["crates", "src", "tests"];

/// Every `.rs` file under `root`'s [`RUST_DIRS`], each folder's files in path order.
pub fn rust_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for name in RUST_DIRS {
        let mut found = Vec::new();
        walk(&root.join(name), &mut found);
        found.sort();
        out.extend(found);
    }
    out
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            walk(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") && path.is_file() {
            out.push(path);
        }
    }
}

/// A text file with its line endings made `\n`. Anything else, such as a link to a device that never ends,
/// is an error.
pub fn read_text(path: &Path) -> std::io::Result<String> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::Error::other("it is not a regular file"));
    }
    let bytes = std::fs::read(path)?;
    Ok(String::from_utf8_lossy(&bytes).replace("\r\n", "\n").replace('\r', "\n"))
}

/// The scripts older jev-code versions copied into a project for each check; a project that has
/// one keeps that check, now run by Kael itself.
const LEGACY_SCRIPTS: [(crate::domain::builtin::Builtin, &str); 2] =
    [(crate::domain::builtin::Builtin::Comments, "scripts/comment_policy.py"), (crate::domain::builtin::Builtin::FeatureMap, "scripts/feature_map.py")];

/// The file that lists the checks the project at `dir` keeps, relative to it: `.kael/checks`,
/// or `.jev/checks` when that older file is there, or the project only has a `.jev` folder.
/// Projects that committed `.jev/` keep using it, the same rule the rest of Kael follows.
pub fn opt_in_file(dir: &Path) -> &'static str {
    use crate::domain::opt_in::{FILE, OLD_FILE};
    let there = |rel: &str| std::fs::symlink_metadata(dir.join(rel)).is_ok();
    if !there(FILE) && (there(OLD_FILE) || (!there(".kael") && there(".jev"))) {
        OLD_FILE
    } else {
        FILE
    }
}

/// Whether the project at `dir` keeps `check`: listed in its [`opt_in_file`], or (from older
/// versions) its script is in `scripts/`.
pub fn keeps(dir: &Path, check: crate::domain::builtin::Builtin) -> bool {
    let listed = read_text(&dir.join(opt_in_file(dir))).map(|t| crate::domain::opt_in::listed(&t)).unwrap_or_default();
    listed.contains(&check) || LEGACY_SCRIPTS.iter().any(|(c, script)| *c == check && dir.join(script).is_file())
}

/// Write the [`opt_in_file`] listing every shipped check, unless the project already has one.
/// Returns the file's path relative to the project when it was written.
pub fn write_opt_in(dir: &Path) -> std::io::Result<Option<&'static str>> {
    let file = opt_in_file(dir);
    let path = dir.join(file);
    if path.exists() {
        return Ok(None);
    }
    std::fs::create_dir_all(path.parent().unwrap_or(dir))?;
    std::fs::write(&path, crate::domain::opt_in::initial_text())?;
    Ok(Some(file))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::builtin::Builtin;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jev-checks-pf-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_project_keeps_what_its_file_lists_or_its_old_scripts_say() {
        let dir = scratch("keeps");
        assert!(!keeps(&dir, Builtin::Comments));
        std::fs::create_dir_all(dir.join("scripts")).unwrap();
        std::fs::write(dir.join("scripts/feature_map.py"), "").unwrap();
        assert!(keeps(&dir, Builtin::FeatureMap) && !keeps(&dir, Builtin::Comments));
        assert_eq!(write_opt_in(&dir).unwrap(), Some(".kael/checks"));
        assert!(keeps(&dir, Builtin::Comments));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_project_with_a_jev_folder_keeps_its_list_there() {
        let dir = scratch("jev-folder");
        std::fs::create_dir_all(dir.join(".jev")).unwrap();
        assert_eq!(write_opt_in(&dir).unwrap(), Some(".jev/checks"));
        assert!(keeps(&dir, Builtin::Comments));
        std::fs::create_dir_all(dir.join(".kael")).unwrap();
        assert_eq!(opt_in_file(&dir), ".jev/checks", "the older list stays in force");
        assert!(keeps(&dir, Builtin::Comments));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_existing_list_is_kept() {
        let dir = scratch("existing");
        std::fs::create_dir_all(dir.join(".jev")).unwrap();
        std::fs::write(dir.join(".jev/checks"), "comments\n").unwrap();
        assert_eq!(write_opt_in(&dir).unwrap(), None);
        assert!(!keeps(&dir, Builtin::FeatureMap));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rust_files_are_listed_folder_by_folder_in_path_order() {
        let dir = scratch("rs");
        for f in ["src/b.rs", "src/a/z.rs", "crates/x.rs", "tests/t.rs", "src/n.txt"] {
            std::fs::create_dir_all(dir.join(f).parent().unwrap()).unwrap();
            std::fs::write(dir.join(f), "").unwrap();
        }
        let names: Vec<String> = rust_files(&dir).iter().map(|p| p.strip_prefix(&dir).unwrap().display().to_string().replace('\\', "/")).collect();
        assert_eq!(names, ["crates/x.rs", "src/a/z.rs", "src/b.rs", "tests/t.rs"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
