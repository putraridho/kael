//! Which shell commands a delegated worker may run when nobody can be asked.
//!
//! A worker runs in its own throwaway git worktree with no person watching. It may run a
//! command only when an "always" rule could be saved for it (see [`bash_rules`]: programs that
//! only read, the listed git inspection subcommands, the project's own build and test
//! commands), and when nothing in it reaches outside the worktree. What workers are told never
//! to do is left out even where a person could allow it: committing (`git add`, `git commit`)
//! and the network (`npm view`, `docker`, `kubectl`, package managers).
//!
//! A worker's command is judged as typed, once, so it may also do what no "always" rule could
//! cover: search with `rg`, `find` or `fd` when no flag in it runs or deletes anything (a rule
//! for `find` would also allow `find -exec`), ask any program for its `--version`, filter a
//! pipe with `sort` or `uniq` when nothing in it writes a file (a rule for `sort` would also
//! allow `sort -o`), and start with `cd <folder inside the worktree> &&` to reach a
//! sub-workspace; the commands after the `cd` are judged as they would be without it.

use crate::domain::bash_rule::bash_rules;
use crate::domain::shell_words::{split_chain, Word};

/// Programs, and their subcommands, a worker never runs without a person: the whole program
/// when the list is empty.
const NOT_FOR_WORKERS: &[(&str, &[&str])] = &[
    ("git", &["add", "commit"]),
    ("npm", &["view", "outdated"]),
    ("pnpm", &["outdated"]),
    ("yarn", &["outdated", "info"]),
    ("docker", &[]),
    ("podman", &[]),
    ("kubectl", &[]),
    ("pip", &[]),
    ("brew", &[]),
    ("apt", &[]),
    ("dnf", &[]),
];

/// Whether a worker may run `command` without asking anyone.
pub fn worker_may_run(command: &str) -> bool {
    let Ok(segments) = split_chain(command) else { return false };
    let stays_inside = segments.iter().all(|segment| segment_stays_inside(segment));
    if !stays_inside {
        return false;
    }
    let after_cd = segments.iter().position(|segment| !enters_subfolder(segment)).unwrap_or(segments.len());
    if after_cd > 0 {
        return after_cd < segments.len() && segments_allowed(&segments[after_cd..]);
    }
    match bash_rules(command) {
        Ok(rules) => rules_allow(&rules),
        Err(_) => segments_allowed(&segments),
    }
}

/// What a shell command reads, for a mode that only reads ([`reads`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reads {
    /// It only reads, and only inside the project.
    Here,
    /// It only reads, and names a place outside the project or asks a registry or a service.
    Elsewhere,
    /// It changes something, runs the project's code, or cannot be told.
    Not,
}

/// Programs, and their subcommands, that only report on something outside the project's files.
const ASKS_ELSEWHERE: &[(&str, &[&str])] = &[
    ("npm", &["ls", "list", "ll", "outdated", "view", "why", "explain"]),
    ("pnpm", &["ls", "list", "outdated", "why"]),
    ("yarn", &["list", "outdated", "why", "info"]),
    ("docker", &["ps", "images", "logs", "inspect", "version", "info"]),
    ("podman", &["ps", "images", "logs", "inspect", "version", "info"]),
    ("kubectl", &["get", "describe", "logs", "version", "top"]),
    ("pip", &["list", "show", "freeze", "check"]),
    ("brew", &["list", "info", "search", "outdated"]),
    ("apt", &["list", "show", "search", "policy"]),
    ("dnf", &["list", "info", "search"]),
];

/// Commands an "always" rule may be saved for that still change something or run the project's
/// own code: not for a mode that only reads.
const CHANGES_SOMETHING: &[(&str, &[&str])] = &[("git", &["add", "commit"]), ("mkdir", &[]), ("touch", &[]), ("cargo", &[]), ("go", &[]), ("npm", &["test", "t"]), ("pnpm", &["test", "t"]), ("yarn", &["test"])];

/// What `command`, run in the folder `project`, reads. A chain is what the worst of its simple
/// commands is. A path inside `project` may be written in full.
pub fn reads(command: &str, project: &std::path::Path) -> Reads {
    let Ok(segments) = split_chain(command) else { return Reads::Not };
    let mut worst = Reads::Here;
    for segment in &segments {
        let segment = &from_project(segment, project);
        let known = enters_subfolder(segment) || searches_only(segment) || filters_only(segment) || prints_only(segment);
        let (reads, elsewhere) = match segment_text(segment).map(|text| bash_rules(&text)) {
            _ if known => (true, false),
            Some(Ok(rules)) => (!rules.iter().any(|rule| rule_names(rule, CHANGES_SOMETHING)), rules.iter().any(|rule| rule_names(rule, ASKS_ELSEWHERE))),
            _ => (false, false),
        };
        if !reads {
            return Reads::Not;
        }
        if elsewhere || !segment_stays_inside(segment) {
            worst = Reads::Elsewhere;
        }
    }
    worst
}

