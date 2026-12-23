//! Whether a shell command only reads, for a mode that changes nothing.
//!
//! Judged as typed, once, so it covers more than an "always" rule could (see
//! [`crate::domain::bash_rule`]): the words are known, and no other command will ever match.
//! Everything here is an allow-list, and what is not on it does not only read. Three things make
//! a command that looks harmless write: a flag (`sort -o`), a second operand (`uniq in out`), and
//! an unquoted wildcard, which can turn into either when a file has the right name.

use std::path::{Component, Path};

use crate::domain::command_class::{is_dangerous_flag, READ_ONLY, SYSTEM_BIN_DIRS};
use crate::domain::shell_words::{split_chain, without_time_wrapper, Word};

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

/// What `command`, run in the folder `project`, reads: what the worst of its simple commands does.
pub fn reads(command: &str, project: &Path) -> Reads {
    let Ok(segments) = split_chain(command) else { return Reads::Not };
    segments.iter().map(|segment| segment_reads(segment, project)).max().unwrap_or(Reads::Not)
}

/// Assignments that may stand before a command, with the values they may have (none listed: any).
const HARMLESS_ENV: &[(&str, &[&str])] = &[
    ("NO_COLOR", &[]), ("FORCE_COLOR", &[]), ("CLICOLOR", &[]), ("CI", &[]), ("TZ", &[]), ("LC_ALL", &[]), ("LANG", &[]), ("COLUMNS", &[]),
    ("PAGER", &["cat", ""]), ("GIT_PAGER", &["cat", ""]), ("GIT_OPTIONAL_LOCKS", &["0"]),
];

fn is_harmless_env(word: &Word) -> bool {
    let Some((name, value)) = word.text.split_once('=') else { return false };
    HARMLESS_ENV.iter().any(|(n, values)| *n == name && (values.is_empty() || values.contains(&value)))
}

fn segment_reads(segment: &[Word], project: &Path) -> Reads {
    let words = &segment[segment.iter().take_while(|w| is_harmless_env(w)).count()..];
    let texts: Vec<String> = words.iter().map(|w| w.text.clone()).collect();
    let words = &words[words.len() - without_time_wrapper(&texts).len()..];
    let Some((program, args)) = words.split_first() else { return Reads::Not };
    if program.quoted {
        return Reads::Not;
    }
    let (dir, name) = program.text.rsplit_once('/').unwrap_or(("", &program.text));
    if program.text.contains('/') && !SYSTEM_BIN_DIRS.contains(&dir) {
        return Reads::Not;
    }
    program_reads(name, args).max(places(name, args, project))
}

/// Programs that print and take no flag or operand that writes: [`READ_ONLY`] without the two in
/// it that make files.
fn prints(name: &str) -> bool {
    (READ_ONLY.contains(&name) && !matches!(name, "mkdir" | "touch")) || name == "test"
}

