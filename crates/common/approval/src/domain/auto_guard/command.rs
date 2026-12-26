//! What a shell command does to the files it names: read as the shell reads it, one simple command
//! after the other.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::domain::auto_skip::Refusal;
use crate::domain::grantable::{expand_braces_checked, nested_shell_scripts, scan_shell_segments, skip_command_wrappers, ShellToken};

use super::places::{Ground, Kind};
use super::script::{self, Heredoc};
use super::{lasting, unreadable};

const MAX_DEPTH: usize = 4;
/// How many values one word is followed through (`for f in a b c`, `{a,b}`).
const MAX_VALUES: usize = 256;
/// How long all of them together may get (`A=$A$A; A=$A$A; ...`).
const MAX_LENGTH: usize = 64 * 1024;

/// Programs that never show or change what is in the files they name.
const NAMES_ONLY: &[&str] = &[
    "ls", "eza", "exa", "stat", "test", "[", "[[", "echo", "printf", "file", "du", "df", "wc", "basename", "dirname", "realpath", "readlink", "tree", "which", "type",
    "command", "true", "false", ":", "exit", "return", "set", "unset", "wait", "sleep", "date", "pwd", "kill", "mkdir", "shasum", "md5sum", "sha1sum", "sha256sum", "sha512sum",
    "md5", "cksum", "export", "declare", "local", "readonly", "alias", "man", "id", "uname", "hostname", "ps", "lsof", "touch",
];

/// Programs that print what is in the files they name, or give it to the next one.
const READERS: &[&str] = &[
    "cat", "head", "tail", "less", "more", "bat", "batcat", "nl", "diff", "cmp", "sort", "uniq", "cut", "tr", "awk", "gawk", "sed", "gsed", "jq", "yq", "xxd", "od", "hexdump", "strings",
    "base64", "rev", "tac", "paste", "column", "fold", "source", ".", "comm", "join", "view", "delta", "colordiff", "openssl", "ssh-keygen", "ssh-add",
];

/// Programs that look for text: what comes first is no file.
const SEARCHES: &[&str] = &["grep", "egrep", "fgrep", "rg", "ag", "ack", "kael-grep", "jev-grep"];

/// Programs that change each file they name.
const CHANGERS: &[&str] = &[
    "tee", "truncate", "shred", "chmod", "chown", "chgrp", "chattr", "setfacl", "patch", "vi", "vim", "nvim", "nano", "emacs", "ed", "ex", "code", "sponge",
];

const DELETES: &[&str] = &["rm", "unlink", "rmdir", "shred", "trash", "srm"];
const COPIES: &[&str] = &["cp", "gcp", "install", "scp", "rsync", "ln", "mv", "gmv", "ditto"];
const PACKS: &[&str] = &["tar", "gtar", "bsdtar", "zip", "7z"];
const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "ash", "mksh", "fish"];

/// Programs that run the code they are given as text, and the flags it comes with.
const RUN_CODE: &[(&str, &[&str])] = &[
    ("python", &["-c"]), ("node", &["-e", "-p", "--eval", "--print", "-pe"]), ("deno", &["eval"]), ("bun", &["-e", "--eval"]), ("ruby", &["-e"]), ("perl", &["-e", "-E", "-ne", "-pe", "-pi", "-ie", "-i"]),
    ("php", &["-r"]), ("osascript", &["-e"]), ("lua", &["-e"]), ("rscript", &["-e"]), ("powershell", &["-c", "-command"]), ("pwsh", &["-c", "-command"]),
];

/// Words in such code that say it changes files.
const CODE_CHANGES: &[&str] = &[
    "write", "'w", "\"w", "'a'", "\"a\"", "append", "unlink", "remove", "rename", "copy", "move", "truncate", "chmod", "rmtree", "rmsync", "symlink", "system", "exec", "spawn", "popen", "subprocess", "-i",
];

