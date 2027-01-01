//! What a command line does, as far as it can be told without running it: the words that each
//! command gets, and where only the shell knows one, what it can stand for.

use std::borrow::Cow;
use std::collections::HashMap;

use kael_shared::domain::glob_meet::can_be_covered;
use kael_shared::domain::text::strip_ansi;

use super::files_seen::{join, ANY_PATH};
use super::shell_commands::{assigned, Passes, Run};

/// In a word that is read: any path, any name, any one character, and the parts of `{a,b}`.
pub(super) const PATH: char = '\u{1}';
pub(super) const NAME: char = '\u{2}';
pub(super) const ONE: char = '\u{3}';
/// A number, which can be a part of a name: `part$i.txt`.
pub(super) const NUMBER: char = '\u{7}';
const OPEN: char = '\u{4}';
const COMMA: char = '\u{5}';
const CLOSE: char = '\u{6}';

/// So many readings of one word are followed; one with more can be any path.
const MOST_READINGS: usize = 16;
/// So many steps are made to read `{a,b}{c,d}`, and a longer word of a variable can be any path.
const MOST_CHOICES: usize = 128;
const LONGEST_VALUE: usize = 4096;
/// So much is kept of what one value or one file was made of.
const MOST_KEPT: usize = 32;
/// How many words like `then` and `do` can stand before a command.
const MOST_WORDS_BEFORE: usize = 8;
/// How much of a command is kept to say which one it was.
const COMMAND_KEPT: usize = 200;
/// How deep a command inside a command is followed.
pub(super) const DEEPEST: usize = 6;
/// So much text is read for one command line, with what each loop and each `bash -c` in it adds.
const MOST_READ: usize = 2_000_000;
/// What one more command inside a command counts for, beside its length.
const ONE_MORE: usize = 1_000;
/// What gives a number or the name of a version, and no path.
const GIVES_A_NUMBER: &[&str] = &["seq ", "date", "nproc", "uname", "whoami", "hostname", "git merge-base ", "git branch --show-current", "git rev-list ", "git describe", "git symbolic-ref ", "git log -1 --format=%h", "git log -1 --format=%H", "git log -1 --format=%ct", "git stash create"];

/// Whether what a command printed says which files it is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Told {
    /// Nothing does.
    Never,
    /// Each line of a search begins with its file.
    Lines,
    /// A search that says so when there was more than one file.
    Several,
    /// A search that says it in a form of its own.
    Search,
    /// The head of each part of a diff does.
    Diff,
    /// It is a diff, or the text of one file without its name.
    Object,
    /// A program put the command together, and the app can say which one ran.
    Program,
}

/// Files that a command had to do with and did not name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unknown {
    /// What their paths look like, as [`super::files_seen::FilesSeen::untold`] has it.
    pub path: String,
    /// The command.
    pub by: String,
    pub told: Told,
}

impl Unknown {
    /// Whether `source`, which can be written from the top of the disk, is one of its files.
    fn can_be(&self, source: &str) -> bool {
        let from_here = |path: &str| format!("./{}", path.trim_start_matches("./").trim_start_matches('/'));
        let path = from_here(&self.path);
        let ends = source.match_indices('/').skip(1).map(|(at, _)| &source[at..]).filter(|_| source.starts_with('/'));
        std::iter::once(source).chain(ends).any(|source| can_be_covered(&from_here(source), &path))
    }

    /// Whether nobody can tell it still, once the command printed `text`.
    pub fn stays_open(&self, text: &str, sources: &[String]) -> bool {
        let text = text.trim();
        let found_nothing = text.starts_with("No ") && !text.contains('\n') && ["match", "result", "file", "found"].iter().any(|word| text.contains(word));
        let says_nothing = text.is_empty() || found_nothing || text.starts_with("(Bash completed with no output)");
        match self.told {
            Told::Never | Told::Program => true,
            Told::Lines => false,
            Told::Search => !says_nothing && !sources.iter().any(|source| self.can_be(source)),
            Told::Several if self.path == ANY_PATH => !says_nothing && !text.lines().all(|line| is_between(line) || names_its_file(line)),
            Told::Several => !says_nothing && !sources.iter().any(|source| self.can_be(source)),
            Told::Diff => is_cut(text),
            Told::Object => is_cut(text) || !says_nothing && !text.lines().any(is_the_head_of_a_diff) && !["commit ", "tag ", "tree "].iter().any(|start| strip_ansi(text).starts_with(start)),
        }
    }
}

/// What `grep` and a shell print beside the lines of files.
fn is_between(line: &str) -> bool {
    let line = line.trim();
    line.is_empty() || line == "--" || ["grep: ", "rg: ", "exit", "Exit code"].iter().any(|start| line.starts_with(start))
}

