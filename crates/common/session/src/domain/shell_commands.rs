//! What the commands do with the files they are given: which ones print their text, and whether
//! what they print says which file it is of.

use super::files_seen::{join, ANY_PATH};
use super::shell::{add_new, is_plain, numbered, pattern, Given, Role, Shell, Stage, Told, Unknown, DEEPEST, NAME, NUMBER, ONE, PATH};

/// A command that prints or changes no text of the files it is given. What it is given that can't
/// be told is no reason to hold back what the chat says.
const TELLS_NOTHING: &[&str] = &[
    "[", "[[", "adb", "alias", "apt", "apt-get", "basename", "brew", "cargo", "case", "cd", "chmod", "chown", "cksum", "cmake", "command", "cp", "createdb", "curl", "date", "declare", "df", "diffstat", "dirname", "dotnet", "dropdb", "du", "echo", "esac", "eslint", "exit", "export", "false", "flutter", "fly", "flyctl", "for", "function", "gh", "go", "gradle", "gradlew",
    "hash", "helm", "heroku", "in", "jobs", "kill", "kubectl", "let", "local", "ls", "lsof", "make", "ln", "md5sum", "mkdir", "mktemp", "mongosh", "mv", "mvn", "mysql", "netlify", "ninja", "npm", "pgrep", "pip", "pip3", "pkill", "pnpm", "popd", "printf", "ps", "psql", "pushd", "pwd", "read", "readlink", "readonly", "realpath", "redis-cli",
    "return", "rm", "rmdir", "rsync", "scp", "source", ".", "find", "rustc", "rustup", "select", "seq", "set", "sha1sum", "sha256sum", "shasum", "shift", "sleep", "stat", "swift", "systemctl", "terraform", "test", "touch", "trap", "tree", "true", "type", "ulimit", "umask", "unset", "wait", "wc",
    "vercel", "which", "xcodebuild", "xcrun", "yarn", "tsc", "zip",
];
/// What makes one of these print what is in a file all the same.
const SHOWS: &[(&str, &[&str])] = &[("date", &["-f", "--file"]), ("kubectl", &["--dry-run", "diff", "kustomize"]), ("terraform", &["show"]), ("tsc", &["--showConfig"])];
/// Words in front of the command that runs.
const BEFORE: &[&str] = &["then", "do", "else", "if", "elif", "while", "until", "!", "{", "}", "sudo", "env", "time", "nohup", "nice", "exec", "builtin", "command", "stdbuf", "setsid", "timeout", "xargs", "npx", "bunx", "pnpx"];
/// Options of any program whose value is the word after them, and no file.
const NAMES_NO_FILE: &[&str] = &["app", "branch", "context", "count", "device", "env", "host", "id", "image", "label", "limit", "message", "name", "namespace", "port", "profile", "project", "region", "set", "tag", "timeout", "title", "url", "user", "version"];
/// Words in the name of an option whose value, after a `=`, is a file or a folder.
const NAMES_A_FILE: &[&str] = &["file", "path", "input", "in", "from", "config", "source", "src", "dir", "folder", "data", "body", "template", "values", "include", "script"];
const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "fish", "script"];
/// What reads a program from its words or from a text that it is given.
const INTERPRETERS: &[&str] = &["python", "python2", "python3", "node", "deno", "bun", "ruby", "perl", "php"];
/// How a program goes through files that it does not name.
const GOES_THROUGH_FILES: &[&str] = &["glob", "walk(", "listdir", "scandir", "iterdir", "readdir", "path.join(", ").join(", "Dir[", "opendir", "subprocess", "child_process", "os.system", "popen"];
/// How a program puts a path together of parts that it has, and how it reads what is there.
const PUTS_TOGETHER: &[&str] = &["}/", "+'/", "+\"/", "+ '/", "+ \"/", "/'+", "/\"+", "/' +", "/\" +", "/ '", "/ \"", ")/'", ")/\"", "chdir"];
const READS: &[&str] = &["open(", "read", "File.", "slurp", "file_get"];
/// Where the apps keep what tools printed. Its lines say which files they are of, unless a later
/// command takes that away.
const SAVED_RESULTS: &[&str] = &["/tool-results/", "/.system_generated/", "/terminal-output/"];
/// A longer path in a container is followed no further.
const COMMAND_SEEN: usize = 400;
/// So often are the scripts that a command line wrote read where it runs them.
const MOST_SCRIPTS_RUN: usize = 32;
const COPIES: &[&str] = &["cp", "ln", "rsync", "ditto", "mv", "scp", "install"];
/// So many copies that a command line makes are followed.
const MOST_COPIES: usize = 16;
/// Options whose value is the word after them, of what runs another command.
const TAKES_A_WORD: &[(&str, &[&str])] = &[
    ("xargs", &["-I", "-i", "-d", "-n", "-P", "-L", "-s", "-a", "-E", "--delimiter", "--max-args", "--max-procs", "--arg-file"]),
    ("sudo", &["-u", "-g", "-h", "-p", "-C"]),
    ("nice", &["-n"]),
    ("env", &["-u", "-C", "--chdir"]),
    ("npx", &["-p", "--package"]),
    ("timeout", &["-s", "-k"]),
];
const DOCKER_TAKES_A_WORD: &[&str] = &["-e", "--env", "-u", "--user", "-w", "--workdir", "-v", "--volume", "-p", "--publish", "--name", "--network", "--entrypoint", "--mount", "-f", "--file", "--env-file", "--platform", "-c", "--container", "-n", "--namespace", "--index", "-l", "--label", "-m", "--memory"];
const SSH_TAKES_A_WORD: &[&str] = &["-p", "-i", "-o", "-l", "-F", "-J", "-L", "-R", "-D", "-b", "-c", "-E", "-W"];
/// What git shows a diff of no file's text with.
const ONLY_COUNTS: &[&str] = &["--stat", "--numstat", "--shortstat", "--dirstat", "--name-only", "--name-status", "--summary", "--raw", "-s", "--no-patch", "--quiet"];

/// How a command was run.
#[derive(Clone, Copy)]
pub(super) struct Run<'a> {
    pub(super) text: &'a str,
    /// The commands whose text goes into it.
    pub(super) before: &'a [Stage],
    pub(super) depth: usize,
}

/// What a command leaves of the text that an earlier one sends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Passes {
    Nothing,
    /// All of it, or its beginning.
    Whole,
    /// Some lines, as they are.
    Lines,
    /// What stands before the first `:`.
    Names,
    Other,
}

