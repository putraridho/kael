//! Whether a shell command only reads, for a mode that changes nothing.
//!
//! Judged as typed, once, so it covers more than an "always" rule could (see
//! [`crate::domain::bash_rule`]): the words are known, and no other command will ever match.
//! It is an allow-list down to the flags. A few programs only print whatever they are given
//! ([`PRINTS`]). Any other may be given only the flags in [`flags`] and only as many operands as
//! it reads, because a command that looks harmless writes through either (`sort -o`, `uniq in
//! out`, `git tag --format --list new`), and a wildcard can turn into both.

use std::path::Path;

use crate::domain::command_class::SYSTEM_BIN_DIRS;
use crate::domain::grantable::PathFacts;
use crate::domain::shell_words::{split_script, without_time_wrapper, Word};

mod flags;
mod scripts;

use flags::{Flags, Parsed};

/// What a shell command reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reads {
    /// It only reads, and only inside the project.
    Here,
    /// It only reads, but names a place outside the project, asks a service or prints secrets.
    Elsewhere,
    /// It changes something, runs other code, or cannot be told.
    Not,
}

/// One simple command: the program without its folder, and its arguments.
type Simple<'a> = (&'a str, &'a [Word]);

/// What `command`, run in the folder `project`, reads: what the worst of its simple commands does.
pub fn reads(command: &str, project: &Path) -> Reads {
    reads_impl(command, project, None)
}

/// [`reads`], resolving existing paths through `facts` so symlinks that leave `project`
/// classify as [`Reads::Elsewhere`].
pub fn reads_with_facts(command: &str, project: &Path, facts: &dyn PathFacts) -> Reads {
    reads_impl(command, project, Some(facts))
}

fn reads_impl(command: &str, project: &Path, facts: Option<&dyn PathFacts>) -> Reads {
    let Ok(segments) = split_script(command) else { return Reads::Not };
    let Some(commands) = segments.iter().map(|segment| simple(segment)).collect::<Option<Vec<Simple>>>() else { return Reads::Not };
    let mut cwd = project.to_path_buf();
    let mut each = Reads::Here;
    for command in &commands {
        each = each.max(command_reads(*command, project, &cwd, facts));
        if command.0 == "cd" && command.1.len() == 1 && !command.1[0].glob && !command.1[0].text.starts_with('-') {
            let dir = &command.1[0].text;
            if !is_outside(dir, project, &cwd, facts) {
                cwd = if Path::new(dir).is_absolute() || Path::new(dir).has_root() { Path::new(dir).to_path_buf() } else { cwd.join(dir) };
            }
        }
    }
    let named_elsewhere = commands.iter().enumerate().any(|(at, (name, _))| *name == "xargs" && !lists_files(&commands[..at]));
    each.max(if named_elsewhere || git_in_a_subfolder(&commands, project) { Reads::Elsewhere } else { Reads::Here })
}

/// Assignments that may stand before a command, with the values they may have (none listed: any).
const HARMLESS_ENV: &[(&str, &[&str])] = &[
    ("NO_COLOR", &[]), ("FORCE_COLOR", &[]), ("CLICOLOR", &[]), ("CI", &[]), ("TZ", &[]), ("LC_ALL", &[]), ("LANG", &[]), ("COLUMNS", &[]),
    ("PAGER", &["cat", ""]), ("GIT_PAGER", &["cat", ""]), ("GIT_OPTIONAL_LOCKS", &["0"]),
];

fn is_harmless_env(word: &Word) -> bool {
    let Some((name, value)) = word.text.split_once('=').filter(|_| !word.quoted) else { return false };
    HARMLESS_ENV.iter().any(|(n, values)| *n == name && (values.is_empty() || values.contains(&value)))
}

/// The program and arguments of a segment, without an assignment or a `timeout` in front. `None`
/// when the program is quoted, a wildcard, or in a folder that is not the system's.
fn simple(segment: &[Word]) -> Option<Simple<'_>> {
    let words = &segment[segment.iter().take_while(|w| is_harmless_env(w)).count()..];
    let texts: Vec<String> = words.iter().map(|w| w.text.clone()).collect();
    let (program, args) = words[words.len() - without_time_wrapper(&texts).len()..].split_first()?;
    let (dir, name) = program.text.rsplit_once('/').unwrap_or(("", &program.text));
    let of_the_system = !program.text.contains('/') || SYSTEM_BIN_DIRS.contains(&dir);
    (!program.quoted && (!program.glob || program.text == "[") && of_the_system).then_some((name, args))
}

/// Programs that only print, whatever flags and files they are given.
const PRINTS: &[&str] = &[
    "ls", "cat", "tac", "rev", "head", "tail", "grep", "egrep", "fgrep", "kael-grep", "jev-grep", "wc", "nl", "cut", "tr", "column", "comm", "paste", "od", "hexdump",
    "stat", "du", "df", "diff", "cmp", "md5sum", "sha1sum", "sha256sum", "sha512sum", "shasum", "b3sum", "cksum", "basename", "dirname", "realpath", "readlink", "pwd", "echo",
    "which", "type", "whoami", "id", "uname", "nproc", "seq", "sleep", "true", "false", "jq",
];

