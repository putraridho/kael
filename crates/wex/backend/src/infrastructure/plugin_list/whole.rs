//! What a yes to a plugin covers: every file of its folder as it is, and what its marketplace says
//! of it. Which of the files its commands run in the end, nobody can tell from their words.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use kael_shared::domain::sha256;
use serde_json::Value;

use super::Files;

/// The most files, and bytes of them, that a yes can cover.
const MOST_FILES: usize = 20_000;
const MOST_BYTES: u64 = 128 * 1024 * 1024;

/// What git keeps for itself in the folder of a plugin that is a repository. Git writes in it all the
/// time, and no repository can bring one. A plugin from npm can bring one below its folder, and
/// Claude Code leaves none at the top of its own copies.
/// FOUND with claude 2.1.358 (2026-12-25).
const GITS: &str = ".git";
/// What Claude Code writes into the folder of a plugin in its cache: a file for each program that
/// uses it, called by its number, and one that says when it left the folder for a newer one.
/// FOUND with claude 2.1.358 (2026-12-25).
const USERS: &str = ".in_use";
const LEFT_AT: &str = ".orphaned_at";
const LONGEST_NOTE: usize = 1024;

/// The mark of a plugin once all of it was looked at.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Whole {
    /// What its manifest and its marketplace say, but for the words that start nothing.
    says: String,
    /// It lies in Claude Code's cache.
    has_notes: bool,
    files: Option<All>,
}

/// A mark of all files of a folder.
#[derive(Debug, Clone, PartialEq)]
struct All {
    mark: String,
    /// Those that can be what Python keeps of a script, each with its own mark.
    kept: Vec<Kept>,
}

#[derive(Debug, Clone, PartialEq)]
struct Kept {
    mark: String,
    /// When it and its script were last changed on this computer; `None` for one that counts always.
    times: Option<(Millis, Millis)>,
}

/// Milliseconds since 1970. When a file was last changed is what the system says, and no installer.
pub(super) type Millis = i64;

impl All {
    /// The mark of all files, but for what Python has kept since the yes `at` that time of a script
    /// that was there then.
    fn mark_at(&self, at: Option<Millis>) -> String {
        let is_new = |kept: &Kept| at.zip(kept.times).is_some_and(|(at, (own, script))| script <= at && own > at);
        let kept = self.kept.iter().filter(|kept| !is_new(kept)).map(|kept| kept.mark.as_str());
        std::iter::once(self.mark.as_str()).chain(kept).collect::<Vec<_>>().join("\n")
    }
}

impl Whole {
    pub(super) fn of(says: String, has_notes: bool) -> Self {
        Self { says, has_notes, files: None }
    }
}

impl Files {
    /// Look at all of the plugin until `end`, so that it can have a yes. What can't be looked at
    /// goes into [`super::Parts::unread`], and then it can't.
    pub fn look_at_all(&mut self, end: Instant) {
        if self.whole.files.is_some() || !self.parts.unread.is_empty() {
            return;
        }
        match all_of(&self.folder, self.whole.has_notes, end) {
            Ok(files) => self.whole.files = Some(files),
            Err(why) => self.parts.unread.push(why),
        }
    }

    /// Whether its manifest and its marketplace say the same as those of `other`.
    pub(in crate::infrastructure) fn says_as(&self, other: &Self) -> bool {
        self.whole.says == other.whole.says
    }

    /// The mark that a yes is for: another one once anything of the plugin changes. `None` until
    /// all of it was looked at.
    pub(super) fn mark(&self) -> Option<String> {
        self.mark_at(None)
    }

    /// The mark that a yes given `at` that time was for, if nothing changed since.
    pub(super) fn mark_at(&self, at: Option<Millis>) -> Option<String> {
        let files = self.whole.files.as_ref().filter(|_| self.parts.unread.is_empty())?.mark_at(at);
        Some(sha256::hex([self.parts.mark(), self.whole.says.clone(), files].join("\n").as_bytes()))
    }
}

/// A mark of every file in `folder`; `None` when they can't all be read until `end`.
pub(in crate::infrastructure) fn mark_of(folder: &Path, end: Instant) -> Option<String> {
    all_of(folder, false, end).ok().map(|files| files.mark_at(None))
}