/// Flags and variables that give a program the login it works with; it doesn't show it.
const LOGIN_FLAGS: &[&str] = &["-i", "-F", "--kubeconfig", "--config", "--userconfig", "--identity", "--key"];
const LOGIN_USERS: &[&str] = &["ssh", "scp", "sftp", "rsync", "kubectl", "helm", "k9s", "kustomize", "docker", "npm", "pnpm", "yarn", "npx", "terraform", "ansible", "ansible-playbook"];
const LOGIN_VARIABLES: &[&str] = &["KUBECONFIG", "DOCKER_CONFIG", "AWS_SHARED_CREDENTIALS_FILE", "AWS_CONFIG_FILE", "NPM_CONFIG_USERCONFIG", "GNUPGHOME", "GOOGLE_APPLICATION_CREDENTIALS", "GIT_SSH", "HOME"];

/// Words of the shell's own before a command.
const KEYWORDS: &[&str] = &["if", "then", "else", "elif", "do", "while", "until", "!", "{", "coproc", "time"];
/// Programs that run the command after them, besides those of [`skip_command_wrappers`].
const RUNNERS: &[&str] = &["doas", "stdbuf", "ionice", "setsid", "caffeinate", "npx", "bunx", "pnpx", "dotenv", "unbuffer", "chronic"];
const RUNNER_PAIRS: &[(&str, &[&str])] = &[
    ("pnpm", &["exec", "dlx"]), ("yarn", &["exec", "dlx"]), ("npm", &["exec", "x"]), ("bun", &["x"]), ("uv", &["run"]), ("poetry", &["run"]), ("bundle", &["exec"]), ("mise", &["exec", "x"]), ("direnv", &["exec"]),
];

/// Why auto mode skips `command`, run in `folder`.
pub(super) fn refuses(command: &str, folder: &Path, ground: &Ground<'_>) -> Option<Refusal> {
    Walk { ground, folder: folder.to_path_buf(), values: HashMap::new(), depth: 0 }.script(command)
}

struct Walk<'a, 'g> {
    ground: &'a Ground<'g>,
    /// The folder the shell is in by now.
    folder: PathBuf,
    /// The variables the command set itself, with every value each can have.
    values: HashMap<String, Vec<String>>,
    depth: usize,
}

/// One simple command as the program sees it.
pub(super) struct Simple {
    /// The program without its folder, in lower case.
    pub program: String,
    pub args: Vec<String>,
}

impl Simple {
    pub fn has(&self, flags: &[&str]) -> bool {
        self.args.iter().any(|arg| flags.iter().any(|flag| arg == flag || arg.strip_prefix(flag).is_some_and(|rest| flag.starts_with("--") && rest.starts_with('='))))
    }

    /// Whether a one-letter flag is there, by itself or among others (`-rf`).
    pub fn letter(&self, letter: char) -> bool {
        self.args.iter().take_while(|arg| *arg != "--").any(|arg| arg.starts_with('-') && !arg.starts_with("--") && arg.contains(letter))
    }

    /// The words that are no flags.
    pub fn operands(&self) -> Vec<&str> {
        let mut only = false;
        self.args.iter().map(String::as_str).filter(|arg| {
            let first = *arg == "--" && !only;
            only |= first;
            !first && (only || !arg.starts_with('-') || *arg == "-")
        }).collect()
    }
}

impl Walk<'_, '_> {
    fn script(&mut self, command: &str) -> Option<Refusal> {
        if self.depth > MAX_DEPTH {
            return Some(unreadable());
        }
        let read = script::read(command);
        let mut results = Vec::new();
        for inner in &read.substitutions {
            if let Some(refusal) = self.nested(inner) {
                return Some(refusal);
            }
            results.push(self.result_of(inner));
        }
        let segments = scan_shell_segments(&read.text);
        let mut before: Vec<String> = Vec::new();
        for (at, segment) in segments.iter().enumerate() {
            let next = segments.get(at + 1).and_then(|next| next.first());
            if let Some(refusal) = self.segment(segment, next, &results, &read.heredocs, &before, &read.text) {
                return Some(refusal);
            }
            before = segment.iter().skip(1).map(|token| token.unescaped.clone()).filter(|word| !word.starts_with('-')).collect();
        }
        None
    }