/// The ones a `find -exec` or `xargs` may run on the files it is given.
const PRINTS_FILES: &[&str] = &[
    "cat", "head", "tail", "grep", "egrep", "fgrep", "wc", "nl", "ls", "stat", "du", "md5sum", "sha1sum", "sha256sum", "basename", "dirname", "echo",
];

fn command_reads((name, args): Simple, project: &Path, cwd: &Path, facts: Option<&dyn PathFacts>) -> Reads {
    let texts: Vec<&str> = args.iter().map(|w| w.text.as_str()).collect();
    let here = |yes: bool| if yes { Reads::Here } else { Reads::Not };
    let known = |flags: &Flags| here(flags.parse(args).is_some());
    let mut pattern = None;
    if args.iter().any(|word| word.glob) && !takes_wildcards(name, args) {
        return Reads::Not;
    }
    let does = match name {
        _ if asks_version(flags::VERSIONS, name, &texts) => Reads::Here,
        _ if asks_version(flags::TOOLCHAINS, name, &texts) => Reads::Elsewhere,
        "grep" | "egrep" | "fgrep" => {
            pattern = flags::GREP.parse(args).and_then(|parsed| parsed.operands.first().copied());
            Reads::Here
        }
        "tail" => here(!texts.iter().any(|arg| follows(arg))),
        "wc" | "du" if texts.iter().any(|arg| arg.starts_with("--f")) => Reads::Elsewhere,
        _ if name.ends_with("sum") && texts.iter().any(|arg| arg.starts_with("--c") || arg.starts_with('-') && !arg.starts_with("--") && arg.contains('c')) => Reads::Elsewhere,
        "jq" if texts.iter().any(|arg| jq_looks_away(arg)) => Reads::Elsewhere,
        _ if PRINTS.contains(&name) => Reads::Here,
        "printf" => here(!evaluates(&texts) && !texts.first().is_some_and(|format| format.starts_with('-') || sets_a_variable(format))),
        "test" => here(!evaluates(&texts)),
        "[" => here(texts.last() == Some(&"]") && !evaluates(&texts)),
        "cd" => here(args.len() == 1 && !args[0].glob && !texts[0].starts_with('-')),
        "command" => here(matches!(texts.first(), Some(&("-v" | "-V")))),
        "env" => if texts.is_empty() { Reads::Elsewhere } else { Reads::Not },
        "printenv" | "ps" => Reads::Elsewhere,
        "date" => here(texts.iter().all(|arg| arg.starts_with('+') || arg.starts_with("-I") || matches!(*arg, "-u" | "-R"))),
        "git" => git_reads(args),
        "rg" => match flags::RG.parse(args) {
            Some(parsed) => {
                pattern = (!parsed.has(&["e", "regexp", "files"])).then(|| parsed.operands.first().copied()).flatten();
                Reads::Here
            }
            None => Reads::Not,
        },
        "fd" | "fdfind" => known(&flags::FD),
        "sort" => known(&flags::SORT),
        "tree" => known(&flags::TREE),
        "file" => known(&flags::FILE),
        "uniq" => here(flags::UNIQ.parse(args).is_some_and(|parsed| parsed.operands.len() <= 1)),
        "find" => find_reads(args, project, cwd, facts),
        "xargs" => xargs_reads(args, project, cwd, facts),
        "sed" => {
            let (script, does) = sed_reads(args);
            pattern = script;
            does
        }
        "awk" | "gawk" | "mawk" => match flags::AWK.parse(args).and_then(|parsed| parsed.operands.first().copied()) {
            Some(program) if !program.glob => {
                pattern = Some(program);
                scripts::awk_reads(&program.text)
            }
            _ => Reads::Not,
        },
        _ => service_reads(name, args),
    };
    does.max(places(args, pattern, project, cwd, facts))
}

/// Whether file names may take the place of a word: not where one more word changes what the
/// command does, as after `git config`, `test` or `uniq`.
fn takes_wildcards(name: &str, args: &[Word]) -> bool {
    match name {
        "git" => git_command(args).is_some_and(|(command, _)| matches!(command, "diff" | "log" | "show" | "blame" | "ls-files" | "grep" | "status" | "check-ignore")),
        "find" | "rg" | "fd" | "fdfind" | "sort" | "tree" | "file" | "sed" | "awk" | "gawk" | "mawk" => true,
        _ => PRINTS.contains(&name),
    }
}

/// Bash's `printf %n` stores a number in the variable that an argument names, `PATH` too.
fn sets_a_variable(format: &str) -> bool {
    format.split('%').skip(1).any(|rest| rest.trim_start_matches(|c| " #+-'.*0123456789hlLqjzt".contains(c)).starts_with('n'))
}

fn asks_version(programs: &[(&str, &[&str])], name: &str, args: &[&str]) -> bool {
    matches!(args, [flag] if programs.iter().any(|(program, flags)| *program == name && flags.contains(flag)))
}

/// `tail -f` never ends.
fn follows(arg: &str) -> bool {
    arg.starts_with("--f") || arg.starts_with("--r") || arg.starts_with('-') && !arg.starts_with("--") && arg.contains(['f', 'F'])
}

/// Bash runs a `$(…)` in an array subscript wherever it takes a name (`test -v 'a[$(x)]'`) or, in
/// some shells, a number, quoted or not.
fn evaluates(args: &[&str]) -> bool {
    args.iter().any(|arg| arg.contains(['$', '`']) || matches!(*arg, "-v" | "-R"))
}

