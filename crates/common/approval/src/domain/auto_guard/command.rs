//! What a shell command does to the files it names: read as the shell reads it, one simple command
//! after the other.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::domain::auto_skip::{Refusal, Why};

use super::places::Ground;
use super::programs::{self, after_flags, program_of, CONVERTS, EDITS_LINES, KEYWORDS, LOGIN_FLAGS, LOGIN_USERS, LOGIN_VARIABLES, NAMES_ONLY, PASSES_ON, POWERSHELLS, RUN_CODE, SEARCHES, SHELLS};
use super::script::{self, Command, Part, Script, Target, Token};
use super::words::{assignment, names_a_login, Known, Printed, Values, LOGIN, MAX_VALUES};
use super::{lasting, unreadable};

/// How many shells inside each other are followed.
const MAX_DEPTH: usize = 6;
/// How many simple commands, and how many files, one call is judged for. No call that somebody
/// wrote comes near it.
const MAX_STEPS: usize = 20_000;

/// Every reason to skip `command`, run in `folder`.
pub(super) fn refusals(command: &str, folder: &Path, ground: &Ground<'_>) -> Vec<Refusal> {
    judged(ground, folder, |walk| {
        walk.script(&script::read(command));
    })
}

/// The same for a command that comes as its words.
pub(super) fn refusals_of_words(words: Vec<String>, folder: &Path, ground: &Ground<'_>) -> Vec<Refusal> {
    judged(ground, folder, |walk| {
        walk.runs(words, &Io::default());
    })
}

pub(super) fn refusals_in_powershell(command: &str, folder: &Path, ground: &Ground<'_>) -> Vec<Refusal> {
    judged(ground, folder, |walk| walk.powershell(command))
}

fn judged(ground: &Ground<'_>, folder: &Path, judge: impl FnOnce(&mut Walk<'_>)) -> Vec<Refusal> {
    let shared = Shared { ground, found: RefCell::default(), left: Cell::new(MAX_STEPS), tags: RefCell::default() };
    judge(&mut Walk { shared: &shared, folder: folder.to_path_buf(), last_folder: folder.to_path_buf(), folders: Vec::new(), lost: false, values: Rc::default(), depth: 0, captured: false, ahead: Vec::new(), there: There::Here });
    shared.found.into_inner()
}

struct Shared<'a> {
    ground: &'a Ground<'a>,
    found: RefCell<Vec<Refusal>>,
    left: Cell<usize>,
    /// The tags that the command made on its way.
    tags: RefCell<Vec<String>>,
}

/// Whose files a command names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum There {
    Here,
    /// On another machine.
    Host,
    /// In a container.
    Container,
}

#[derive(Clone)]
pub(super) struct Walk<'a> {
    shared: &'a Shared<'a>,
    /// The folder the shell is in by now, the one before it, and those `pushd` left.
    pub(super) folder: PathBuf,
    last_folder: PathBuf,
    folders: Vec<PathBuf>,
    /// It went to a folder that only running the command would name.
    pub(super) lost: bool,
    values: Rc<Values>,
    depth: usize,
    /// What it prints goes to another command, not to the model.
    captured: bool,
    /// The variables set in front of the command that is judged.
    ahead: Vec<(String, Vec<String>)>,
    pub(super) there: There,
}

/// What a command prints, where that is known.
#[derive(Debug, Clone, Default)]
pub(super) struct Output {
    text: Option<String>,
    /// The files it lists.
    names: Vec<String>,
    login: bool,
}

impl Output {
    fn named(names: Vec<String>) -> Self {
        Self { names, ..Self::default() }
    }

    fn one(text: String) -> Self {
        Self { names: vec![text.clone()], text: Some(text), login: false }
    }
}

/// What a command is given to read, and where what it prints goes.
#[derive(Debug, Clone, Default)]
pub(super) struct Io {
    given: Option<Output>,
    /// The model sees what it prints.
    seen: bool,
}

