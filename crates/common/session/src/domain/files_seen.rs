//! Which files a turn's tools had to do with, as far as the chat says: what the privacy rules go
//! by when the turn is passed on, for its answer can have what was in them.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashSet};

use kael_shared::domain::redact::{redact, MASK};
use kael_shared::domain::secrets::{scan, SecretKind};

use super::shell::{Shell, Told, Unknown};
use super::shell_words;

/// Stands for any path in [`FilesSeen::untold`].
pub const ANY_PATH: &str = "**";
/// So many are kept for a turn. With more, any file may be among them.
const MOST: usize = 20_000;
/// The same of paths that nobody can tell.
const MOST_UNTOLD: usize = 2_000;
/// A longer text in quotes is no path.
const LONGEST_PATH: usize = 1024;
/// The same for one with a space in it, in a program.
const LONGEST_NAME: usize = 200;
/// So many of the files that a result names are compared with what its command left open.
const MOST_SOURCES: usize = 500;
/// How much of a command says which one it was.
const COMMAND_SHOWN: usize = 80;

/// What a command names before a secret: `--password x`.
const SECRET_OPTIONS: &[&str] = &["--password", "--passwd", "--pass", "--token", "--secret", "--api-key", "--apikey", "--access-key", "--secret-key", "--auth-token", "--client-secret", "--passphrase", "--key", "--user", "-u"];
/// The same in one letter, of the programs that have it.
const SHORT_SECRET_OPTIONS: &[(&str, &[&str])] = &[("docker login", &["-p"]), ("podman login", &["-p"]), ("sshpass", &["-p"]), ("redis-cli", &["-a"]), ("http", &["-a"]), ("https", &["-a"]), ("zip", &["-P"]), ("unzip", &["-P"]), ("openssl", &["-k", "-K", "-pass"]), ("aws configure", &["aws_secret_access_key", "aws_session_token"])];
/// Names without a `/` or a `.` that an exported list keeps: another word can be a password.
const PLAIN_NAMES: &[&str] = &["Brewfile", "credentials", "Dockerfile", "Gemfile", "hosts", "Jenkinsfile", "Justfile", "LICENSE", "Makefile", "passwd", "Procfile", "Rakefile", "secrets", "shadow", "Vagrantfile"];
/// So many secrets are looked for inside other words; the rest only as words of their own.
const MOST_SECRETS_INSIDE: usize = 64;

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
        self.open.iter().any(|unknown| matches!(unknown.told, Told::Lines | Told::Several))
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

    /// Names each path that begins in `project` in full too.
    pub fn also_from(&mut self, project: &str) {
        let in_full: Vec<String> = self.named().filter(|path| path.contains(['/', '.'])).map(|path| join(project, path)).collect();
        in_full.iter().for_each(|path| self.name(path));
        let untold: Vec<(String, String)> = self.untold().filter(|(path, _)| *path != ANY_PATH).map(|(path, by)| (join(project, path), by.to_string())).collect();
        untold.iter().for_each(|(path, by)| self.cannot_tell(path, by));
    }

    /// Leaves out what is too much to save, and says so.
    pub fn keep_the_most(&mut self) {
        if self.named.len() > MOST {
            self.named = std::mem::take(&mut self.named).into_iter().take(MOST).collect();
            self.cannot_tell(ANY_PATH, "(there were more than Kael keeps of a turn)");
        }
        if self.untold.len() > MOST_UNTOLD {
            self.untold.clear();
            self.cannot_tell(ANY_PATH, "(there were more than Kael keeps of a turn)");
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
        let secrets = Secrets::of(text);
        self.without_secrets(text, |files| {
            files.words(&ran.said);
            files.paths_in(&ran.written, is_a_path);
            files.paths_in(&ran.programs, |word| word.contains(['/', '.']));
            shell_words::hidden_paths(&ran.programs).iter().filter(|path| path.contains('/') && path.contains(' ') && path.len() < LONGEST_NAME && !path.contains(['(', ')', '\\'])).for_each(|path| files.name(path));
            ran.named.iter().for_each(|path| files.name(path));
            now.iter().for_each(|unknown| files.cannot_tell(&unknown.path, &unknown.by));
        });
        let mut open: Vec<Unknown> = open.into_iter().map(|unknown| Unknown { path: secrets.blanked(&unknown.path), by: secrets.blanked(&unknown.by), told: unknown.told }).collect();
        open.sort_by(|a, b| (&a.path, a.told as u8).cmp(&(&b.path, b.told as u8)));
        open.dedup_by(|a, b| a.path == b.path && a.told == b.told);
        Ran { folders: ran.folders, open }
    }

    /// A command that `program` puts together itself.
    pub fn open_command(&self, program: &str) -> Unknown {
        Unknown { path: ANY_PATH.into(), by: Secrets::of(program).blanked(program), told: Told::Program }
    }

    /// What a tool printed after it `ran`, and the files that `text` says it is of.
    pub fn result(&mut self, text: &str, sources: &[String], ran: &Ran) {
        for path in sources {
            let path = redact(path);
            ran.folders.iter().for_each(|folder| self.name(&join(folder, &path)));
            self.name(&path);
        }
        let from_folders = ran.folders.iter().flat_map(|folder| sources.iter().take(MOST_SOURCES).map(move |path| join(folder, path)));
        let sources: Vec<String> = sources.iter().take(MOST_SOURCES).cloned().chain(from_folders).collect();
        let (left, settled): (Vec<&Unknown>, Vec<&Unknown>) = ran.open.iter().partition(|open| open.stays_open(text, &sources));
        let is_settled = |open: &Unknown| matches!(open.told, Told::Search | Told::Several) && settled.iter().any(|other| other.by == open.by && other.told == open.told);
        for open in left.into_iter().filter(|open| !is_settled(open)) {
            self.cannot_tell(&open.path, &open.by);
        }
    }

    /// Adds what `add` finds in `text`, with what is secret in it blanked.
    fn without_secrets(&mut self, text: &str, add: impl FnOnce(&mut Self)) {
        let secrets = Secrets::of(text);
        if secrets.all.is_empty() {
            return add(self);
        }
        let mut found = Self::default();
        add(&mut found);
        for name in found.named() {
            let blanked = secrets.blanked(name);
            if !secrets.has_a_piece(name) && !blanked.replace(MASK, "").is_empty() {
                self.name(&blanked);
            } else if looks_like_a_path_too(name) {
                self.cannot_tell(ANY_PATH, "(one of them looks like a password)");
            }
        }
        found.untold().for_each(|(path, by)| self.cannot_tell(&secrets.blanked(path), &secrets.blanked(by)));
    }

    /// What is left for a copy that goes to someone else: what looks like a file. Another word may
    /// be a password that nothing says is one.
    pub fn leave_out_what_may_be_secret(&mut self) {
        let is_old = self.kept == Kept::WithSecrets;
        self.kept = if is_old { Kept::Whole } else { self.kept };
        let is_plain_name = |word: &str| looks_like_a_path(word) || PLAIN_NAMES.contains(&word) || word.starts_with("id_") && word.len() < 20 && looks_like_a_path(&format!("./{word}"));
        let may_be_one: HashSet<String> = self.named.iter().filter(|word| !is_plain_name(word)).cloned().collect();
        let in_a_folder = |path: &str| path.rsplit_once('/').filter(|(_, name)| may_be_one.contains(*name)).map(|(folder, _)| format!("{folder}/"));
        self.named = std::mem::take(&mut self.named).into_iter().map(|path| in_a_folder(&path).unwrap_or(path)).collect();
        let (left, out): (BTreeSet<String>, BTreeSet<String>) = std::mem::take(&mut self.named).into_iter().partition(|word| is_plain_name(word));
        let was_a_path = |word: &String| word.contains(['/', '.']) && (is_old || !word.contains("://") && pieces_of(word).any(|piece| looks_like_a_path(piece) && !left.contains(piece)));
        let is_shorter = out.iter().any(was_a_path);
        self.named = left;
        for (path, by) in std::mem::take(&mut self.untold) {
            let path = if looks_like_a_path(&path) || path.chars().all(|c| matches!(c, '*' | '/')) { path } else { ANY_PATH.to_string() };
            let program = by.split_whitespace().find(|word| !word.contains('=')).unwrap_or_default();
            self.cannot_tell(&path, program);
        }
        if is_shorter {
            self.cannot_tell(ANY_PATH, "(an exported copy leaves them out)");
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

/// The parts of a text between the signs that stand in no path.
fn pieces_of(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '/' | '.' | '-' | '_' | '~' | '*')))
}

