//! Which paths stand in a command line or another text that a tool was given, and which files a
//! printed result says it is of.

use std::collections::HashMap;

use super::files_seen::{join, ANY_PATH};

const QUOTES: [char; 3] = ['"', '\'', '`'];
/// What a command has right beside a path: `--file=a.rs`, `sort<a.rs`, `{a.rs,b.rs}`,
/// `HEAD:a.rs`.
const MARKS: [char; 9] = ['=', '<', '>', '|', '&', ';', '{', ',', ':'];
const FILE_ADDRESS: &str = "file://";

/// Where `text` may name a path that does not stand there as a word of its own, which is all that
/// the privacy rules look at: in quotes (`read({path:"a.rs"})`), beside a mark, in the address of a
/// file, and behind the escapes of a program that wrote it.
pub fn hidden_paths(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    add_hidden(text, &mut found);
    if text.contains('\\') {
        let text = without_escapes(text);
        found.extend(text.lines().map(String::from));
        add_hidden(&text, &mut found);
    }
    found
}

fn add_hidden(text: &str, found: &mut Vec<String>) {
    for line in text.lines() {
        for quoted in line.split(QUOTES) {
            let is_whole = quoted.len() == line.len();
            let named = quoted.split(MARKS).filter(|named| named.len() < quoted.len());
            let pieces = Some(quoted).filter(|_| !is_whole).into_iter().chain(named).map(without_code);
            found.extend(pieces.filter(|piece| !piece.is_empty()).map(String::from));
        }
    }
    found.extend(text.split(FILE_ADDRESS).skip(1).map(|rest| {
        let path = rest.split(|c: char| c.is_whitespace() || QUOTES.contains(&c) || matches!(c, ')' | '>')).next().unwrap_or_default();
        let path = path.strip_prefix("localhost").unwrap_or(path);
        percent_decoded(path).unwrap_or_else(|| path.to_string())
    }));
}

/// `piece` without the words of a program that were cut at its ends: `).env(` between two texts in
/// quotes is a call and no file `.env`.
fn without_code(piece: &str) -> &str {
    let piece = piece.trim();
    let first = piece.split_whitespace().next().filter(|word| word.starts_with([')', ']', '}']));
    let piece = piece[first.map_or(0, str::len)..].trim_start();
    let last = piece.split_whitespace().next_back().filter(|word| word.ends_with(['(', '[']));
    piece[..piece.len() - last.map_or(0, str::len)].trim_end().trim_end_matches(['\\', '}'])
}

/// `text` as it was before a program wrote it inside quotes.
fn without_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('\\') {
        out.push_str(before);
        let sign = after.strip_prefix('u').and_then(|hex| Some((char::from_u32(u32::from_str_radix(hex.get(..4)?, 16).ok()?)?, &hex[4..])));
        rest = if let Some((sign, rest)) = sign {
            out.push(sign);
            rest
        } else if let Some(rest) = after.strip_prefix(['n', 'r', 't']) {
            out.push('\n');
            rest
        } else {
            after
        };
    }
    out + rest
}

pub fn percent_decoded(name: &str) -> Option<String> {
    let mut out = Vec::with_capacity(name.len());
    let mut bytes = name.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let hex = [bytes.next()?, bytes.next()?];
        out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
    }
    String::from_utf8(out).ok()
}

/// What a command line does, as far as it can be told without running it.
#[derive(Debug, Default)]
pub struct Shell {
    /// Its text, without the plain words that it only prints.
    pub said: String,
    /// Every word as the shell passes it on, also as seen from the folder it is in by then.
    pub named: Vec<String>,
    /// Words that only the shell knows, as patterns, each with its command.
    pub untold: Vec<(String, String)>,
    /// The folders it was in.
    pub folders: Vec<String>,
    values: HashMap<String, Vec<String>>,
}

/// In a word that is read: any path, any name, any one character, and the parts of `{a,b}`.
const PATH: char = '\u{1}';
const NAME: char = '\u{2}';
const ONE: char = '\u{3}';
const OPEN: char = '\u{4}';
const COMMA: char = '\u{5}';
const CLOSE: char = '\u{6}';

