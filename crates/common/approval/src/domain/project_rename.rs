//! A rename inside the project (`mv old new`), which Edit mode accepts like an edit.
//!
//! Claude Code asks before every `mv` in `acceptEdits` since 2.1.340, because a move can
//! overwrite a file or carry it out of the project. Edit mode already lets the model write any
//! file in the project, so a move that stays inside it, replaces nothing and touches no hidden
//! folder gives the model no more than an edit would. Anything else is still asked.

use std::path::{Component, Path, PathBuf};

use crate::domain::grantable::Places;
use crate::domain::shell_words::split_chain;

/// Flags that change nothing about where files go or whether one is replaced.
const HARMLESS_FLAGS: &[&str] = &["-v", "--verbose"];
/// Flags that make `mv` refuse to replace an existing file.
const NO_CLOBBER_FLAGS: &[&str] = &["-n", "--no-clobber"];

/// Whether `command` is one plain `mv` whose sources and destination are all inside the
/// project, outside every hidden folder (`.git`, `.claude`, `.env` files), reached through no
/// symbolic link, and that replaces no existing file (or says `-n`). The sources must exist.
pub fn is_project_rename(command: &str, places: &Places) -> bool {
    let Ok(segments) = split_chain(command) else { return false };
    let [words] = segments.as_slice() else { return false };
    let [program, args @ ..] = words.as_slice() else { return false };
    if program.quoted || program.text != "mv" {
        return false;
    }
    let mut no_clobber = false;
    let mut operands = Vec::new();
    let mut flags_done = false;
    for word in args {
        let text = word.text.as_str();
        if text.chars().any(|c| matches!(c, '*' | '?' | '[' | ']' | '~')) {
            return false;
        }
        if !flags_done && text == "--" {
            flags_done = true;
        } else if !flags_done && text.starts_with('-') {
            if NO_CLOBBER_FLAGS.contains(&text) {
                no_clobber = true;
            } else if !HARMLESS_FLAGS.contains(&text) {
                return false;
            }
        } else {
            match inside_project(text, places) {
                Some(path) => operands.push(path),
                None => return false,
            }
        }
    }
    let Some((destination, sources)) = operands.split_last() else { return false };
    if sources.is_empty() || sources.iter().any(|s| places.disk.0.real_path(s).is_none()) {
        return false;
    }
    let disk = &places.disk.0;
    if disk.is_dir(destination) {
        no_clobber || sources.iter().all(|s| s.file_name().is_some_and(|name| disk.real_path(&destination.join(name)).is_none() && !disk.is_symlink(&destination.join(name))))
    } else {
        sources.len() == 1 && (no_clobber || disk.real_path(destination).is_none())
    }
}

/// The operand as a path inside the project, below it, made of plain names that are not
/// hidden, with no symbolic link from the project down to it; `None` otherwise.
fn inside_project(operand: &str, places: &Places) -> Option<PathBuf> {
    if operand.is_empty() {
        return None;
    }
    let given = Path::new(operand);
    let full = if given.is_absolute() { given.to_path_buf() } else { places.project.join(given) };
    let below = full.strip_prefix(&places.project).ok()?;
    let mut path = places.project.clone();
    let mut depth = 0;
    for part in below.components() {
        match part {
            Component::CurDir => continue,
            Component::Normal(name) if !name.to_string_lossy().starts_with('.') => {
                path.push(name);
                depth += 1;
                if places.disk.0.is_symlink(&path) {
                    return None;
                }
            }
            _ => return None,
        }
    }
    (depth > 0).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::grantable::{Disk, PathFacts};
    use std::collections::BTreeSet;
    use std::sync::Arc;

    /// A disk holding these files and folders (and links), all under `/work/app`.
    struct FakeDisk {
        files: BTreeSet<PathBuf>,
        dirs: BTreeSet<PathBuf>,
        links: BTreeSet<PathBuf>,
    }

    impl PathFacts for FakeDisk {
        fn is_symlink(&self, path: &Path) -> bool {
            self.links.contains(path)
        }
        fn real_path(&self, path: &Path) -> Option<PathBuf> {
            (self.files.contains(path) || self.dirs.contains(path)).then(|| path.to_path_buf())
        }
        fn is_dir(&self, path: &Path) -> bool {
            self.dirs.contains(path)
        }
    }

    fn places() -> Places {
        let at = |names: &[&str]| names.iter().map(|n| PathBuf::from(format!("/work/app/{n}"))).collect();
        let disk = FakeDisk { files: at(&["a.rs", "b.rs", "src/old.rs", "src/kept.rs", "docs/a.rs"]), dirs: at(&["src", "docs", "out"]), links: at(&["linked"]) };
        Places { project: PathBuf::from("/work/app"), home: Some(PathBuf::from("/home/u")), temp: PathBuf::from("/tmp"), disk: Disk(Arc::new(disk)) }
    }

    #[test]
    fn a_rename_or_move_that_stays_in_the_project_and_replaces_nothing_is_accepted() {
        for command in [
            "mv src/old.rs src/new.rs",
            "mv ./a.rs c.rs",
            "mv /work/app/a.rs /work/app/src/a.rs",
            "mv -v a.rs b.rs src/",
            "mv a.rs out",
            "mv -n a.rs src/kept.rs",
            "mv -- a.rs 'new name.rs'",
        ] {
            assert!(is_project_rename(command, &places()), "{command}");
        }
    }

    #[test]
    fn a_move_that_could_replace_leave_or_hide_something_is_still_asked() {
        for command in [
            "mv a.rs b.rs",              // replaces b.rs
            "mv a.rs docs",              // docs/a.rs exists
            "mv -f a.rs c.rs",           // a flag we do not know the effect of
            "mv a.rs ../c.rs",           // leaves the project
            "mv a.rs /tmp/c.rs",         // leaves the project
            "mv a.rs .git/c.rs",         // a hidden folder
            "mv .env env",               // a hidden file
            "mv a.rs linked/c.rs",       // through a link
            "mv missing.rs c.rs",        // nothing to move
            "mv a.rs b.rs c.rs",         // several files onto one name
            "mv a.rs",                   // no destination
            "mv *.rs src/",              // a glob
            "mv a.rs c.rs && rm b.rs",   // more than one command
            "mv $X c.rs",                // a variable
            "/bin/mv a.rs c.rs",         // a program by path
            "mv src .",                  // the project itself as a destination
            "cp a.rs c.rs",              // not a move
        ] {
            assert!(!is_project_rename(command, &places()), "{command}");
        }
    }
}