/// `src/a.rs:text`, `a.rs:12:text`, `a.rs-12-text`. `db.host: x` is a line of a file, and does not
/// begin with the name of one.
fn names_its_file(line: &str) -> bool {
    line.match_indices([':', '-']).take(8).any(|(at, sign)| {
        let (path, rest) = (&line[..at], &line[at + 1..]);
        let after_number = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        let has_a_number = after_number.len() < rest.len() && after_number.starts_with(sign);
        path.contains(char::is_alphabetic) && !path.contains(['=', ' ', '"', '\'']) && (path.contains('/') && sign == ":" || path.contains(['/', '.']) && has_a_number)
    })
}

fn is_the_head_of_a_diff(line: &str) -> bool {
    strip_ansi(line).starts_with("diff --")
}

/// Whether the app left out a part of a long text and says so there.
fn is_cut(text: &str) -> bool {
    text.contains("Output too large") || text.contains("Output is being written to: ") || text.lines().any(|line| line.contains("truncated") && line.contains(['…', '[', '<']) || line.contains("truncated") && line.contains("..."))
}

/// A command line that was read.
#[derive(Debug, Default)]
pub struct Shell {
    /// Its text, without the plain words that it only prints.
    pub said: String,
    /// The texts that it writes into files, and the programs that it gives to be run.
    pub written: String,
    pub programs: String,
    /// Every word as the shell passes it on, also as seen from the folder it is in by then.
    pub named: Vec<String>,
    pub unknown: Vec<Unknown>,
    /// The folders it was in.
    pub folders: Vec<String>,
    values: HashMap<String, Vec<String>>,
    /// What was copied or linked, and where to.
    pub(super) copies: Vec<(String, String)>,
    /// What `$1` and the like can be.
    pub(super) arguments: Vec<String>,
    /// Where in `unknown` each `{`, `for` or `if` that is still open began.
    open: Vec<usize>,
    /// What is in a value that a command gave, and not told yet: `X=$(cat $F)`.
    held: HashMap<String, Vec<Unknown>>,
    /// The same of the files that the commands before wrote, and of those that they copied.
    wrote: HashMap<String, Vec<Unknown>>,
    pub(super) copied: Vec<Unknown>,
    /// Whether it packed files, which it can unpack under other names.
    pub(super) has_packed: bool,
    /// The files whose variables the shell has.
    pub(super) sourced: Vec<Unknown>,
    /// The texts that were written into files, which a later command can run.
    pub(super) scripts: Vec<(String, String)>,
    pub(super) scripts_run: usize,
    /// Folders that single commands ran in.
    pub(super) visited: Vec<String>,
    /// How much may still be read.
    left: usize,
    /// The command of the line itself, for one inside it that says nothing.
    whole: String,
}

/// What a word is to its command.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    #[default]
    Given,
    /// A file whose text goes into the command.
    Input,
    /// A file that it writes.
    Output,
    /// The text itself goes into the command.
    Text,
}

#[derive(Default, Clone)]
struct Word {
    /// Each way to read it.
    readings: Vec<String>,
    is_open: bool,
    role: Role,
}

/// A word with each way to read it.
pub(super) type Given = (Vec<String>, Role);

/// One command of a line of them with `|` between.
#[derive(Default)]
pub(super) struct Stage {
    words: Vec<Word>,
    /// Where its text is.
    from: usize,
    to: usize,
    /// The texts that `<<` gives it.
    pub(super) texts: Vec<String>,
    /// What the commands inside its words left unknown.
    inner: Vec<Unknown>,
    /// Where in [`Shell::unknown`] the group that it ends began.
    ends: Option<usize>,
    /// It is what a list of values holds: `a=(x y)`.
    is_a_list: bool,
    pub(super) given: Vec<Given>,
}

impl Stage {
    /// Its first word that is not there for the one after it.
    fn first_word(&self) -> &str {
        self.words.iter().map(Word::so_far).find(|word| !matches!(*word, "then" | "do" | "else" | "!" | "{")).unwrap_or_default()
    }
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
        let is_too_much = self.readings.len() * values.len() > MOST_READINGS || self.readings.iter().any(|reading| reading.len() > LONGEST_VALUE);
        self.readings = match is_too_much {
            true => vec![PATH.to_string()],
            false => self.readings.iter().flat_map(|reading| values.iter().map(move |value| format!("{reading}{value}"))).collect(),
        };
    }

    /// What is given so far, where it has one reading.
    fn so_far(&self) -> &str {
        self.readings.first().map_or("", String::as_str)
    }
}

impl Shell {
    /// `folders` are where it runs, when that is not the project's own.
    pub fn run(text: &str, folders: &[String]) -> Self {
        let mut shell = Self { folders: folders.to_vec(), left: MOST_READ + 20 * text.len(), ..Self::default() };
        if shell.folders.is_empty() {
            shell.folders.push(String::new());
        }
        shell.read(text, 0);
        if text.contains("dotglob") || text.contains("glob_dots") {
            shell.cannot_tell(ANY_PATH, text, Told::Never);
        }
        let visited = std::mem::take(&mut shell.visited);
        shell.folders.extend(visited);
        shell.folders.retain(|folder| !folder.is_empty());
        shell
    }