/// Whether an argument of `jq` is its program and names the environment or another file (these
/// words, unless they are the name of a field, `.env`), or is a flag that reads the program from one.
fn jq_looks_away(program: &str) -> bool {
    if program.starts_with("--fr") || program.starts_with("--ru") || program.starts_with('-') && !program.starts_with("--") && program.contains(['f', 'L']) {
        return true;
    }
    let is_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
    ["env", "ENV", "import", "include"].iter().any(|word| {
        program.match_indices(word).any(|(at, _)| {
            let before = program[..at].chars().next_back();
            let after = program[at + word.len()..].chars().next();
            !before.is_some_and(|c| is_name(c) || c == '.') && !after.is_some_and(is_name)
        })
    })
}

/// Git's words after the options every command takes, and whether they are harmless.
fn git_command(args: &[Word]) -> Option<(&str, &[Word])> {
    let mut args = args;
    loop {
        let texts: Vec<&str> = args.iter().take(2).map(|w| w.text.as_str()).collect();
        args = match texts[..] {
            ["--no-pager" | "-P" | "--no-optional-locks" | "--literal-pathspecs", ..] => &args[1..],
            ["-C", _] if !args[1].glob => &args[2..],
            ["-c", "core.pager=cat" | "color.ui=never" | "color.ui=false" | "color.ui=always"] => &args[2..],
            _ => break,
        };
    }
    let (command, rest) = args.split_first()?;
    (!command.glob).then_some((command.text.as_str(), rest))
}

/// What a git command reads. Beyond its flags ([`flags::GIT`]): `%G?` in a format runs the program
/// that checks signatures; `:/` and `:(top)` start at the repository's top, which can be above the
/// project; `stash`, `worktree` and `submodule` need their reading command first (`git stash -m
/// list` stashes); `branch` and `tag` create what they are given unless they are told to list;
/// `config` reads a setting named alone and sets one named with a value (`edit` has no dot); and
/// another address for `ls-remote` may name a program to run (`ext::`, a repository on this disk).
fn git_reads(args: &[Word]) -> Reads {
    let Some((command, rest)) = git_command(args) else { return Reads::Not };
    let Some((_, known)) = flags::GIT.iter().find(|(name, _)| *name == command) else { return Reads::Not };
    let Some(parsed) = known.parse(rest) else { return Reads::Not };
    let operands = parsed.texts();
    let here = |yes: bool| if yes { Reads::Here } else { Reads::Not };
    if rest.iter().any(|word| word.text.contains("%G") || word.text.contains("%(signature")) {
        return Reads::Not;
    }
    if operands.iter().any(|path| path.starts_with(":/") || path.starts_with(":(")) {
        return Reads::Elsewhere;
    }
    let first = rest.first().map(|word| word.text.as_str());
    match command {
        "branch" | "tag" => here(operands.is_empty() || parsed.has(&["list", "l", "merged", "no-merged", "contains", "no-contains", "points-at"])),
        "reflog" => here(!matches!(operands.first(), Some(&("delete" | "expire" | "drop" | "write")))),
        "stash" => here(matches!(first, Some("list" | "show"))),
        "worktree" => here(first == Some("list") && operands.len() == 1),
        "submodule" => here(matches!(first, None | Some("status"))),
        "symbolic-ref" => here(operands.len() == 1),
        "remote" => match operands[..] {
            [] | ["get-url", _] => Reads::Here,
            ["show", ..] => Reads::Elsewhere,
            _ => Reads::Not,
        },
        "config" if operands.len() == 1 && operands[0].contains('.') || parsed.has(&["get", "get-all", "get-regexp", "get-urlmatch", "list", "l"]) || matches!(operands.first(), Some(&("get" | "list"))) => Reads::Elsewhere,
        "config" => Reads::Not,
        "ls-remote" if operands.iter().all(|remote| !remote.contains("::") && !remote.starts_with(['.', '/'])) => Reads::Elsewhere,
        "ls-remote" => Reads::Not,
        _ => Reads::Here,
    }
}

/// `find` with tests and actions that change nothing; `-exec` only with a program that prints.
fn find_reads(args: &[Word], project: &Path, cwd: &Path, facts: Option<&dyn PathFacts>) -> Reads {
    let mut does = Reads::Here;
    let mut rest = args;
    while let Some((word, after)) = rest.split_first() {
        rest = after;
        if word.glob && word.text.starts_with(['*', '?', '[', '-']) {
            return Reads::Not;
        }
        if word.text == "-exec" {
            let ends = |at: &usize| after[*at].text == ";" || after[*at].text == "+" && *at > 0 && after[*at - 1].text == "{}";
            let Some(end) = (0..after.len()).find(ends) else { return Reads::Not };
            does = does.max(given_files(&after[..end], "{}", project, cwd, facts));
            rest = &after[end + 1..];
        } else if word.text.starts_with('-') && !flags::FIND.contains(&word.text.as_str()) {
            return Reads::Not;
        }
    }
    does
}