/// Every file in `folder` with a mark of what is in it and whether it can be run, a line for each,
/// but for Claude Code's notes when it `has_notes`. A link has to stay in the folder.
fn all_of(folder: &Path, has_notes: bool, end: Instant) -> Result<All, String> {
    let cant = |at: &Path| at.display().to_string();
    let root = folder.canonicalize().map_err(|_| cant(folder))?;
    let short = |at: &Path| at.strip_prefix(&root).unwrap_or(at).to_path_buf();
    let is_gits = |at: &Path| !has_notes && at.starts_with(GITS);
    let (mut lines, mut kept, mut left) = (Vec::new(), Vec::new(), MOST_BYTES);
    let mut folders: Vec<PathBuf> = vec![root.clone()];
    while let Some(at) = folders.pop() {
        for entry in std::fs::read_dir(&at).map_err(|_| cant(&short(&at)))? {
            let entry = entry.map_err(|_| cant(&short(&at)))?;
            let (at, about) = (entry.path(), entry.metadata().map_err(|_| cant(&short(&entry.path())))?);
            let name = short(&at);
            if is_gits(&name) && !about.is_symlink() {
                continue;
            }
            if lines.len() + kept.len() + folders.len() >= MOST_FILES {
                return Err(format!("more than {MOST_FILES} files"));
            }
            if Instant::now() >= end {
                return Err("all of its files in time".into());
            }
            if about.is_symlink() {
                let to = at.canonicalize().ok().filter(|to| to.starts_with(&root)).map(|to| short(&to));
                let to = to.filter(|to| !is_gits(to)).ok_or_else(|| format!("where the link {} leads", cant(&name)))?;
                lines.push(format!("{name:?} -> {to:?}"));
            } else if about.is_dir() {
                folders.push(at);
            } else if about.is_file() {
                let mut text = Vec::new();
                let file = std::fs::File::open(&at).map_err(|_| cant(&name))?;
                file.take(left + 1).read_to_end(&mut text).map_err(|_| cant(&name))?;
                left = left.checked_sub(text.len() as u64).ok_or_else(|| format!("more than {} MB", MOST_BYTES / 1024 / 1024))?;
                let mark = || format!("{name:?} {}{}", sha256::hex(&text), if can_run(&about) { " runs" } else { "" });
                if is_in_pythons_folder(&at) {
                    kept.push(Kept { mark: mark(), times: times_of_pythons(&at) });
                } else if !(has_notes && is_a_note(&name, &text)) {
                    lines.push(mark());
                }
            } else {
                return Err(cant(&name));
            }
        }
    }
    lines.sort();
    kept.sort_by(|one, other| one.mark.cmp(&other.mark));
    Ok(All { mark: sha256::hex(lines.join("\n").as_bytes()), kept })
}

/// Whether the file `at` is called as one that Python keeps of a script.
pub(super) fn is_in_pythons_folder(at: &Path) -> bool {
    const FOLDER: &str = "__pycache__";
    at.parent().is_some_and(|folder| folder.ends_with(FOLDER)) && at.extension().is_some_and(|kind| kind == "pyc")
}

/// When the file `at` and its script were last changed, if it reads like what Python keeps of a
/// script next to its folder, once a hook has run it: Python takes it only for the script as it is.
/// The caller has to know that it came after a yes. In a repository none counts as one.
/// <https://docs.python.org/3/reference/import.html#cached-bytecode-invalidation>
#[cfg(unix)]
pub(super) fn times_of_pythons(at: &Path) -> Option<(Millis, Millis)> {
    use std::os::unix::fs::MetadataExt;
    const JUST: i64 = 5;
    let changed = |about: &std::fs::Metadata| about.ctime() * 1000 + about.ctime_nsec() / 1_000_000;
    let of = || {
        let folder = at.parent().filter(|_| is_in_pythons_folder(at))?;
        let name = at.file_name()?.to_str()?.split('.').next()?.to_string();
        let script = std::fs::symlink_metadata(folder.parent()?.join(name + ".py")).ok().filter(|script| script.is_file())?;
        let mut head = [0; 16];
        std::fs::File::open(at).ok()?.read_exact(&mut head).ok()?;
        let word = |from: usize| Some(u32::from_le_bytes(head.get(from..from + 4)?.try_into().ok()?));
        let is_of_it = (word(4)?, word(8)?, word(12)?) == (0, script.mtime() as u32, script.size() as u32) && (script.ctime() - script.mtime()).abs() <= JUST;
        is_of_it.then(|| changed(&script))
    };
    let own = at.symlink_metadata().ok().filter(|about| about.is_file())?;
    let is_gits = at.ancestors().any(|folder| folder.join(GITS).symlink_metadata().is_ok());
    of().filter(|_| !is_gits).map(|script| (changed(&own), script))
}

#[cfg(not(unix))]
pub(super) fn times_of_pythons(_: &Path) -> Option<(Millis, Millis)> {
    None
}

/// Whether the file `at` in `folder` is one of Claude Code's notes.
pub(super) fn is_claudes_note(folder: &Path, at: &Path) -> bool {
    let is_small = at.symlink_metadata().is_ok_and(|about| about.is_file() && about.len() <= LONGEST_NOTE as u64);
    is_small && at.strip_prefix(folder).is_ok_and(|name| std::fs::read(at).is_ok_and(|text| is_a_note(name, &text)))
}

/// Whether the file `at` with this `text` is one of Claude Code's notes, by its name and by what
/// it says: nothing, a number, or some of them and of plain words with their names, so that it is
/// no script under a note's name.
fn is_a_note(at: &Path, text: &[u8]) -> bool {
    let is_a_number = || at.file_name().is_some_and(|name| name.to_string_lossy().bytes().all(|digit| digit.is_ascii_digit()));
    let is_called_so = at == Path::new(LEFT_AT) || at.parent() == Some(Path::new(USERS)) && is_a_number();
    let is_plain = |text: &str| text.chars().all(|c| c.is_ascii_alphanumeric() || " :.,+-_/".contains(c));
    let is_flat = |(name, value): (&String, &Value)| is_plain(name) && value.as_str().map_or(!value.is_array() && !value.is_object(), is_plain);
    let says_so = || match serde_json::from_slice::<Value>(text) {
        Ok(Value::Object(all)) => all.iter().all(is_flat),
        Ok(value) => value.is_number(),
        Err(_) => text.is_empty(),
    };
    is_called_so && text.len() <= LONGEST_NOTE && says_so()
}

#[cfg(unix)]
fn can_run(about: &std::fs::Metadata) -> bool {
    std::os::unix::fs::PermissionsExt::mode(&about.permissions()) & 0o111 != 0
}

#[cfg(not(unix))]
fn can_run(_: &std::fs::Metadata) -> bool {
    false
}