/// `segment` with each word that is a full path inside `project` written from there.
fn from_project(segment: &[Word], project: &std::path::Path) -> Vec<Word> {
    let short = |word: &Word| {
        let path = std::path::Path::new(&word.text);
        let plain = path.is_absolute() && path.components().all(|c| !matches!(c, std::path::Component::ParentDir));
        let rest = path.strip_prefix(project).ok().filter(|_| plain && project.parent().is_some())?;
        Some(if rest.as_os_str().is_empty() { ".".to_string() } else { rest.to_string_lossy().into_owned() })
    };
    segment.iter().enumerate().map(|(i, word)| Word { text: short(word).filter(|_| i > 0).unwrap_or_else(|| word.text.clone()), quoted: word.quoted }).collect()
}

/// One simple command that only prints, but has a form that writes, so no "always" rule covers it:
/// `tree` without `-o`, `test`, `file` without `-C`, and `date` with at most a format.
fn prints_only(segment: &[Word]) -> bool {
    let Some((program, args)) = segment.split_first() else { return false };
    if program.quoted {
        return false;
    }
    let mut args = args.iter().map(|word| word.text.as_str());
    match program.text.as_str() {
        "tree" => !args.any(|arg| arg.starts_with("--o") || (arg.starts_with('-') && !arg.starts_with("--") && arg.contains(['o', 'R']))),
        "file" => !args.any(|arg| arg.starts_with("--c") || (arg.starts_with('-') && !arg.starts_with("--") && arg.contains('C'))),
        "date" => args.all(|arg| arg == "-u" || arg.starts_with('+')),
        "test" => true,
        _ => false,
    }
}

/// Safe environment variable assignments allowed before a worker's command.
const SAFE_WORKER_ENVS: &[&str] = &[
    "RUSTFLAGS",
    "RUSTDOCFLAGS",
    "RUST_LOG",
    "RUST_BACKTRACE",
    "CARGO_TERM_COLOR",
    "NO_COLOR",
    "FORCE_COLOR",
    "CLICOLOR",
    "CI",
    "TZ",
    "LC_ALL",
    "LANG",
];

fn without_safe_env(segment: &[Word]) -> &[Word] {
    let skip = segment
        .iter()
        .take_while(|w| {
            w.text
                .split_once('=')
                .is_some_and(|(name, _)| SAFE_WORKER_ENVS.contains(&name))
        })
        .count();
    if skip < segment.len() { &segment[skip..] } else { segment }
}

/// Whether every simple command of a chain is one a worker may run on its own: a search or
/// version report, a filter, or one with an "always" rule that is not for something workers
/// never do.
fn segments_allowed(segments: &[Vec<Word>]) -> bool {
    segments.iter().all(|segment| {
        let segment = without_safe_env(segment);
        searches_only(segment)
            || filters_only(segment)
            || runs_python_tests(segment)
            || runs_js_checks(segment)
            || segment_text(segment).is_some_and(|text| bash_rules(&text).is_ok_and(|rules| rules_allow(&rules)))
    })
}

/// `cd <folder>` into a plain relative folder. The caller has already refused a folder that
/// is absolute, the home folder or a step up, so what is left stays inside the worktree.
fn enters_subfolder(segment: &[Word]) -> bool {
    let [program, folder] = segment else { return false };
    let plain = |text: &str| !text.is_empty() && !text.starts_with('-') && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'));
    !program.quoted && program.text == "cd" && !folder.quoted && plain(&folder.text)
}

/// One simple command that only filters what it is given: `sort` without a flag that names an
/// output file, runs a program or picks a temporary folder, or `uniq` with at most one
/// positional word (a second one is the file it writes).
fn filters_only(segment: &[Word]) -> bool {
    let Some((program, args)) = segment.split_first() else { return false };
    if program.quoted {
        return false;
    }
    let args: Vec<&str> = args.iter().map(|word| word.text.as_str()).collect();
    match program.text.as_str() {
        "sort" => !args.iter().any(|arg| sort_writes_or_runs(arg)),
        "uniq" => args.iter().filter(|arg| !arg.starts_with('-')).count() <= 1,
        _ => false,
    }
}