impl Io {
    /// For a command this one runs: it prints to the same place, and is given nothing.
    pub fn for_another(&self) -> Self {
        Self { given: None, seen: self.seen }
    }

    pub fn text(&self) -> &str {
        self.given.as_ref().and_then(|given| given.text.as_deref()).unwrap_or_default()
    }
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

    /// The word after one of `flags`, or behind its `=`.
    pub fn value_of(&self, flags: &[&str]) -> Option<&str> {
        self.args.iter().enumerate().find_map(|(at, arg)| {
            let next = || self.args.get(at + 1).map(String::as_str);
            flags.iter().find_map(|flag| if arg == flag { next() } else { arg.strip_prefix(flag).filter(|_| flag.starts_with("--")).and_then(|rest| rest.strip_prefix('=')) })
        })
    }
}

impl<'a> Walk<'a> {
    pub(super) fn ground(&self) -> &'a Ground<'a> {
        self.shared.ground
    }

    /// The home folder that the command set for itself.
    pub(super) fn own_home(&self) -> Option<&str> {
        self.values.get("HOME").and_then(|values| values.first()).map(String::as_str)
    }

    pub(super) fn found(&self, refusal: impl IntoIterator<Item = Refusal>) {
        self.shared.found.borrow_mut().extend(refusal);
    }

    /// Whether there is a step left; the call is refused when there isn't.
    pub(super) fn step(&self) -> bool {
        let left = self.shared.left.get();
        self.shared.left.set(left.saturating_sub(1));
        self.found((left == 1).then(unreadable));
        left > 0
    }

    fn script(&mut self, script: &Script) -> Output {
        if script.too_deep || self.depth > MAX_DEPTH {
            self.found([unreadable()]);
            return Output::default();
        }
        let mut printed = HashMap::new();
        let mut outside = Vec::new();
        let mut last = Output::default();
        for part in &script.parts {
            match part {
                Part::Open => outside.push((self.folder.clone(), self.values.clone(), self.lost)),
                Part::Close => {
                    if let Some((folder, values, lost)) = outside.pop() {
                        (self.folder, self.values, self.lost) = (folder, values, lost);
                    }
                }
                Part::Command(command) => {
                    if !self.step() {
                        return Output::default();
                    }
                    last = self.command(command, script, &mut printed, last);
                }
            }
        }
        last
    }