impl Passes {
    pub(super) fn of(words: &[Given]) -> Self {
        let start = Start::of(words);
        let given = &words[(start.at + 1).min(words.len())..];
        let options: Vec<&str> = given.iter().filter(|(_, role)| *role == Role::Given).map(|(readings, _)| first(readings)).collect();
        if start.feeds_names {
            return Self::Other;
        }
        match name_of(words, start.at) {
            "wc" | "diffstat" | "md5sum" | "sha1sum" | "sha256sum" | "shasum" | "cksum" | "pbcopy" | "true" => Self::Nothing,
            "cat" | "tee" | "less" | "more" | "delta" | "bat" | "head" => Self::Whole,
            "tail" if options.iter().any(|option| matches!(*option, "-n+1" | "+1")) => Self::Whole,
            "tail" | "sort" | "uniq" | "tac" => Self::Lines,
            "sed" => match &options[..] {
                ["-n", script] | ["-En", script] | ["-ne", script] if is_about_line_numbers(script, 'p') => if script.starts_with("1,") { Self::Whole } else { Self::Lines },
                [script] if is_about_line_numbers(script, 'q') => Self::Whole,
                _ => Self::Other,
            },
            "cut" => match &options[..] {
                [by] if by.starts_with("-c1-") || by.starts_with("-c-") || by.starts_with("-b1-") || by.starts_with("-b-") => Self::Whole,
                ["-c" | "-b", span] if span.starts_with("1-") || span.starts_with('-') => Self::Whole,
                ["-d:", "-f1"] | ["-d", ":", "-f1"] | ["-f1", "-d:"] | ["-f1", "-d", ":"] => Self::Names,
                ["-d:", .., fields] | ["-d", ":", fields] if ["-f1,", "-f1-", "-f-"].iter().any(|start| fields.starts_with(start)) => Self::Lines,
                _ => Self::Other,
            },
            "awk" if matches!(&options[..], ["-F:", "{print $1}"] | ["-F", ":", "{print $1}"]) => Self::Names,
            name @ ("grep" | "egrep" | "fgrep" | "rg") => {
                let search = Search::of(name, given);
                match (search.says_no_text, search.only_matching) {
                    (true, _) => Self::Nothing,
                    (false, true) => Self::Other,
                    (false, false) => Self::Lines,
                }
            }
            _ => Self::Other,
        }
    }

    /// What can be said of files that were not named, once the command had the text; `None` when
    /// nothing of their text is left.
    pub(super) fn leaves(self, told: Told) -> Option<Told> {
        match self {
            Self::Nothing => None,
            Self::Names if told == Told::Lines => None,
            Self::Whole => Some(told),
            Self::Lines if matches!(told, Told::Lines | Told::Several | Told::Search) => Some(told),
            Self::Lines | Self::Names | Self::Other => Some(Told::Never),
        }
    }
}

fn first(readings: &[String]) -> &str {
    readings.first().map_or("", String::as_str)
}

/// The program at `at`, without its folder; one that does what a better known one does has that
/// one's name.
fn name_of(words: &[Given], at: usize) -> &str {
    match words.get(at).map_or("", |(readings, _)| first(readings)).rsplit('/').next().unwrap_or_default() {
        "ag" | "ack" | "kael-grep" | "rga" | "ug" | "ugrep" => "rg",
        "ggrep" | "zgrep" => "grep",
        "gsed" => "sed",
        "gcat" | "zcat" => "cat",
        "colordiff" => "diff",
        name => name,
    }
}

/// `10,20p`, `200q`.
fn is_about_line_numbers(script: &str, sign: char) -> bool {
    script.strip_suffix(sign).is_some_and(|lines| !lines.is_empty() && lines.chars().all(|c| c.is_ascii_digit() || matches!(c, ',' | '$')))
}

/// Where the command itself stands in its words, after `sudo`, `X=1` and the like.
#[derive(Default)]
struct Start {
    at: usize,
    /// `xargs` runs it with the names it is sent.
    feeds_names: bool,
    /// What stands for such a name in its words.
    mark: Option<String>,
}

impl Start {
    fn of(words: &[Given]) -> Self {
        let mut start = Self::default();
        let mut runner = "";
        while let Some((readings, role)) = words.get(start.at) {
            let word = first(readings);
            let takes_a_word = TAKES_A_WORD.iter().find(|(name, _)| *name == runner).is_some_and(|(_, options)| options.contains(&word));
            if *role != Role::Given || assigned(word).is_some() {
            } else if BEFORE.contains(&word) {
                runner = word;
                start.feeds_names |= word == "xargs";
            } else if runner.is_empty() {
                break;
            } else if let Some(option) = word.strip_prefix('-') {
                let value = if takes_a_word { words.get(start.at + 1).map(|(readings, _)| first(readings)) } else { option.strip_prefix('I') };
                if runner == "xargs" && option.starts_with('I') {
                    start.mark = value.map(String::from);
                }
                start.at += usize::from(takes_a_word);
            } else if !(word.starts_with(|c: char| c.is_ascii_digit()) || (runner == "timeout" && word.starts_with(PATH))) {
                break;
            }
            start.at += 1;
        }
        start.at = start.at.min(words.len());
        start
    }
}

/// `NAME=value` in two.
pub(super) fn assigned(word: &str) -> Option<(&str, &str)> {
    word.split_once('=').filter(|(name, _)| !name.is_empty() && name.trim_end_matches('+').chars().all(|c| c.is_alphanumeric() || c == '_'))
}

/// What `grep` and `rg` were asked.
#[derive(Default)]
struct Search {
    /// It prints names or numbers only.
    says_no_text: bool,
    only_matching: bool,
    leaves_out_the_names: bool,
    /// Its lines do not begin with `path:`.
    is_in_another_form: bool,
    is_of_folders: bool,
    /// Without a place it looks into the text that it is sent.
    takes_text_first: bool,
    /// Where the files and folders stand among its words.
    places: Vec<usize>,
    /// The names that it looks into.
    names: Vec<String>,
}

impl Search {
    fn of(name: &str, given: &[Given]) -> Self {
        let is_rg = name == "rg";
        let mut search = Self { is_of_folders: is_rg || name == "git grep", takes_text_first: is_rg, ..Self::default() };
        let mut has_a_pattern = false;
        let mut is_over = false;
        let mut at = 0;
        while let Some((readings, role)) = given.get(at) {
            let word = first(readings);
            at += 1;
            if *role != Role::Given {
                continue;
            }
            if is_over || !word.starts_with('-') || word == "-" {
                match has_a_pattern {
                    true => search.places.push(at - 1),
                    false => has_a_pattern = true,
                }
            } else if word == "--" {
                is_over = true;
            } else if let Some(long) = word.strip_prefix("--") {
                let (option, value) = long.split_once('=').map_or((long, None), |(option, value)| (option, Some(value)));
                let mut next = || {
                    at += 1;
                    given.get(at - 1).map_or("", |(readings, _)| first(readings))
                };
                match option {
                    "recursive" | "dereference-recursive" => search.is_of_folders = true,
                    "no-filename" | "null-data" => search.leaves_out_the_names = true,
                    "only-matching" => search.only_matching = true,
                    "files-with-matches" | "files-without-match" | "count" | "count-matches" | "quiet" | "silent" | "type-list" => search.says_no_text = true,
                    "files" => (search.says_no_text, has_a_pattern) = (true, true),
                    "json" | "heading" | "pretty" | "null" | "replace" | "passthru" | "label" => search.is_in_another_form = true,
                    "color" | "colour" => search.is_in_another_form |= value.unwrap_or_else(&mut next) == "always",
                    "regexp" | "file" => {
                        has_a_pattern = true;
                        value.unwrap_or_else(&mut next);
                    }
                    "include" => search.names.push(value.unwrap_or_else(&mut next).to_string()),
                    "after-context" | "before-context" | "context" | "max-count" | "exclude" | "exclude-dir" | "glob" | "iglob" | "type" | "type-not" | "threads" | "max-depth" | "sort" | "sortr" | "max-columns" | "directories" if value.is_none() => _ = next(),
                    _ => {}
                }
            } else {
                for (i, c) in word.char_indices().skip(1) {
                    let takes_a_word = matches!(c, 'A' | 'B' | 'C' | 'm' | 'e' | 'f') || matches!((is_rg, c), (true, 'g' | 't' | 'T' | 'j' | 'M' | 'r' | 'd' | 'E') | (false, 'd' | 'D'));
                    match c {
                        'e' | 'f' => has_a_pattern = true,
                        'r' | 'R' if !is_rg => search.is_of_folders = true,
                        'r' => search.is_in_another_form = true,
                        'h' if !is_rg => search.leaves_out_the_names = true,
                        'I' if is_rg => search.leaves_out_the_names = true,
                        'o' => search.only_matching = true,
                        'l' | 'L' | 'c' | 'q' if !(is_rg && c == 'L') => search.says_no_text = true,
                        'z' if !is_rg => search.leaves_out_the_names = true,
                        'Z' | '0' | 'z' | 'p' if c != 'p' || is_rg => search.is_in_another_form = true,
                        _ => {}
                    }
                    if takes_a_word {
                        at += usize::from(i + 1 == word.len());
                        break;
                    }
                }
            }
        }
        search
    }