/// One simple command that runs the project's Python tests the way `cargo test` runs Rust
/// ones: `pytest ...`, `python -m pytest ...` or `python -m unittest ...` (any `python`,
/// `python3`, `python3.12`). Code the worker wrote runs, as it does under `cargo test`, inside
/// its own throwaway worktree. Never `python -c`, a script (`python3 x.py`), or `-m` for another
/// module, and `pytest -p` (loads a plugin by name) is left out.
fn runs_python_tests(segment: &[Word]) -> bool {
    let Some((program, args)) = segment.split_first() else { return false };
    if program.quoted {
        return false;
    }
    let args: Vec<&str> = args.iter().map(|word| word.text.as_str()).collect();
    let python = {
        let name = program.text.as_str();
        name.strip_prefix("python").is_some_and(|v| v.chars().all(|c| c.is_ascii_digit() || c == '.'))
    };
    let pytest_flags_ok = |flags: &[&str]| !flags.iter().any(|f| f.starts_with("-p") && !f.starts_with("--"));
    match (program.text.as_str(), python, args.as_slice()) {
        ("pytest" | "py.test", _, flags) => pytest_flags_ok(flags),
        (_, true, ["-m", "pytest", flags @ ..]) => pytest_flags_ok(flags),
        (_, true, ["-m", "unittest", ..]) => true,
        _ => false,
    }
}

/// JavaScript/TypeScript test, typecheck and lint tools a worker may run inside its own
/// throwaway worktree (directly, from `node_modules/.bin`, or through `npx`/`pnpm`/`yarn`).
const JS_CHECK_TOOLS: &[&str] = &["vitest", "jest", "tsc", "eslint", "prettier", "biome", "oxlint"];

/// Whether `script` is a standard test, lint, typecheck, format-check or build script name
/// for `npm run <script>` / `pnpm run <script>` / `yarn run <script>` / `bun run <script>`.
fn is_js_check_script(script: &str) -> bool {
    let matches_prefix = |base: &str| {
        script == base
            || script
                .strip_prefix(base)
                .is_some_and(|rest| rest.starts_with(':') || rest.starts_with('-'))
    };
    ["test", "lint", "typecheck", "type-check", "ts-check", "tsc", "check", "build"]
        .iter()
        .any(|base| matches_prefix(base))
        || matches!(script, "format:check" | "format-check")
}

/// One simple command that runs a JavaScript/TypeScript project's tests, typechecker, linter
/// or build inside the worker's throwaway worktree: `npx vitest run ...`, `npx tsc --noEmit`,
/// `npx eslint ...`, `npm run ts-check`, `pnpm run lint`, `pnpm lint`, `yarn typecheck`,
/// `./node_modules/.bin/vitest ...`. Never allows `npx -y`/`--package`/`-c` (which could fetch
/// or run arbitrary packages) or unrelated package scripts like `npm run deploy` or `pnpm deploy`.
fn runs_js_checks(segment: &[Word]) -> bool {
    let Some((program, args)) = segment.split_first() else { return false };
    if program.quoted {
        return false;
    }
    let args: Vec<&str> = args.iter().map(|word| word.text.as_str()).collect();
    let local_bin = program
        .text
        .strip_prefix("./node_modules/.bin/")
        .or_else(|| program.text.strip_prefix("node_modules/.bin/"));
    if let Some(tool) = local_bin {
        return JS_CHECK_TOOLS.contains(&tool);
    }
    match (program.text.as_str(), args.as_slice()) {
        (tool, _) if JS_CHECK_TOOLS.contains(&tool) => true,
        ("npx", ["--no" | "--no-install", tool, ..]) | ("npx" | "pnpx" | "bunx", [tool, ..]) => {
            JS_CHECK_TOOLS.contains(tool)
        }
        ("pnpm", ["exec", tool, ..]) | ("yarn", [tool, ..]) if JS_CHECK_TOOLS.contains(tool) => true,
        ("npm" | "pnpm" | "yarn" | "bun", ["run", script, ..]) => is_js_check_script(script),
        ("pnpm" | "yarn" | "bun", [script, ..]) => is_js_check_script(script),
        _ => false,
    }
}

/// A `sort` flag that writes a file (`-o`, `--output`), runs a program (`--compress-program`)
/// or sets where it writes temporary files (`-T`, `--temporary-directory`), in a short cluster
/// (`-uo`) or as an unambiguous abbreviation (`--out`).
fn sort_writes_or_runs(arg: &str) -> bool {
    let name = arg.split_once('=').map_or(arg, |(name, _)| name);
    if let Some(long) = name.strip_prefix("--") {
        return !long.is_empty() && ["output", "compress-program", "temporary-directory"].iter().any(|flag| flag.starts_with(long));
    }
    arg.strip_prefix('-').is_some_and(|short| short.contains(['o', 'T']))
}

/// Whether none of `rules` is for something workers never do.
fn rules_allow(rules: &[String]) -> bool {
    !rules.iter().any(|rule| rule_names(rule, NOT_FOR_WORKERS))
}

/// `find` flags that run a command, delete, or write a file.
const FIND_ACTIONS: &[&str] = &["-exec", "-execdir", "-ok", "-okdir", "-delete", "-fls", "-fprint", "-fprint0", "-fprintf"];