    /// A script inside this one: what it sets and where it goes stays there.
    fn nested(&self, script: &str) -> Option<Refusal> {
        Walk { ground: self.ground, folder: self.folder.clone(), values: self.values.clone(), depth: self.depth + 1 }.script(script)
    }

    /// What a substitution prints, where that is known without running it.
    fn result_of(&self, inner: &str) -> Option<String> {
        let words: Vec<&str> = inner.split_whitespace().collect();
        match words.as_slice() {
            ["mktemp", ..] => Some(self.ground.places.temp.join("mktemp").to_string_lossy().into_owned()),
            ["pwd", ..] => Some(self.folder.to_string_lossy().into_owned()),
            ["git", "rev-parse", "--show-toplevel"] => Some(self.ground.places.project.to_string_lossy().into_owned()),
            ["echo", one] if !one.contains(['$', '`', '*', '\'', '"']) => Some((*one).to_string()),
            _ => None,
        }
    }

    /// Every word a token can become, with variables, substitutions and braces filled in.
    fn words(&self, token: &str, results: &[Option<String>]) -> Option<Vec<String>> {
        let mut filled = token.to_string();
        for (n, result) in results.iter().enumerate() {
            if let Some(result) = result {
                filled = filled.replace(&script::substitution_mark(n), result);
            }
        }
        let mut all = vec![filled];
        for _ in 0..4 {
            let next: Vec<String> = all.iter().flat_map(|word| self.with_variable(word)).take(MAX_VALUES).collect();
            if next == all {
                break;
            }
            if next.iter().map(String::len).sum::<usize>() > MAX_LENGTH {
                return None;
            }
            all = next;
        }
        let mut out = Vec::new();
        for word in all {
            let (words, overflowed) = expand_braces_checked(&word);
            if overflowed || out.len() + words.len() > MAX_VALUES * 2 {
                return None;
            }
            out.extend(words);
        }
        Some(out)
    }

    /// `word` with its first known variable filled in, once for each value.
    fn with_variable(&self, word: &str) -> Vec<String> {
        for (at, _) in word.match_indices('$') {
            let rest = &word[at + 1..];
            let (name, after) = match rest.strip_prefix('{') {
                Some(inner) => {
                    let len = inner.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').count();
                    let Some(close) = inner.find('}') else { continue };
                    (&inner[..len], &inner[close + 1..])
                }
                None => {
                    let len = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').count();
                    (&rest[..len], &rest[len..])
                }
            };
            let values = match name {
                "TMPDIR" | "TEMP" if !self.values.contains_key(name) => vec![self.ground.places.temp.to_string_lossy().into_owned()],
                "PWD" => vec![self.folder.to_string_lossy().into_owned()],
                "HOME" if !self.values.contains_key(name) => vec![self.ground.home().to_string_lossy().into_owned()],
                name => match self.values.get(name) {
                    Some(values) => values.clone(),
                    None => continue,
                },
            };
            return values.iter().map(|value| format!("{}{value}{after}", &word[..at])).collect();
        }
        vec![word.to_string()]
    }