    fn told(&self, is_of_one: bool) -> Told {
        match () {
            () if self.leaves_out_the_names => Told::Never,
            () if self.is_in_another_form => Told::Search,
            () if is_of_one => Told::Several,
            () => Told::Lines,
        }
    }
}

/// The words of git's own options are not those of its command: `git -C ops -c a=b show`. Gives
/// where the command stands, and the folders that `-C` names.
fn git_command(given: &[Given]) -> (usize, Vec<String>) {
    let mut at = 0;
    let mut folders = Vec::new();
    while let Some((readings, _)) = given.get(at).filter(|(readings, _)| first(readings).starts_with('-')) {
        let option = first(readings);
        if matches!(option, "-C" | "--work-tree") {
            folders.extend(given.get(at + 1).into_iter().flat_map(|(readings, _)| readings.clone()));
        }
        at += 1 + usize::from(matches!(option, "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--exec-path"));
    }
    (at.min(given.len()), folders)
}

/// What a command does with the words it is given that only the shell knows.
struct Does {
    told: Option<Told>,
    /// Words that are no files: what is looked for, a program.
    no_files: Vec<usize>,
}

impl Does {
    fn nothing() -> Self {
        Self { told: None, no_files: Vec::new() }
    }

    /// `is_somewhere` when only the shell knows the folder that it runs in.
    fn of(name: &str, given: &[Given], is_somewhere: bool) -> Self {
        let words: Vec<&str> = given.iter().map(|(readings, _)| first(readings)).collect();
        let has = |options: &[&str]| words.iter().any(|word| options.iter().any(|option| word == option || word.strip_prefix(option).is_some_and(|rest| option.starts_with("--") && rest.starts_with('='))));
        let has_sign = |sign: char| words.iter().any(|word| word.starts_with('-') && !word.starts_with("--") && !word.starts_with("-M") && !word.starts_with("-I") && word.contains(sign));
        let program = |options: &[&str]| -> Vec<usize> {
            let at = if has(options) { None } else { words.iter().position(|word| !word.starts_with('-')) };
            at.into_iter().collect()
        };
        match name {
            "git" => {
                let (at, _) = git_command(given);
                let own = &words[at..];
                let has = |options: &[&str]| own.iter().any(|word| options.iter().any(|option| word == option || word.starts_with(&format!("{option}="))));
                let has_a_patch = has(&["-p", "-u", "--patch", "--cc", "-c", "--patch-with-stat", "-L", "-U", "--unified"]) || own.iter().any(|word| (word.starts_with("-L") || word.starts_with("-U")) && word.len() > 2);
                let told = match own.first().copied().unwrap_or_default() {
                    "show" | "diff" if has(ONLY_COUNTS) && !has_a_patch => None,
                    "show" => Some(Told::Object),
                    "diff" => Some(Told::Diff),
                    "log" | "whatchanged" | "stash" | "reflog" | "diff-tree" | "diff-index" | "diff-files" if has_a_patch => Some(Told::Diff),
                    "format-patch" if has(&["--stdout"]) => Some(Told::Diff),
                    "grep" => {
                        let search = Search::of("git grep", &given[(at + 1).min(given.len())..]);
                        if search.says_no_text { None } else { Some(search.told(false)) }
                    }
                    "cat-file" if has(&["-t", "-s", "-e", "--batch-check"]) => None,
                    "blame" | "annotate" | "cat-file" | "range-diff" | "difftool" => Some(Told::Never),
                    _ => None,
                };
                let no_files = if own.first() == Some(&"grep") { own.iter().skip(1).position(|word| !word.starts_with('-')).map(|found| found + at + 1).into_iter().collect() } else { Vec::new() };
                Self { told, no_files }
            }
            "grep" | "egrep" | "fgrep" | "rg" => {
                let search = Search::of(name, given);
                let is_of_one = search.places.len() == 1 && (!search.is_of_folders || name == "rg") && (is_somewhere || !given[search.places[0]].0.iter().all(|place| is_plain(place)));
                let told = if search.says_no_text { None } else { Some(search.told(is_of_one)) };
                let no_files = (0..given.len()).filter(|at| given[*at].1 == Role::Given && !search.places.contains(at)).collect();
                Self { told, no_files }
            }
            "sed" | "perl" if has_sign('i') || has(&["--in-place"]) => Self::nothing(),
            "sed" | "awk" | "gawk" | "jq" | "yq" => {
                let mut no_files = program(&["-e", "-f", "--expression", "--file", "--from-file"]);
                no_files.extend(words.iter().enumerate().filter(|(_, word)| matches!(**word, "-v" | "-F" | "--arg" | "-e")).map(|(at, _)| at + 1));
                no_files.extend(words.iter().enumerate().filter(|(_, word)| **word == "--arg").map(|(at, _)| at + 2));
                Self { told: Some(Told::Never), no_files }
            }
            "head" | "tail" => Self { told: Some(Told::Never), no_files: words.iter().enumerate().filter(|(_, word)| matches!(**word, "-n" | "-c")).map(|(at, _)| at + 1).collect() },
            "cargo" | "npm" | "pnpm" | "yarn" if matches!(words.first(), Some(&("run" | "exec" | "dlx" | "x"))) => Self { told: Some(Told::Never), no_files: (0..words.iter().position(|word| *word == "--").unwrap_or(words.len())).collect() },
            "go" if words.first() == Some(&"run") => Self { told: Some(Told::Never), no_files: vec![0] },
            "gzip" if !has_sign('c') && !has(&["--stdout", "--to-stdout"]) => Self::nothing(),
            "psql" if has_sign('a') || has_sign('e') || has(&["--echo-all", "--echo-queries"]) => Self { told: Some(Told::Never), no_files: Vec::new() },
            "jj" => Self { told: Some(Told::Never), no_files: (0..words.len()).collect() },
            "gh" | "glab" | "hg" | "svn" if words.iter().take(2).any(|word| *word == "diff") => Self { told: Some(Told::Diff), no_files: (0..words.len()).collect() },
            name if SHOWS.iter().any(|(program, shows)| *program == name && has(shows)) => Self { told: Some(Told::Never), no_files: Vec::new() },
            "make" => Self { told: Some(Told::Never), no_files: words.iter().enumerate().filter(|(_, word)| assigned(word).is_none()).map(|(at, _)| at).collect() },
            name if name.is_empty() || TELLS_NOTHING.contains(&name) && !words.iter().any(|word| word.starts_with("/dev/std") || word.starts_with("/dev/fd")) => Self::nothing(),
            name if INTERPRETERS.contains(&name) => Self { told: Some(Told::Never), no_files: Vec::new() },
            _ => Self { told: Some(Told::Never), no_files: values_of_options(&words) },
        }
    }
}