/// A command that prints or changes no text of the files it is given. What it is given that can't
/// be told is no reason to hold back what the chat says.
const TELLS_NOTHING: &[&str] = &[
    "[", "[[", "alias", "apt", "apt-get", "basename", "brew", "cargo", "cd", "chmod", "chown", "command", "curl", "date", "declare", "df", "dirname", "docker", "du", "echo", "exit", "export", "false", "gh", "hash", "jobs", "kill", "let",
    "local", "ls", "lsof", "make", "mkdir", "mktemp", "npm", "npx", "pip", "pip3", "pkill", "pnpm", "popd", "printf", "ps", "pushd", "pwd", "read", "readonly", "realpath", "return", "rm", "rmdir", "rustc", "rustup", "seq", "set",
    "shift", "sleep", "stat", "test", "touch", "trap", "true", "type", "ulimit", "umask", "unset", "wait", "wc", "which", "yarn",
];
/// What git shows of files; its other commands print none of their text.
const GIT_SHOWS: &[&str] = &["show", "diff", "log", "blame", "grep", "cat-file", "stash", "archive", "format-patch"];
/// Words in front of the command that runs.
const BEFORE: &[&str] = &["then", "do", "else", "if", "elif", "while", "until", "!", "sudo", "env", "time", "nohup", "nice", "exec", "builtin", "command", "stdbuf", "timeout", "xargs"];
/// So many readings of one word are followed; one with more can be any path.
const MOST_READINGS: usize = 16;
/// How much of a command is kept to say which one it was.
const COMMAND_KEPT: usize = 200;
/// How deep a command inside a command is followed.
const DEEPEST: usize = 6;

#[derive(Default, Clone)]
struct Word {
    /// Each way to read it.
    readings: Vec<String>,
    is_open: bool,
    /// A file whose text goes into the command.
    is_input: bool,
}

impl Word {
    fn push(&mut self, c: char) {
        self.open();
        self.readings.iter_mut().for_each(|reading| reading.push(c));
    }

    fn open(&mut self) {
        self.is_open = true;
        if self.readings.is_empty() {
            self.readings.push(String::new());
        }
    }

    fn push_any_of(&mut self, values: &[String]) {
        self.open();
        self.readings = self.readings.iter().flat_map(|reading| values.iter().map(move |value| format!("{reading}{value}"))).collect();
        if self.readings.len() > MOST_READINGS {
            self.readings = vec![PATH.to_string()];
        }
    }
}

impl Shell {
    /// `folders` are where it runs, when that is not the project's own.
    pub fn run(text: &str, folders: &[String]) -> Self {
        let mut shell = Self { folders: folders.to_vec(), ..Self::default() };
        if shell.folders.is_empty() {
            shell.folders.push(String::new());
        }
        shell.read(text, 0);
        shell.folders.retain(|folder| !folder.is_empty());
        shell
    }

