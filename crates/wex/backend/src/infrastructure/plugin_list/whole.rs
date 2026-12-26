//! What a yes to a plugin covers: every file of its folder as it is, and what its marketplace says
//! of it. Which of the files its commands run in the end, nobody can tell from their words.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use kael_shared::domain::sha256;
use serde_json::Value;

use crate::infrastructure::mcp_list::Provider;

use super::seen::{self, OneFile, Seen};
use super::Files;

/// What is unread of a plugin whose files take longer to read than a turn or a page can wait.
pub(super) const TOO_SLOW: &str = "all of its files in time";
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
/// Codex's note in its clone of a marketplace, which is in its copy of a plugin that is the whole
/// repository too, and the words in it.
/// FOUND with codex 0.180.0 (2026-12-26).
const INSTALLED: &str = ".codex-marketplace-install.json";
const FROM_WHERE: [&str; 5] = ["source_type", "source", "ref_name", "sparse_paths", "revision"];
const LONGEST_NOTE: usize = 1024;

/// The mark of a plugin once all of it was looked at.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Whole {
    /// What its manifest and its marketplace say, but for the words that start nothing.
    says: String,
    /// The provider in whose cache it lies, which writes notes of its own into it.
    notes_of: Option<Provider>,
    files: Option<All>,
}

/// A mark of all files of a folder.
#[derive(Debug, Clone, PartialEq)]
struct All {
    mark: String,
    /// Those that are where Python keeps what it makes of scripts, by name, each with its own mark.
    pythons: BTreeMap<PathBuf, String>,
}

/// What a yes is for: a mark of all of a plugin but for what is where Python keeps things, and one for
/// each of those. Python makes them anew at any time, so a plugin with fewer of them is the same one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Mark {
    all: String,
    pythons: BTreeMap<String, PathBuf>,
}

/// What a mark starts with: another one once Kael marks something else of a plugin.
pub(super) const MARKED_NOW: &str = "2:";

impl std::fmt::Display for Mark {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let pythons = self.pythons.keys().map(|mark| format!("+{mark}")).collect::<String>();
        write!(f, "{MARKED_NOW}{}{pythons}", self.all)
    }
}

impl Mark {
    /// The files that this one has and the `given` one, as it was kept, hasn't; `None` when anything else
    /// differs.
    pub fn more_than(&self, given: &str) -> Option<Vec<&Path>> {
        let mut given = given.strip_prefix(MARKED_NOW)?.split('+');
        let is_it = given.next() == Some(&self.all);
        let known: Vec<&str> = given.collect();
        is_it.then(|| {
            let mut more: Vec<&Path> = self.pythons.iter().filter(|(mark, _)| !known.contains(&mark.as_str())).map(|(_, file)| file.as_path()).collect();
            more.sort_unstable();
            more
        })
    }
}

impl Whole {
    pub(super) fn of(says: String, notes_of: Option<Provider>) -> Self {
        Self { says, notes_of, files: None }
    }
}

impl Files {
    /// Look at all of the plugin until `end`, so that it can have a yes. What can't be looked at
    /// goes into [`super::Parts::unread`], and then it can't.
    pub fn look_at_all(&mut self, end: Instant) {
        self.look_with(None, end);
    }

    /// [`Self::look_at_all`] for a turn, which looks at a plugin more than once: a file that was read for the
    /// same turn, and that the disk says nobody wrote to since, isn't read again.
    pub(super) fn look_at_all_for_a_turn(&mut self, end: Instant) {
        self.look_with(Some(&seen::OF_THIS_TURN), end);
    }

    pub(super) fn look_with(&mut self, seen: Option<&Seen>, end: Instant) {
        if self.whole.files.is_some() || !self.parts.unread.is_empty() {
            return;
        }
        match all_of(&self.folder, self.whole.notes_of, seen, end) {
            Ok(files) => self.whole.files = Some(files),
            Err(why) => self.parts.unread.push(why),
        }
    }

    /// Whether its manifest and its marketplace say the same as those of `other`.
    pub(in crate::infrastructure) fn says_as(&self, other: &Self) -> bool {
        self.whole.says == other.whole.says
    }

    /// Whether the file of ChatGPT apps that its manifest names, if any, is the one that `other`'s does.
    pub(in crate::infrastructure) fn names_the_apps_of(&self, other: &Self) -> bool {
        let [its, others] = [self, other].map(|files| serde_json::from_str::<Value>(&files.whole.says).unwrap_or_default()["apps"].take());
        its.is_null() || its == others
    }

    /// The mark that a yes is for: another one once anything of the plugin changes. `None` until
    /// all of it was looked at.
    pub(super) fn mark(&self) -> Option<Mark> {
        let files = self.whole.files.as_ref().filter(|_| self.parts.unread.is_empty())?;
        let all = sha256::hex([self.parts.mark(), self.whole.says.clone(), files.mark.clone()].join("\n").as_bytes());
        Some(Mark { all, pythons: files.pythons.iter().map(|(file, mark)| (mark.clone(), file.clone())).collect() })
    }