    /// Reads a command line that stands inside another one.
    pub(super) fn read(&mut self, text: &str, depth: usize) {
        let open = std::mem::take(&mut self.open);
        self.read_to(&text.chars().collect::<Vec<_>>(), 0, false, depth);
        self.open = open;
    }

    /// The same, with `arguments` for `$1`.
    pub(super) fn read_with(&mut self, text: &str, arguments: Vec<String>, depth: usize) {
        let before = std::mem::replace(&mut self.arguments, arguments);
        self.read(text, depth);
        self.arguments = before;
    }

    /// Reads from `at` to the end, or to the `)` that closes a `$(`. Gives back where that is.
    fn read_to(&mut self, chars: &[char], mut at: usize, is_inside: bool, depth: usize) -> usize {
        let length = if is_inside { ONE_MORE } else { chars.len() + ONE_MORE };
        if depth > DEEPEST || self.left < length {
            self.cannot_tell(ANY_PATH, &chars[at..(at + COMMAND_KEPT).min(chars.len())].iter().collect::<String>(), Told::Never);
            return chars.len();
        }
        self.left -= length;
        let mut word = Word::default();
        let mut line: Vec<Stage> = Vec::new();
        let mut stage = Stage { from: at, ..Stage::default() };
        let mut began = self.unknown.len();
        let mut groups: Vec<usize> = Vec::new();
        let mut text_begins: Option<usize> = None;
        let (mut is_ended, mut is_a_list) = (false, false);
        let mut open_cases = 0_usize;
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
                            '$' | '`' => at = self.expand(chars, at - 1, &mut word, true, depth),
                            next => word.push(next),
                        }
                    }
                    at += 1;
                }
                '$' if chars.get(at) == Some(&'\'') => at = with_escapes(chars, at + 1, &mut word),
                '$' | '`' => at = self.expand(chars, at - 1, &mut word, false, depth),
                '@' | '!' | '+' | '?' | '*' if chars.get(at) == Some(&'(') && pattern_end(chars, at, c, word.is_open).is_some() => {
                    at = pattern_end(chars, at, c, word.is_open).unwrap_or(at);
                    word.push(PATH);
                }
                ' ' | '\t' | '\r' => take(&mut word, &mut stage.words),
                '#' if !word.is_open => at += chars[at..].iter().take_while(|c| **c != '\n').count(),
                '<' if chars.get(at) == Some(&'<') && chars.get(at + 1) != Some(&'<') => {
                    take(&mut word, &mut stage.words);
                    at += 1 + usize::from(chars.get(at + 1) == Some(&'-'));
                    at += chars[at..].iter().take_while(|c| matches!(c, ' ' | '\t')).count();
                    let (end, after) = end_word(chars, at);
                    let is_plain = after - at > end.chars().count();
                    at = after;
                    let begins = text_begins.unwrap_or_else(|| at + chars[at..].iter().take_while(|c| **c != '\n').count() + 1).min(chars.len());
                    let (text, after) = text_to(chars, begins, &end);
                    text_begins = Some(after);
                    if !is_plain {
                        self.run_inside(&text, depth);
                    }
                    stage.texts.push(text);
                }
                '<' | '>' => {
                    let runs_it = ["source", ".", "bash", "sh", "zsh", "xargs"].contains(&stage.first_word()) || ["bash", "sh", "zsh", "source", "."].contains(&word.so_far());
                    if c == '<' && chars.get(at) == Some(&'(') && runs_it {
                        let inside: String = chars[at..].iter().take(COMMAND_KEPT).collect();
                        if !inside.contains("curl ") && !inside.contains("wget ") {
                            self.cannot_tell(ANY_PATH, &inside, Told::Never);
                        }
                    }
                    if word.readings.iter().all(|w| w.chars().all(|c| c.is_ascii_digit())) {
                        word = Word::default();
                    }
                    take(&mut word, &mut stage.words);
                    let signs: String = std::iter::once(c).chain(chars[at..].iter().take_while(|c| matches!(c, '<' | '>' | '&' | '|')).copied()).collect();
                    at += signs.len() - 1;
                    word.role = match signs.as_str() {
                        "<<<" => Role::Text,
                        signs if signs.starts_with('<') => Role::Input,
                        _ => Role::Output,
                    };
                }
                '&' if chars.get(at) == Some(&'>') => {}
                '\n' if line_goes_on(&line, &stage, &word) => {
                    if let Some(begins) = text_begins.take() {
                        at = begins;
                    }
                }
                '\n' | ';' | '|' | '&' | '(' | ')' => {
                    take(&mut word, &mut stage.words);
                    word = Word::default();
                    match stage.first_word() {
                        "case" => open_cases += 1,
                        "esac" => open_cases = open_cases.saturating_sub(1),
                        _ => {}
                    }
                    stage.to = at - 1;
                    stage.inner = self.unknown.split_off(began.min(self.unknown.len()));
                    let is_an_array = c == '(' && stage.words.last().is_some_and(|word| word.so_far().ends_with('='));
                    if is_an_array {
                        let name = stage.words.pop().map(|word| word.so_far().trim_end_matches(['=', '+']).to_string()).unwrap_or_default();
                        self.values.insert(name, vec![PATH.to_string()]);
                    }
                    let is_a_pipe = c == '|' && chars.get(at) != Some(&'|');
                    at += usize::from(is_a_pipe && chars.get(at) == Some(&'&'));
                    stage.is_a_list = is_a_list;
                    is_a_list = (is_a_list || is_an_array) && c != ')';
                    line.push(std::mem::take(&mut stage));
                    if !is_a_pipe {
                        self.run_line(std::mem::take(&mut line), chars, depth);
                    }
                    match c {
                        '\n' => at = text_begins.take().unwrap_or(at),
                        '(' => groups.push(self.unknown.len()),
                        ')' => match groups.pop() {
                            Some(since) => stage.ends = Some(since),
                            None if is_inside && open_cases == 0 => {
                                is_ended = true;
                                break;
                            }
                            None => {}
                        },
                        _ => {}
                    }
                    stage.from = at;
                    began = self.unknown.len();
                }
                '*' => word.push(NAME),
                '?' => word.push(ONE),
                '[' => match class_end(chars, at) {
                    Some(end) => {
                        word.push(ONE);
                        at = end;
                    }
                    None => word.push('['),
                },
                '{' if chars.get(at).is_some_and(|c| !c.is_whitespace()) => word.push(OPEN),
                ',' if word.so_far().contains(OPEN) => word.push(COMMA),
                '}' if word.so_far().contains(OPEN) => word.push(CLOSE),
                c => word.push(c),
            }
        }
        if !is_ended {
            take(&mut word, &mut stage.words);
            stage.to = chars.len();
            stage.inner = self.unknown.split_off(began.min(self.unknown.len()));
            line.push(stage);
            self.run_line(line, chars, depth);
        }
        at.min(chars.len())
    }

    /// Runs the `$(commands)` in a text that the shell fills in.
    fn run_inside(&mut self, text: &str, depth: usize) {
        if !text.contains(['$', '`']) {
            return;
        }
        if depth > DEEPEST || self.left < text.len() {
            return self.cannot_tell(ANY_PATH, text, Told::Never);
        }
        self.left -= text.len();
        let chars: Vec<char> = text.chars().collect();
        let mut at = 0;
        while at < chars.len() {
            match chars[at] {
                '\\' => at += 2,
                '$' | '`' => at = self.expand(&chars, at, &mut Word::default(), true, depth),
                _ => at += 1,
            }
        }
    }

    /// What stands at `at` in the place of a text only the shell has, `$NAME` or `$(command)`.
    /// Gives back where it ends. In a value that `is_quoted`, a `*` is only a `*`.
    fn expand(&mut self, chars: &[char], at: usize, word: &mut Word, is_quoted: bool, depth: usize) -> usize {
        let end_of = |from: usize, open: char, close: char| {
            let mut depth = 1;
            chars[from.min(chars.len())..].iter().position(|c| {
                depth += i32::from(*c == open && open != close) - i32::from(*c == close);
                depth == 0
            }).map_or(chars.len(), |end| from + end)
        };
        let text = |from: usize, to: usize| chars[from.min(to)..to].iter().collect::<String>();
        let folders = self.folders.clone();
        let (inner, end) = match (chars[at], chars.get(at + 1)) {
            ('`', _) => {
                let end = end_of(at + 1, '`', '`');
                let inner = text(at + 1, end);
                self.read(&inner, depth + 1);
                (inner, end + 1)
            }
            (_, Some('(')) if chars.get(at + 2) == Some(&'(') && chars.get(end_of(at + 3, '(', ')') + 1).is_none_or(|c| *c == ')') => {
                let inside = text(at + 3, end_of(at + 3, '(', ')'));
                self.run_inside(&inside, depth + 1);
                word.push(NUMBER);
                return (end_of(at + 3, '(', ')') + 2).min(chars.len());
            }
            (_, Some('(')) => {
                let open = std::mem::take(&mut self.open);
                let end = self.read_to(chars, at + 2, true, depth + 1);
                self.open = open;
                (text(at + 2, end.saturating_sub(1).max(at + 2).min(at + 2 + COMMAND_KEPT)), end)
            }
            (_, Some('{')) => {
                let end = brace_end(chars, at + 2);
                let inside = text(at + 2, end);
                let is_a_name = !inside.is_empty() && inside.chars().all(|c| c.is_alphanumeric() || c == '_');
                let name: String = inside.trim_start_matches('!').chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                self.take_held(&name, is_a_name);
                match is_a_name {
                    true => word.push_any_of(&self.value_in(&inside, is_quoted)),
                    false if inside.starts_with('#') => word.push(NUMBER),
                    false => {
                        self.run_inside(&inside, depth + 1);
                        word.push(PATH);
                    }
                }
                return (end + 1).min(chars.len());
            }
            (_, Some(c)) if c.is_alphabetic() || *c == '_' => {
                let name: String = chars[at + 1..].iter().take_while(|c| c.is_alphanumeric() || **c == '_').collect();
                self.take_held(&name, true);
                word.push_any_of(&self.value_in(&name, is_quoted));
                return at + 1 + name.chars().count();
            }
            (_, Some(c)) if c.is_ascii_digit() || matches!(c, '@' | '*') => {
                let values = if self.arguments.is_empty() { vec![PATH.to_string()] } else { self.arguments.clone() };
                word.push_any_of(&values);
                return at + 2;
            }
            (_, Some('?' | '$' | '!' | '#' | '-')) => {
                word.push(NUMBER);
                return at + 2;
            }
            (_, Some('\'' | '"')) if !word.is_quoted_at(chars, at) => return at + 1,
            _ => {
                word.push('$');
                return at + 1;
            }
        };
        self.folders = folders;
        let inner = ["2>/dev/null", "2> /dev/null", "2>&1"].iter().fold(inner, |inner, sign| inner.replace(sign, ""));
        match inner.trim() {
            "pwd" | "pwd -P" | "git rev-parse --show-toplevel" => word.push('.'),
            inner if inner == "mktemp" || inner.starts_with("mktemp -") => "/tmp/mktemp".chars().for_each(|c| word.push(c)),
            inner if GIVES_A_NUMBER.iter().any(|command| inner.starts_with(command)) && !inner.contains(['|', ';', '&', '\n']) && !inner.contains("--name") => word.push(NUMBER),
            inner if inner.starts_with("git rev-parse ") && !inner.contains(['|', ';', '&', '\n', ':', '$']) && !inner.contains(" --show-") && !inner.contains(" --git-") => word.push(NUMBER),
            _ => word.push(PATH),
        }
        end.min(chars.len())
    }

    fn value(&self, name: &str) -> Vec<String> {
        match (self.values.get(name), name) {
            (Some(values), _) => values.clone(),
            (None, "PWD") => vec![".".into()],
            (None, "HOME") => vec!["~".into()],
            (None, "TMPDIR") => vec!["/tmp".into()],
            (None, "RANDOM" | "LINENO" | "SECONDS") => vec![NUMBER.to_string()],
            (None, "USER" | "LOGNAME") => vec![NAME.to_string()],
            (None, _) => vec![PATH.to_string()],
        }
    }

    /// The shell reads a `*` in a value that no quotes stand around.
    fn value_in(&self, name: &str, is_quoted: bool) -> Vec<String> {
        let mut values = self.value(name);
        if !is_quoted {
            values.iter_mut().filter(|value| value.contains(['*', '?', '['])).for_each(|value| {
                let chars: Vec<char> = value.chars().collect();
                let mut at = 0;
                let mut read = String::new();
                while let Some(c) = chars.get(at) {
                    at += 1;
                    match (c, class_end(&chars, at).filter(|_| *c == '[')) {
                        (_, Some(end)) => (read, at) = (read + &ONE.to_string(), end),
                        ('*', _) => read.push(NAME),
                        ('?', _) => read.push(ONE),
                        (c, _) => read.push(*c),
                    }
                }
                *value = read;
            });
        }
        values
    }

    /// What the value of `name` was made of goes to the command that it is given to. A part of it
    /// says nothing of its files.
    fn take_held(&mut self, name: &str, is_all: bool) {
        for held in self.held.get(name).cloned().unwrap_or_default() {
            self.unknown.push(Unknown { told: if is_all { held.told } else { Told::Never }, ..held });
        }
    }

    pub(super) fn say(&mut self, text: &str) {
        self.said.push_str(text);
        self.said.push('\n');
    }

    pub(super) fn cannot_tell(&mut self, path: &str, by: &str, told: Told) {
        let by = match says_something(by) {
            true => by,
            false => &self.whole,
        };
        self.unknown.push(Unknown { path: path.to_string(), by: as_written(by), told });
    }

    /// `X=$(cat $F)` shows nothing of the file until `$X` is used. In a loop that can be further up.
    fn hold(&mut self, given: &[Given], inner: Vec<Unknown>) {
        let names: Vec<&str> = given.iter().filter(|(_, role)| *role == Role::Given).filter_map(|(readings, _)| assigned(readings.first()?)).map(|(name, _)| name.trim_end_matches('+')).collect();
        if names.is_empty() || names.len() < given.len() || !self.open.is_empty() {
            return self.unknown.extend(inner);
        }
        for name in names {
            add_new(self.held.entry(name.to_string()).or_default(), &inner);
        }
    }

    /// Runs commands with `|` between them: what the later ones do with the text of an earlier one
    /// can take away what says which files it is of.
    fn run_line(&mut self, mut line: Vec<Stage>, chars: &[char], depth: usize) {
        for stage in &mut line {
            stage.given = std::mem::take(&mut stage.words).into_iter().map(|word| (word.readings.iter().flat_map(|reading| choices(reading)).collect(), word.role)).collect();
        }
        let passes: Vec<Passes> = line.iter().map(|stage| Passes::of(&stage.given)).collect();
        let written: Vec<(usize, Vec<String>)> = line.iter().map(|stage| files_written(&stage.given)).enumerate().filter(|(_, files)| !files.is_empty()).collect();
        for at in 0..line.len() {
            let text: String = chars[line[at].from.min(line[at].to)..line[at].to].iter().collect();
            let mut inner = Vec::new();
            add_new(&mut inner, &std::mem::take(&mut line[at].inner));
            if matches!(line[at].given.first().and_then(|(readings, _)| readings.first()).map(String::as_str), Some("for" | "select" | "while" | "until" | "case" | "done")) {
                inner.iter_mut().for_each(|unknown| unknown.told = Told::Never);
            }
            if depth == 0 {
                self.whole.clone_from(&text);
            }
            let mut since = self.unknown.len();
            self.hold(&line[at].given, inner);
            self.read_what_was_written(&line[at].given, passes[at], &text);
            for (readings, _) in line[at].given.iter().take(MOST_WORDS_BEFORE) {
                match readings.first().map_or("", String::as_str) {
                    "{" | "for" | "select" | "while" | "until" | "if" | "case" => self.open.push(since),
                    "}" | "done" | "fi" | "esac" => since = self.open.pop().unwrap_or(since),
                    "then" | "do" | "else" | "!" | "time" => {}
                    _ => break,
                }
            }
            since = line[at].ends.take().unwrap_or(since);
            let (before, this) = line.split_at(at);
            if this[0].is_a_list {
                this[0].given.iter().flat_map(|(readings, _)| readings).filter(|word| is_plain(word)).for_each(|word| self.named.push(word.clone()));
                self.say(&text);
            } else {
                self.command(&Run { text: &text, before, depth }, &this[0].given, &this[0].texts);
            }
            let left = self.unknown.split_off(since.min(self.unknown.len()));
            let as_passed = |left: &[Unknown], passes: &[Passes]| -> Vec<Unknown> { left.iter().filter_map(|unknown| Some(Unknown { told: passes.iter().try_fold(unknown.told, |told, passes| passes.leaves(told))?, ..unknown.clone() })).collect() };
            for (later, files) in written.iter().filter(|(later, _)| *later >= at && !left.is_empty()) {
                let of_this = as_passed(&left, &passes[at + 1..later + 1]);
                for file in files {
                    match self.wrote.len() < MOST_READINGS || self.wrote.contains_key(file) {
                        true => add_new(self.wrote.entry(file.clone()).or_default(), &of_this),
                        false => add_new(&mut self.copied, &of_this),
                    }
                }
            }
            self.unknown.extend(as_passed(&left, &passes[at + 1..]));
        }
    }

    /// What a command before wrote into a file is in what this one prints of it.
    fn read_what_was_written(&mut self, given: &[Given], passes: Passes, by: &str) {
        if self.wrote.is_empty() {
            return;
        }
        let words = given.iter().filter(|(_, role)| *role != Role::Output).flat_map(|(readings, _)| readings);
        let mut read = Vec::new();
        words.filter_map(|word| self.wrote.get(word)).for_each(|unknown| add_new(&mut read, unknown));
        for unknown in read {
            if let Some(told) = passes.leaves(unknown.told) {
                self.cannot_tell(&unknown.path, by, told);
            }
        }
    }

    pub(super) fn set(&mut self, name: &str, values: Vec<String>) {
        let known = self.values.entry(name.to_string()).or_default();
        known.extend(values);
        known.dedup();
        if known.len() > MOST_READINGS || known.iter().any(|value| value.len() > LONGEST_VALUE) {
            *known = vec![PATH.to_string()];
        }
    }

    pub(super) fn enter(&mut self, folders: &[String]) {
        if folders.is_empty() || folders.iter().any(|folder| folder == "-") {
            return;
        }
        let entered: Vec<String> = self.folders.iter().flat_map(|from| folders.iter().map(move |folder| join(from, folder))).collect();
        for folder in entered {
            if !self.folders.contains(&folder) {
                self.folders.push(folder);
            }
        }
        if self.folders.len() > MOST_READINGS || self.folders.iter().any(|folder| folder.len() > LONGEST_VALUE) {
            self.folders = vec![PATH.to_string()];
        }
    }
}