/// Whether a command that prints text has some of a file, and not only of what it is sent.
fn reads_a_file(name: &str, given: &[Given], no_files: &[usize]) -> bool {
    let is_one = |at: usize, (readings, role): &Given| match role {
        Role::Given => !no_files.contains(&at) && !first(readings).starts_with('-'),
        Role::Input => true,
        Role::Output | Role::Text => false,
    };
    matches!(name, "git" | "rg") || matches!(name, "grep" | "egrep" | "fgrep") && Search::of(name, given).is_of_folders || given.iter().enumerate().any(|(at, word)| is_one(at, word))
}

/// Whether `diff` goes through two folders, and shows the lines.
fn is_of_folders(given: &[Given]) -> bool {
    let has = |sign: char, long: &str| given.iter().any(|(readings, _)| first(readings) == long || first(readings).starts_with('-') && !first(readings).starts_with("--") && first(readings).contains(sign));
    has('r', "--recursive") && !has('q', "--brief")
}

/// Where the values stand of options that name no file: `--app "$X"`, `--port=$X`, `-DX="$X"`.
fn values_of_options(words: &[&str]) -> Vec<usize> {
    let mut found = Vec::new();
    for (at, word) in words.iter().enumerate() {
        let Some(option) = word.strip_prefix('-') else { continue };
        match option.split_once('=') {
            Some((name, _)) if is_plain(name) && (!word.starts_with("--") || NAMES_NO_FILE.contains(&name.trim_start_matches('-'))) && !name.to_ascii_lowercase().split(['-', '.', '_']).any(|part| NAMES_A_FILE.contains(&part)) => found.push(at),
            None if option.strip_prefix('-').is_some_and(|name| NAMES_NO_FILE.contains(&name)) => found.push(at + 1),
            _ => {}
        }
    }
    found
}