    /// Whether all of it is still as it was when it was looked at.
    pub(in crate::infrastructure) fn are_the_same_now(&self, end: Instant) -> bool {
        let mut now = self.clone();
        now.whole.files = None;
        now.look_at_all(end);
        now.mark().is_some_and(|now| Some(now) == self.mark())
    }

    /// Take `files` of Python's out of the folder, and look at it again until `end`.
    pub(super) fn without_pythons(&mut self, files: &[PathBuf], end: Instant) {
        for file in files.iter().filter(|file| is_pythons(file)) {
            take_out(&self.folder.join(file));
        }
        self.whole.files = None;
        self.look_at_all(end);
    }
}

/// Take a file of Python's away, and its folder once that is empty.
pub(in crate::infrastructure) fn take_out(file: &Path) {
    let _ = std::fs::remove_file(file);
    let _ = file.parent().map(std::fs::remove_dir);
}

/// A mark of every file in `folder`; `None` when they can't all be read until `end`.
pub(in crate::infrastructure) fn mark_of(folder: &Path, end: Instant) -> Option<String> {
    let files = all_of(folder, None, None, end).ok()?;
    Some(std::iter::once(files.mark).chain(files.pythons.into_values()).collect::<Vec<_>>().join("+"))
}

/// A mark of the name and the size of every file in `folder`, however many and big they are, but for what
/// Python makes of scripts; `None` when they can't all be looked at until `end`.
pub(in crate::infrastructure) fn sizes_of(folder: &Path, end: Instant) -> Option<String> {
    let (mut lines, mut folders) = (Vec::new(), vec![folder.to_path_buf()]);
    while let Some(at) = folders.pop() {
        for entry in std::fs::read_dir(&at).ok()? {
            let entry = entry.ok().filter(|_| Instant::now() < end)?;
            let (at, about) = (entry.path(), entry.metadata().ok()?);
            let name = at.strip_prefix(folder).unwrap_or(&at);
            if about.is_dir() && name != Path::new(GITS) {
                folders.push(at);
            } else if !about.is_dir() && !is_pythons(name) {
                lines.push(format!("{name:?} {:?} {}{}", std::fs::read_link(&at).ok(), about.len(), if can_run(&about) { " runs" } else { "" }));
            }
        }
    }
    lines.sort();
    Some(sha256::hex(lines.join("\n").as_bytes()))
}

/// Every file in `folder` with a mark of what is in it and whether it can be run, a line for each,
/// but for the `notes_of` a provider. A link has to stay in the folder. What was `seen` isn't read again.
fn all_of(folder: &Path, notes_of: Option<Provider>, seen: Option<&Seen>, end: Instant) -> Result<All, String> {
    let cant = |at: &Path| at.display().to_string();
    let root = folder.canonicalize().map_err(|_| cant(folder))?;
    let short = |at: &Path| at.strip_prefix(&root).unwrap_or(at).to_path_buf();
    let is_gits = |at: &Path| notes_of != Some(Provider::Claude) && at.starts_with(GITS);
    let (mut lines, mut pythons, mut left) = (Vec::new(), BTreeMap::new(), MOST_BYTES);
    let mut folders: Vec<PathBuf> = vec![root.clone()];
    while let Some(at) = folders.pop() {
        for entry in std::fs::read_dir(&at).map_err(|_| cant(&short(&at)))? {
            let entry = entry.map_err(|_| cant(&short(&at)))?;
            let (at, about) = (entry.path(), entry.metadata().map_err(|_| cant(&short(&entry.path())))?);
            let name = short(&at);
            if is_gits(&name) && !about.is_symlink() {
                continue;
            }
            if lines.len() + pythons.len() + folders.len() >= MOST_FILES {
                return Err(format!("more than {MOST_FILES} files"));
            }
            if Instant::now() >= end {
                return Err(TOO_SLOW.into());
            }
            if about.is_symlink() {
                let to = at.canonicalize().ok().filter(|to| to.starts_with(&root)).map(|to| short(&to));
                let to = to.filter(|to| !is_gits(to)).ok_or_else(|| format!("where the link {} leads", cant(&name)))?;
                lines.push(format!("{name:?} -> {to:?}"));
            } else if about.is_dir() {
                folders.push(at);
            } else if about.is_file() {
                let was_read = seen.and_then(|seen| seen.of(&root, &name, &about)).filter(|file| file.len <= left);
                let file = was_read.map_or_else(|| {
                    let looked = std::time::SystemTime::now();
                    let mut text = Vec::new();
                    let file = std::fs::File::open(&at).map_err(|_| cant(&name))?;
                    let opened = file.metadata().map_err(|_| cant(&name))?;
                    file.take(left + 1).read_to_end(&mut text).map_err(|_| cant(&name))?;
                    if text.len() as u64 > left {
                        return Err(format!("more than {} MB", MOST_BYTES / 1024 / 1024));
                    }
                    let is_note = [Provider::Claude, Provider::Codex].into_iter().find(|provider| is_a_note(*provider, &name, &text));
                    let file = OneFile { len: text.len() as u64, mark: sha256::hex(&text), is_note };
                    if let Some(seen) = seen {
                        seen.keep((&root, &name), &opened, looked, &file);
                    }
                    Ok(file)
                }, Ok)?;
                left -= file.len;
                let mark = || format!("{name:?} {}{}", file.mark, if can_run(&about) { " runs" } else { "" });
                if is_pythons(&name) {
                    pythons.insert(name.clone(), sha256::hex(mark().as_bytes()));
                } else if file.is_note.is_none() || file.is_note != notes_of {
                    lines.push(mark());
                }
            } else {
                return Err(cant(&name));
            }
        }
    }
    lines.sort();
    Ok(All { mark: sha256::hex(lines.join("\n").as_bytes()), pythons })
}