/// One simple command that only searches or reports a version: `rg` without `--pre` or
/// `--hostname-bin` (both run a program), `find` without [`FIND_ACTIONS`], `fd` without
/// `--exec`/`-x`/`-X`, or `<program> --version`.
fn searches_only(segment: &[Word]) -> bool {
    let Some((program, args)) = segment.split_first() else { return false };
    if program.quoted {
        return false;
    }
    let args: Vec<&str> = args.iter().map(|word| word.text.as_str()).collect();
    match program.text.as_str() {
        "kael-grep" | "jev-grep" => true,
        "rg" => !args.iter().any(|arg| arg.starts_with("--pre") || arg.starts_with("--hostname-bin")),
        "find" => !args.iter().any(|arg| FIND_ACTIONS.contains(arg)),
        "fd" | "fdfind" => !args.iter().any(|arg| arg.starts_with("--exec") || (arg.starts_with('-') && !arg.starts_with("--") && arg.contains(['x', 'X']))),
        name => args == ["--version"] && !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')),
    }
}

/// A simple command written back as one command line, each word that is not plain in single
/// quotes; `None` when a word holds a single quote.
fn segment_text(segment: &[Word]) -> Option<String> {
    let plain = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '=' | ':' | ',' | '+' | '@' | '%'));
    let words: Option<Vec<String>> = segment
        .iter()
        .map(|word| match (plain(&word.text), word.text.contains('\'')) {
            (true, _) => Some(word.text.clone()),
            (false, false) => Some(format!("'{}'", word.text)),
            (false, true) => None,
        })
        .collect();
    words.map(|words| words.join(" "))
}

/// `Bash(git commit:*)` or `Bash(git log --oneline -5)`: whether its program and subcommand
/// are in `list`, where no subcommand means the whole program.
fn rule_names(rule: &str, list: &[(&str, &[&str])]) -> bool {
    let inner = rule.strip_prefix("Bash(").and_then(|r| r.strip_suffix(')')).unwrap_or(rule);
    let inner = inner.strip_suffix(":*").unwrap_or(inner);
    let mut words = inner.split_whitespace();
    let program = words.next().unwrap_or_default();
    let program = program.rsplit('/').next().unwrap_or(program);
    let sub = words.next().unwrap_or_default();
    list.iter().any(|(p, subs)| *p == program && (subs.is_empty() || subs.contains(&sub)))
}

/// Whether all path arguments in a segment stay inside the worktree. For `rg` (when not
/// listing `--files`), the first positional argument is a regex pattern rather than a path,
/// so patterns like `"/audit|..."` are not mistaken for absolute paths.
fn segment_stays_inside(segment: &[Word]) -> bool {
    let segment = without_safe_env(segment);
    let is_rg = segment.first().is_some_and(|w| !w.quoted && w.text == "rg");
    let files_mode = is_rg && segment.iter().skip(1).any(|w| w.text == "--files");
    let mut saw_rg_pattern = !is_rg || files_mode || segment.iter().skip(1).any(|w| w.text == "-e" || w.text == "--regexp" || w.text.starts_with("-e") || w.text.starts_with("--regexp="));
    let mut after_double_dash = false;
    let mut skip_flag_value = false;
    for word in segment.iter().skip(1) {
        if skip_flag_value {
            skip_flag_value = false;
            if leaves_the_folder(&word.text) {
                return false;
            }
            continue;
        }
        if !after_double_dash && word.text == "--" {
            after_double_dash = true;
            continue;
        }
        if !after_double_dash && word.text.starts_with('-') {
            if is_rg && matches!(word.text.as_str(), "-g" | "--glob" | "-t" | "--type" | "-T" | "--type-not" | "-f" | "--file" | "-A" | "-B" | "-C" | "-m" | "--max-count" | "-j" | "--threads" | "--pre" | "--hostname-bin") {
                skip_flag_value = true;
            }
            if leaves_the_folder(&word.text) {
                return false;
            }
            continue;
        }
        if !saw_rg_pattern {
            saw_rg_pattern = true;
            continue;
        }
        if leaves_the_folder(&word.text) {
            return false;
        }
    }
    true
}

/// A word that names a place outside the current folder: an absolute path, the home folder,
/// or a step up (`..`), on its own, as a flag's value (`--file=/etc/x`), or glued to a short
/// flag (`-C/etc`).
fn leaves_the_folder(word: &str) -> bool {
    let outside = |s: &str| s.starts_with('/') || s.starts_with('~');
    let after_eq = word.split_once('=').map(|(_, v)| v);
    let glued = word.strip_prefix('-').filter(|w| !w.starts_with('-')).and_then(|w| w.get(1..));
    let steps_up = word.split(['/', '=']).any(|part| part == "..");
    outside(word) || after_eq.is_some_and(outside) || glued.is_some_and(outside) || steps_up
}