impl Word {
    /// Whether the `$` at `at` stands before the quote that ends its text, as in `"costs 5$"`.
    fn is_quoted_at(&self, chars: &[char], at: usize) -> bool {
        self.is_open && chars.get(at + 1) == Some(&'"')
    }
}

/// Whether a line end comes right after a `|`.
fn line_goes_on(line: &[Stage], stage: &Stage, word: &Word) -> bool {
    !line.is_empty() && stage.words.is_empty() && !word.is_open
}

/// Where a pattern like `[a-z]` or `[[:space:]_]` ends, whose inside begins at `at`; `None` for a
/// `[` that is a command or a plain sign.
fn class_end(chars: &[char], at: usize) -> Option<usize> {
    let mut end = at;
    while end < at + 200 {
        match chars.get(end)? {
            c if c.is_whitespace() => return None,
            '[' if chars.get(end + 1) == Some(&':') => end += chars[end..].iter().take(20).position(|c| *c == ']')? + 1,
            ']' if end > at => return Some(end + 1),
            _ => end += 1,
        }
    }
    None
}

/// Where a `${` ends whose inside begins at `at`: a `}` in quotes does not end it.
fn brace_end(chars: &[char], mut at: usize) -> usize {
    let mut open = 1;
    let mut quote = None;
    while let Some(c) = chars.get(at) {
        match (quote, *c) {
            (_, '\\') => at += 1,
            (Some(end), c) if c == end => quote = None,
            (Some('\''), _) => {}
            (None, '"' | '\'') if chars[at + 1..].contains(c) => quote = Some(*c),
            (_, '{') if at > 0 && chars[at - 1] == '$' => open += 1,
            (None, '}') => open -= 1,
            (Some(_), '}') if open > 1 => open -= 1,
            _ => {}
        }
        if open == 0 {
            return at;
        }
        at += 1;
    }
    chars.len()
}