impl Shell {
    /// What one command does. `texts` are those that `<<` gives it.
    pub(super) fn command(&mut self, run: &Run, words: &[Given], texts: &[String]) {
        if run.depth > DEEPEST {
            return self.cannot_tell(ANY_PATH, run.text, Told::Never);
        }
        let start = Start::of(words);
        let other_folder = (0..start.at).find(|at| matches!(first(&words[*at].0), "-C" | "--chdir") && words[..*at].iter().any(|(readings, _)| first(readings) == "env")).and_then(|at| words.get(at + 1));
        if let Some((folder, _)) = other_folder {
            let before = self.folders.clone();
            self.enter(folder);
            self.command(run, &words[start.at..], texts);
            self.been_in(before);
            return;
        }
        for (readings, _) in &words[..start.at] {
            if let Some((name, _)) = assigned(first(readings)) {
                let is_added_to = name.ends_with('+');
                let values = if is_added_to { vec![PATH.to_string()] } else { readings.iter().filter_map(|word| Some(word.split_once('=')?.1.to_string())).collect() };
                self.set(name.trim_end_matches('+'), values);
            }
        }
        for name in words.iter().filter_map(|(readings, _)| first(readings).strip_suffix("++").or_else(|| first(readings).strip_suffix("--"))).filter(|name| !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_')) {
            self.set(name, vec![NUMBER.to_string()]);
        }
        let name = name_of(words, start.at).to_string();
        let given = &words[(start.at + 1).min(words.len())..];
        if let Some((readings, _)) = words.get(start.at).filter(|(readings, role)| *role == Role::Given && first(readings).trim().contains(' ') && first(readings).contains(char::is_alphabetic)) {
            let rest = given.iter().map(|(readings, _)| first(readings)).collect::<Vec<_>>().join(" ");
            readings.clone().iter().for_each(|command| self.read(&format!("{command} {rest}"), run.depth + 1));
        }
        self.set_values(&name, given);
        let is_said = matches!(name.as_str(), "echo" | "printf") && !start.feeds_names;
        match is_said {
            true => run.text.split_whitespace().filter(|word| word.contains(['/', '.'])).for_each(|word| self.say(word)),
            false => self.say(run.text),
        }
        self.keep_scripts(run, &name, given, texts);
        let kept = match name.as_str() {
            "cat" | "tee" | "git" | "gh" => &mut self.written,
            name if INTERPRETERS.contains(&name) => &mut self.programs,
            _ => &mut self.said,
        };
        texts.iter().for_each(|text| {
            kept.push_str(text);
            kept.push('\n');
        });
        let list = words[..start.at].windows(2).find(|two| matches!(first(&two[0].0), "-a" | "--arg-file")).filter(|_| start.feeds_names);
        list.into_iter().flat_map(|two| &two[1].0).for_each(|list| if !is_plain(list) { self.cannot_tell(&pattern(list), run.text, Told::Never) });
        let fed = match start.feeds_names {
            true if list.is_some() => vec![PATH.to_string()],
            true => names_from(run.before, &self.folders),
            false => Vec::new(),
        };
        if start.feeds_names && SHELLS.contains(&name.as_str()) {
            let mark = start.mark.as_deref().filter(|mark| !mark.is_empty());
            let arguments = std::mem::replace(&mut self.arguments, fed.clone());
            for name in mark.map_or(&fed[..1.min(fed.len())], |_| &fed[..]) {
                let filled: Vec<Given> = given.iter().map(|(readings, role)| (readings.iter().map(|word| mark.map_or_else(|| word.clone(), |mark| word.replace(mark, name))).collect(), *role)).collect();
                self.runs_another("sh", &Run { before: &[], ..*run }, &filled.into_iter().chain([(fed.clone(), Role::Given)]).collect::<Vec<_>>(), texts);
            }
            self.arguments = arguments;
            return self.words(words, None, false, &[], run.text);
        }
        if self.runs_another(&name, run, given, texts) {
            return self.words(words, None, false, &[], run.text);
        }
        self.run_script(run, words, start.at, given);
        let is_somewhere = self.folders.iter().any(|folder| !is_plain(folder));
        let does = Does::of(&name, given, is_somewhere);
        let told = if start.feeds_names { does.told.map(|told| match told { Told::Lines => Told::Several, Told::Object => Told::Never, told => told }) } else { does.told };
        let no_files: Vec<usize> = does.no_files.iter().map(|at| at + start.at + 1).collect();
        self.words(words, told, is_said, &no_files, run.text);
        if let (Some(told), Some(mark)) = (told, start.mark.as_ref().filter(|mark| !mark.is_empty())) {
            for word in given.iter().flat_map(|(readings, _)| readings).filter(|word| word.contains(mark.as_str())) {
                fed.iter().for_each(|name| self.cannot_tell(&pattern(&word.replace(mark.as_str(), name)), run.text, told));
            }
        } else if let Some(told) = told {
            fed.iter().for_each(|name| self.cannot_tell(&pattern(name), run.text, told));
        }
        let has_read = match &*name {
            _ if told.is_some() && reads_a_file(&name, given, &does.no_files) => self.copied.clone(),
            "set" | "printenv" | "export" | "declare" if given.iter().all(|(readings, _)| first(readings).starts_with('-')) && !run.text.contains('=') => self.sourced.clone(),
            "" if words.iter().any(|(readings, _)| first(readings) == "env") => self.sourced.clone(),
            _ => Vec::new(),
        };
        has_read.iter().for_each(|read| self.cannot_tell(&read.path, &read.by, Told::Never));
        match name.as_str() {
            "find" => self.found(run, given),
            "git" => self.git(run, given, told),
            "grep" | "egrep" | "fgrep" | "rg" => {
                if let Some(told) = told.filter(|_| !start.feeds_names) {
                    self.searched(run, &Search::of(&name, given), given, told);
                }
            }
            "tar" | "bsdtar" if given.iter().any(|(readings, _)| first(readings) == "--to-stdout" || (!first(readings).starts_with("--") && first(readings).contains('O') && !first(readings).contains('/'))) => self.cannot_tell(ANY_PATH, run.text, Told::Never),
            "unzip" if given.iter().any(|(readings, _)| first(readings).starts_with("-p")) => self.cannot_tell(ANY_PATH, run.text, Told::Never),
            "zip" => self.has_packed = true,
            "tar" | "bsdtar" if given.first().is_some_and(|(readings, _)| first(readings).contains('c') && !first(readings).contains('/')) => self.has_packed = true,
            "tar" | "bsdtar" | "unzip" if self.has_packed => add_new(&mut self.copied, &[Unknown { path: ANY_PATH.into(), by: run.text.to_string(), told: Told::Never }]),
            "jj" if given.iter().take(2).any(|(readings, _)| matches!(first(readings), "diff" | "show")) => self.cannot_tell(ANY_PATH, run.text, Told::Never),
            "diff" if is_of_folders(given) => self.cannot_tell_from_here(&[PATH.to_string()], run.text, Told::Diff),
            "gh" | "glab" | "hg" | "svn" if told == Some(Told::Diff) => self.cannot_tell(ANY_PATH, run.text, Told::Diff),
            "cp" | "ln" | "rsync" | "ditto" | "mv" | "scp" | "install" => {
                let fed = if start.feeds_names && fed.is_empty() { vec![PATH.to_string()] } else { fed.clone() };
                let words = given.iter().filter(|(_, role)| *role == Role::Given).flat_map(|(readings, _)| readings).chain(&fed);
                let from: Vec<Unknown> = words.filter(|word| !word.starts_with('-') && !is_plain(word)).map(|word| Unknown { path: pattern(word), by: run.text.to_string(), told: Told::Never }).collect();
                add_new(&mut self.copied, &from);
                let places: Vec<String> = given.iter().filter(|(readings, role)| *role == Role::Given && !first(readings).starts_with('-')).map(|(readings, _)| first(readings).trim_end_matches('/').to_string()).collect();
                if let Some((to, from)) = places.split_last().filter(|(to, _)| is_plain(to)) {
                    self.copies.extend(from.iter().take(MOST_COPIES).map(|from| (from.clone(), to.clone())));
                }
            }
            "cd" if given.iter().all(|(_, role)| *role != Role::Given) => self.enter(&["~".to_string()]),
            "cd" | "pushd" => self.enter(&given.iter().flat_map(|(readings, _)| readings).filter(|word| !word.starts_with('-') || word.as_str() == "-").cloned().collect::<Vec<_>>()),
            "awk" | "gawk" if given.iter().any(|(readings, _)| ["getline", "system(", "| \""].iter().any(|sign| first(readings).contains(sign))) => self.cannot_tell(ANY_PATH, run.text, Told::Never),
            "curl" => {
                let files: Vec<String> = given.iter().flat_map(|(readings, _)| readings).filter_map(|word| word.strip_prefix("file://")).filter(|word| !is_plain(word)).map(String::from).collect();
                self.cannot_tell_from_here(&files, run.text, Told::Never);
            }
            name if INTERPRETERS.contains(&name) => {
                let is_inline = given.iter().any(|(readings, _)| matches!(first(readings), "-c" | "-e" | "-p" | "-E" | "-r" | "--eval" | "--print"));
                let programs: Vec<&str> = given.iter().filter(|_| is_inline).map(|(readings, _)| first(readings)).chain(texts.iter().map(String::as_str)).collect();
                let is_sent_one = run.before.last().is_some_and(|last| !last.texts.is_empty()) && given.iter().all(|(readings, role)| *role != Role::Given || first(readings).starts_with('-'));
                let programs: Vec<&str> = programs.into_iter().chain(run.before.last().filter(|_| is_sent_one).into_iter().flat_map(|last| &last.texts).map(String::as_str)).collect();
                for program in &programs[if is_sent_one { programs.len() - 1 } else { programs.len() }..] {
                    self.programs.push_str(program);
                    self.programs.push('\n');
                }
                let has = |signs: &[&str]| programs.iter().any(|program| signs.iter().any(|sign| program.contains(sign)));
                if has(GOES_THROUGH_FILES) || (has(PUTS_TOGETHER) && has(READS)) {
                    self.cannot_tell(ANY_PATH, run.text, Told::Never);
                }
            }
            "make" | "gmake" | "ninja" => self.beside(given, "-C", run),
            "source" | "." if given.first().is_some_and(|(readings, _)| !is_plain(first(readings))) => {
                let from: Vec<Unknown> = given[0].0.iter().map(|word| Unknown { path: pattern(word), by: run.text.to_string(), told: Told::Never }).collect();
                add_new(&mut self.sourced, &from);
            }
            "source" | "." if given.iter().any(|(readings, _)| first(readings) == "/dev/stdin") => texts.iter().for_each(|text| self.read(text, run.depth + 1)),
            "trap" => given.iter().take(1).for_each(|(readings, _)| self.read(first(readings), run.depth + 1)),
            _ if !TELLS_NOTHING.contains(&name.as_str()) => {
                let at = given.windows(2).position(|two| SHELLS.contains(&first(&two[0].0).rsplit('/').next().unwrap_or_default()) && first(&two[1].0).starts_with('-') && first(&two[1].0).contains('c'));
                if let Some(at) = at {
                    self.command(&Run { depth: run.depth + 1, ..*run }, &given[at..], texts);
                }
            }
            _ => {}
        }
    }

    /// The words of a command as seen from the folder that `option` names.
    fn beside(&mut self, given: &[Given], option: &str, run: &Run) {
        let Some(at) = given.iter().position(|(readings, _)| first(readings) == option) else { return };
        let before = self.folders.clone();
        self.enter(&given.get(at + 1).map(|(readings, _)| readings.clone()).unwrap_or_default());
        self.words(&given[at..], None, false, &[], run.text);
        self.been_in(before);
    }