/// `xargs` in front of a program that prints.
fn xargs_reads(args: &[Word], project: &Path, cwd: &Path, facts: Option<&dyn PathFacts>) -> Reads {
    let mut rest = args;
    let mut placeholder = "";
    while let Some((word, after)) = rest.split_first().filter(|(word, _)| word.text.starts_with('-')) {
        let mut names = Vec::new();
        let Some(takes_next) = flags::XARGS.takes_next(&word.text, &mut names).filter(|_| !word.glob) else { return Reads::Not };
        rest = after;
        let mut value = word.text.split_once('I').map_or("", |(_, value)| value);
        if takes_next {
            let Some((next, after)) = rest.split_first() else { return Reads::Not };
            (value, rest) = (&next.text, after);
        }
        if names.iter().any(|name| name == "I") {
            placeholder = value;
        }
    }
    given_files(rest, placeholder, project, cwd, facts)
}

/// What a program does that `find` or `xargs` gives file names, in place of the word `placeholder`:
/// only a word of its own, since glued to others it could spell another path (`.` and `.`).
fn given_files(command: &[Word], placeholder: &str, project: &Path, cwd: &Path, facts: Option<&dyn PathFacts>) -> Reads {
    let Some((name, args)) = simple(command) else { return Reads::Not };
    let spells = |word: &Word| !placeholder.is_empty() && word.text != placeholder && word.text.contains(placeholder);
    if !PRINTS_FILES.contains(&name) || command.iter().any(spells) {
        return Reads::Not;
    }
    command_reads((name, args), project, cwd, facts)
}

/// Whether the last of `commands` hands on a list of the project's files, at most filtered: then
/// what `xargs` is given is inside the project. `printf` could spell any path.
fn lists_files(commands: &[Simple]) -> bool {
    let filters = |(name, args): &Simple| {
        match *name {
            "head" | "tail" | "sort" => flags::ORDERS_LINES.parse(args).is_some_and(|parsed| parsed.texts().iter().all(|arg| arg.parse::<u32>().is_ok())),
            "grep" | "egrep" | "fgrep" => flags::GREP_LINES.parse(args).is_some_and(|parsed| parsed.operands.len() == 1),
            _ => false,
        }
    };
    commands.iter().rev().find(|command| !filters(command)).is_some_and(|(name, args)| prints_file_names(name, args))
}

fn prints_file_names(name: &str, args: &[Word]) -> bool {
    let with = |flags: &Flags, needs: &[&str], not: &[&str]| flags.parse(args).is_some_and(|parsed: Parsed| (needs.is_empty() || parsed.has(needs)) && !parsed.has(not));
    match name {
        "find" => !args.iter().any(|word| matches!(word.text.as_str(), "-printf" | "-ls" | "-exec")),
        "fd" | "fdfind" => true,
        "ls" => args.iter().all(|word| !word.text.starts_with('-') || word.text[1..].chars().all(|c| "1AtrSd".contains(c))),
        "rg" => with(&flags::RG, &["files", "l", "files-with-matches"], &["json", "stats", "type-list", "passthru", "c", "count", "count-matches", "vimgrep"]),
        "grep" | "egrep" | "fgrep" => with(&flags::GREP, &["l", "files-with-matches"], &["c", "count"]),
        "git" => match git_command(args) {
            Some(("ls-files", _)) => true,
            Some(("grep", rest)) => flags::GIT.iter().any(|(name, known)| *name == "grep" && known.parse(rest).is_some_and(|parsed| parsed.has(&["l", "files-with-matches", "name-only"]))),
            Some(("diff", rest)) => flags::GIT_DIFF_NAMES.parse(rest).is_some_and(|parsed| parsed.has(&["name-only"])),
            _ => false,
        },
        _ => false,
    }
}

/// Whether git runs in another folder than the project's own: a repository inside it brings
/// settings of its own, which can name programs for git to run.
fn git_in_a_subfolder(commands: &[Simple], project: &Path) -> bool {
    let away = |dir: &str| !matches!(dir, "." | "./") && Path::new(dir) != project;
    let mut moved = false;
    commands.iter().any(|(name, args)| {
        moved |= *name == "cd" && args.iter().any(|dir| away(&dir.text));
        *name == "git" && (moved || args.windows(2).any(|pair| pair[0].text == "-C" && away(&pair[1].text)))
    })
}

/// The `sed` script that is an operand, and what all its scripts do.
fn sed_reads(args: &[Word]) -> (Option<&Word>, Reads) {
    let Some(parsed) = flags::SED.parse(args) else { return (None, Reads::Not) };
    let given: Vec<&str> = parsed.values.iter().map(|(_, script)| script.as_str()).collect();
    let scripts = parsed.flags.iter().filter(|flag| matches!(flag.as_str(), "e" | "expression")).count();
    let (operand, all) = match parsed.operands.first() {
        _ if scripts > 0 && scripts == given.len() => (None, given),
        Some(script) if scripts == 0 && !script.glob => (Some(*script), vec![script.text.as_str()]),
        _ => return (None, Reads::Not),
    };
    (operand, if all.iter().all(|script| scripts::sed_prints(script)) { Reads::Here } else { Reads::Not })
}