/// Reads `$'it\'s \303\251'` from behind its first quote. Gives back where it ends.
fn with_escapes(chars: &[char], mut at: usize, word: &mut Word) -> usize {
    let mut bytes: Vec<u8> = Vec::new();
    while let Some(c) = chars.get(at).filter(|c| **c != '\'') {
        at += 1;
        if *c != '\\' {
            bytes.extend(c.encode_utf8(&mut [0; 4]).bytes());
            continue;
        }
        let Some(c) = chars.get(at) else { break };
        let (from, base, most) = match c {
            '0'..='7' => (at, 8, 3),
            'x' => (at + 1, 16, 2),
            'u' => (at + 1, 16, 4),
            _ => (at + 1, 0, 0),
        };
        let digits: String = chars[from.min(chars.len())..].iter().take(most).take_while(|c| base > 0 && c.is_digit(base)).collect();
        match (c, u32::from_str_radix(&digits, base.max(2))) {
            ('u', Ok(code)) => bytes.extend(char::from_u32(code).unwrap_or('?').encode_utf8(&mut [0; 4]).bytes()),
            (_, Ok(code)) => bytes.push((code & 0xff) as u8),
            ('n' | 'r' | 't', _) => bytes.push(b' '),
            (c, _) => bytes.extend(c.encode_utf8(&mut [0; 4]).bytes()),
        }
        at = from + digits.len();
    }
    word.open();
    String::from_utf8_lossy(&bytes).chars().for_each(|c| word.push(c));
    at + 1
}