    fn read(&mut self, text: &str, depth: usize) {
        if depth > DEEPEST {
            self.untold.push((ANY_PATH.into(), text.into()));
            return;
        }
        let chars: Vec<char> = text.chars().collect();
        let (mut words, mut word, mut from, mut at) = (Vec::<Word>::new(), Word::default(), 0, 0);
        let mut inputs: Vec<String> = Vec::new();
        while at < chars.len() {
            let c = chars[at];
            at += 1;
            match c {
                '\\' => match chars.get(at) {
                    Some('\n') => at += 1,
                    Some(next) => {
                        word.push(*next);
                        at += 1;
                    }
                    None => {}
                },
                '\'' => {
                    word.open();
                    while let Some(next) = chars.get(at).filter(|c| **c != '\'') {
                        word.push(*next);
                        at += 1;
                    }
                    at += 1;
                }
                '"' => {
                    word.open();
                    while let Some(next) = chars.get(at).copied().filter(|c| *c != '"') {
                        at += 1;
                        match next {
                            '\\' => {
                                if let Some(kept) = chars.get(at) {
                                    word.push(*kept);
                                    at += 1;
                                }
                            }
                            '$' | '`' => at = self.expand(&chars, at - 1, &mut word, depth),
                            next => word.push(next),
                        }
                    }
                    at += 1;
                }
                '$' | '`' => at = self.expand(&chars, at - 1, &mut word, depth),
                ' ' | '\t' | '\r' => take(&mut word, &mut words),
                '#' if !word.is_open => at += chars[at..].iter().take_while(|c| **c != '\n').count(),
                '<' if chars.get(at) == Some(&'<') && chars.get(at + 1) != Some(&'<') => {
                    take(&mut word, &mut words);
                    at += 1 + usize::from(chars.get(at + 1) == Some(&'-'));
                    let end: String = chars[at..].iter().skip_while(|c| **c == ' ').take_while(|c| !c.is_whitespace() && !matches!(c, ';' | '|' | '&' | '>' | ')')).collect();
                    at += chars[at..].iter().take_while(|c| **c == ' ').count() + end.chars().count();
                    inputs.push(end.chars().filter(|c| !matches!(c, '\'' | '"' | '\\')).collect());
                }
                '<' | '>' => {
                    if word.readings.iter().all(|w| w.chars().all(|c| c.is_ascii_digit())) {
                        word = Word::default();
                    }
                    take(&mut word, &mut words);
                    at += chars[at..].iter().take_while(|c| matches!(c, '<' | '>' | '&' | '|')).count();
                    word.is_input = c == '<';
                }
                '&' if chars.get(at) == Some(&'>') => {}
                '\n' | ';' | '|' | '&' | '(' | ')' => {
                    take(&mut word, &mut words);
                    self.command(&std::mem::take(&mut words), &chars[from..at - 1]);
                    from = at;
                    if c == '\n' {
                        for end in std::mem::take(&mut inputs) {
                            let rest: String = chars[at..].iter().collect();
                            let body: String = rest.split_inclusive('\n').take_while(|line| line.trim() != end).collect();
                            at += body.chars().count();
                            at += chars[at..].iter().take_while(|c| **c != '\n').count();
                            self.say(&body);
                        }
                        from = at.min(chars.len());
                    }
                }
                '*' => word.push(NAME),
                '?' => word.push(ONE),
                '[' => match chars[at..].iter().take(40).position(|c| *c == ']' || c.is_whitespace()).filter(|end| chars[at + end] == ']' && word.is_open) {
                    Some(end) => {
                        word.push(ONE);
                        at += end + 1;
                    }
                    None => word.push('['),
                },
                '{' if chars.get(at).is_some_and(|c| !c.is_whitespace()) => word.push(OPEN),
                ',' if word.readings.iter().any(|w| w.contains(OPEN)) => word.push(COMMA),
                '}' if word.readings.iter().any(|w| w.contains(OPEN)) => word.push(CLOSE),
                c => word.push(c),
            }
        }
        take(&mut word, &mut words);
        self.command(&words, &chars[from.min(chars.len())..]);
    }

    /// What stands at `at` in the place of a text only the shell has, `$NAME` or `$(command)`.
    /// Gives back where it ends.
    fn expand(&mut self, chars: &[char], at: usize, word: &mut Word, depth: usize) -> usize {
        let end_of = |from: usize, open: char, close: char| {
            let mut depth = 1;
            chars[from..].iter().position(|c| {
                depth += i32::from(*c == open && open != close) - i32::from(*c == close);
                depth == 0
            }).map_or(chars.len(), |end| from + end)
        };
        let text = |from: usize, to: usize| chars[from.min(to)..to].iter().collect::<String>();
        let (inner, end) = match (chars[at], chars.get(at + 1)) {
            ('`', _) => {
                let end = end_of(at + 1, '`', '`');
                (text(at + 1, end), end + 1)
            }
            (_, Some('(')) if chars.get(at + 2) == Some(&'(') => {
                word.push('0');
                return (end_of(at + 2, '(', ')') + 1).min(chars.len());
            }
            (_, Some('(')) => {
                let end = end_of(at + 2, '(', ')');
                (text(at + 2, end), end + 1)
            }
            (_, Some('{')) => {
                let end = end_of(at + 2, '{', '}');
                let name: String = chars[at + 2..end].iter().take_while(|c| c.is_alphanumeric() || **c == '_').collect();
                word.push_any_of(&if name.is_empty() { vec!["0".into()] } else { self.value(&name) });
                return (end + 1).min(chars.len());
            }
            (_, Some(c)) if c.is_alphabetic() || *c == '_' => {
                let name: String = chars[at + 1..].iter().take_while(|c| c.is_alphanumeric() || **c == '_').collect();
                word.push_any_of(&self.value(&name));
                return at + 1 + name.chars().count();
            }
            (_, Some(c)) if c.is_ascii_digit() || matches!(c, '@' | '*') => {
                word.push(PATH);
                return at + 2;
            }
            (_, Some('?' | '$' | '!' | '#' | '-')) => {
                word.push('0');
                return at + 2;
            }
            _ => {
                word.push('$');
                return at + 1;
            }
        };
        match inner.trim() {
            "pwd" | "git rev-parse --show-toplevel" => word.push('.'),
            _ => {
                let folders = self.folders.clone();
                self.read(&inner, depth + 1);
                self.folders = folders;
                word.push(PATH);
            }
        }
        end.min(chars.len())
    }