/// A command that asks a registry, a service or this machine for something. npm also takes the
/// address of a package, which it fetches with git, and `a/b` is one on GitHub.
fn service_reads(name: &str, args: &[Word]) -> Reads {
    let first = args.first().map(|word| word.text.as_str());
    let asks = flags::SERVICES.iter().filter(|(program, ..)| *program == name).any(|(_, commands, known)| {
        let words = |command: &str| command.split(' ').count();
        let command = commands.iter().find(|command| args.len() >= words(command) && command.split(' ').zip(args).all(|(word, arg)| word == arg.text));
        let registered = |package: &str| !package.contains(':') && !package.strip_prefix('@').and_then(|scoped| scoped.split_once('/')).map_or(package, |(_, name)| name).contains('/');
        let plain = |parsed: Parsed| name != "npm" || !parsed.operands.is_empty() && parsed.texts().iter().all(|package| registered(package)) || parsed.operands.is_empty() && first != Some("view");
        command.is_some_and(|command| known.parse(&args[words(command)..]).is_some_and(plain))
    });
    if asks { Reads::Elsewhere } else { Reads::Not }
}

/// Whether every place the arguments name is inside `project`. `pattern` may look like a path
/// (`rg "/api/v1"`) and is none; a wildcard in it would make it several words.
fn places(args: &[Word], pattern: Option<&Word>, project: &Path, cwd: &Path, facts: Option<&dyn PathFacts>) -> Reads {
    let is_pattern = |word: &Word| !word.glob && pattern.is_some_and(|pattern| std::ptr::eq(pattern, word));
    if args.iter().any(|word| !is_pattern(word) && (leaves(&word.text, project, cwd, facts) || may_match_the_parent(word))) { Reads::Elsewhere } else { Reads::Here }
}

/// Older shells let `.*` and `.?` stand for `..` too.
fn may_match_the_parent(word: &Word) -> bool {
    word.glob && word.text.split('/').any(|part| part.strip_prefix('.').is_some_and(|rest| rest.starts_with(['*', '?', '['])))
}

/// Whether `word` names a place outside `project`: on its own, as a flag's value
/// (`--file=/etc/x`), or behind any letters of a short flag (`-nf/etc/x`).
fn leaves(word: &str, project: &Path, cwd: &Path, facts: Option<&dyn PathFacts>) -> bool {
    let value = word.split_once('=').map(|(_, value)| value).filter(|_| word.starts_with('-'));
    let glued = word.strip_prefix('-').filter(|w| !w.starts_with('-')).and_then(|w| w.find(['/', '~', '.']).map(|at| &w[at..]));
    [Some(word), value, glued].into_iter().flatten().any(|path| is_outside(path, project, cwd, facts))
}