    /// One simple command with its redirections. In `2>` the number belongs to the arrow, and what
    /// `>|` writes stands at the start of `next`.
    fn segment(&mut self, segment: &[ShellToken], next: Option<&ShellToken>, results: &[Option<String>], heredocs: &[Heredoc], before: &[String], whole: &str) -> Option<Refusal> {
        for inner in nested_shell_scripts(segment) {
            let filled = self.words_joined(&inner, results);
            if let Some(refusal) = self.nested(&filled) {
                return Some(refusal);
            }
        }
        let mut tokens: Vec<&ShellToken> = Vec::new();
        let (mut writes, mut reads, mut given): (Vec<String>, Vec<String>, Vec<&Heredoc>) = (Vec::new(), Vec::new(), Vec::new());
        let mut i = 0;
        while let Some(token) = segment.get(i) {
            let redirects = !token.quoted && matches!(token.unescaped.as_str(), ">" | ">>" | "<" | "<<");
            if !redirects {
                tokens.push(token);
                i += 1;
                continue;
            }
            if tokens.last().is_some_and(|last| !last.quoted && last.unescaped.chars().all(|c| c.is_ascii_digit())) && tokens.len() > 1 {
                tokens.pop();
            }
            let target = segment.get(i + 1).or(next.filter(|_| i + 1 == segment.len()));
            if let Some(target) = target {
                if let Some(heredoc) = heredocs.iter().enumerate().find(|(n, _)| target.unescaped == script::heredoc_mark(*n)).map(|(_, h)| h) {
                    given.push(heredoc);
                } else {
                    let Some(words) = self.words(&target.unescaped, results) else { return Some(unreadable()) };
                    if token.unescaped.starts_with('>') { writes.extend(words) } else { reads.extend(words) }
                }
            }
            i += 2;
        }
        for word in &writes {
            if let Some(refusal) = self.changes(word) {
                return Some(refusal);
            }
        }
        for word in &reads {
            if let Some(refusal) = self.shows(word) {
                return Some(refusal);
            }
        }
        for heredoc in given.iter().filter(|heredoc| !heredoc.literal) {
            for inner in script::read(&heredoc.text).substitutions {
                if let Some(refusal) = self.nested(&inner) {
                    return Some(refusal);
                }
            }
        }
        let owned: Vec<ShellToken> = tokens.into_iter().cloned().collect();
        self.simple(&owned, results, &given, before, whole)
    }

    fn words_joined(&self, text: &str, results: &[Option<String>]) -> String {
        let mut filled = text.to_string();
        for (n, result) in results.iter().enumerate() {
            filled = filled.replace(&script::substitution_mark(n), result.as_deref().unwrap_or("$unknown"));
        }
        filled
    }

    /// One simple command without its redirections. A variable set in front of it is only for it.
    fn simple(&mut self, segment: &[ShellToken], results: &[Option<String>], given: &[&Heredoc], before: &[String], whole: &str) -> Option<Refusal> {
        let mut segment = segment;
        while segment.first().is_some_and(|token| !token.quoted && KEYWORDS.contains(&token.unescaped.as_str())) {
            segment = &segment[1..];
        }
        if let [keyword, name, rest @ ..] = segment {
            if !keyword.quoted && matches!(keyword.unescaped.as_str(), "for" | "select") {
                let values = rest.iter().skip(1).filter_map(|token| self.words(&token.unescaped, results)).flatten().take(MAX_VALUES).collect();
                self.values.insert(name.unescaped.clone(), values);
                return None;
            }
        }
        let command = skip_command_wrappers(segment);
        let assigned: Vec<(String, Vec<String>)> = segment[..segment.len() - command.len()].iter().filter_map(|token| {
            let (name, value) = token.unescaped.split_once('=')?;
            Some((name.trim_start_matches('-').to_string(), self.words(value, results)?))
        }).collect();
        let Some(first) = command.first() else {
            self.values.extend(assigned);
            return None;
        };
        let mut words: Vec<String> = Vec::new();
        for token in command {
            let Some(more) = self.words(&token.unescaped, results) else { return Some(unreadable()) };
            words.extend(more);
        }
        if matches!(first.unescaped.as_str(), "export" | "declare" | "local" | "readonly" | "typeset") {
            for token in &command[1..] {
                if let Some((name, value)) = token.unescaped.split_once('=') {
                    let Some(values) = self.words(value, results) else { return Some(unreadable()) };
                    self.values.insert(name.to_string(), values);
                }
            }
            return None;
        }
        if let Some(refusal) = self.runs(words, first, given, before, whole) {
            return Some(refusal);
        }
        let program = program_of(&first.unescaped);
        let harmless = NAMES_ONLY.contains(&program.as_str()) || SHELLS.contains(&program.as_str());
        assigned.iter().filter(|(name, _)| !harmless && !LOGIN_VARIABLES.contains(&name.as_str())).flat_map(|(_, values)| values).find_map(|value| self.shows(value))
    }