    fn value(&self, name: &str) -> Vec<String> {
        match (self.values.get(name), name) {
            (Some(values), _) => values.clone(),
            (None, "PWD") => vec![".".into()],
            (None, "HOME") => vec!["~".into()],
            (None, "TMPDIR") => vec!["/tmp".into()],
            (None, "RANDOM" | "LINENO" | "SECONDS" | "USER") => vec!["0".into()],
            (None, _) => vec![PATH.to_string()],
        }
    }

    fn say(&mut self, text: &str) {
        self.said.push_str(text);
        self.said.push('\n');
    }

    fn command(&mut self, words: &[Word], text: &[char]) {
        let text: String = text.iter().collect();
        let words: Vec<(Vec<String>, bool)> = words.iter().map(|word| (word.readings.iter().flat_map(|reading| choices(reading)).collect(), word.is_input)).collect();
        let by: String = text.trim_start().chars().take(COMMAND_KEPT).collect();
        let first = |at: usize| words.get(at).and_then(|(readings, _)| readings.first()).map_or("", String::as_str);
        let mut at = 0;
        let mut feeds_names = false;
        while at < words.len() {
            let word = first(at);
            if let Some((name, _)) = word.split_once('=').filter(|(name, _)| !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')) {
                let values = words[at].0.iter().filter_map(|word| Some(word.split_once('=')?.1.to_string())).collect();
                self.set(name, values);
            } else if !BEFORE.contains(&word) && !(at > 0 && (word.starts_with('-') || word.starts_with(|c: char| c.is_ascii_digit()))) {
                break;
            }
            feeds_names |= word == "xargs";
            at += 1;
        }
        let name = first(at).rsplit('/').next().unwrap_or_default().to_string();
        let given = &words[(at + 1).min(words.len())..];
        match name.as_str() {
            "for" | "select" => {
                let values: Vec<String> = given.iter().skip(2).flat_map(|(readings, _)| readings.clone()).collect();
                self.set(first(at + 1), if values.is_empty() { vec![PATH.to_string()] } else { values });
            }
            "read" | "mapfile" | "readarray" => given.iter().flat_map(|(readings, _)| readings).filter(|word| !word.starts_with('-')).for_each(|word| self.set(word, vec![PATH.to_string()])),
            "export" | "local" | "declare" | "readonly" => {
                for (readings, _) in given {
                    if let Some((name, _)) = readings.first().and_then(|word| word.split_once('=')) {
                        self.set(name, readings.iter().filter_map(|word| Some(word.split_once('=')?.1.to_string())).collect());
                    }
                }
            }
            _ => {}
        }
        let is_said = matches!(name.as_str(), "echo" | "printf") && !feeds_names;
        match is_said {
            true => text.split_whitespace().filter(|word| word.contains(['/', '.'])).for_each(|word| self.say(word)),
            false => self.say(&text),
        }
        let subcommand = given.iter().filter_map(|(readings, _)| readings.first()).find(|word| !word.starts_with('-')).map_or("", String::as_str);
        let is_quiet = TELLS_NOTHING.contains(&name.as_str()) || (name == "git" && !GIT_SHOWS.contains(&subcommand)) || name.is_empty() || matches!(name.as_str(), "for" | "select" | "case" | "in" | "function");
        for (readings, is_input) in &words {
            for reading in readings.iter().flat_map(|reading| [reading.as_str()].into_iter().chain(reading.split(['=', ':']).skip(1))) {
                self.word(reading, !is_quiet || *is_input, is_said, &by);
            }
        }
        if name == "find" {
            self.found(given, &by);
        } else if (feeds_names && !is_quiet) || leaves_out_the_names(&name, given) {
            self.untold.push((ANY_PATH.into(), by.clone()));
        }
        if matches!(name.as_str(), "cd" | "pushd") {
            self.enter(&given.iter().flat_map(|(readings, _)| readings).filter(|word| !word.starts_with('-')).cloned().collect::<Vec<_>>());
        } else if name == "git" {
            let at = given.iter().position(|(readings, _)| readings.first().is_some_and(|word| word == "-C"));
            let folders: Vec<String> = at.and_then(|at| given.get(at + 1)).map(|(readings, _)| readings.clone()).unwrap_or_default();
            let named: Vec<&String> = given.iter().flat_map(|(readings, _)| readings).collect();
            for (folder, word) in folders.iter().flat_map(|folder| named.iter().map(move |word| (folder, word))) {
                self.word(&join(folder, word), !is_quiet, false, &by);
            }
        }
    }