/// Where a pattern like `@(a|b)` or `!(ops)` ends, whose `(` stands at `at`; `None` when `sign`
/// stands before a command in `( )`.
fn pattern_end(chars: &[char], at: usize, sign: char, is_in_a_word: bool) -> Option<usize> {
    let end = at + chars[at..].iter().take(200).position(|c| matches!(c, ')' | '\n' | ';'))?;
    let goes_on = chars.get(end + 1).is_some_and(|c| !c.is_whitespace() && !matches!(c, ';' | '&' | '|' | ')'));
    (chars[end] == ')' && (is_in_a_word || sign != '!' || goes_on)).then_some(end + 1)
}

/// The word that ends a text after `<<`, without its quotes, and where it ends.
fn end_word(chars: &[char], mut at: usize) -> (String, usize) {
    let mut word = String::new();
    let mut quote = None;
    while let Some(c) = chars.get(at) {
        match (quote, *c) {
            (Some(open), c) if c == open => quote = None,
            (Some(_), c) => word.push(c),
            (None, '\'' | '"') => quote = Some(*c),
            (None, '\\') => {}
            (None, c) if c.is_whitespace() || matches!(c, ';' | '|' | '&' | '<' | '>' | ')') => break,
            (None, c) => word.push(c),
        }
        at += 1;
    }
    (word, at)
}