    /// Goes back to `folders`. What was printed meanwhile can be from the others.
    fn been_in(&mut self, folders: Vec<String>) {
        let others = std::mem::replace(&mut self.folders, folders);
        self.visited.extend(others.into_iter().filter(|folder| is_plain(folder)));
        self.visited.dedup();
    }

    /// Notes the texts that a command writes into a file, which a later one can run.
    fn keep_scripts(&mut self, run: &Run, name: &str, given: &[Given], texts: &[String]) {
        let file = match name {
            "cat" | "echo" | "printf" => given.iter().find(|(_, role)| *role == Role::Output),
            "tee" => given.iter().find(|(readings, role)| *role == Role::Given && !first(readings).starts_with('-')),
            _ => None,
        };
        let Some((file, _)) = file.filter(|_| self.scripts.len() < MOST_COPIES) else { return };
        let words: Vec<&str> = given.iter().filter(|(_, role)| *role == Role::Given).map(|(readings, _)| first(readings)).collect();
        let text = match name {
            "echo" | "printf" => words.join(" ").replace("\\n", "\n"),
            "tee" if texts.is_empty() => run.before.last().map(|last| last.texts.concat()).unwrap_or_default(),
            _ => texts.concat(),
        };
        if !text.is_empty() {
            self.scripts.push((first(file).trim_start_matches("./").to_string(), text));
        }
    }

    /// Reads a script that the same command line wrote, where a command runs it.
    fn run_script(&mut self, run: &Run, words: &[Given], at: usize, given: &[Given]) {
        let name = name_of(words, at);
        let word = words.get(at).map_or("", |(readings, _)| first(readings));
        let runs_one = SHELLS.contains(&name) || INTERPRETERS.contains(&name) || matches!(name, "source" | ".");
        let script = if runs_one { given.iter().map(|(readings, _)| first(readings)).find(|word| !word.starts_with('-')).unwrap_or_default() } else { word };
        let script = script.trim_start_matches("./");
        let texts: Vec<String> = self.scripts.iter().filter(|(file, _)| !script.is_empty() && (file == script || file.rsplit('/').next() == script.rsplit('/').next())).map(|(_, text)| text.clone()).collect();
        for text in texts {
            self.scripts_run += 1;
            if self.scripts_run > MOST_SCRIPTS_RUN {
                return self.cannot_tell(ANY_PATH, run.text, Told::Never);
            }
            let is_for_a_shell = SHELLS.contains(&name) || matches!(name, "source" | ".") || (!runs_one && !["python", "node", "ruby", "perl"].iter().any(|other| text.lines().next().is_some_and(|line| line.contains(other))));
            if is_for_a_shell {
                self.read(&text, run.depth + 1);
            } else {
                if [GOES_THROUGH_FILES, PUTS_TOGETHER].iter().any(|signs| signs.iter().any(|sign| text.contains(sign))) {
                    self.cannot_tell(ANY_PATH, run.text, Told::Never);
                }
                self.programs.push_str(&text);
                self.programs.push('\n');
            }
        }
    }

    /// The values that a command gives names.
    fn set_values(&mut self, name: &str, given: &[Given]) {
        let word = |at: usize| given.get(at).map_or("", |(readings, _)| first(readings));
        match name {
            "for" | "select" => {
                let values: Vec<String> = given.iter().skip(2).flat_map(|(readings, _)| readings.clone()).collect();
                self.set(word(0), if values.is_empty() { vec![PATH.to_string()] } else { values });
            }
            "read" | "mapfile" | "readarray" => given.iter().filter(|(_, role)| *role == Role::Given).flat_map(|(readings, _)| readings).filter(|word| !word.starts_with('-')).for_each(|word| self.set(word, vec![PATH.to_string()])),
            "printf" if word(0) == "-v" => self.set(word(1), vec![PATH.to_string()]),
            "set" => {
                let after = given.iter().skip_while(|(readings, _)| first(readings) != "--").skip(1).flat_map(|(readings, _)| readings.clone()).collect::<Vec<_>>();
                if !after.is_empty() {
                    self.arguments = after;
                }
            }
            "export" | "local" | "declare" | "readonly" => {
                for (readings, _) in given {
                    if let Some((name, _)) = readings.first().and_then(|word| word.split_once('=')) {
                        self.set(name, readings.iter().filter_map(|word| Some(word.split_once('=')?.1.to_string())).collect());
                    }
                }
            }
            _ => {}
        }
    }

    /// Runs what a shell, `ssh` or `docker exec` was told to run. Whether the command was one of
    /// these.
    fn runs_another(&mut self, name: &str, run: &Run, given: &[Given], texts: &[String]) -> bool {
        let depth = run.depth + 1;
        let joined = |words: &[Given]| words.iter().map(|(readings, _)| first(readings)).collect::<Vec<_>>().join(" ");
        let skip_options = |mut at: usize, takes_a_word: &[&str]| {
            while let Some(option) = given.get(at).map(|(readings, _)| first(readings)).filter(|word| word.starts_with('-')) {
                at += 1 + usize::from(takes_a_word.contains(&option));
            }
            at
        };
        match name {
            name if SHELLS.contains(&name) => {
                let mut at = 0;
                let (mut has_a_script, mut reads_its_input) = (false, false);
                while let Some(option) = given.get(at).filter(|(_, role)| *role == Role::Given).map(|(readings, _)| first(readings)).filter(|word| word.starts_with(['-', '+'])) {
                    let is_short = !option.starts_with("--");
                    has_a_script |= is_short && option.contains('c');
                    reads_its_input |= option == "-s";
                    at += 1 + usize::from(is_short && option.ends_with(['o', 'O']) || matches!(option, "--rcfile" | "--init-file"));
                }
                let at = at.min(given.len());
                if let Some((script, _)) = given.get(at).filter(|_| has_a_script) {
                    let arguments: Vec<String> = given[at + 1..].iter().flat_map(|(readings, _)| readings.clone()).collect();
                    script.iter().for_each(|script| self.read_with(script, arguments.clone(), depth));
                    return true;
                }
                let sent: Vec<String> = texts.iter().cloned().chain(given.iter().filter(|(_, role)| *role == Role::Text).map(|(readings, _)| first(readings).to_string())).collect();
                sent.iter().for_each(|text| self.read(text, depth));
                let reads_what_it_is_sent = (reads_its_input || given.get(at).is_none_or(|(_, role)| *role != Role::Given)) && sent.is_empty();
                if let Some(last) = run.before.last().filter(|_| reads_what_it_is_sent) {
                    let name = name_of(&last.given, Start::of(&last.given).at);
                    match name {
                        "echo" | "printf" => self.read(&joined(&last.given[1..]), depth),
                        "cat" if !last.texts.is_empty() => last.texts.iter().for_each(|text| self.read(text, depth)),
                        "curl" | "wget" => {}
                        _ => self.cannot_tell(ANY_PATH, run.text, Told::Never),
                    }
                }
                !sent.is_empty()
            }
            "eval" => {
                self.read(&joined(given), depth);
                true
            }
            "ssh" => {
                let at = skip_options(0, SSH_TAKES_A_WORD) + 1;
                given.get(at..).filter(|words| !words.is_empty()).into_iter().for_each(|words| self.read(&joined(words), depth));
                texts.iter().for_each(|text| self.read(text, depth));
                true
            }
            "docker" | "podman" | "docker-compose" | "kubectl" => {
                let Some(at) = given.iter().take(4).position(|(readings, _)| matches!(first(readings), "exec" | "run")) else { return name != "kubectl" };
                let at = skip_options(skip_options(at + 1, DOCKER_TAKES_A_WORD) + 1, DOCKER_TAKES_A_WORD);
                if let Some(words) = given.get(at..).filter(|words| !words.is_empty()) {
                    let inside = words.iter().flat_map(|(readings, _)| readings).filter(|word| word.starts_with('/') && word.len() < COMMAND_SEEN);
                    self.named.extend(inside.flat_map(|word| word.match_indices('/').skip(1).map(|(at, _)| word[at + 1..].to_string())));
                    self.command(&Run { depth, ..*run }, words, texts);
                }
                true
            }
            _ => false,
        }
    }