fn is_outside(path: &str, project: &Path, cwd: &Path, facts: Option<&dyn PathFacts>) -> bool {
    if path == "/dev/null" {
        return false;
    }
    let given = Path::new(path);
    if path.starts_with('~')
        || path.split('/').any(|part| part == "..")
        || ((given.is_absolute() || given.has_root()) && (project.parent().is_none() || !given.starts_with(project)))
    {
        return true;
    }
    let Some(facts) = facts else { return false };
    let candidate = if given.is_absolute() || given.has_root() { given.to_path_buf() } else { cwd.join(given) };
    let real_project = facts.real_path(project).unwrap_or_else(|| project.to_path_buf());
    if let Some(real) = facts.real_path(&candidate) {
        return !real.starts_with(&real_project);
    }
    if facts.is_symlink(&candidate) {
        return true;
    }
    candidate.ancestors().skip(1).take_while(|a| a.starts_with(project) && *a != project).any(|ancestor| {
        facts.is_symlink(ancestor) && facts.real_path(ancestor).is_none_or(|real| !real.starts_with(&real_project))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(expected: Reads, commands: &[&str]) {
        let wrong: Vec<String> = commands.iter().map(|command| (command, reads(command, Path::new("/home/u/app")))).filter(|(_, got)| *got != expected).map(|(command, got)| format!("{command}  is {got:?}")).collect();
        assert!(wrong.is_empty(), "not {expected:?}:\n{}", wrong.join("\n"));
    }

    #[test]
    fn what_a_model_types_to_look_around_reads_the_project() {
        all(Reads::Here, &[
            "ls -la", "pwd", "cat src/a.rs", "cat *.txt", "head -50 src/a.rs", "wc -l src/*.rs", "stat a.rs", "test -f a.rs && cat a.rs", "[ -f a.rs ]",
            "git status --short && git branch -a", "git --no-pager log --oneline -5", "git --no-pager diff HEAD~1", "git -C . status", "git -C /home/u/app log -3",
            "git log --oneline -- '*.rs'", "git diff -- src/*.rs", "git log --pretty=format:'%h|%an|%s'", "git log -S'foo('", "git show 'HEAD^{tree}'",
            "git show HEAD:src/a.rs | head -40", "git grep -n 'fn main'", "git branch --merged main", "git branch --list 'feat/*'", "git branch --show-current",
            "git tag", "git tag -l 'v1*'", "git remote -v", "git remote get-url origin", "git stash list", "git stash show -p", "git worktree list", "git reflog",
            "GIT_PAGER=cat git log -3", "LC_ALL=C sort a.txt", "NO_COLOR=1 git diff",
            "grep -rn 'fn main' src | head -20", "grep -rn \"'use client'\" src", "grep -rn \"import .* from 'react'\" src", "grep -n \"don't\" README.md",
            "grep -rn --include=\"*.{ts,tsx}\" useState .", "rg --files | wc -l", "rg \"/api/v1\" src", "rg -n 'a|b' -g '*.rs'",
            "find . -name '*.rs' -not -path './target/*' 2>/dev/null | head", "find . -name '*.rs' | xargs wc -l", "find . -name '*.rs' -print0 | xargs -0 grep -l main",
            "sed -n '10,40p' src/a.rs", "sed -n '/fn a/,/^}/p' src/a.rs", "sed -n '10,40p;60,80p' src/a.rs", "sed -n '$p' a.rs",
            "ls -la | awk '{print $5, $9}'", "awk -F: '{print $1}' a.txt", "awk 'NR==3' a.txt",
            "cat src/a.rs | sort | uniq -c | sort -rn", "sort -k2 -t, a.csv", "jq '.dependencies' package.json", "tree -L 2", "file a.bin", "date +%F",
            "cd src && ls", "cd /home/u/app && git log -3", "cd /home/u/app && git -C . status", "cd /home/u/app/src && grep -n x a.rs", "cat /home/u/app/src/a.rs", "ls /home/u/app",
            "node --version", "node -v", "command -v node", "which cargo", "timeout 10 git log -1", "printf '%s\\n' a", "tail -n 20 a.txt", "cat .env*", "grep -rl x . | sort -u | head -n 5 | xargs wc -l", "git ls-files | grep rs | xargs grep -n x", "grep '$(a)' a.txt",
            "cat a | sed 's/^/  /'", "sed -n 's/a/b/p' a", "sed -n '10,20p;20q' a", "sed 10q a", "sed '/^#/d' a", "sed -n -e '1,5p' -e '9,10p' a", "sed -n '/foo\\.bar/p' a", "sed -n '/a/,+5p' a",
            "awk 'NR>=10 && NR<=20' a", "awk '$1 > 5' a", "awk '$1 > 5 {print $2}' a", "awk 'length > 100' a", "awk '/a|b/' a", "awk 'NR>5 || NR==2' a", "awk -v x=1 '/foo/' a", "awk -F : '/foo/{print $1}' a",
            "awk '{s += $1} END {print s, NR}' a", "awk '{print length($0), $0}' a", "awk '{print \"TOTAL\", toupper($1)}' a",
            "git show stash@{0}", "git stash show -p stash@{0}", "git diff HEAD@{1}", "git diff @{u}", "git -c core.pager=cat log", "git branch -avv", "git tag -n5", "git symbolic-ref --short HEAD",
            "git log -n 5 --format='%h %s' -- src", "git log --since '2 weeks ago' --author=me", "git diff --stat main...HEAD", "git diff --name-only | xargs grep -l x", "git blame -L 10,20 a.rs", "git ls-files '*.rs' | head",
            "# look around\nls\n\n# and here\ngit status", "ls # list", "grep -rn \"foo$\" src", "find . -type f | xargs -I{} cat {}", "find . -name '*.rs' -exec grep -l x {} +", "find . -exec wc -l {} \\;",
            "tac a", "comm -12 a b", "od -c a", "seq 3", "nproc", "date -Iseconds", "jq '.include' tsconfig.json", "jq '.imports' package.json", "jq '.environment' a.json", "grep x a /dev/null", "cat /dev/null",
            "rg -n -A 3 '/api' src", "rg -tpy -g '!x' foo", "make --version", "git shortlog -sn", "echo \"exit: $?\"", "ls src; echo $?", "awk '{printf \"%s\\n\", $1}' a", "printf '%d %-5s%%\\n' 1 a", "sed -ne '1,5p' a", "find . -name '*.rs' -exec wc -l {} \\; -print", "/usr/bin/git status", "echo '---'; ls",
        ]);
    }

    #[test]
    fn a_place_outside_the_project_a_service_or_a_secret_is_elsewhere() {
        all(Reads::Elsewhere, &[
            "cat /etc/hosts", "ls ~/.ssh", "cat ../secret.txt", "cat /home/u/app/../other/x", "cat /home/u/application/x", "cd /etc && cat hosts", "cd .. && ls",
            "git -C /home/u/other log", "rg -nvezzz /home/u/secret.txt", "rg --regexp=x /etc/passwd",
            "grep -nf/etc/passwd a.txt", "grep -f /etc/passwd a.txt", "grep x --exclude-from=/etc/passwd a", "grep x /etc/passwd", "rg x src /etc", "find / -name x",
            "jq -n env", "jq -n '$ENV.TOKEN'", "awk '{print ENVIRON[\"TOKEN\"]}' a", "printenv", "printenv TOKEN", "env", "git config --get user.email",
            "printf '\\057etc\\057hostname' | xargs cat", "cat names | xargs cat", "xargs cat", "find . -printf '/etc/passwd' | xargs cat", 
            "find . | head -5 names | xargs cat", "cat .*/secret.txt", "jq --from-file /etc/hostname a", "jq -n 'import \"creds\" as $d {search:\"/x\"}; $d'",
            "cd nested && git status", "git -C nested diff", "cargo --version", "go version", "rg -g x --regexp=a /etc/passwd", "grep -- '-*' /home/u/.ssh/id_rsa", "grep --exclude-from /etc/hostname x a", "printf '\\057etc' | /usr/bin/xargs cat", "cd nested && /usr/bin/git status", "/usr/bin/git -C nested status",
            "git log -1 --name-only | xargs cat", "git diff --name-only -p | xargs cat", "echo x | grep -l --label=' /etc/hostname' x - | xargs cat", "ls -l | xargs cat", "printf 'x -- -l' | grep -e -l | xargs cat",
            "find . -name hostname | grep -o '/etc/.*' | xargs cat", "find . | tail -c +5 | xargs cat", "printf 'x' | wc --files0-from=-", "git config user.email", "ls -a | xargs ls", "ls | grep -r x | xargs cat", "jq -n '0-env.TOKEN[7:]'", "jq -nf a.jq", "wc --files=list", "wc --f=list", "sha256sum -c sums", "git ls-files :/ | xargs cat", "git grep -n x :/", "npm view @a/b", "docker ps", "npm view react", "npm view react versions --json", "gh pr list --state open --limit 5", "gh pr view 12", "git ls-remote",
        ]);
    }

    #[test]
    fn what_changes_something_runs_code_or_could_does_not_only_read() {
        all(Reads::Not, &[
            "", "echo hi > shell.txt", "echo hi >> shell.txt", "rm -rf victim", "mkdir x", "touch x", "cp a b", "ls | tee x", "ls | xargs rm", "ls | xargs", "ls; rm x",
            "ls & rm x", "cat $(ls)", "for f in *; do cat $f; done", "./ls", "/tmp/ls", "PATH=. ls", "PAGER=./x git log", "GIT_EXTERNAL_DIFF=./x git diff", "env ls",
            "git commit -am x", "git add .", "git push --force", "git branch old", "git branch -D old", "git branch -m a b", "git branch --merged -d x", "git tag v1", "git tag -d v1",
            "git stash", "git stash drop", "git stash pop", "git remote add x y", "git remote remove x", "git worktree add x", "git reflog expire --all", "echo 'x' | python3 -v", "uniq \"a\"*", "uniq \\a*", "uniq ''a*", "sort \"-\"*", "git log \"-\"*", "rg x \"-\"*", "git grep -e -- --open-files-in-pager=./x a", "git grep -e -- -O./x a",
            "git blame -L -- --output=victim a", "git ls-remote --sort -- --upload-pack=./x .", "git ls-remote ext::sh", "find -- src -*", "rg -e -- -*", "fd -e -- -*", "find . -maxdepth 0 | xargs -I X cat .X/.X/etc/hostname",
            "ls | rg --replace=' /etc/hostname' '.*' | xargs cat", "find -files0-from -", "find . -exec sh -c x {} \\;", "find . -exec grep x {}", "find . -exec cat .{} \\;", "file -f -", "rg -f a.txt x",
            "awk 'BEGIN{SYMTAB[\"AR\" \"GV\"][1]=\"/etc/hostname\"}{print}'", "awk '{print >> \"x\"}'", "awk '{print \"}\" > \"x\"}'", "awk '/\"/{print \"a\" > \"x\"}'", "awk 'BEGIN{f=\"system\"; @f(\"x\")}'", "awk 'BEGIN { while ((\"cmd\" | getline) > 0) print }'",
            "git cat-file --filters HEAD:a", "git show --textconv HEAD:a", "git diff --ext-diff", "pip list --log victim", "apt list -o Dir::Bin::dpkg=./x", "npm view git+file:evil", "npm ls --logs-dir=pwned", "pnpm list", "yarn list", "yarn -v", "java version",
            "gradle version", "rustc version", "git symbolic-ref HEAD refs/heads/x", "git config --edit", "git config --unset a.b", "git ls-files --format=/etc/passwd | xargs cat", "sed 's/a/b/e' a", "sed 's/a/b/w x' a", "sed 's/[/]/x/w y/' a", "sed '1r /etc/x' a", "sed -e p -e 'w x' a", "sed --expression='w x' a", "sed -ne 'w x' a", "sed -e'w x' a",
            "ls \"$(rm x)\"", "ls \"$HOME\"", "{ rm x; }", "ls {a,b}", "ls {1..3}", "# x\nrm x", "ls # $(x)\nrm x", "docker logs -f x", "awk '#\"\nBEGIN{system(\"touch x\")}'", "awk '{print \"\\\"\" > \"x\"}'", "sed -n -e'1e touch x' p", "sed -e'w x' p", "sed 's/[/b/;s,],/c/w x,' a", "sed -n '/[/p;s,],/w x,' a",
            "git stash -m list", "git stash -a -m list", "git stash -- list", "printf 'abc%n' PATH", "printf 'abc%-5n' PATH", "test *", "[ * ]", "printf *", "'LC_ALL=./x' ls", "ls | xargs -n [1t]* cat", "ls | xargs -I [1t]* cat", "git symbolic-ref refs/*",
            "git reflog delet* HEAD@{0}", "git config user.*", "git log --format='%G?'", "find . -maxdepth 0 -exec cat + .{}/secret.txt \\;", "strings @list", "git -C * status", "npm view a/b", "npm view x@a/b", "npm view", "git config edit", "gh run watch 1", "git reflog -q delete x", "git config user.name x",
            "git log --output=x", "git diff --outp=x", "git diff --outp x", "git -c alias.x='!rm a' x", "git --exec-path=. status", "git x", "git", "git grep -O x", "git grep -nO./x a",
            "git grep --open=./x a", "git fetch", "git checkout .", "git bisect start",
            "python3 -c 'print(1)'", "python3 x.py", "cargo test", "cargo metadata", "npm test", "npm run build", "npx tsc --noEmit", "make", "make -v", "pytest -v",
            "curl https://example.com", "gh pr merge 12", "gh pr view 12 --web", "gh api x", "docker run x", "kubectl delete x",
            "sort -o a a", "sort -uoa a", "sort --out=a a", "sort --compress-prog=./x a", "sort *", "uniq a b", "uniq - README.md", "cat a | uniq - b", "uniq -c - out", "uniq *.txt",
            "uniq a /home/u/app/-x", "uniq -- -in -out", "uniq {a,b}", "sort -*", "git log --*", "printf -v 'a[$(rm x)]' x", "printf '%d' 'a[$(rm x)]'", "test -v 'a[$(rm x)]'", "[ -v 'a[$(rm x)]' ]", "test 'a[`rm x`]' -eq 0",
            "git tag --format --list v9", "git branch --format --list new9", "git branch --sort --list new8", "git help --web log", "tail -f a", "yes --version", "./x --version", "awk 'BEGIN{ARGV[1]=\"/etc/hostname\";ARGC=2} {print}'", "tree -o out", "tree --output=out", "tree *", "date -s 10:00", "file -C -m x",
            "find . -delete", "find . -name x -exec rm {} +", "find . -fprintf x y", "find *", "fd -x rm", "fd . --exec rm", "rg --pre ./x a", "rg --pre=./x a", "rg * a",
            "sed -i s/a/b/ a", "sed -n 'w x' a", "sed -n '1e rm' a", "sed -n '1,2p;w x' a", "sed -n 's/a/b/w x' a", "sed -n '/a/w p' a", "sed -n -i p a", "sed -n p -i a",
            "awk '{print > \"x\"}' a", "awk '{print | \"sh\"}' a", "awk 'BEGIN{system(\"rm a\")}'", "awk -f x a", "awk '{\"rm\" | getline}'", "awk '@load \"x\"' a",
            "ls | xargs -I{} sh -c 'rm {}'", "ls | xargs uniq", "'ls'", "command rm x", "[ -f x", "cd", "cd -",
        ]);
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_resolving_outside_the_project_read_elsewhere() {
        use std::collections::BTreeMap;
        use std::os::unix::fs::symlink;
        use std::path::PathBuf;
        struct FakeFacts {
            links: BTreeMap<PathBuf, PathBuf>,
        }
        impl PathFacts for FakeFacts {
            fn is_symlink(&self, path: &Path) -> bool {
                self.links.contains_key(path)
            }
            fn real_path(&self, path: &Path) -> Option<PathBuf> {
                if let Some(target) = self.links.get(path) {
                    return Some(target.clone());
                }
                for (link, target) in &self.links {
                    if let Ok(rest) = path.strip_prefix(link) {
                        return Some(target.join(rest));
                    }
                }
                None
            }
            fn is_dir(&self, _: &Path) -> bool {
                false
            }
        }
        let project = Path::new("/home/u/app");
        let mut links = BTreeMap::new();
        links.insert(project.join("ssh_key"), PathBuf::from("/home/u/.ssh/id_rsa"));
        links.insert(project.join("dir_link"), PathBuf::from("/home/u/.ssh"));
        links.insert(project.join("sub/nested_key"), PathBuf::from("/home/u/.ssh/id_rsa"));
        links.insert(project.join("inside_link"), project.join("src/real.rs"));
        let facts = FakeFacts { links };

        for cmd in [
            "cat ssh_key",
            "cat ./ssh_key",
            "head -20 /home/u/app/ssh_key",
            "cat dir_link/id_rsa",
            "cat dir_link/missing",
            "cd sub && cat nested_key",
            "grep -f ssh_key a.rs",
            "jq '.x' ssh_key",
        ] {
            assert_eq!(reads_with_facts(cmd, project, &facts), Reads::Elsewhere, "{cmd}");
        }
        assert_eq!(reads_with_facts("cat inside_link", project, &facts), Reads::Here);

        let root = std::env::temp_dir().join(format!("kael-read-symlink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let proj = root.join("proj");
        let outside = root.join("outside/.ssh");
        std::fs::create_dir_all(proj.join("sub")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(proj.join("ok.txt"), "ok").unwrap();
        std::fs::write(outside.join("id_rsa"), "secret").unwrap();
        symlink(outside.join("id_rsa"), proj.join("id_rsa")).unwrap();
        symlink(&outside, proj.join("ssh_dir")).unwrap();
        symlink(proj.join("ok.txt"), proj.join("sub/ok_link.txt")).unwrap();
        let sys = crate::infrastructure::path_facts::SystemPathFacts;
        assert_eq!(reads_with_facts("cat ok.txt", &proj, &sys), Reads::Here);
        assert_eq!(reads_with_facts("cat sub/ok_link.txt", &proj, &sys), Reads::Here);
        assert_eq!(reads_with_facts("cat id_rsa", &proj, &sys), Reads::Elsewhere);
        assert_eq!(reads_with_facts("cat ssh_dir/id_rsa", &proj, &sys), Reads::Elsewhere);
        assert_eq!(reads_with_facts("cat ssh_dir/nonexistent", &proj, &sys), Reads::Elsewhere);
        let _ = std::fs::remove_dir_all(&root);
    }
}