    /// Judge `words`, a program and its arguments. `xargs` gets what the command before it named, or
    /// something in the folder. A program Kael doesn't know changes a file when a flag says so, and
    /// otherwise reads it.
    fn runs(&mut self, words: Vec<String>, first: &ShellToken, given: &[&Heredoc], before: &[String], whole: &str) -> Option<Refusal> {
        let words = past_runners(words);
        let (program, args) = words.split_first()?;
        let simple = Simple { program: program_of(program), args: args.to_vec() };
        let name = simple.program.as_str();
        if matches!(name, "cd" | "pushd") {
            let to = simple.args.iter().find(|arg| !arg.starts_with('-') || *arg == "-").cloned();
            self.folder = match to {
                None => self.ground.home().to_path_buf(),
                Some(to) if to == "-" => self.ground.places.project.clone(),
                Some(to) => self.ground.resolve(&to, &self.folder).map(|dir| self.ground.places.disk.0.real_path(&dir).unwrap_or(dir)).unwrap_or_else(|| self.folder.clone()),
            };
            return None;
        }
        if name == "xargs" || name == "parallel" {
            let inner = after_flags(&simple.args, &["-n", "-I", "-P", "-L", "-s", "-d", "-a", "-E", "-J", "-R", "-j"]);
            let mut words = inner.to_vec();
            if words.is_empty() {
                return None;
            }
            let given_paths: Vec<String> = before.iter().filter(|word| self.ground.resolve(word, &self.folder).is_some()).cloned().collect();
            words.extend(if given_paths.is_empty() { vec!["./x".to_string()] } else { given_paths });
            return self.runs(words, first, given, &[], whole);
        }
        if name == "find" || name == "fd" || name == "fdfind" {
            return self.find(&simple, first, whole);
        }
        let with_input: String = std::iter::once(whole).chain(given.iter().map(|heredoc| heredoc.text.as_str())).collect::<Vec<_>>().join("\n");
        if let Some(refusal) = lasting::refuses(&simple, &with_input, self.depth, |path| self.ground.resolve(path, &self.folder).is_some_and(|path| self.ground.deletes(&path, true).is_none() && !self.ground.in_project(&path))) {
            return Some(refusal);
        }
        if DELETES.contains(&name) {
            return self.deletes(&simple);
        }
        let sh = SHELLS.contains(&name);
        if sh && simple.operands().is_empty() {
            if let Some(refusal) = given.iter().find_map(|heredoc| self.nested(&heredoc.text)) {
                return Some(refusal);
            }
        }
        if let Some((_, flags)) = RUN_CODE.iter().find(|(program, _)| name == *program || (name.starts_with(program) && name[program.len()..].chars().all(|c| c.is_ascii_digit() || c == '.'))) {
            let inline = simple.args.windows(2).filter(|pair| flags.contains(&pair[0].as_str())).map(|pair| pair[1].as_str());
            let code: Vec<&str> = inline.chain(given.iter().map(|heredoc| heredoc.text.as_str())).collect();
            let in_place = simple.program == "perl" && simple.args.iter().any(|arg| arg.starts_with("-i") || arg.starts_with("-pi") || arg.starts_with("-ni"));
            if let Some(refusal) = code.iter().find_map(|code| self.code(code)) {
                return Some(refusal);
            }
            let rest: Vec<String> = simple.args.iter().filter(|arg| !code.contains(&arg.as_str())).cloned().collect();
            return self.files(&rest, in_place);
        }
        if name == "git" {
            return self.git(&simple);
        }
        if NAMES_ONLY.contains(&name) {
            return if name == "touch" { simple.operands().iter().find_map(|file| self.changes(file)) } else { None };
        }
        if SEARCHES.contains(&name) {
            let pattern_given = simple.args.iter().any(|arg| arg.starts_with("-e") || arg.starts_with("--regexp") || arg == "--files");
            let files = simple.operands().into_iter().skip(usize::from(!pattern_given)).map(String::from);
            let from_files = simple.args.iter().filter(|arg| arg.starts_with("-f") || arg.starts_with("--file=")).cloned();
            return self.files(&files.chain(from_files).collect::<Vec<_>>(), false);
        }
        if name == "dd" {
            return simple.args.iter().find_map(|arg| match arg.split_once('=') {
                Some(("of", file)) => self.changes(file),
                Some(("if", file)) => self.shows(file),
                _ => None,
            });
        }
        if COPIES.contains(&name) {
            return self.copies(&simple);
        }
        if PACKS.contains(&name) {
            return self.whole_folders(&simple.operands()).or_else(|| self.files(&simple.args, false));
        }
        if CHANGERS.contains(&name) {
            return simple.operands().iter().find_map(|file| self.changes(file));
        }
        let in_place = match name {
            "sed" | "gsed" => simple.letter('i') || simple.has(&["--in-place"]),
            "yq" | "jq" => simple.letter('i') || simple.has(&["--inplace"]),
            "awk" | "gawk" => simple.args.windows(2).any(|pair| pair[0] == "-i" && pair[1] == "inplace"),
            "sort" => simple.args.iter().any(|arg| arg.starts_with("-o") || arg.starts_with("--output")),
            "ssh-keygen" => !simple.letter('l') && !simple.letter('y') && !simple.letter('F'),
            _ if READERS.contains(&name) => false,
            _ => simple.has(&["-w", "-i", "--write", "--fix", "--in-place", "--output", "-o"]),
        };
        if LOGIN_USERS.contains(&name) {
            let others: Vec<String> = simple.args.iter().enumerate().filter(|(at, arg)| {
                let of_flag = *at > 0 && LOGIN_FLAGS.contains(&simple.args[at - 1].as_str());
                !of_flag && !LOGIN_FLAGS.iter().any(|flag| arg.starts_with(flag))
            }).map(|(_, arg)| arg.clone()).collect();
            return self.files(&others, in_place);
        }
        if name == "ssh-add" {
            return None;
        }
        self.files(&simple.args, in_place)
    }

