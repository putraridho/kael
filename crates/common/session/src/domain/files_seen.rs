//! Which files a turn's tools had to do with, as far as the chat says: what the privacy rules go
//! by when the turn is passed on, for its answer can have what was in them.

use std::collections::{BTreeMap, BTreeSet};

use super::shell_words::{self, Shell};

/// Stands for any path in [`FilesSeen::untold`].
pub const ANY_PATH: &str = "**";
/// So many are kept for a turn. With more, any file may be among them.
const MOST: usize = 20_000;
/// A longer text in quotes is no path.
const LONGEST_PATH: usize = 1024;
/// How much of a command says which one it was.
const COMMAND_SHOWN: usize = 80;

/// The files of a turn, or of a whole chat.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilesSeen {
    named: BTreeSet<String>,
    untold: BTreeMap<String, String>,
}

impl FilesSeen {
    /// Each is a path, or a line of text with paths in it.
    pub fn named(&self) -> impl Iterator<Item = &str> {
        self.named.iter().map(String::as_str)
    }

    /// Paths that only the shell or another agent knew, where `*` stands for a name and `**`
    /// ([`ANY_PATH`]) for any path, each with what was run.
    pub fn untold(&self) -> impl Iterator<Item = (&str, &str)> {
        self.untold.iter().map(|(path, by)| (path.as_str(), by.as_str()))
    }

    pub fn is_empty(&self) -> bool {
        self.named.is_empty() && self.untold.is_empty()
    }

    pub fn extend(&mut self, other: &Self) {
        self.extend_named(other);
        other.untold().for_each(|(path, by)| self.cannot_tell(path, by));
    }

    /// Takes over what `other` names, and not what it can't tell.
    pub fn extend_named(&mut self, other: &Self) {
        other.named().for_each(|line| self.name(line));
    }

    pub fn name(&mut self, line: &str) {
        let line = line.trim();
        if can_be_a_path(line) && !self.named.contains(line) {
            self.named.insert(line.to_string());
        }
    }

    /// Leaves out what `before` has already, where that always stays with it.
    pub fn without(&mut self, before: &Self) {
        self.named.retain(|path| !before.named.contains(path));
        self.untold.retain(|path, _| !before.untold.contains_key(path));
    }

    /// Writes the paths in `project` from there.
    pub fn write_from_project(&mut self, project: &str) {
        let start = format!("{}/", project.trim_end_matches('/'));
        if start.len() > 1 {
            self.named = std::mem::take(&mut self.named).into_iter().map(|path| path.strip_prefix(&start).map(String::from).filter(|path| !path.is_empty()).unwrap_or(path)).collect();
        }
    }

    /// Leaves out what is too much to save, and says so.
    pub fn keep_the_most(&mut self) {
        if self.named.len() > MOST {
            self.named = std::mem::take(&mut self.named).into_iter().take(MOST).collect();
            self.cannot_tell(ANY_PATH, "more files than Kael keeps of a turn");
        }
    }

    /// About how much text it has.
    pub fn bytes(&self) -> usize {
        self.named().map(str::len).sum()
    }

    /// `by` may have read a file that `path` stands for.
    pub fn cannot_tell(&mut self, path: &str, by: &str) {
        let by = by.split_whitespace().collect::<Vec<_>>().join(" ");
        self.untold.entry(path.to_string()).or_insert_with(|| by.chars().take(COMMAND_SHOWN).collect());
    }

    /// A path that a tool was given, when it ran in one of `folders`.
    pub fn path(&mut self, path: &str, folders: &[String]) {
        for path in [path.to_string()].into_iter().chain(shell_words::hidden_paths(path)) {
            folders.iter().for_each(|folder| self.name(&join(folder, &path)));
            self.name(&path);
        }
    }

    /// Any other text that the model has: every word of it can be a path.
    pub fn text(&mut self, text: &str) {
        text.split_whitespace().for_each(|word| self.name(word));
        for path in shell_words::hidden_paths(text) {
            if path.contains('/') && path.len() < LONGEST_PATH {
                self.name(&path);
            }
            path.split_whitespace().for_each(|word| self.name(word));
        }
    }

    /// The text that was written into a file, or that was looked for. A name alone (`.env` in a
    /// list of what git leaves out) is no file that was read; a path, or one in quotes, may be.
    pub fn content(&mut self, text: &str) {
        text.split_whitespace().filter(|word| word.contains('/')).for_each(|word| self.name(word));
        shell_words::hidden_paths(text).iter().filter(|path| path.contains(['/', '.']) && !path.contains(char::is_whitespace)).for_each(|path| self.name(path));
    }

    /// A command line that ran in one of `folders`. Gives back the folders it went to.
    pub fn command(&mut self, text: &str, folders: &[String]) -> Vec<String> {
        let ran = Shell::run(text, folders);
        self.text(&ran.said);
        ran.named.iter().for_each(|path| self.name(path));
        ran.untold.iter().for_each(|(path, by)| self.cannot_tell(path, by));
        ran.folders
    }

    /// What a tool printed when it ran in one of `folders`. A search and a diff say which file each
    /// part is of; a list of names alone has nothing of the files.
    pub fn result(&mut self, text: &str, folders: &[String]) {
        for path in shell_words::sources(text) {
            folders.iter().for_each(|folder| self.name(&join(folder, &path)));
            self.name(&path);
        }
    }

    /// Adds where the links among the named paths lead, as `follow` says.
    pub fn follow_links(&mut self, follow: impl FnMut(&str) -> Option<String>) {
        let led: Vec<String> = self.named().filter_map(follow).collect();
        led.iter().for_each(|path| self.name(path));
    }
}

/// Most words of a command are none: its signs, its numbers and its plain options.
fn can_be_a_path(word: &str) -> bool {
    let has_a_sign = |signs: &[char]| word.contains(signs);
    let has_a_name = word.contains(char::is_alphabetic) || has_a_sign(&['*', '?']) || (has_a_sign(&['/', '.']) && word.contains(char::is_numeric));
    has_a_name && (!word.starts_with('-') || has_a_sign(&['/', '.', '=', '*', '?']))
}

/// `path` as seen from `folder`, when it does not say itself where it begins.
pub fn join(folder: &str, path: &str) -> String {
    match path.starts_with(['/', '~', '-']) || folder.is_empty() || folder == "." {
        true => path.to_string(),
        false => format!("{}/{path}", folder.trim_end_matches('/')),
    }
}

#[cfg(test)]
#[path = "files_seen_tests.rs"]
mod tests;