/// A word that no scan takes for a secret, and that names a place.
fn looks_like_a_path(word: &str) -> bool {
    word.contains(['/', '.']) && !word.contains(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '(' | ')' | ';' | '&' | '|' | ',' | '<' | '>' | '%' | '!' | '#' | '\\')) && !word.contains(['=', '@', ':', '+']) && redact(word) == word && !word.split(['/', '.']).any(|name| name.len() > 20 && name.contains(|c: char| c.is_ascii_digit()) && name.contains(char::is_alphabetic))
}

/// `keys/token1` after `--secret` can be a password and a file.
fn looks_like_a_path_too(word: &str) -> bool {
    word.contains('/') && !word.starts_with('/') && !word.ends_with('/') && word.split('/').all(|name| !name.is_empty() && name.len() < 16 && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')))
}

/// What is secret in a text, as it stands there and as a program would read it.
#[derive(Default)]
struct Secrets {
    /// The longest first.
    all: Vec<String>,
    words: HashSet<String>,
    pieces: HashSet<String>,
}

impl Secrets {
    fn of(text: &str) -> Self {
        let all = secrets_in(text);
        let words: HashSet<String> = all.iter().cloned().collect();
        let pieces = all.iter().flat_map(|secret| secret.split(BESIDE_A_SECRET)).filter(|piece| piece.chars().count() > 2).map(String::from).collect();
        Self { all, words, pieces }
    }

    fn inside(&self) -> impl Iterator<Item = &String> {
        self.all.iter().take(MOST_SECRETS_INSIDE)
    }

    /// Whether `name` is a secret, or a part that it was cut into.
    fn has_a_piece(&self, name: &str) -> bool {
        name.chars().count() > 2 && (self.words.contains(name) || self.pieces.contains(name) || self.inside().any(|secret| secret.contains(name)))
    }

    fn blanked(&self, text: &str) -> String {
        let text = self.inside().fold(text.to_string(), |text, secret| if text.contains(secret.as_str()) { text.replace(secret.as_str(), MASK) } else { text });
        match self.all.len() > MOST_SECRETS_INSIDE {
            true => text.split_inclusive(BESIDE_A_SECRET).map(|piece| {
                let word = piece.trim_end_matches(BESIDE_A_SECRET);
                if self.words.contains(word) { Cow::Owned(format!("{MASK}{}", &piece[word.len()..])) } else { Cow::Borrowed(piece) }
            }).collect(),
            false => text,
        }
    }
}

/// What can stand beside a secret in a word.
const BESIDE_A_SECRET: [char; 10] = ['=', ':', '@', ',', '"', '\'', '`', '/', ';', ' '];

fn secrets_in(text: &str) -> Vec<String> {
    let mut secrets: Vec<String> = Vec::new();
    let mut add = |secret: &str| {
        let secret = secret.trim_matches(['"', '\'', '`', '\\', ',']);
        if secret.chars().count() > 3 {
            secrets.push(secret.to_string());
            secrets.extend([shell_words::without_escapes(secret)].into_iter().chain(shell_words::percent_decoded(secret)).filter(|other| other != secret));
            secrets.extend(secret.split_once(['$', '*', '?']).map(|(known, _)| known.to_string()).filter(|known| known.chars().count() > 3));
        }
    };
    let parts: Vec<&str> = if text.contains("PRIVATE KEY") { vec![text] } else { text.lines().collect() };
    for part in parts {
        for finding in scan(part) {
            let secret = &part[finding.range.clone()];
            match finding.kind {
                SecretKind::PrivateKey => secret.split_whitespace().for_each(&mut add),
                SecretKind::NamedSecret if is_surely_a_path(secret) || says_it_is_a_file(&part[..finding.range.start]) => {}
                _ => add(secret),
            }
        }
        beside_a_name(part).for_each(&mut add);
        if part.contains(" -") || part.contains("aws configure") {
            let words: Vec<&str> = part.split_whitespace().collect();
            let short: Vec<&str> = SHORT_SECRET_OPTIONS.iter().filter(|(program, _)| part.contains(program)).flat_map(|(_, options)| options.iter().copied()).collect();
            let of_a_login = |word: &str| word.split_once(':').map(|(_, secret)| secret.to_string());
            for two in words.windows(2).filter(|two| (SECRET_OPTIONS.contains(&two[0]) || short.contains(&two[0])) && !two[1].starts_with(['-', '$']) && !is_surely_a_path(two[1])) {
                match two[0] {
                    "-u" | "--user" => of_a_login(two[1]).iter().for_each(|secret| add(secret)),
                    _ => {
                        add(two[1]);
                        of_a_login(two[1]).iter().for_each(|secret| add(secret));
                    }
                }
            }
            let is_of_mysql = words.iter().any(|program| program.ends_with("mysql") || program.ends_with("mysqldump"));
            for word in words.iter().filter(|word| word.starts_with('-')) {
                let login = ["--user=", "-u"].iter().find_map(|option| word.strip_prefix(option)).filter(|login| login.len() > 1);
                login.and_then(of_a_login).iter().for_each(|secret| add(secret));
                if is_of_mysql {
                    word.strip_prefix("-p").into_iter().for_each(&mut add);
                }
            }
        }
    }
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    secrets.dedup();
    secrets
}

/// What stands after `pass=`, in the quotes after `PASSWORD`, and in front of the `@` of an
/// address.
fn beside_a_name(text: &str) -> impl Iterator<Item = &str> {
    let lower = text.to_ascii_lowercase();
    let after = |name: &'static str| lower.match_indices(name).map(|(at, _)| at).take(MOST_SECRETS_INSIDE).collect::<Vec<usize>>().into_iter().filter(|at| !text[..*at].ends_with(|c: char| c.is_alphanumeric())).map(move |at| at + name.len());
    let until = |at: usize, ends: fn(char) -> bool| &text[at..text[at..].find(ends).map_or(text.len(), |end| at + end)];
    let values = ["pass=", "pw=", "pwd=", "passwd=", "password=", "passphrase="].into_iter().flat_map(after).map(|at| until(at, |c| c.is_whitespace() || matches!(c, '&' | ';' | '"' | '\'')));
    let quoted = ["password '", "password \"", "identified by '", "identified by \""].into_iter().flat_map(after).map(|at| until(at, |c| matches!(c, '"' | '\'')));
    let logins = ["://"].into_iter().flat_map(|sign| lower.match_indices(sign).map(|(at, _)| at + sign.len()).take(MOST_SECRETS_INSIDE).collect::<Vec<usize>>());
    let logins = logins.filter_map(|at| until(at, |c| c.is_whitespace() || matches!(c, '/' | '"' | '\'')).rsplit_once('@')).map(|(login, _)| login.split_once(':').map_or(login, |(_, secret)| secret)).filter(|login| *login != "git");
    let found: Vec<&str> = values.filter(|value| !value.starts_with(['$', '/', '~', '.'])).chain(quoted).chain(logins).collect();
    found.into_iter()
}

/// Whether `before` ends with a name like `TOKEN_FILE=`.
fn says_it_is_a_file(before: &str) -> bool {
    let name = before.trim_end_matches(['=', ':', ' ', '"', '\'']).rsplit(char::is_whitespace).next().unwrap_or_default().to_ascii_lowercase();
    ["_file", "_path", "_dir", "file", "path"].iter().any(|end| name.ends_with(end))
}

/// `PASSWORD_FILE=secrets/prod.yml` names a file, and `TOKEN=ab/cd1` none.
fn is_surely_a_path(value: &str) -> bool {
    let value = value.trim_matches(['"', '\'']);
    let has_an_ending = value.rsplit_once('.').is_some_and(|(name, ending)| !name.is_empty() && (1..=5).contains(&ending.len()) && ending.chars().all(|c| c.is_ascii_alphabetic()));
    value.contains('/') && (value.starts_with(['/', '.', '~']) || has_an_ending) && !value.contains(['=', '+', '@', ':'])
}

/// Most words of a command are none: its signs, its numbers and its plain options.
fn can_be_a_path(word: &str) -> bool {
    let has_a_sign = |signs: &[char]| word.contains(signs);
    let has_a_name = word.contains(char::is_alphabetic) || has_a_sign(&['*', '?']) || (has_a_sign(&['/', '.']) && word.contains(char::is_numeric));
    has_a_name && (!word.starts_with('-') || has_a_sign(&['/', '.', '=', '*', '?']))
}

/// What read files that nobody can tell: a command as it was run, or in words.
pub fn shown(by: &str) -> String {
    match by.strip_prefix('(').and_then(|by| by.strip_suffix(')')) {
        Some(words) => words.to_string(),
        None => format!("`{by}`"),
    }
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