/// What the program does with its arguments, whatever places they name.
fn program_reads(name: &str, args: &[Word]) -> Reads {
    let texts: Vec<&str> = args.iter().map(|w| w.text.as_str()).collect();
    let flag = |long: &[&str], short: &[char]| texts.iter().any(|arg| has_flag(arg, long, short));
    let here = |yes: bool| if yes { Reads::Here } else { Reads::Not };
    if texts == ["--version"] || (texts.len() == 1 && VERSION_FLAGS.contains(&(name, texts[0]))) {
        return here(name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')));
    }
    if !prints(name) && args.iter().take_while(|w| w.text != "--").any(may_become_a_flag) {
        return Reads::Not;
    }
    match name {
        "jq" if texts.iter().any(|arg| ["env", "ENV", "input_filename"].iter().any(|word| arg.contains(word))) => Reads::Elsewhere,
        "cd" => here(args.len() == 1 && !texts[0].starts_with('-')),
        "[" => here(texts.last() == Some(&"]")),
        "command" => here(matches!(texts.first(), Some(&("-v" | "-V")))),
        "type" => Reads::Here,
        "env" | "printenv" if texts.iter().all(|arg| name == "printenv" && !arg.starts_with('-')) => Reads::Elsewhere,
        "git" => git_reads(&texts),
        "gh" => gh_reads(&texts),
        "rg" => here(!flag(&["pre", "pre-glob", "hostname-bin"], &[])),
        "fd" | "fdfind" => here(!flag(&["exec", "exec-batch"], &['x', 'X'])),
        "find" => here(!texts.iter().any(|arg| FIND_ACTIONS.contains(arg))),
        "sort" => here(!flag(&["output", "compress-program", "temporary-directory", "files0-from"], &['o', 'T'])),
        "uniq" => here(texts.iter().filter(|arg| !arg.starts_with('-') || **arg == "-").count() <= 1 && !args.iter().any(has_wildcard)),
        "tree" => here(!flag(&["output"], &['o', 'R'])),
        "file" => here(!flag(&["compile"], &['C'])),
        "date" => here(texts.iter().all(|arg| *arg == "-u" || arg.starts_with('+'))),
        "sed" => here(prints_lines(&texts)),
        "awk" | "gawk" | "mawk" => awk_reads(&texts),
        "xargs" => here(xargs_prints(args)),
        _ if prints(name) => Reads::Here,
        _ if asks_a_service(name, &texts) => Reads::Elsewhere,
        _ => Reads::Not,
    }
}

/// How some programs spell `--version`.
const VERSION_FLAGS: &[(&str, &str)] = &[
    ("node", "-v"), ("npm", "-v"), ("pnpm", "-v"), ("yarn", "-v"), ("ruby", "-v"), ("php", "-v"), ("bun", "-v"), ("python", "-V"), ("python3", "-V"),
    ("rustc", "-V"), ("cargo", "-V"), ("go", "version"),
];

const FIND_ACTIONS: &[&str] = &["-exec", "-execdir", "-ok", "-okdir", "-delete", "-fls", "-fprint", "-fprint0", "-fprintf"];

/// Whether `arg` is one of `long` (whole, with a value, or abbreviated) or holds one of `short`
/// anywhere in a cluster, where it may also be the value of another flag: then it is refused for
/// nothing, never the other way round.
fn has_flag(arg: &str, long: &[&str], short: &[char]) -> bool {
    match arg.strip_prefix("--") {
        Some("") => false,
        Some(name) => {
            let name = name.split('=').next().unwrap_or(name);
            long.iter().any(|flag| flag.starts_with(name))
        }
        None => arg.starts_with('-') && arg.contains(short),
    }
}

fn has_wildcard(word: &Word) -> bool {
    !word.quoted && word.text.contains(['*', '?', '['])
}

/// An unquoted word that starts with a wildcard stands for file names, and one may be `-ox`.
fn may_become_a_flag(word: &Word) -> bool {
    !word.quoted && word.text.starts_with(['*', '?', '['])
}

/// Git's reading commands, by any of their options.
const GIT_READS: &[&str] = &[
    "status", "diff", "log", "show", "blame", "annotate", "ls-files", "ls-tree", "rev-parse", "rev-list", "describe", "shortlog", "cat-file", "show-ref",
    "for-each-ref", "merge-base", "name-rev", "diff-tree", "diff-index", "diff-files", "range-diff", "whatchanged", "cherry", "count-objects", "check-ignore",
    "check-attr", "grep", "show-branch", "version", "help",
];

/// Options that make `git branch` and `git tag` list instead of create.
const GIT_LISTS: &[&str] = &["--list", "-l", "--merged", "--no-merged", "--contains", "--no-contains", "--points-at"];
/// Their other options that change nothing.
const GIT_LIST_STYLE: &[&str] = &["-a", "-r", "-v", "-vv", "-n", "-i", "--all", "--remotes", "--verbose", "--show-current", "--sort", "--format", "--column", "--no-column", "--color", "--no-color", "--ignore-case"];

fn git_reads(args: &[&str]) -> Reads {
    let mut args = args;
    loop {
        args = match args {
            ["--no-pager" | "-P" | "--no-optional-locks" | "--literal-pathspecs", rest @ ..] | ["-C", _, rest @ ..] => rest,
            _ => break,
        };
    }
    let Some((sub, rest)) = args.split_first() else { return Reads::Not };
    if *sub != "--version" && rest.iter().take_while(|arg| **arg != "--").any(|arg| is_dangerous_flag(arg) || (*sub == "grep" && has_flag(arg, &["open-files-in-pager"], &['O']))) {
        return Reads::Not;
    }
    let here = |yes: bool| if yes { Reads::Here } else { Reads::Not };
    match (*sub, rest) {
        ("branch" | "tag", _) => {
            let name = |arg: &&&str| arg.split('=').next().unwrap_or(arg).to_string();
            let flags: Vec<String> = rest.iter().filter(|arg| arg.starts_with('-')).map(|arg| name(&arg)).collect();
            let known = flags.iter().all(|f| GIT_LISTS.contains(&f.as_str()) || GIT_LIST_STYLE.contains(&f.as_str()));
            let lists = flags.iter().any(|f| GIT_LISTS.contains(&f.as_str()));
            here(known && (lists || flags.len() == rest.len()))
        }
        ("remote", [] | ["-v" | "--verbose"] | ["get-url", ..]) | ("stash", ["list" | "show", ..]) | ("worktree", ["list", ..]) | ("submodule", ["status", ..] | []) => Reads::Here,
        ("reflog", rest) => here(rest.first().is_none_or(|arg| *arg == "show" || arg.starts_with('-'))),
        ("config", ["--get" | "--get-all" | "--list" | "-l" | "get" | "list", ..]) | ("ls-remote", _) | ("remote", ["show", ..]) => Reads::Elsewhere,
        (sub, _) => here(GIT_READS.contains(&sub)),
    }
}

/// `gh` commands that show something from GitHub.
fn gh_reads(args: &[&str]) -> Reads {
    match args {
        ["pr" | "issue" | "run" | "release" | "repo" | "workflow", "view" | "list" | "diff" | "checks" | "status", rest @ ..] if !rest.iter().any(|arg| has_flag(arg, &["web"], &['w'])) => Reads::Elsewhere,
        _ => Reads::Not,
    }
}

/// Programs, and their subcommands, that report on a registry, a service or this machine.
const SERVICES: &[(&str, &[&str])] = &[
    ("npm", &["ls", "list", "ll", "outdated", "view", "why", "explain"]),
    ("pnpm", &["ls", "list", "outdated", "why"]),
    ("yarn", &["list", "outdated", "why", "info"]),
    ("docker", &["ps", "images", "logs", "inspect", "version", "info"]),
    ("podman", &["ps", "images", "logs", "inspect", "version", "info"]),
    ("kubectl", &["get", "describe", "logs", "version", "top"]),
    ("pip", &["list", "show", "freeze", "check"]),
    ("pip3", &["list", "show", "freeze", "check"]),
    ("brew", &["list", "info", "search", "outdated"]),
    ("apt", &["list", "show", "search", "policy"]),
    ("dnf", &["list", "info", "search"]),
];

fn asks_a_service(name: &str, args: &[&str]) -> bool {
    let sub = args.first().copied().unwrap_or_default();
    SERVICES.iter().any(|(program, subs)| *program == name && subs.contains(&sub)) && !args.iter().any(|arg| is_dangerous_flag(arg))
}

/// `sed -n` with a script that only prints lines: `10,40p`, `$p`, `/from/,/to/p`, several with `;`.
fn prints_lines(args: &[&str]) -> bool {
    let quiet = args.iter().take_while(|arg| matches!(**arg, "-n" | "-E" | "-r" | "-nE" | "-nr" | "-En")).count();
    let (flags, rest) = args.split_at(quiet);
    let Some((script, files)) = rest.split_first() else { return false };
    flags.iter().any(|flag| flag.contains('n')) && script.split(';').all(is_print) && files.iter().all(|file| !file.starts_with('-'))
}

/// One `sed` command: at most two addresses and a `p`.
fn is_print(command: &str) -> bool {
    /// What is left after an address, when there is one.
    fn after_address(s: &str) -> Option<&str> {
        if let Some(pattern) = s.strip_prefix('/') {
            let end = pattern.find('/')?;
            return (!pattern[..end].contains(['\\', '\n'])).then(|| &pattern[end + 1..]);
        }
        let rest = s.strip_prefix('$').unwrap_or_else(|| s.trim_start_matches(|c: char| c.is_ascii_digit()));
        (rest.len() < s.len()).then_some(rest)
    }
    let command = command.trim();
    let one = after_address(command).unwrap_or(command);
    let two = one.strip_prefix(',').map_or(Some(one), after_address);
    two == Some("p")
}

/// `awk` with its program on the command line, without what could run a command, write a file or
/// load code: no `>` or `|`, none of these words.
fn awk_reads(args: &[&str]) -> Reads {
    let mut args = args;
    loop {
        args = match args {
            ["-F" | "-v", _, rest @ ..] => rest,
            [flag, rest @ ..] if flag.starts_with("-F") => rest,
            _ => break,
        };
    }
    let Some((program, files)) = args.split_first() else { return Reads::Not };
    let runs = program.starts_with('-') || program.contains(['>', '|', '@']) || ["system", "getline", "close"].iter().any(|word| program.contains(word));
    if runs || files.iter().any(|file| file.starts_with('-')) {
        Reads::Not
    } else if program.contains("ENVIRON") {
        Reads::Elsewhere
    } else {
        Reads::Here
    }
}

/// `xargs` in front of a program that only prints, whatever it is given.
fn xargs_prints(args: &[Word]) -> bool {
    let mut args = args;
    loop {
        args = match args {
            [flag, _, rest @ ..] if matches!(flag.text.as_str(), "-n" | "-I" | "-L" | "-P") => rest,
            [flag, rest @ ..] if matches!(flag.text.as_str(), "-0" | "-r" | "-t" | "--null" | "--no-run-if-empty") || flag.text.strip_prefix("-n").is_some_and(|n| n.parse::<u32>().is_ok()) => rest,
            _ => break,
        };
    }
    args.first().is_some_and(|program| !program.quoted && prints(&program.text) && program.text != "jq")
}

/// Whether every place the arguments name is inside `project`. A search's pattern may look like
/// a path (`rg "/api/v1"`); it is told apart only when no flag could have given the pattern.
fn places(name: &str, args: &[Word], project: &Path) -> Reads {
    let searches = matches!(name, "rg" | "grep" | "egrep" | "fgrep" | "kael-grep" | "jev-grep" | "sed" | "awk" | "gawk" | "mawk" | "jq");
    let gives_pattern = |arg: &str| has_flag(arg, &["regexp", "file", "files"], &['e', 'f']);
    let mut pattern_left = searches && !args.iter().any(|word| gives_pattern(&word.text));
    for word in args {
        if pattern_left && !word.text.starts_with('-') {
            pattern_left = false;
        } else if leaves(&word.text, project) {
            return Reads::Elsewhere;
        }
    }
    Reads::Here
}

/// Whether `word` names a place outside `project`: on its own, as a flag's value
/// (`--file=/etc/x`), or behind any letters of a short flag (`-nf/etc/x`).
fn leaves(word: &str, project: &Path) -> bool {
    let value = word.split_once('=').map(|(_, value)| value).filter(|_| word.starts_with('-'));
    let glued = word.strip_prefix('-').filter(|w| !w.starts_with('-')).and_then(|w| w.find(['/', '~']).map(|at| &w[at..]));
    [Some(word), value, glued].into_iter().flatten().any(|path| is_outside(path, project))
}

fn is_outside(path: &str, project: &Path) -> bool {
    if path.starts_with('~') || path.split('/').any(|part| part == "..") {
        return true;
    }
    let path = Path::new(path);
    path.is_absolute() && (project.parent().is_none() || !path.starts_with(project) || path.components().any(|c| matches!(c, Component::ParentDir)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(expected: Reads, commands: &[&str]) {
        for command in commands {
            assert_eq!(reads(command, Path::new("/home/u/app")), expected, "{command}");
        }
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
            "cd src && ls", "cd /home/u/app && git log -3", "cd /home/u/app/src && grep -n x a.rs", "cat /home/u/app/src/a.rs", "ls /home/u/app",
            "node --version", "node -v", "command -v node", "which cargo", "timeout 10 git log -1", "/usr/bin/git status", "echo '---'; ls",
        ]);
    }

    #[test]
    fn a_place_outside_the_project_a_service_or_a_secret_is_elsewhere() {
        all(Reads::Elsewhere, &[
            "cat /etc/hosts", "ls ~/.ssh", "cat ../secret.txt", "cat /home/u/app/../other/x", "cat /home/u/application/x", "cd /etc && cat hosts", "cd .. && ls",
            "git -C /home/u/other log", "rg -nvezzz /home/u/secret.txt", "rg -f a.txt /etc/passwd", "rg --file=a.txt /etc/passwd", "rg --regexp=x /etc/passwd",
            "grep -nf/etc/passwd a.txt", "grep -f /etc/passwd a.txt", "grep x --exclude-from=/etc/passwd a", "grep x /etc/passwd", "rg x src /etc", "find / -name x",
            "jq -n env", "jq -n '$ENV.TOKEN'", "awk '{print ENVIRON[\"TOKEN\"]}' a", "printenv", "printenv TOKEN", "env", "git config --get user.email",
            "docker ps", "npm view react", "gh pr view 12", "git ls-remote",
        ]);
    }

    #[test]
    fn what_changes_something_runs_code_or_could_does_not_only_read() {
        all(Reads::Not, &[
            "", "echo hi > shell.txt", "echo hi >> shell.txt", "rm -rf victim", "mkdir x", "touch x", "cp a b", "ls | tee x", "ls | xargs rm", "ls | xargs", "ls; rm x",
            "ls & rm x", "cat $(ls)", "for f in *; do cat $f; done", "./ls", "/tmp/ls", "PATH=. ls", "PAGER=./x git log", "GIT_EXTERNAL_DIFF=./x git diff", "env ls",
            "git commit -am x", "git add .", "git push --force", "git branch old", "git branch -D old", "git branch -m a b", "git branch --merged -d x", "git tag v1", "git tag -d v1",
            "git stash", "git stash drop", "git stash pop", "git remote add x y", "git remote remove x", "git worktree add x", "git reflog expire --all", "git config user.name x",
            "git log --output=x", "git diff --outp=x", "git diff --outp x", "git -c alias.x='!rm a' x", "git --exec-path=. status", "git x", "git", "git grep -O x", "git grep -nO./x a",
            "git grep --open=./x a", "git fetch", "git checkout .", "git bisect start",
            "python3 -c 'print(1)'", "python3 x.py", "cargo test", "cargo metadata", "npm test", "npm run build", "npx tsc --noEmit", "make", "make -v", "pytest -v",
            "curl https://example.com", "gh pr merge 12", "gh pr view 12 --web", "gh api x", "docker run x", "kubectl delete x",
            "sort -o a a", "sort -uoa a", "sort --out=a a", "sort --compress-prog=./x a", "sort *", "uniq a b", "uniq - README.md", "cat a | uniq - b", "uniq -c - out", "uniq *.txt",
            "uniq a /home/u/app/-x", "tree -o out", "tree --output=out", "tree *", "date -s 10:00", "file -C -m x",
            "find . -delete", "find . -name x -exec rm {} +", "find . -fprintf x y", "find *", "fd -x rm", "fd . --exec rm", "rg --pre ./x a", "rg --pre=./x a", "rg * a",
            "sed -i s/a/b/ a", "sed -n 'w x' a", "sed -n '1e rm' a", "sed -n '1,2p;w x' a", "sed -n 's/a/b/w x' a", "sed -n '/a/w p' a", "sed p a", "sed -n -i p a", "sed -n p -i a",
            "awk '{print > \"x\"}' a", "awk '{print | \"sh\"}' a", "awk 'BEGIN{system(\"rm a\")}'", "awk -f x a", "awk '{\"rm\" | getline}'", "awk '@load \"x\"' a",
            "ls | xargs -I{} sh -c 'rm {}'", "ls | xargs uniq", "'ls'", "command rm x", "[ -f x", "cd", "cd -",
        ]);
    }
}