    /// The words of a command, each seen from every folder it can be in.
    fn words(&mut self, words: &[Given], told: Option<Told>, is_said: bool, no_files: &[usize], by: &str) {
        let command = by.split_whitespace().next().unwrap_or_default().to_string();
        for (at, (readings, role)) in words.iter().enumerate() {
            let told = match role {
                Role::Given => told.filter(|_| !no_files.contains(&at)),
                Role::Input => Some(Told::Never),
                Role::Output | Role::Text => None,
            };
            for reading in readings {
                let parts: Vec<&str> = reading.split(['=', ':']).collect();
                let is_a_file_of_git = told == Some(Told::Object) && parts.len() > 1;
                let is_known = told.is_some_and(|told| matches!(told, Told::Diff | Told::Object)) && parts.len() > 1 && is_plain(parts[parts.len() - 1]);
                let told = if is_a_file_of_git { Some(Told::Never) } else { told };
                self.word(reading, told.filter(|_| !is_known), is_said, &command, by);
                parts.iter().skip(1).for_each(|part| self.word(part, told, is_said, &command, by));
            }
        }
    }

    fn word(&mut self, word: &str, told: Option<Told>, is_said: bool, command: &str, by: &str) {
        let originals: Vec<String> = self.copies.iter().take(MOST_COPIES).filter_map(|(from, to)| Some((from, word.strip_prefix(to.as_str())?.strip_prefix('/')?))).flat_map(|(from, rest)| {
            let name = from.rsplit('/').next().unwrap_or_default();
            [Some(join(from, rest)), rest.strip_prefix(name).filter(|_| !name.is_empty()).map(|rest| format!("{from}{rest}"))]
        }).flatten().collect();
        for word in std::iter::once(word).chain(originals.iter().map(String::as_str)) {
            self.word_itself(word, told, is_said, command, by);
        }
    }

    fn word_itself(&mut self, word: &str, told: Option<Told>, is_said: bool, command: &str, by: &str) {
        if told.is_some() && SAVED_RESULTS.iter().any(|folder| word.contains(folder)) {
            self.cannot_tell(ANY_PATH, by, Told::Lines);
        }
        if word.contains(' ') && !is_plain(word) {
            for part in word.split(' ').filter(|part| !part.is_empty()) {
                self.word_itself(part, told, is_said, command, by);
            }
        }
        let from_here = ["~+/", "/proc/self/cwd/"].iter().find_map(|here| word.strip_prefix(here));
        let word = &*numbered(from_here.unwrap_or(word));
        let looks_like_one = word.contains(['/', '.', PATH, NAME, ONE]);
        let is_an_option = word.starts_with('-') && !word.contains(['/', '=']);
        for folder in self.folders.clone() {
            let path = join(&folder, word);
            if is_plain(&path) {
                if !is_said || looks_like_one {
                    self.named.push(path);
                }
            } else if let Some(told) = told.filter(|_| !is_an_option && (looks_like_one || is_plain(word) && word != command)) {
                self.cannot_tell(&pattern(&path), by, told);
            }
        }
    }

    /// Each of `paths` as seen from every folder that the command can be in, as a pattern.
    fn cannot_tell_from_here(&mut self, paths: &[String], by: &str, told: Told) {
        for folder in self.folders.clone() {
            paths.iter().for_each(|path| self.cannot_tell(&pattern(&join(&folder, path)), by, told));
        }
    }

    fn searched(&mut self, run: &Run, search: &Search, given: &[Given], told: Told) {
        if !search.is_of_folders {
            return;
        }
        let places: Vec<String> = search.places.iter().flat_map(|at| given[*at].0.clone()).collect();
        let is_sent_text = search.takes_text_first && !run.before.is_empty() && places.is_empty();
        if !is_sent_text {
            self.cannot_tell_from_here(&below(&places, &search.names), run.text, told);
        }
    }

    /// What git shows of files that stand in its history, or in the whole project.
    fn git(&mut self, run: &Run, given: &[Given], told: Option<Told>) {
        let (at, folders) = git_command(given);
        if !folders.is_empty() {
            let before = self.folders.clone();
            self.enter(&folders);
            self.words(&given[at..], told.filter(|told| *told == Told::Never), false, &[], run.text);
            self.been_in(before);
        }
        let words: Vec<&str> = given[at..].iter().flat_map(|(readings, _)| readings).map(String::as_str).collect();
        let command = words.first().copied().unwrap_or_default();
        if matches!(command, "clone" | "worktree") {
            let places: Vec<&str> = given[at..].iter().skip(1).filter(|(_, role)| *role == Role::Given).map(|(readings, _)| first(readings)).filter(|word| !word.starts_with('-')).collect();
            match places[..] {
                ["add", to, ..] if command == "worktree" => self.copies.push((".".into(), to.trim_end_matches('/').into())),
                [from, to] if command == "clone" => self.copies.push((from.into(), to.trim_end_matches('/').into())),
                _ => {}
            }
        }
        let Some(told) = told else { return };
        let places: Vec<String> = words.iter().skip_while(|word| **word != "--").skip(1).filter(|word| ![":!", ":^", ":(exclude"].iter().any(|start| word.starts_with(start))).map(|word| if word.starts_with(':') { PATH.to_string() } else { word.to_string() }).map(|word| word.replace(['*', NAME], &PATH.to_string()).replace('?', &ONE.to_string())).collect();
        let is_one_file = command == "show" && words.iter().skip(1).any(|word| !word.starts_with('-') && word.contains(':') && !word.starts_with(':'));
        let is_of_named_files = command == "diff" && words.contains(&"--no-index");
        let of_folders = match command {
            "show" => !is_one_file,
            "diff" => !is_of_named_files,
            "cat-file" => words.iter().any(|word| word.starts_with("--batch")),
            "blame" | "annotate" => false,
            _ => true,
        };
        if of_folders {
            let is_plain_show = command == "show" && words.iter().all(|word| is_plain(word));
            let told = if is_plain_show { Told::Diff } else { told };
            match places.is_empty() && command != "grep" || words.iter().any(|word| *word == ":/" || word.starts_with(":(top")) {
                true => self.cannot_tell(ANY_PATH, run.text, told),
                false => self.cannot_tell_from_here(&below(&places, &[]), run.text, told),
            }
        }
    }