    /// A shell inside this one: what it sets and where it goes stays there.
    pub(super) fn inside(&self) -> Walk<'a> {
        Walk { depth: self.depth + 1, ..self.clone() }
    }

    pub(super) fn nested(&self, text: &str) -> Output {
        self.inside().script(&script::read(text))
    }

    /// What the substitutions of `tokens` do, and what they print.
    fn substitutions(&self, tokens: &[&Token], script: &Script, printed: &mut HashMap<usize, Printed>) {
        for n in tokens.iter().flat_map(|token| script::marks_in(&token.text)) {
            let Some(inner) = script.substitutions.get(n).filter(|_| self.step()) else { continue };
            let output = Walk { captured: true, ..self.inside() }.script(inner);
            if output.login {
                printed.insert(n, Printed { text: None, names: vec![LOGIN.to_string()] });
            } else if !output.names.is_empty() {
                printed.insert(n, Printed { text: output.text, names: output.names });
            }
        }
    }

    fn words(&self, token: &Token, printed: &HashMap<usize, Printed>) -> Vec<String> {
        let known = Known { ground: self.ground(), folder: &self.folder, values: &self.values, printed };
        known.words(token).unwrap_or_else(|_| {
            self.found([Refusal::new(Why::RunsLater, "names more files than Kael can follow").instead("Write the files out, a few at a time.")]);
            Vec::new()
        })
    }

    /// One simple command. `before` is what the one in front of it printed.
    fn command(&mut self, command: &Command, script: &Script, printed: &mut HashMap<usize, Printed>, before: Output) -> Output {
        let targets = command.redirects.iter().filter_map(|redirect| match &redirect.target {
            Target::File(token) | Target::Text(token) => Some(token),
            Target::Heredoc(_) => None,
        });
        let all: Vec<&Token> = command.tokens.iter().chain(targets).chain(command.arrays.iter().flat_map(|(_, values)| values)).collect();
        if !script.substitutions.is_empty() {
            self.substitutions(&all, script, printed);
        }
        let mut given = command.from_pipe.then_some(before);
        let mut seen = !self.captured && !command.to_pipe;
        for redirect in &command.redirects {
            match &redirect.target {
                Target::File(token) => {
                    for word in self.words(token, printed) {
                        if redirect.writes { self.writes(&word, redirect.appends) } else { self.shows(&word) }
                    }
                    seen &= !redirect.writes || redirect.errors;
                }
                Target::Heredoc(n) => {
                    let Some(heredoc) = script.heredocs.get(*n) else { continue };
                    if !heredoc.literal {
                        for inner in &script::read_body(&heredoc.text).substitutions {
                            Walk { captured: !seen, ..self.inside() }.script(inner);
                        }
                    }
                    given = Some(Output { text: Some(heredoc.text.clone()), names: heredoc.text.split_whitespace().take(MAX_VALUES).map(String::from).collect(), login: false });
                }
                Target::Text(token) => given = Some(Output::one(self.words(token, printed).join(" "))),
            }
        }
        for (name, values) in &command.arrays {
            let values = values.iter().flat_map(|token| self.words(token, printed)).take(MAX_VALUES).collect();
            Rc::make_mut(&mut self.values).insert(name.clone(), values);
        }
        self.simple(&command.tokens, printed, &Io { given, seen })
    }

    /// One simple command without its redirections. A variable set in front of it is only for it.
    fn simple(&mut self, tokens: &[Token], printed: &HashMap<usize, Printed>, io: &Io) -> Output {
        let mut tokens = tokens;
        while tokens.first().is_some_and(|token| !token.quoted && KEYWORDS.contains(&token.text.as_str())) {
            tokens = &tokens[1..];
        }
        if let [keyword, name, rest @ ..] = tokens {
            match keyword.text.as_str() {
                "for" | "select" if !keyword.quoted => {
                    let values = rest.iter().skip(1).flat_map(|token| self.words(token, printed)).take(MAX_VALUES).collect();
                    Rc::make_mut(&mut self.values).insert(name.text.clone(), values);
                    return Output::default();
                }
                "function" if !keyword.quoted => return self.simple(rest, printed, io),
                _ => {}
            }
        }
        let set: Vec<(String, Vec<String>)> = tokens.iter().map_while(|token| {
            let (name, value) = assignment(&token.text)?;
            Some((name.to_string(), self.words(&Token { text: value.to_string(), quoted: true }, printed)))
        }).collect();
        let words: Vec<String> = tokens[set.len()..].iter().flat_map(|token| self.words(token, printed)).collect();
        let Some(first) = words.first() else {
            Rc::make_mut(&mut self.values).extend(set);
            return Output::default();
        };
        if matches!(first.as_str(), "export" | "declare" | "local" | "readonly" | "typeset") {
            for token in &tokens[set.len()..] {
                if let Some((name, value)) = assignment(&token.text) {
                    let values = self.words(&Token { text: value.to_string(), quoted: true }, printed);
                    Rc::make_mut(&mut self.values).insert(name.to_string(), values);
                }
            }
            return Output::default();
        }
        let program = program_of(first);
        let harmless = NAMES_ONLY.contains(&program.as_str()) || SHELLS.contains(&program.as_str());
        for value in set.iter().filter(|(name, _)| !harmless && !LOGIN_VARIABLES.contains(&name.as_str())).flat_map(|(_, values)| values) {
            self.shows(value);
        }
        let before = std::mem::replace(&mut self.ahead, set);
        let output = self.runs(words, io);
        self.ahead = before;
        output
    }

    /// The value of a variable the command itself set.
    fn set_to(&self, name: &str) -> Option<&str> {
        let ahead = self.ahead.iter().rev().find(|(set, _)| set == name).map(|(_, values)| values);
        ahead.or_else(|| self.values.get(name)).and_then(|values| values.first()).map(String::as_str)
    }

    /// Judge `words`, a program and its arguments, and say what it prints.
    pub(super) fn runs(&mut self, words: Vec<String>, io: &Io) -> Output {
        if !self.step() || self.depth > MAX_DEPTH {
            self.found((self.depth > MAX_DEPTH).then(unreadable));
            return Output::default();
        }
        let mut scripts = Vec::new();
        let words = programs::past_runners(words, &mut |script| scripts.push(script.to_string()));
        for script in &scripts {
            self.nested(script);
        }
        let Some((program, args)) = words.split_first() else { return Output::default() };
        let simple = Simple { program: program_of(program), args: args.to_vec() };
        if let Some(output) = self.runs_another(&simple, io) {
            return output;
        }
        let scratch = |path: &str| self.is_scratch(path);
        let set_to = |name: &str| self.set_to(name).map(String::from);
        let tags = self.shared.tags.borrow().clone();
        let around = lasting::Around { given: io.text(), seen: io.seen, set_to: &set_to, tags: &tags, is_scratch: &scratch };
        let refusal = if self.there == There::Here { lasting::refuses(&simple, &around) } else { lasting::refuses_elsewhere(&simple, &around, self.there == There::Container) };
        let shows_a_secret = || lasting::refuses(&simple, &lasting::Around { seen: true, ..around }).is_some_and(|refusal| refusal.why == Why::Secret);
        let login = !io.seen && shows_a_secret();
        self.found(refusal);
        self.shared.tags.borrow_mut().extend(lasting::tag_made(&simple));
        let mut output = self.prints(&simple, io);
        self.found((output.login && io.seen).then(shows_a_login));
        output.login |= login;
        self.touches(&simple, io);
        output
    }

    /// Whether a file is in a temporary folder.
    pub(super) fn is_scratch(&self, path: &str) -> bool {
        self.ground().resolve(path, &self.folder).is_some_and(|path| self.ground().deletes(&path, true).is_none() && !self.ground().in_project(&path))
    }

    /// A program that runs another command, or goes to another folder; `None` for any other.
    fn runs_another(&mut self, simple: &Simple, io: &Io) -> Option<Output> {
        let name = simple.program.as_str();
        match name {
            _ if SHELLS.contains(&name) => {
                let Some((text, rest)) = programs::shell_script(&simple.args) else {
                    return simple.operands().is_empty().then(|| self.nested(io.text()));
                };
                let mut inner = self.inside();
                inner.captured |= !io.seen;
                Rc::make_mut(&mut inner.values).extend(rest.iter().enumerate().take(10).map(|(n, word)| (n.to_string(), vec![word.clone()])));
                for all in ["@", "*"] {
                    Rc::make_mut(&mut inner.values).insert(all.into(), rest.iter().skip(1).take(MAX_VALUES).cloned().collect());
                }
                Some(inner.script(&script::read(text)))
            }
            "eval" => Some(self.nested(&simple.args.join(" "))),
            "trap" => Some(self.nested(simple.operands().first()?)),
            "su" => Some(self.nested(simple.value_of(&["-c", "--command"])?)),
            _ if POWERSHELLS.contains(&name) => {
                let at = simple.args.iter().position(|arg| matches!(arg.to_ascii_lowercase().as_str(), "-c" | "-command"))?;
                self.inside().powershell(&simple.args[at + 1..].join(" "));
                Some(Output::default())
            }
            "ssh" => {
                let rest = after_flags(&simple.args, &["-i", "-p", "-l", "-o", "-F", "-J", "-L", "-R", "-D", "-W", "-b", "-c", "-E", "-e", "-I", "-m", "-O", "-Q", "-S", "-w", "-B"]);
                let words = rest.get(1..)?;
                let by_name = words.first().is_none_or(|first| SHELLS.contains(&program_of(first).as_str()));
                self.elsewhere(&if by_name { words.to_vec() } else { vec!["sh".into(), "-c".into(), words.join(" ")] }, There::Host, HashMap::new(), io)
            }
            "docker" | "podman" | "nerdctl" | "docker-compose" => {
                let at = simple.args.iter().position(|arg| arg == "exec" || (arg == "run" && (name == "docker-compose" || simple.args.first().is_some_and(|sub| sub == "compose"))))?;
                let flags = simple.args.get(at + 1..).unwrap_or_default();
                let set = flags.windows(2).filter(|pair| matches!(pair[0].as_str(), "-e" | "--env")).filter_map(|pair| assignment(&pair[1])).map(|(name, value)| (name.to_string(), vec![value.to_string()])).collect();
                let rest = after_flags(flags, &["-e", "-u", "-w", "-v", "-p", "--env", "--user", "--workdir", "--env-file", "--index", "--entrypoint", "--name"]);
                self.elsewhere(rest.get(1..)?, There::Container, set, io)
            }
            "kubectl" | "oc" if simple.args.iter().any(|arg| arg == "exec") => {
                let at = simple.args.iter().position(|arg| arg == "--")?;
                self.elsewhere(&simple.args[at + 1..], There::Host, HashMap::new(), io)
            }
            "tmux" if simple.args.iter().any(|arg| matches!(arg.as_str(), "new" | "new-session" | "neww" | "new-window" | "splitw" | "split-window")) => {
                let text = simple.args.iter().rev().take_while(|arg| !arg.starts_with('-')).find(|arg| arg.contains(char::is_whitespace))?;
                Some(self.nested(text))
            }
            "xargs" | "parallel" => {
                let holder = simple.value_of(&["-I", "-J"]).or_else(|| simple.args.iter().find_map(|arg| arg.strip_prefix("-I").filter(|word| !word.is_empty())));
                let mut words = after_flags(&simple.args, &["-n", "-I", "-P", "-L", "-s", "-d", "-a", "-E", "-J", "-R", "-j"]).to_vec();
                if words.is_empty() {
                    return Some(Output::default());
                }
                let names = io.given.as_ref().map(|given| given.names.clone()).filter(|names| !names.is_empty()).unwrap_or_else(|| vec!["./x".into()]);
                match holder {
                    Some(holder) => words = words.iter().flat_map(|word| if word.contains(holder) { names.iter().take(MAX_VALUES).map(|name| word.replace(holder, name)).collect() } else { vec![word.clone()] }).collect(),
                    None => words.extend(names),
                }
                Some(self.inside().runs(words, &io.for_another()))
            }
            "find" | "fd" | "fdfind" => {
                self.find(simple, io);
                None
            }
            "cd" | "pushd" | "set-location" => {
                let to = simple.args.iter().find(|arg| !arg.starts_with('-') || *arg == "-").cloned();
                let from = self.folder.clone();
                if name == "pushd" {
                    self.folders.push(from.clone());
                }
                self.lost = to.as_deref().is_some_and(|to| to.starts_with('$') || script::is_unknown(to));
                self.folder = match to.as_deref() {
                    None => self.ground().home().to_path_buf(),
                    Some("-") => self.last_folder.clone(),
                    Some(_) if self.lost => from.clone(),
                    Some(to) => self.ground().resolve(to, &from).map(|dir| self.ground().places.disk.0.real_path(&dir).unwrap_or(dir)).unwrap_or_else(|| from.clone()),
                };
                self.last_folder = from;
                Some(Output::default())
            }
            "popd" => {
                self.folder = self.folders.pop().unwrap_or_else(|| self.ground().places.project.clone());
                self.lost = false;
                Some(Output::default())
            }
            "read" => {
                let names = io.given.as_ref().map(|given| given.names.clone()).filter(|names| !names.is_empty())?;
                for name in simple.operands() {
                    Rc::make_mut(&mut self.values).insert(name.to_string(), names.clone());
                }
                Some(Output::default())
            }
            "echo" | "printf" => {
                let shows = io.seen && simple.args.iter().any(|arg| arg.contains(LOGIN) || names_a_login(arg));
                self.found(shows.then(shows_a_login));
                None
            }
            _ => None,
        }
    }

    /// A command on another machine or in a container, with the variables that are `set` there: what it
    /// is given goes there too.
    fn elsewhere(&self, words: &[String], there: There, set: Values, io: &Io) -> Option<Output> {
        let mut inner = self.inside();
        inner.there = there;
        inner.captured |= !io.seen;
        inner.values = Rc::new(set);
        match (words, there) {
            ([], There::Host) => Some(inner.script(&script::read(io.text()))),
            ([], _) => None,
            _ => Some(inner.runs(words.to_vec(), io)),
        }
    }

    /// PowerShell's own spelling, as far as the shell's rules read it: `\` is part of a path and a
    /// backtick only joins lines.
    fn powershell(&mut self, text: &str) {
        let mut text = text.replace("`\n", " ").replace('\\', "/");
        for home in ["$env:USERPROFILE", "$env:HOME", "$Env:USERPROFILE", "${env:USERPROFILE}"] {
            text = text.replace(home, "$HOME");
        }
        let profile = self.ground().home().join(".profile").to_string_lossy().into_owned();
        Rc::make_mut(&mut self.values).insert("PROFILE".into(), vec![profile]);
        self.script(&script::read(&text));
    }

    /// What `simple` prints, where that is known without running it.
    fn prints(&self, simple: &Simple, io: &Io) -> Output {
        let path = |path: PathBuf| Output::one(path.to_string_lossy().into_owned());
        let args: Vec<&str> = simple.args.iter().map(String::as_str).collect();
        let operands = simple.operands();
        let resolved = |word: Option<&&str>| word.and_then(|word| self.ground().resolve(word, &self.folder));
        match (simple.program.as_str(), args.as_slice()) {
            ("echo" | "printf", _) => {
                let words: Vec<String> = args.iter().skip_while(|arg| matches!(**arg, "-n" | "-e" | "-ne" | "-en" | "--")).map(|arg| arg.replace("\\n", "\n")).collect();
                Output { text: Some(words.join(" ")), login: words.iter().any(|word| word.contains(LOGIN) || names_a_login(word)), names: words }
            }
            ("mktemp", _) => path(self.ground().places.temp.join("mktemp")),
            ("pwd", _) => path(self.folder.clone()),
            ("git", ["rev-parse", "--show-toplevel"]) => path(self.ground().root().to_path_buf()),
            ("git", ["rev-parse", "--git-dir" | "--git-common-dir" | "--absolute-git-dir"]) => path(self.ground().root().join(".git")),
            ("git", ["rev-parse", "--git-path", inner]) => path(self.ground().root().join(".git").join(inner)),
            ("git", ["ls-files", ..]) => Output::named(vec!["./x".into()]),
            ("go", ["env", "GOCACHE" | "GOMODCACHE"]) => path(self.ground().home().join(".cache/go-build")),
            ("dirname", _) => resolved(operands.first()).and_then(|path| path.parent().map(Path::to_path_buf)).map(path).unwrap_or_default(),
            ("basename", _) => operands.first().and_then(|word| Path::new(word).file_name()).map(|name| Output::one(name.to_string_lossy().into_owned())).unwrap_or_default(),
            ("realpath" | "readlink", _) => resolved(operands.last()).map(path).unwrap_or_default(),
            ("find" | "fd" | "fdfind", _) => Output::named(self.finds(simple).files),
            ("ls", _) => Output::named(if operands.is_empty() { vec!["./x".into()] } else { operands.iter().map(|word| word.to_string()).collect() }),
            (name, _) if SEARCHES.contains(&name) && (simple.letter('l') || simple.has(&["--files-with-matches", "--files"])) => {
                let files = searched(simple);
                Output::named(if files.is_empty() { vec!["./x".into()] } else { files })
            }
            (name, _) if io.given.as_ref().is_some_and(|given| given.login) && !PASSES_ON.contains(&name) => {
                let only_names = args.iter().any(|arg| arg.contains("keys") || arg.contains("length"));
                let by_code = RUN_CODE.iter().any(|(program, _)| name.starts_with(program)) && args.iter().any(|arg| arg.contains("stdin"));
                Output { login: (CONVERTS.contains(&name) && !only_names) || by_code, ..Output::default() }
            }
            (name, _) if PASSES_ON.contains(&name) => {
                let files = if name == "cat" || name == "tee" || name == "tac" { operands.len() } else { 0 };
                if files == 0 || name == "tee" { io.given.clone().unwrap_or_default() } else { Output::default() }
            }
            _ => Output::default(),
        }
    }

    /// The files a program reads, less the text that some take first and the logins they only use.
    pub(super) fn read_by(&self, simple: &Simple) -> Vec<String> {
        let name = simple.program.as_str();
        if SEARCHES.contains(&name) {
            let from_files = simple.args.iter().filter(|arg| arg.starts_with("-f") || arg.starts_with("--file=")).cloned();
            return searched(simple).into_iter().chain(from_files).collect();
        }
        if let Some((_, given, with_word)) = EDITS_LINES.iter().find(|(program, ..)| *program == name) {
            let has_text = simple.args.iter().any(|arg| given.contains(&arg.as_str()) || arg.starts_with("--expression=") || matches!(arg.as_str(), "-f" | "--file" | "--from-file"));
            let mut files = Vec::new();
            let mut args = simple.args.iter().filter(|arg| !arg.is_empty());
            let mut text = !has_text;
            while let Some(arg) = args.next() {
                if given.contains(&arg.as_str()) || (with_word.contains(&arg.as_str()) && !matches!(arg.as_str(), "-f" | "--file")) {
                    args.next();
                } else if !arg.starts_with('-') && !std::mem::take(&mut text) {
                    files.push(arg.clone());
                }
            }
            return files;
        }
        if LOGIN_USERS.contains(&name) {
            let is_login = |flag: &str| LOGIN_FLAGS.contains(&flag) && !(name == "curl" && flag == "-F");
            return simple.args.iter().enumerate().filter(|(at, arg)| {
                let of_flag = *at > 0 && is_login(&simple.args[at - 1]);
                !of_flag && !arg.starts_with("IdentityFile=") && !LOGIN_FLAGS.iter().any(|flag| arg.starts_with(flag) && is_login(flag))
            }).map(|(_, arg)| arg.clone()).collect();
        }
        simple.args.clone()
    }
}

fn shows_a_login() -> Refusal {
    Refusal::new(Why::Secret, "would show a password or a login").instead("Use the tool that has the login directly.")
}

/// The files a search looks in: all but its pattern.
pub(super) fn searched(simple: &Simple) -> Vec<String> {
    let mut skip = !simple.args.iter().any(|arg| arg.starts_with("-e") || arg.starts_with("--regexp") || arg == "--files");
    let mut args = simple.args.iter();
    let mut files = Vec::new();
    while let Some(arg) = args.next() {
        if matches!(arg.as_str(), "-e" | "-g" | "--glob" | "-t" | "--type" | "-A" | "-B" | "-C" | "-m" | "--regexp" | "--include" | "--exclude" | "--exclude-dir") {
            args.next();
        } else if matches!(arg.as_str(), "-f" | "--file") {
            files.extend(args.next().cloned());
            skip = false;
        } else if !arg.starts_with('-') && !std::mem::take(&mut skip) {
            files.push(arg.clone());
        }
    }
    files
}