    /// Files a program reads, or changes in place, among `args`: by themselves, or behind a flag.
    fn files(&self, args: &[String], in_place: bool) -> Option<Refusal> {
        args.iter().flat_map(|arg| candidates(arg)).find_map(|file| if in_place { self.changes(file) } else { self.shows(file) })
    }

    /// The path in `word`; `None` for a sentence, whatever it mentions.
    fn path(&self, word: &str) -> Option<PathBuf> {
        let sentence = word.contains(char::is_whitespace) && !word.split_whitespace().next().is_some_and(|start| start.starts_with(['/', '~', '.', '$']) && start.contains('/'));
        if sentence {
            return None;
        }
        self.ground.resolve(word, &self.folder)
    }

    fn shows(&self, word: &str) -> Option<Refusal> {
        let path = self.path(word)?;
        (self.ground.kind(&path) == Some(Kind::Secret)).then(|| self.ground.shows(&path))
    }

    fn changes(&self, word: &str) -> Option<Refusal> {
        let path = self.path(word)?;
        self.ground.kind(&path).map(|_| self.ground.changes(&path))
    }

    /// `cp`, `mv` and the like: each source, and where it goes. Into a folder, a file keeps its name.
    fn copies(&self, simple: &Simple) -> Option<Refusal> {
        let mut operands = simple.operands();
        let into = simple.args.windows(2).find(|pair| pair[0] == "-t" || pair[0] == "--target-directory").map(|pair| pair[1].as_str())
            .or_else(|| simple.args.iter().find_map(|arg| arg.strip_prefix("--target-directory=")));
        let login = |file: &&str| simple.args.windows(2).any(|pair| LOGIN_FLAGS.contains(&pair[0].as_str()) && pair[1] == *file);
        if matches!(simple.program.as_str(), "scp" | "rsync") {
            operands.retain(|file| !login(file));
        }
        let to = match into {
            Some(dir) => {
                operands.retain(|file| *file != dir);
                dir
            }
            None if simple.program == "ln" && operands.len() == 1 => ".",
            None => operands.pop()?,
        };
        let remote = |file: &str| matches!(simple.program.as_str(), "scp" | "rsync") && file.contains(':');
        if !remote(to) {
            if let Some(refusal) = self.changes(to) {
                return Some(refusal);
            }
        }
        for from in operands.into_iter().filter(|file| !remote(file)) {
            if let Some(refusal) = self.shows(from) {
                return Some(refusal);
            }
            if matches!(simple.program.as_str(), "mv" | "gmv") {
                if let Some(refusal) = self.changes(from) {
                    return Some(refusal);
                }
            }
            let name = Path::new(from).file_name().map(|name| Path::new(to).join(name).to_string_lossy().into_owned());
            if let Some(refusal) = name.filter(|_| !remote(to)).and_then(|file| self.changes(&file)) {
                return Some(refusal);
            }
            if simple.program != "ln" {
                if let Some(refusal) = self.whole_folders(&[from]) {
                    return Some(refusal);
                }
            }
        }
        None
    }

