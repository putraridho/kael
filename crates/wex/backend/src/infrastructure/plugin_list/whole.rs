//! What a yes to a plugin covers: every file of its folder as it is, and what its marketplace says
//! of it. Which of the files its commands run in the end, nobody can tell from their words.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use kael_shared::domain::sha256;
use serde_json::{json, Value};

use super::Files;

/// The most files, and bytes of them, that a yes can cover.
const MOST_FILES: usize = 20_000;
const MOST_BYTES: u64 = 128 * 1024 * 1024;

/// What git keeps for itself. No repository can bring such a folder, and git writes in it all the
/// time.
const GITS: &str = ".git";
/// What Claude Code writes into the folder of a plugin that it installed: the numbers of the
/// programs that use it, and when it left the folder for a newer one.
/// FOUND with claude 2.1.358 (2026-12-25).
const USERS: &str = ".in_use";
const LEFT_AT: &str = ".orphaned_at";
const LONGEST_NOTE: u64 = 1024;

/// The mark of a plugin once all of it was looked at.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Whole {
    /// What its manifest and its marketplace say, but for the words that start nothing.
    says: String,
    mark: Option<String>,
}

impl Whole {
    pub(super) fn of(says: String) -> Self {
        Self { says, mark: None }
    }
}

impl Files {
    /// Look at all of the plugin until `end`, so that it can have a yes. What can't be looked at
    /// goes into [`super::Parts::unread`], and then it can't.
    pub fn look_at_all(&mut self, end: Instant) {
        if self.whole.mark.is_some() || !self.parts.unread.is_empty() {
            return;
        }
        match self.names_a_note().map_or_else(|| all_of(&self.folder, end), Err) {
            Ok(files) => self.whole.mark = Some(sha256::hex([self.parts.mark(), self.whole.says.clone(), files].join("\n").as_bytes())),
            Err(why) => self.parts.unread.push(why),
        }
    }

    /// The mark that a yes is for: another one once anything of the plugin changes. `None` until
    /// all of it was looked at.
    pub(super) fn mark(&self) -> Option<&str> {
        self.whole.mark.as_deref().filter(|_| self.parts.unread.is_empty())
    }

    /// A command that names one of the files that a yes leaves out.
    fn names_a_note(&self) -> Option<String> {
        let says = self.parts.entries().chain([&json!(self.whole.says)]).map(Value::to_string).collect::<String>();
        [USERS, LEFT_AT].into_iter().find(|name| says.contains(name)).map(|name| format!("what a command does with {name}"))
    }
}

/// Every file in `folder` with a mark of what is in it, a line for each. A link has to stay in the
/// folder.
fn all_of(folder: &Path, end: Instant) -> Result<String, String> {
    let cant = |at: &Path| at.display().to_string();
    let root = folder.canonicalize().map_err(|_| cant(folder))?;
    let short = |at: &Path| at.strip_prefix(&root).unwrap_or(at).to_path_buf();
    let is_left_out = |at: &Path, len: u64| at.components().any(|part| part.as_os_str() == GITS) || is_a_note(at, len);
    let (mut lines, mut left) = (Vec::new(), MOST_BYTES);
    let mut folders: Vec<PathBuf> = vec![root.clone()];
    while let Some(at) = folders.pop() {
        for entry in std::fs::read_dir(&at).map_err(|_| cant(&short(&at)))? {
            let entry = entry.map_err(|_| cant(&short(&at)))?;
            let (at, about) = (entry.path(), entry.metadata().map_err(|_| cant(&short(&entry.path())))?);
            let name = short(&at);
            if is_left_out(&name, about.len()) && !about.is_symlink() {
                continue;
            }
            if lines.len() + folders.len() >= MOST_FILES {
                return Err(format!("more than {MOST_FILES} files"));
            }
            if Instant::now() >= end {
                return Err("all of its files in time".into());
            }
            if about.is_symlink() {
                let to = at.canonicalize().ok().filter(|to| to.starts_with(&root)).map(|to| short(&to));
                let to = to.filter(|to| !is_left_out(to, 0)).ok_or_else(|| format!("where the link {} leads", cant(&name)))?;
                lines.push(format!("{name:?} -> {to:?}"));
            } else if about.is_dir() {
                folders.push(at);
            } else if about.is_file() {
                let mut text = Vec::new();
                let file = std::fs::File::open(&at).map_err(|_| cant(&name))?;
                file.take(left + 1).read_to_end(&mut text).map_err(|_| cant(&name))?;
                left = left.checked_sub(text.len() as u64).ok_or_else(|| format!("more than {} MB", MOST_BYTES / 1024 / 1024))?;
                lines.push(format!("{name:?} {}", sha256::hex(&text)));
            } else {
                return Err(cant(&name));
            }
        }
    }
    lines.sort();
    Ok(lines.join("\n"))
}

fn is_a_note(at: &Path, len: u64) -> bool {
    let is_a_number = || at.file_name().is_some_and(|name| name.to_string_lossy().bytes().all(|digit| digit.is_ascii_digit()));
    len <= LONGEST_NOTE && (at == Path::new(LEFT_AT) || at.parent() == Some(Path::new(USERS)) && is_a_number())
}
