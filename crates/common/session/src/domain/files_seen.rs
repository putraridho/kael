//! Which files a turn's tools had to do with, as far as the chat says: what the privacy rules go
//! by when the turn is passed on, for its answer can have what was in them.

use std::collections::{BTreeMap, BTreeSet};

use kael_shared::domain::redact::{redact, MASK};
use kael_shared::domain::secrets::{scan, SecretKind};

use super::shell::{Shell, Told, Unknown};
use super::shell_words;

/// Stands for any path in [`FilesSeen::untold`].
pub const ANY_PATH: &str = "**";
/// So many are kept for a turn. With more, any file may be among them.
const MOST: usize = 20_000;
/// A longer text in quotes is no path.
const LONGEST_PATH: usize = 1024;
/// How much of a command says which one it was.
const COMMAND_SHOWN: usize = 80;

/// What a command names before a secret: `--password x`.
const SECRET_OPTIONS: &[&str] = &["--password", "--passwd", "--pass", "--token", "--secret", "--api-key", "--apikey", "--access-key", "--secret-key", "--auth-token", "--client-secret", "--user", "-u"];

/// What a command left open until its text is there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ran {
    /// The folders it went to.
    pub folders: Vec<String>,
    pub open: Vec<Unknown>,
}

impl Ran {
    /// Whether each line of what it prints begins with the name of a file.
    pub fn is_a_search(&self) -> bool {
        self.open.iter().any(|unknown| unknown.told == Told::Lines)
    }
}

/// The files of a turn, or of a whole chat.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilesSeen {
    named: BTreeSet<String>,
    untold: BTreeMap<String, String>,
    kept: Kept,
}

/// What is known of such a list beside what is in it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kept {
    /// Nobody made one: Kael ran the turn itself, or an older Kael saved it.
    #[default]
    Not,
    /// All there is stands in it, also when that is nothing.
    Whole,
    /// Kael 1.72.0 saved it, which did not blank secrets in it.
    WithSecrets,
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

    pub fn kept(&self) -> Kept {
        self.kept
    }

    pub fn as_kept(self, kept: Kept) -> Self {
        Self { kept, ..self }
    }

    pub fn extend(&mut self, other: &Self) {
        self.kept = self.kept.max(other.kept);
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
        self.without_secrets(path, |files| {
            for path in [path.to_string()].into_iter().chain(shell_words::hidden_paths(path)) {
                folders.iter().for_each(|folder| files.name(&join(folder, &path)));
                files.name(&path);
            }
        });
    }

    /// Any other text that the model has: every word of it can be a path.
    pub fn text(&mut self, text: &str) {
        self.without_secrets(text, |files| files.words(text));
    }

    /// What a tool was given under the name `key`, which can say that it is a secret.
    pub fn value(&mut self, key: &str, text: &str) {
        self.without_secrets(&format!("{key}: \"{text}\""), |files| files.words(text));
    }

    fn words(&mut self, text: &str) {
        text.split_whitespace().for_each(|word| self.name(word));
        for path in shell_words::hidden_paths(text) {
            if path.contains('/') && path.len() < LONGEST_PATH {
                self.name(&path);
            }
            path.split_whitespace().for_each(|word| self.name(word));
        }
    }

    /// The text that was written into a file, or that was looked for. A name alone (`.env` in a
    /// list of what git leaves out, `secrets/`) is no file that was read; a path may be.
    pub fn content(&mut self, text: &str) {
        self.without_secrets(text, |files| files.paths_in(text, is_a_path));
    }

    fn paths_in(&mut self, text: &str, is_one: impl Fn(&str) -> bool) {
        text.split_whitespace().filter(|word| is_a_path(word)).for_each(|word| self.name(word));
        shell_words::hidden_paths(text).iter().filter(|path| is_one(path) && !path.contains(char::is_whitespace)).for_each(|path| self.name(path));
    }

    /// A command line that ran in one of `folders`.
    pub fn command(&mut self, text: &str, folders: &[String]) -> Ran {
        let ran = Shell::run(text, folders);
        let (now, open): (Vec<Unknown>, Vec<Unknown>) = ran.unknown.into_iter().partition(|unknown| unknown.told == Told::Never);
        let secrets = secrets_in(text);
        self.without_secrets(text, |files| {
            files.words(&ran.said);
            files.paths_in(&ran.written, is_a_path);
            files.paths_in(&ran.programs, |word| word.contains(['/', '.']));
            ran.named.iter().for_each(|path| files.name(path));
            now.iter().for_each(|unknown| files.cannot_tell(&unknown.path, &unknown.by));
        });
        let mut open: Vec<Unknown> = open.into_iter().map(|unknown| Unknown { path: blanked(&unknown.path, &secrets), by: blanked(&unknown.by, &secrets), told: unknown.told }).collect();
        open.sort_by(|a, b| (&a.path, a.told as u8).cmp(&(&b.path, b.told as u8)));
        open.dedup_by(|a, b| a.path == b.path && a.told == b.told);
        Ran { folders: ran.folders, open }
    }

    /// A command that `program` puts together itself.
    pub fn open_command(&self, program: &str) -> Unknown {
        Unknown { path: ANY_PATH.into(), by: blanked(program, &secrets_in(program)), told: Told::Program }
    }

    /// What a tool printed after it `ran`, and the files that `text` says it is of.
    pub fn result(&mut self, text: &str, sources: &[String], ran: &Ran) {
        for path in sources {
            let path = redact(path);
            ran.folders.iter().for_each(|folder| self.name(&join(folder, &path)));
            self.name(&path);
        }
        for open in ran.open.iter().filter(|open| open.stays_open(text, !sources.is_empty())) {
            self.cannot_tell(&open.path, &open.by);
        }
    }

    /// Adds what `add` finds in `text`, with what is secret in it blanked.
    fn without_secrets(&mut self, text: &str, add: impl FnOnce(&mut Self)) {
        let secrets = secrets_in(text);
        if secrets.is_empty() {
            return add(self);
        }
        let mut found = Self::default();
        add(&mut found);
        for name in found.named() {
            let is_a_piece = name.chars().count() > 2 && secrets.iter().any(|secret| secret.contains(name));
            let name = blanked(name, &secrets);
            if !is_a_piece && !name.replace(MASK, "").is_empty() {
                self.name(&name);
            }
        }
        found.untold().for_each(|(path, by)| self.cannot_tell(&blanked(path, &secrets), &blanked(by, &secrets)));
    }

    /// What is left for a copy that goes to someone else, of a list that was made before secrets
    /// were blanked in it: a word without a `/` or a `.` may be one.
    pub fn leave_out_what_may_be_secret(&mut self) {
        if self.kept != Kept::WithSecrets {
            return;
        }
        self.kept = Kept::Whole;
        let before = self.named.len();
        let looks_like_a_path = |word: &str| word.contains(['/', '.']) && !word.contains(['=', '@', ':', '+']) && redact(word) == word && !word.split(['/', '.']).any(|name| name.len() > 20 && name.contains(|c: char| c.is_ascii_digit()) && name.contains(char::is_alphabetic));
        self.named.retain(|word| looks_like_a_path(word));
        let is_shorter = self.named.len() < before;
        self.untold.values_mut().for_each(|by| *by = by.split_whitespace().next().unwrap_or_default().to_string());
        if is_shorter {
            self.cannot_tell(ANY_PATH, "what an exported copy leaves out");
        }
    }

    /// Adds where the links among the named paths lead, as `follow` says.
    pub fn follow_links(&mut self, follow: impl FnMut(&str) -> Option<String>) {
        let led: Vec<String> = self.named().filter_map(follow).collect();
        led.iter().for_each(|path| self.name(path));
    }
}