    fn whole_folders(&self, folders: &[&str]) -> Option<Refusal> {
        folders.iter().filter_map(|folder| self.path(folder)).find(|folder| self.ground.holds_a_secret(folder)).map(|folder| self.ground.shows(&folder))
    }

    fn deletes(&self, simple: &Simple) -> Option<Refusal> {
        let all_in_it = simple.letter('r') || simple.letter('R') || simple.has(&["--recursive"]);
        for operand in simple.operands() {
            let unknown = script::is_unknown(operand) || operand.contains('$');
            if unknown && all_in_it && operand.starts_with(['$', '\u{2}']) {
                return Some(lasting::unknown_folder());
            }
            let Some(path) = self.path(operand) else { continue };
            if let Some(refusal) = self.ground.deletes(&path, all_in_it) {
                return Some(refusal);
            }
            if let Some(refusal) = self.ground.kind(&path).map(|_| self.ground.changes(&path)) {
                return Some(refusal);
            }
        }
        None
    }

    /// `find`: what it deletes, writes or runs. A deletion takes what it finds in its folders, and the
    /// project's own files are git's or `/undo`'s.
    fn find(&mut self, simple: &Simple, first: &ShellToken, whole: &str) -> Option<Refusal> {
        let roots: Vec<String> = simple.args.iter().take_while(|arg| !arg.starts_with(['-', '(', '!'])).cloned().collect();
        let roots = if roots.is_empty() || simple.program != "find" { vec![".".to_string()] } else { roots };
        if simple.has(&["-delete"]) {
            let found: Vec<String> = roots.iter().map(|root| format!("{root}/x")).collect();
            if let Some(refusal) = found.iter().filter_map(|file| self.path(file)).find_map(|file| self.ground.deletes(&file, false)) {
                return Some(refusal);
            }
        }
        if let Some(at) = simple.args.iter().position(|arg| matches!(arg.as_str(), "-fprint" | "-fprint0" | "-fprintf" | "-fls")) {
            if let Some(refusal) = simple.args.get(at + 1).and_then(|file| self.changes(file)) {
                return Some(refusal);
            }
        }
        let run = simple.args.iter().position(|arg| matches!(arg.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir" | "-x" | "-X" | "--exec" | "--exec-batch"))?;
        let inner: Vec<String> = simple.args[run + 1..].iter().take_while(|arg| !matches!(arg.as_str(), ";" | "+")).cloned().collect();
        roots.iter().find_map(|root| {
            let mut words: Vec<String> = inner.iter().map(|word| word.replace("{}", &format!("{root}/x"))).collect();
            if !inner.iter().any(|word| word.contains("{}")) {
                words.push(format!("{root}/x"));
            }
            self.runs(words, first, &[], &[], whole)
        })
    }

    /// Code given as text: which files it names, and whether it changes any.
    fn code(&self, code: &str) -> Option<Refusal> {
        let changes = CODE_CHANGES.iter().any(|word| code.contains(word));
        code.split(|c: char| c.is_whitespace() || matches!(c, '\'' | '"' | '`' | '(' | ')' | ',' | ';' | '[' | ']' | '{' | '}' | '<' | '>' | '=' | '|'))
            .filter(|word| word.contains(['.', '~']) && word.len() > 1)
            .find_map(|word| self.shows(word).or_else(|| changes.then(|| self.changes(word)).flatten()))
    }

    fn git(&self, simple: &Simple) -> Option<Refusal> {
        let (sub, args) = lasting::git_subcommand(&simple.args)?;
        match sub {
            "config" => lasting::git_config(args),
            "diff" if args.iter().any(|arg| arg == "--no-index") => self.files(args, false),
            "hash-object" => self.files(args, false),
            "worktree" | "rm" | "clean" | "add" | "checkout" | "restore" => None,
            _ => args.iter().find_map(|arg| arg.strip_prefix("--output=")).and_then(|file| self.changes(file)),
        }
    }
}

fn program_of(word: &str) -> String {
    let name = word.rsplit(['/', '\\']).next().unwrap_or(word).to_ascii_lowercase();
    name.strip_suffix(".exe").map(String::from).unwrap_or(name)
}

/// The arguments after a program's own flags, some of which take a word.
fn after_flags<'a>(args: &'a [String], with_word: &[&str]) -> &'a [String] {
    let mut i = 0;
    while let Some(arg) = args.get(i).filter(|arg| arg.starts_with('-')) {
        i += if with_word.contains(&arg.as_str()) { 2 } else { 1 };
        if arg == "--" {
            break;
        }
    }
    args.get(i..).unwrap_or_default()
}