    fn set(&mut self, name: &str, values: Vec<String>) {
        let known = self.values.entry(name.to_string()).or_default();
        known.extend(values);
        known.dedup();
        if known.len() > MOST_READINGS {
            *known = vec![PATH.to_string()];
        }
    }

    fn enter(&mut self, folders: &[String]) {
        if folders.is_empty() || folders.iter().any(|folder| folder == "-") {
            return;
        }
        let entered: Vec<String> = self.folders.iter().flat_map(|from| folders.iter().map(move |folder| join(from, folder))).collect();
        for folder in entered {
            if !self.folders.contains(&folder) {
                self.folders.push(folder);
            }
        }
        if self.folders.len() > MOST_READINGS {
            self.folders = vec![PATH.to_string()];
        }
    }

    /// One word of a command, seen from every folder the command can be in.
    fn word(&mut self, word: &str, is_read: bool, is_said: bool, by: &str) {
        let is_plain = |text: &str| !text.contains([PATH, NAME, ONE]);
        for folder in self.folders.clone() {
            let path = join(&folder, word);
            let looks_like_one = word.contains(['/', '.', PATH, NAME, ONE]);
            if is_plain(&path) {
                if !is_said || looks_like_one {
                    self.named.push(path);
                }
            } else if is_read && (looks_like_one || is_plain(word) && !word.starts_with('-') && word != by.split_whitespace().next().unwrap_or_default()) {
                self.untold.push((pattern(&path), by.to_string()));
            }
        }
    }

    /// `find` with a command for each file names none of them: any one below its folders with a
    /// name that it looks for.
    fn found(&mut self, given: &[(Vec<String>, bool)], text: &str) {
        let words: Vec<&str> = given.iter().filter_map(|(readings, _)| readings.first()).map(String::as_str).collect();
        if !words.iter().any(|word| word.starts_with("-exec") || word.starts_with("-ok")) {
            return;
        }
        let below: Vec<&str> = words.iter().copied().take_while(|word| !word.starts_with(['-', '(', '!'])).collect();
        let names: Vec<String> = words.windows(2).filter(|two| matches!(two[0], "-name" | "-iname")).map(|two| two[1].replace('*', &NAME.to_string()).replace('?', &ONE.to_string())).collect();
        for folder in if below.is_empty() { vec!["."] } else { below } {
            let any = join(folder, &PATH.to_string());
            for name in if names.is_empty() { vec![String::new()] } else { names.clone() } {
                let path = if name.is_empty() { any.clone() } else { format!("{any}/{name}") };
                for from in self.folders.clone() {
                    self.untold.push((pattern(&join(&from, &path)), text.to_string()));
                }
            }
        }
    }
}