/// The lines from `at` to one that is `end`, and where the line after that begins.
fn text_to(chars: &[char], mut at: usize, end: &str) -> (String, usize) {
    let begins = at;
    while at < chars.len() {
        let length = chars[at..].iter().take_while(|c| **c != '\n').count();
        let line = &chars[at..at + length];
        let next = (at + length + 1).min(chars.len());
        if line.iter().skip_while(|c| **c == '\t').copied().eq(end.chars()) {
            return (chars[begins..at].iter().collect(), next);
        }
        at = next;
    }
    (chars[begins.min(at)..at].iter().collect(), at)
}

/// A word that did not begin yet keeps what it is to be: in `< a.rs` the sign comes first.
fn take(word: &mut Word, words: &mut Vec<Word>) {
    if word.is_open {
        words.push(std::mem::take(word));
    }
}

/// `a{b,c}` as `ab` and `ac`. One with too many readings can be any path.
fn choices(word: &str) -> Vec<String> {
    let mut left = MOST_CHOICES;
    let all = choices_of(word, &mut left).unwrap_or_default();
    if left == 0 || all.is_empty() || all.len() > MOST_READINGS { vec![PATH.to_string()] } else { all }
}

fn choices_of(word: &str, left: &mut usize) -> Option<Vec<String>> {
    *left = left.checked_sub(1)?;
    let Some((close, open)) = word.find(CLOSE).and_then(|close| Some((close, word[..close].rfind(OPEN)?))) else {
        return Some(vec![word.replace(OPEN, "{").replace(COMMA, ",").replace(CLOSE, "}")]);
    };
    let (before, inside, after) = (&word[..open], &word[open + 1..close], &word[close + 1..]);
    if !inside.contains(COMMA) {
        return match inside.split_once("..") {
            Some((from, to)) if !from.is_empty() && !to.is_empty() => choices_of(&format!("{before}{NAME}{after}"), left),
            _ => choices_of(&format!("{before}{{{inside}}}{after}"), left),
        };
    }
    let mut all = Vec::new();
    for one in inside.split(COMMA) {
        all.extend(choices_of(&format!("{before}{one}{after}"), left)?);
    }
    Some(all)
}