/// `npx vercel --prod`: the program that `npx` runs.
fn past_runners(mut words: Vec<String>) -> Vec<String> {
    for _ in 0..4 {
        let Some(first) = words.first().map(|word| program_of(word)) else { break };
        let skip = if RUNNERS.contains(&first.as_str()) {
            1
        } else if RUNNER_PAIRS.iter().any(|(program, subs)| first == *program && words.get(1).is_some_and(|sub| subs.contains(&sub.as_str()))) {
            2
        } else {
            break;
        };
        let rest = after_flags(&words[skip..], &["-p", "--package", "-n", "-c", "-o", "-e", "-f"]).to_vec();
        if rest.is_empty() {
            break;
        }
        words = rest;
    }
    words
}

/// Where a word can hold a path: all of it, after `=`, behind a flag's letter or an `@`.
fn candidates(word: &str) -> Vec<&str> {
    let mut out = vec![word];
    if let Some((_, value)) = word.split_once('=') {
        out.push(value);
        out.extend(value.split(':').filter(|part| !part.is_empty()));
    }
    if let Some(at) = word.find('@') {
        out.push(&word[at + 1..]);
    }
    if let Some(rest) = word.strip_prefix('-').filter(|word| !word.starts_with('-')) {
        if let Some(at) = rest.find(['/', '~', '.', '$']) {
            out.push(&rest[at..]);
        }
    }
    if word.contains(':') {
        out.extend(word.split(':').filter(|part| part.starts_with(['/', '~', '.', '$'])));
    }
    out
}