/// Whether a word of a text has a `/` between two names.
fn is_a_path(word: &str) -> bool {
    word.trim_matches(|c: char| !(c.is_alphanumeric() || matches!(c, '/' | '.' | '~' | '_' | '*'))).trim_end_matches('/').contains('/')
}

/// What is secret in `text`, as it stands there and as a program would read it.
fn secrets_in(text: &str) -> Vec<String> {
    let mut secrets: Vec<String> = Vec::new();
    let mut add = |secret: &str| {
        let secret = secret.trim_matches(['"', '\'', '`', '\\']);
        if secret.chars().count() > 3 {
            secrets.push(secret.to_string());
            secrets.extend([shell_words::without_escapes(secret)].into_iter().chain(shell_words::percent_decoded(secret)).filter(|other| other != secret));
        }
    };
    let parts: Vec<&str> = if text.contains("PRIVATE KEY") { vec![text] } else { text.lines().collect() };
    for part in parts {
        for finding in scan(part) {
            let secret = &part[finding.range];
            match finding.kind {
                SecretKind::PrivateKey => secret.split_whitespace().for_each(&mut add),
                SecretKind::NamedSecret if is_surely_a_path(secret) => {}
                _ => add(secret),
            }
        }
        if part.contains(" -u") || part.contains("--") {
            let words: Vec<&str> = part.split_whitespace().collect();
            for two in words.windows(2).filter(|two| SECRET_OPTIONS.contains(&two[0]) && !two[1].starts_with(['-', '$']) && !is_surely_a_path(two[1])) {
                match two[0] {
                    "-u" | "--user" => two[1].split_once(':').into_iter().for_each(|(_, secret)| add(secret)),
                    _ => add(two[1]),
                }
            }
        }
    }
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    secrets.dedup();
    secrets
}

/// `PASSWORD_FILE=secrets/prod.yml` names a file, and `TOKEN=ab/cd1` none.
fn is_surely_a_path(value: &str) -> bool {
    let value = value.trim_matches(['"', '\'']);
    let has_an_ending = value.rsplit_once('.').is_some_and(|(name, ending)| !name.is_empty() && (1..=5).contains(&ending.len()) && ending.chars().all(|c| c.is_ascii_alphabetic()));
    value.contains('/') && (value.starts_with(['/', '.', '~']) || has_an_ending) && !value.contains(['=', '+', '@', ':'])
}

fn blanked(text: &str, secrets: &[String]) -> String {
    secrets.iter().fold(text.to_string(), |text, secret| if text.contains(secret.as_str()) { text.replace(secret.as_str(), MASK) } else { text })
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