/// Whether a search is told not to say which file a line is of.
fn leaves_out_the_names(name: &str, given: &[(Vec<String>, bool)]) -> bool {
    let short = match name {
        "grep" | "egrep" | "fgrep" => 'h',
        "rg" => 'I',
        _ => return false,
    };
    given.iter().flat_map(|(readings, _)| readings).any(|word| word == "--no-filename" || (word.starts_with('-') && !word.starts_with("--") && word.contains(short)))
}

fn take(word: &mut Word, words: &mut Vec<Word>) {
    let word = std::mem::take(word);
    if word.is_open {
        words.push(word);
    }
}

/// `path` as a privacy rule writes one. Going up from a folder that can't be told leads anywhere.
fn pattern(path: &str) -> String {
    match path.contains("/..") {
        true => ANY_PATH.into(),
        false => path.replace(PATH, ANY_PATH).replace(NAME, "*").replace(ONE, "?"),
    }
}

/// `a{b,c}` as `ab` and `ac`.
fn choices(word: &str) -> Vec<String> {
    let Some((close, open)) = word.find(CLOSE).and_then(|close| Some((close, word[..close].rfind(OPEN)?))) else {
        return vec![word.replace(OPEN, "{").replace(COMMA, ",").replace(CLOSE, "}")];
    };
    let (before, inside, after) = (&word[..open], &word[open + 1..close], &word[close + 1..]);
    if !inside.contains(COMMA) {
        return choices(&format!("{before}{{{inside}}}{after}"));
    }
    let all: Vec<String> = inside.split(COMMA).flat_map(|one| choices(&format!("{before}{one}{after}"))).collect();
    if all.len() > MOST_READINGS { vec![PATH.to_string()] } else { all }
}

/// The files that a printed text says it is of: `path:12:` and `path:` of a search, the head of a
/// diff, a file's name above its numbered lines or its text, and a `file://` address.
pub fn sources(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut add = |path: &str| {
        let path = path.trim().trim_matches(['"', '\'', '`']);
        if !path.is_empty() && path != "/dev/null" && found.last().is_none_or(|last| last != path) {
            found.push(path.to_string());
        }
    };
    let mut above = "";
    for line in text.lines() {
        let line = line.trim_end();
        if let Some(both) = line.strip_prefix("diff --git ") {
            both.split(" b/").flat_map(|path| [path, path.trim_start_matches("a/")]).for_each(&mut add);
        } else if let Some(path) = ["+++ ", "--- ", "rename from ", "rename to ", "copy from "].iter().find_map(|start| line.strip_prefix(start)) {
            let path = path.split('\t').next().unwrap_or_default();
            [path, path.trim_start_matches(['a', 'b']).trim_start_matches('/')].into_iter().for_each(&mut add);
        } else if let Some(path) = line.strip_prefix("==> ").and_then(|path| path.strip_suffix(" <==")) {
            add(path);
        } else if line.starts_with(|c: char| c.is_ascii_digit()) && line.trim_start_matches(|c: char| c.is_ascii_digit()).starts_with([':', '-']) {
            add(above);
        }
        above = if line.starts_with(|c: char| c.is_ascii_digit()) { above } else { line };
        let of_line = line.match_indices(':').take(2).map(|(at, _)| (&line[..at], &line[at + 1..])).find(|(path, rest)| path.contains(['/', '.']) && !path.contains("://") && !rest.starts_with("//"));
        if let Some((path, rest)) = of_line {
            let has_a_number = rest.starts_with(|c: char| c.is_ascii_digit());
            if has_a_number || !path.contains(char::is_whitespace) {
                add(path);
            } else if let Some(last) = path.split_whitespace().next_back() {
                add(last);
            }
        }
        line.split(FILE_ADDRESS).skip(1).for_each(|_| hidden_paths(line).iter().for_each(|path| add(path)));
    }
    found
}

#[cfg(test)]
#[path = "shell_words_tests.rs"]
mod tests;