/// `path` as a privacy rule writes one. Going up from a folder that can't be told leads anywhere.
pub(super) fn pattern(path: &str) -> String {
    match path.contains("/..") {
        true => ANY_PATH.into(),
        false => {
            let path = numbered(path).replace(PATH, ANY_PATH).replace(NAME, "*").replace(ONE, "?");
            if path.chars().all(|c| matches!(c, '*' | '/')) && path.starts_with(ANY_PATH) { ANY_PATH.into() } else { path }
        }
    }
}

/// Adds to `known` what it does not have yet; with too much of it, any file may be meant.
pub(super) fn add_new(known: &mut Vec<Unknown>, more: &[Unknown]) {
    for unknown in more {
        let is_any = |known: &Unknown| known.path == ANY_PATH && known.told == Told::Never;
        if known.contains(unknown) || known.len() > MOST_KEPT && known.iter().any(is_any) {
            continue;
        }
        known.push(if known.len() < MOST_KEPT { unknown.clone() } else { Unknown { path: ANY_PATH.into(), told: Told::Never, by: unknown.by.clone() } });
    }
}

/// The files that a command writes its text into.
fn files_written(given: &[Given]) -> Vec<String> {
    let is_tee = given.first().is_some_and(|(readings, _)| readings.first().is_some_and(|name| name == "tee"));
    let written = given.iter().skip(usize::from(is_tee)).filter(|(_, role)| *role == Role::Output || is_tee);
    written.flat_map(|(readings, _)| readings).filter(|file| is_plain(file) && file.contains(char::is_alphabetic) && !file.starts_with(['-', '&']) && !file.starts_with("/dev/")).cloned().collect()
}

/// Whether a command that stood inside another one has a name.
fn says_something(by: &str) -> bool {
    by.trim_start().starts_with(|c: char| !matches!(c, PATH | NAME | ONE | NUMBER)) && by.chars().take(COMMAND_KEPT).any(char::is_alphabetic)
}

/// The beginning of a command as a person writes it.
fn as_written(by: &str) -> String {
    let mut by = by.trim_start();
    while let Some(rest) = ["do ", "then ", "else ", "{ ", "( "].iter().find_map(|word| by.strip_prefix(word)) {
        by = rest.trim_start();
    }
    let mut written = String::new();
    for c in by.chars().take(COMMAND_KEPT) {
        match c {
            PATH | NUMBER => written.push_str("$\u{2026}"),
            NAME => written.push('*'),
            ONE => written.push('?'),
            OPEN => written.push('{'),
            COMMA => written.push(','),
            CLOSE => written.push('}'),
            c => written.push(c),
        }
    }
    written
}

/// `word` with a number of which only the shell knows which one. It counts where it is a part of a
/// name.
pub(super) fn numbered(word: &str) -> Cow<'_, str> {
    if !word.contains(NUMBER) {
        return Cow::Borrowed(word);
    }
    let is_a_part = !word.starts_with('-') && word.chars().any(|c| c.is_alphabetic() || matches!(c, '/' | '.' | PATH | NAME | ONE)) || word.contains('/');
    Cow::Owned(word.replace(NUMBER, &if is_a_part { NAME } else { '0' }.to_string()))
}

/// Whether nothing of `text` is left to the shell.
pub(super) fn is_plain(text: &str) -> bool {
    !text.contains([PATH, NAME, ONE])
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