    /// `find` with a command for each file names none of them: any one below its folders with a
    /// name that it looks for.
    fn found(&mut self, run: &Run, given: &[Given]) {
        let begins: Vec<usize> = given.iter().enumerate().filter(|(_, (readings, _))| first(readings).starts_with("-exec") || first(readings).starts_with("-ok")).map(|(at, _)| at).take(MOST_COPIES).collect();
        begins.into_iter().for_each(|at| self.found_one(run, given, at));
    }

    /// The command at `at` of a `find`.
    fn found_one(&mut self, run: &Run, given: &[Given], at: usize) {
        let sub: Vec<Given> = given[at + 1..].iter().take_while(|(readings, _)| !matches!(first(readings), ";" | "+")).cloned().collect();
        let names = found_names(given);
        let start = Start::of(&sub);
        let name = name_of(&sub, start.at);
        let own = &sub[(start.at + 1).min(sub.len())..];
        if SHELLS.contains(&name) {
            let arguments: Vec<String> = names.iter().flat_map(|name| self.folders.iter().map(move |folder| join(folder, name))).collect();
            let script = own.iter().position(|(readings, _)| !first(readings).starts_with('-'));
            for script in script.into_iter().flat_map(|at| own[at].0.clone()) {
                let arguments = if arguments.len() > 4 { vec![PATH.to_string()] } else { arguments.clone() };
                let filled: Vec<String> = if script.contains("{}") { arguments.iter().map(|name| script.replace("{}", name)).collect() } else { vec![script] };
                filled.iter().for_each(|script| self.read_with(script, arguments.clone(), run.depth + 1));
            }
            return;
        }
        if COPIES.contains(&name) {
            let from: Vec<Unknown> = names.iter().map(|name| Unknown { path: pattern(name), by: run.text.to_string(), told: Told::Never }).collect();
            add_new(&mut self.copied, &from);
        }
        let Some(told) = Does::of(name, own, false).told else { return };
        let told = match told {
            Told::Lines => Told::Several,
            Told::Several | Told::Search => told,
            _ => Told::Never,
        };
        let names: Vec<String> = match name {
            "grep" | "egrep" | "fgrep" | "rg" if own.iter().any(|(readings, _)| first(readings).starts_with('-') && !first(readings).starts_with("--") && first(readings).contains(['r', 'R'])) => names.iter().flat_map(|name| [name.clone(), format!("{name}/{PATH}")]).collect(),
            _ => match own.iter().map(|(readings, _)| first(readings)).find(|word| word.contains("{}/")) {
                Some(word) => names.iter().map(|name| word.replace("{}", name)).collect(),
                None => names,
            },
        };
        self.cannot_tell_from_here(&names, run.text, told);
    }
}

/// What is in `places` (all there is when there are none), where it has one of `names`, whose `*`
/// stands for a dot in front too.
fn below(places: &[String], names: &[String]) -> Vec<String> {
    let all = [".".to_string()];
    let places = if places.is_empty() { &all[..] } else { places };
    let names: Vec<String> = names.iter().map(|name| name.replace(['*', NAME], &PATH.to_string()).replace('?', &ONE.to_string())).collect();
    places.iter().flat_map(|place| {
        let itself = Some(place.clone()).filter(|place| place != "." && names.is_empty());
        let any = join(place, &PATH.to_string());
        let named: Vec<String> = if names.is_empty() { vec![any] } else { names.iter().map(|name| format!("{any}/{name}")).collect() };
        itself.into_iter().chain(named)
    }).collect()
}

/// What the files look like that `find` finds.
fn found_names(given: &[Given]) -> Vec<String> {
    let words: Vec<&str> = given.iter().filter_map(|(readings, _)| readings.first()).map(String::as_str).collect();
    let folders: Vec<String> = given.iter().take_while(|(readings, _)| !first(readings).starts_with(['-', '(', '!'])).flat_map(|(readings, _)| readings.clone()).collect();
    below(&folders, &looked_for(&words[words.iter().position(|word| word.starts_with(['-', '(', '!'])).unwrap_or(words.len())..]).unwrap_or_default())
}

/// The names that `find` looks for, when it looks for nothing else.
fn looked_for(words: &[&str]) -> Option<Vec<String>> {
    let does = |word: &str| word.starts_with("-exec") || word.starts_with("-ok") || word.starts_with("-print");
    let tests = &words[..words.iter().position(|word| does(word)).unwrap_or(words.len())];
    let pruned = tests.iter().rposition(|word| *word == "-prune").map_or(0, |at| at + 1);
    let tests = tests[pruned..].strip_prefix(&["-o"]).unwrap_or(&tests[pruned..]);
    let mut names = Vec::new();
    let mut is_named = false;
    let mut at = 0;
    while at < tests.len() {
        match tests[at] {
            "!" | "-not" => {
                at += 1;
                if tests.get(at) == Some(&"(") {
                    at += tests[at..].iter().position(|word| *word == ")")?;
                } else {
                    at += 1;
                }
            }
            "-name" | "-iname" => {
                names.push(tests.get(at + 1)?.to_string());
                is_named = true;
                at += 1;
            }
            "-o" | "-or" | "," if !std::mem::take(&mut is_named) => return None,
            _ => {}
        }
        at += 1;
    }
    is_named.then_some(names)
}

/// The names that commands send to `xargs`, as patterns.
fn names_from(before: &[Stage], folders: &[String]) -> Vec<String> {
    let any = vec![PATH.to_string()];
    for stage in before.iter().rev() {
        let start = Start::of(&stage.given);
        let given = &stage.given[(start.at + 1).min(stage.given.len())..];
        let plain = || given.iter().filter(|(readings, role)| *role == Role::Given && !first(readings).starts_with('-')).flat_map(|(readings, _)| readings.clone()).collect::<Vec<_>>();
        let names = match name_of(&stage.given, start.at) {
            "head" | "tail" | "sort" | "uniq" | "tr" | "shuf" if given.iter().all(|(readings, role)| *role == Role::Given && !first(readings).contains('/')) => continue,
            name @ ("grep" | "egrep" | "fgrep" | "rg") => {
                let search = Search::of(name, given);
                match (search.places.is_empty() && !search.is_of_folders, search.says_no_text) {
                    (true, false) => continue,
                    (_, true) => below(&search.places.iter().flat_map(|at| given[*at].0.clone()).collect::<Vec<_>>(), &search.names),
                    _ => return any,
                }
            }
            "find" => found_names(given),
            "ls" => below(&plain(), &[]).into_iter().chain([NAME.to_string()]).collect(),
            "echo" | "printf" => plain().iter().flat_map(|text| text.split_whitespace().map(String::from).collect::<Vec<_>>()).collect(),
            "git" => {
                let (at, _) = git_command(given);
                match given.get(at).map(|(readings, _)| first(readings)) {
                    Some("ls-files") => below(&given[at + 1..].iter().flat_map(|(readings, _)| readings).filter(|word| !word.starts_with('-')).map(|word| word.replace(['*', NAME], &PATH.to_string())).collect::<Vec<_>>(), &[]),
                    _ => return any,
                }
            }
            _ => return any,
        };
        return if names.len() > 16 { any } else { folders.iter().flat_map(|folder| names.iter().map(move |name| join(folder, name))).collect() };
    }
    any
}