/// Where Python keeps what it makes of a script.
const PYTHONS: &str = "__pycache__";

/// Whether the file `at` is where Python keeps what it makes of a script once that is imported. It takes
/// some of those for any script, so such a file is as good as code.
/// It writes one as `x.pyc.140234567` first, which stays when it is stopped there.
/// <https://docs.python.org/3/reference/import.html#cached-bytecode-invalidation>
pub(in crate::infrastructure) fn is_pythons(at: &Path) -> bool {
    let name = at.file_name().unwrap_or_default().to_string_lossy();
    let whole = name.rsplit_once('.').filter(|(_, number)| !number.is_empty() && number.bytes().all(|digit| digit.is_ascii_digit())).map_or(&*name, |(whole, _)| whole);
    at.parent().is_some_and(|folder| folder.ends_with(PYTHONS)) && whole.ends_with(".pyc")
}

/// Whether the file `at` in `folder` is one of the notes of `provider`.
pub(super) fn is_its_note(provider: Provider, folder: &Path, at: &Path) -> bool {
    let is_small = at.symlink_metadata().is_ok_and(|about| about.is_file() && about.len() <= LONGEST_NOTE as u64);
    is_small && at.strip_prefix(folder).is_ok_and(|name| std::fs::read(at).is_ok_and(|text| is_a_note(provider, name, &text)))
}

/// Whether the file `at` with this `text` is one of the notes of `provider`, by its name and by what it
/// says, so that it is no script under a note's name. One of Claude Code's says nothing, a number, or some
/// of them and of plain words with their names, and Codex's says where the plugin came from.
/// Claude Code writes `10672.tmp.8df4d5a7` first, and then calls it `10672`.
/// FOUND with claude 2.1.358 (2026-12-26).
fn is_a_note(provider: Provider, at: &Path, text: &[u8]) -> bool {
    let is_a_number = || at.file_name().is_some_and(|name| {
        let name = name.to_string_lossy();
        let number = name.split_once(".tmp.").filter(|(_, rest)| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_alphanumeric())).map_or(&*name, |(number, _)| number);
        !number.is_empty() && number.bytes().all(|digit| digit.is_ascii_digit())
    });
    let is_called_so = at == Path::new(LEFT_AT) || at.parent() == Some(Path::new(USERS)) && is_a_number();
    let is_plain = |text: &str| text.chars().all(|c| c.is_ascii_alphanumeric() || " :.,+-_/".contains(c));
    let is_flat = |(name, value): (&String, &Value)| is_plain(name) && value.as_str().map_or(!value.is_array() && !value.is_object(), is_plain);
    let says_so = || match serde_json::from_slice::<Value>(text) {
        Ok(Value::Object(all)) => all.iter().all(is_flat),
        Ok(value) => value.is_number(),
        Err(_) => text.is_empty(),
    };
    let is_an_address = |text: &str| text.chars().all(|c| c.is_alphanumeric() || " :.,+-_/@~%=".contains(c));
    let is_a_place = |value: &Value| match value {
        Value::Array(all) => all.iter().all(|one| one.as_str().is_some_and(is_an_address)),
        value => value.is_null() || value.as_str().is_some_and(is_an_address),
    };
    let says_from_where = || serde_json::from_slice::<Value>(text).is_ok_and(|said| said.as_object().is_some_and(|said| said.iter().all(|(key, value)| FROM_WHERE.contains(&key.as_str()) && is_a_place(value))));
    text.len() <= LONGEST_NOTE && match provider {
        Provider::Claude => is_called_so && says_so(),
        Provider::Codex => at == Path::new(INSTALLED) && says_from_where(),
        _ => false,
    }
}

#[cfg(unix)]
fn can_run(about: &std::fs::Metadata) -> bool {
    std::os::unix::fs::PermissionsExt::mode(&about.permissions()) & 0o111 != 0
}

#[cfg(not(unix))]
fn can_run(_: &std::fs::Metadata) -> bool {
    false
}
