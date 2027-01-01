//! `kael-grep`: fast, gitignore-aware, token-capped code search for models and humans.
//!
//! Finds files with `rg`'s own library, so `.gitignore` and `-g` mean what they do there. Outside a git
//! repository it skips `target`, `node_modules` and hidden directories. It also skips links and binary
//! files, caps matches per file and overall, and truncates long lines so minified files never flood a
//! model's context. A search that could not look somewhere never passes for "no matches" ([`Outcome`]).

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use ignore::overrides::{Override, OverrideBuilder};
use ignore::WalkBuilder;
use regex::{Regex, RegexBuilder};

pub const DEFAULT_MAX_PER_FILE: usize = 20;
pub const DEFAULT_MAX_TOTAL: usize = 100;
pub const DEFAULT_MAX_LINE_CHARS: usize = 240;

const SKIP_DIRS: &[&str] = &["target", "node_modules"];
const BINARY_PROBE_LEN: usize = 8192;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrepOptions {
    /// A line matches when any of these does.
    pub patterns: Vec<String>,
    pub paths: Vec<PathBuf>,
    pub ignore_case: bool,
    pub fixed_strings: bool,
    pub files_with_matches: bool,
    pub count_only: bool,
    pub quiet: bool,
    pub globs: Vec<String>,
    pub before: usize,
    pub after: usize,
    pub max_per_file: usize,
    pub max_total: usize,
    pub max_line_chars: usize,
    pub no_ignore: bool,
}

impl Default for GrepOptions {
    fn default() -> Self {
        Self {
            patterns: Vec::new(),
            paths: vec![PathBuf::from(".")],
            ignore_case: false,
            fixed_strings: false,
            files_with_matches: false,
            count_only: false,
            quiet: false,
            globs: Vec::new(),
            before: 0,
            after: 0,
            max_per_file: DEFAULT_MAX_PER_FILE,
            max_total: DEFAULT_MAX_TOTAL,
            max_line_chars: DEFAULT_MAX_LINE_CHARS,
            no_ignore: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliAction {
    Run(GrepOptions),
    Help,
    Version,
}

pub fn help_text() -> &'static str {
    "\
kael-grep — gitignore-aware, token-capped code search

USAGE:
    kael-grep [OPTIONS] <PATTERN> [PATH...]

OPTIONS:
    -i, --ignore-case         Case-insensitive search
    -F, --fixed-strings       Treat PATTERN as a literal substring
    -l, --files-with-matches  Print only paths of files with matches
    -c, --count               Print match count per file
    -q, --quiet               Suppress output; exit 0 on any match
    -g, --glob <GLOB>         Include or exclude (!glob) files, as in rg: *.{ts,tsx}, src/**;
                              one with a slash starts at the current folder
    -A <N>                    Print N lines after each match
    -B <N>                    Print N lines before each match
    -C <N>                    Print N lines before and after each match
    -m, --max-count <N>       Max matches per file (default: 20, 0 = unlimited)
        --max-total <N>       Max total matches (default: 100, 0 = unlimited)
        --max-line <N>        Max chars per output line (default: 240, 0 = unlimited)
        --no-ignore           Include .gitignored and hidden directories
    -e <PATTERN>              Explicit pattern (useful when starting with '-'); repeat it to
                              match any of several
    -n, --line-number         Show line numbers (default, accepted for compatibility)
    -r, -R, --recursive       Search recursively (default, accepted for compatibility)
    -h, --help                Print help
    -V, --version             Print version

Binary files are not searched, nor are links inside a directory. Outside a git repository, neither
are hidden directories, target and node_modules, unless you name them or pass --no-ignore.

EXIT CODES: 0 matches, 1 no matches, 2 something could not be searched"
}

fn next_val<'a>(args: &'a [String], i: &mut usize, flag: &str) -> Result<&'a str, String> {
    *i += 1;
    args.get(*i).map(String::as_str).ok_or_else(|| format!("missing value for {flag}"))
}

fn parse_usize(val: &str, flag: &str) -> Result<usize, String> {
    val.parse::<usize>().map_err(|_| format!("invalid number for {flag}: {val}"))
}

/// Parse CLI arguments (without argv[0]).
pub fn parse_args(args: &[String]) -> Result<CliAction, String> {
    let mut opts = GrepOptions::default();
    let mut positionals: Vec<String> = Vec::new();
    let mut after_double_dash = false;
    let mut i = 0;

    while i < args.len() {
        let arg = &args[i];
        if after_double_dash {
            positionals.push(arg.clone());
            i += 1;
            continue;
        }
        match arg.as_str() {
            "--" => after_double_dash = true,
            "-h" | "--help" => return Ok(CliAction::Help),
            "-V" | "--version" => return Ok(CliAction::Version),
            "-i" | "--ignore-case" => opts.ignore_case = true,
            "-F" | "--fixed-strings" => opts.fixed_strings = true,
            "-l" | "--files-with-matches" => opts.files_with_matches = true,
            "-c" | "--count" => opts.count_only = true,
            "-q" | "--quiet" => opts.quiet = true,
            "-n" | "--line-number" | "-r" | "-R" | "--recursive" => {}
            "--no-ignore" => opts.no_ignore = true,
            "-e" => opts.patterns.push(next_val(args, &mut i, "-e")?.to_string()),
            "-g" | "--glob" => opts.globs.push(next_val(args, &mut i, arg)?.to_string()),
            "-A" => opts.after = parse_usize(next_val(args, &mut i, "-A")?, "-A")?,
            "-B" => opts.before = parse_usize(next_val(args, &mut i, "-B")?, "-B")?,
            "-C" => {
                let n = parse_usize(next_val(args, &mut i, "-C")?, "-C")?;
                opts.before = n;
                opts.after = n;
            }
            "-m" | "--max-count" => opts.max_per_file = parse_usize(next_val(args, &mut i, arg)?, arg)?,
            "--max-total" => opts.max_total = parse_usize(next_val(args, &mut i, "--max-total")?, "--max-total")?,
            "--max-line" => opts.max_line_chars = parse_usize(next_val(args, &mut i, "--max-line")?, "--max-line")?,
            s if s.starts_with("--glob=") => opts.globs.push(s["--glob=".len()..].to_string()),
            s if s.starts_with("--max-count=") => opts.max_per_file = parse_usize(&s["--max-count=".len()..], "--max-count")?,
            s if s.starts_with("--max-total=") => opts.max_total = parse_usize(&s["--max-total=".len()..], "--max-total")?,
            s if s.starts_with("--max-line=") => opts.max_line_chars = parse_usize(&s["--max-line=".len()..], "--max-line")?,
            s if s.starts_with('-') && s.len() > 1 && !s.starts_with("--") => {
                let chars: Vec<char> = s[1..].chars().collect();
                let mut idx = 0;
                while idx < chars.len() {
                    match chars[idx] {
                        'i' => opts.ignore_case = true,
                        'F' => opts.fixed_strings = true,
                        'l' => opts.files_with_matches = true,
                        'c' => opts.count_only = true,
                        'q' => opts.quiet = true,
                        'n' | 'r' | 'R' => {}
                        c @ ('A' | 'B' | 'C' | 'm') => {
                            let rest: String = chars[idx + 1..].iter().collect();
                            let val = if rest.is_empty() {
                                next_val(args, &mut i, &format!("-{c}"))?.to_string()
                            } else {
                                rest
                            };
                            let n = parse_usize(&val, &format!("-{c}"))?;
                            match c {
                                'A' => opts.after = n,
                                'B' => opts.before = n,
                                'C' => {
                                    opts.before = n;
                                    opts.after = n;
                                }
                                'm' => opts.max_per_file = n,
                                _ => unreachable!(),
                            }
                            break;
                        }
                        other => return Err(format!("unknown option: -{other}")),
                    }
                    idx += 1;
                }
            }
            s if s.starts_with("--") => return Err(format!("unknown option: {s}")),
            positional => positionals.push(positional.to_string()),
        }
        i += 1;
    }

    let mut positionals = positionals.into_iter();
    if opts.patterns.is_empty() {
        opts.patterns.extend(positionals.next());
    }
    if opts.patterns.is_empty() {
        return Err("missing PATTERN (run with --help for usage)".to_string());
    }
    if positionals.len() > 0 {
        opts.paths = positionals.map(PathBuf::from).collect();
    }
    Ok(CliAction::Run(opts))
}

fn compile_regexes(opts: &GrepOptions) -> Result<Vec<Regex>, String> {
    let compile = |pattern: &String| {
        let source = if opts.fixed_strings { regex::escape(pattern) } else { pattern.clone() };
        RegexBuilder::new(&source).case_insensitive(opts.ignore_case).build().map_err(|e| format!("invalid pattern `{pattern}`: {e}"))
    };
    opts.patterns.iter().map(compile).collect()
}

fn without_dot(path: &Path) -> &Path {
    path.strip_prefix(".").unwrap_or(path)
}

/// The `-g` globs. One with a slash starts at `cwd`, or at `root` when that is outside `cwd`.
fn overrides(globs: &[String], root: &Path, cwd: &Path) -> Result<Override, String> {
    let outside = without_dot(root).starts_with("..") || (root.is_absolute() && !root.starts_with(cwd));
    let mut builder = OverrideBuilder::new(if outside { root } else { cwd });
    for glob in globs {
        builder.add(glob).map_err(|e| format!("invalid glob `{glob}`: {e}"))?;
    }
    builder.build().map_err(|e| e.to_string())
}

fn in_repository(dir: &Path) -> bool {
    let holds_git = |dir: &Path| dir.join(".git").is_file() || dir.join(".git/HEAD").is_file();
    fs::canonicalize(dir).is_ok_and(|dir| dir.ancestors().any(holds_git))
}

/// The files to search, and an error for each place that could not be looked at. Links are not
/// followed: they can lead back to where they are, or out of the directory that was named.
fn collect_files(opts: &GrepOptions) -> Result<(BTreeSet<PathBuf>, Vec<String>), String> {
    let cwd = std::env::current_dir().unwrap_or_default();
    let (mut files, mut errors) = (BTreeSet::new(), Vec::new());
    for root in &opts.paths {
        let globs = overrides(&opts.globs, root, &cwd)?;
        match fs::metadata(root) {
            Ok(kind) if kind.is_dir() => {}
            Ok(kind) if kind.is_file() => {
                if !globs.matched(root, false).is_ignore() {
                    files.insert(without_dot(root).to_path_buf());
                }
                continue;
            }
            Ok(_) => {
                if root != Path::new("/dev/null") {
                    errors.push(format!("{}: not a file or a directory", root.display()));
                }
                continue;
            }
            Err(e) => {
                errors.push(format!("{}: {e}", root.display()));
                continue;
            }
        }
        let mut walk = WalkBuilder::new(root);
        walk.standard_filters(!opts.no_ignore).hidden(false).ignore(false).overrides(globs);
        if !opts.no_ignore {
            let in_repository = in_repository(root);
            walk.filter_entry(move |entry| {
                let name = entry.file_name().to_string_lossy();
                let is_dir = entry.file_type().is_some_and(|kind| kind.is_dir());
                let skipped = name == ".git" || (is_dir && !in_repository && (SKIP_DIRS.contains(&&*name) || name.starts_with('.')));
                entry.depth() == 0 || !skipped
            });
        }
        for entry in walk.build() {
            match entry {
                Ok(entry) if entry.file_type().is_some_and(|kind| kind.is_file()) => {
                    files.insert(without_dot(entry.path()).to_path_buf());
                }
                Ok(_) => {}
                Err(e) => errors.push(e.to_string()),
            }
        }
    }
    if files.is_empty() && errors.is_empty() {
        errors.push("no files were searched: none fits the -g globs, or all are ignored (--no-ignore searches those too)".to_string());
    }
    Ok((files, errors))
}

/// What a search came to. `errors` name what could not be searched, so that the answer may be
/// missing matches; `notes` help with an answer of none.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub found: bool,
    pub errors: Vec<String>,
    pub notes: Vec<&'static str>,
}

impl Outcome {
    /// 0 for matches, 1 for none, 2 when something could not be searched. As with `rg`, a quiet
    /// search that matched is a 0 all the same.
    pub fn exit_code(&self, quiet: bool) -> u8 {
        match (self.found, self.errors.is_empty()) {
            (true, _) if quiet => 0,
            (_, false) => 2,
            (found, true) => u8::from(!found),
        }
    }

    /// The lines for stderr, with ten errors at most.
    pub fn messages(&self) -> Vec<String> {
        const SHOWN: usize = 10;
        let more = self.errors.len().saturating_sub(SHOWN);
        let more = (more > 0).then(|| format!("{more} more could not be searched"));
        let errors = self.errors.iter().take(SHOWN).cloned().chain(more);
        errors.chain(self.notes.iter().map(|note| note.to_string())).collect()
    }
}

fn truncate_line(line: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return line.to_string();
    }
    let mut chars = line.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

fn format_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    s.strip_prefix("./").unwrap_or(&s).to_string()
}

/// Run `opts`, writing formatted matches to `out`.
pub fn run_to_writer<W: Write>(opts: &GrepOptions, out: &mut W) -> Result<Outcome, String> {
    let regexes = compile_regexes(opts)?;
    let (files, errors) = collect_files(opts)?;
    let mut outcome = Outcome { errors, ..Outcome::default() };

    let mut total_shown = 0usize;
    let mut total_matches = 0usize;
    let mut matched_files = 0usize;
    let mut truncated = false;

    for file in files {
        let bytes = match fs::read(&file) {
            Ok(bytes) => bytes,
            Err(e) => {
                if e.kind() != io::ErrorKind::NotFound {
                    outcome.errors.push(format!("{}: {e}", file.display()));
                }
                continue;
            }
        };
        let probe_len = bytes.len().min(BINARY_PROBE_LEN);
        if bytes[..probe_len].contains(&0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let lines: Vec<&str> = text.lines().collect();
        let match_indices: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter_map(|(idx, line)| regexes.iter().any(|re| re.is_match(line)).then_some(idx))
            .collect();

        if match_indices.is_empty() {
            continue;
        }
        outcome.found = true;
        matched_files += 1;
        total_matches += match_indices.len();

        if opts.quiet {
            return Ok(outcome);
        }

        let display_path = format_path(&file);
        if opts.files_with_matches {
            if opts.max_total > 0 && total_shown >= opts.max_total {
                truncated = true;
                continue;
            }
            writeln!(out, "{display_path}").map_err(|e| e.to_string())?;
            total_shown += 1;
            continue;
        }

        if opts.count_only {
            if opts.max_total > 0 && total_shown >= opts.max_total {
                truncated = true;
                continue;
            }
            writeln!(out, "{display_path}:{}", match_indices.len()).map_err(|e| e.to_string())?;
            total_shown += 1;
            continue;
        }

        let per_file_cap = if opts.max_per_file == 0 {
            match_indices.len()
        } else {
            opts.max_per_file
        };
        let remaining_total = if opts.max_total == 0 {
            usize::MAX
        } else {
            opts.max_total.saturating_sub(total_shown)
        };
        if remaining_total == 0 {
            truncated = true;
            continue;
        }

        let take_n = match_indices.len().min(per_file_cap).min(remaining_total);
        if take_n < match_indices.len() {
            truncated = true;
        }
        let chosen = &match_indices[..take_n];
        total_shown += chosen.len();

        if opts.before == 0 && opts.after == 0 {
            for &idx in chosen {
                let line = truncate_line(lines[idx], opts.max_line_chars);
                writeln!(out, "{display_path}:{}:{line}", idx + 1).map_err(|e| e.to_string())?;
            }
        } else {
            let mut printed = vec![false; lines.len()];
            let mut is_match = vec![false; lines.len()];
            for &idx in chosen {
                is_match[idx] = true;
                let start = idx.saturating_sub(opts.before);
                let end = idx.saturating_add(opts.after).saturating_add(1).min(lines.len());
                for flag in &mut printed[start..end] {
                    *flag = true;
                }
            }
            let mut prev_printed: Option<usize> = None;
            for (idx, line) in lines.iter().enumerate() {
                if !printed[idx] {
                    continue;
                }
                if let Some(prev) = prev_printed {
                    if idx > prev + 1 {
                        writeln!(out, "--").map_err(|e| e.to_string())?;
                    }
                }
                let sep = if is_match[idx] { ':' } else { '-' };
                let shown = truncate_line(line, opts.max_line_chars);
                writeln!(out, "{display_path}{sep}{}{sep}{shown}", idx + 1).map_err(|e| e.to_string())?;
                prev_printed = Some(idx);
            }
        }
    }

    if truncated && !opts.quiet {
        writeln!(
            out,
            "... truncated (showing {total_shown} of {total_matches} matches across {matched_files} files; pass --max-total 0 or narrow the path)"
        )
        .map_err(|e| e.to_string())?;
    }

    if !outcome.found && outcome.errors.is_empty() && !opts.quiet {
        outcome.notes.push(match opts.no_ignore {
            true => "no match; links and binary files were not searched",
            false => "no match; links, binary files and ignored files were not searched (--no-ignore adds the ignored ones)",
        });
        if !opts.fixed_strings && opts.patterns.iter().any(|pattern| pattern.contains(r"\|")) {
            outcome.notes.push(r"`\|` looks for the character `|`; write `|` to match either side");
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod parse_tests;
#[cfg(test)]
mod search_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use kael_testkit::scratch_dir::scratch_dir;
    use std::process::Command;

    fn run_str(args: &[&str], dir: &Path) -> (bool, String) {
        let owned: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let CliAction::Run(mut opts) = parse_args(&owned).unwrap() else {
            panic!("expected Run");
        };
        opts.paths = vec![dir.to_path_buf()];
        let mut buf = Vec::new();
        let found = run_to_writer(&opts, &mut buf).unwrap().found;
        (found, String::from_utf8(buf).unwrap())
    }

    #[test]
    fn parses_common_grep_and_rg_flags() {
        let args: Vec<String> = ["-rin", "-g", "*.rs", "-C2", "--max-total=50", "fn main", "crates/"]
            .into_iter()
            .map(String::from)
            .collect();
        let CliAction::Run(opts) = parse_args(&args).unwrap() else { panic!() };
        assert!(opts.ignore_case);
        assert_eq!(opts.globs, vec!["*.rs"]);
        assert_eq!(opts.before, 2);
        assert_eq!(opts.after, 2);
        assert_eq!(opts.max_total, 50);
        assert_eq!(opts.patterns, ["fn main"]);
        assert_eq!(opts.paths, vec![PathBuf::from("crates/")]);
    }

    #[test]
    fn searches_files_skips_binary_and_caps_lines() {
        let s = scratch_dir("grep", "basic");
        fs::write(s.join("a.rs"), "fn main() {}\nlet x = 1;\n").unwrap();
        fs::write(s.join("long.txt"), format!("match {}\n", "a".repeat(300))).unwrap();
        fs::write(s.join("bin.dat"), b"match\x00binary").unwrap();

        let (found, out) = run_str(&["--max-line", "20", "match"], &s);
        assert!(found);
        assert!(out.contains("long.txt:1:match aaaaaaaaaaaaaa…"), "{out}");
        assert!(!out.contains("bin.dat"), "binary file must be skipped: {out}");
    }

    #[test]
    fn respects_globs_and_max_total_truncation() {
        let s = scratch_dir("grep", "globs");
        fs::write(s.join("a.rs"), "hit 1\nhit 2\nhit 3\n").unwrap();
        fs::write(s.join("b.txt"), "hit 4\n").unwrap();

        let (found, out) = run_str(&["-g", "*.rs", "--max-total", "2", "hit"], &s);
        assert!(found);
        assert!(out.contains("a.rs:1:hit 1"), "{out}");
        assert!(out.contains("a.rs:2:hit 2"), "{out}");
        assert!(!out.contains("hit 3"), "{out}");
        assert!(!out.contains("b.txt"), "{out}");
        assert!(out.contains("... truncated (showing 2 of 3 matches"), "{out}");
    }

    #[test]
    fn fixed_strings_and_context_lines_work() {
        let s = scratch_dir("grep", "ctx");
        fs::write(s.join("f.txt"), "one\na[0]\nthree\nfour\nfive\n").unwrap();

        let (found, out) = run_str(&["-F", "-C1", "a[0]"], &s);
        assert!(found);
        assert!(out.contains("f.txt-1-one"), "{out}");
        assert!(out.contains("f.txt:2:a[0]"), "{out}");
        assert!(out.contains("f.txt-3-three"), "{out}");
    }

    #[test]
    fn returns_false_when_no_matches() {
        let s = scratch_dir("grep", "empty");
        fs::write(s.join("a.txt"), "hello\n").unwrap();
        let (found, out) = run_str(&["absent"], &s);
        assert!(!found);
        assert!(out.is_empty());
    }

    #[test]
    fn files_with_matches_count_and_quiet_modes() {
        let s = scratch_dir("grep", "modes");
        fs::write(s.join("a.rs"), "needle\nother\nneedle\n").unwrap();
        fs::write(s.join("b.rs"), "needle\n").unwrap();

        let (found, files_out) = run_str(&["-l", "needle"], &s);
        assert!(found);
        assert!(files_out.contains("a.rs\n") && files_out.contains("b.rs\n"), "{files_out}");
        assert!(!files_out.contains("needle"), "{files_out}");

        let (found, count_out) = run_str(&["-c", "needle"], &s);
        assert!(found);
        assert!(count_out.contains("a.rs:2\n") && count_out.contains("b.rs:1\n"), "{count_out}");

        let (found, quiet_out) = run_str(&["-q", "needle"], &s);
        assert!(found);
        assert!(quiet_out.is_empty());
    }

    #[test]
    fn ignore_case_dash_e_and_double_dash() {
        let s = scratch_dir("grep", "flags");
        fs::write(s.join("a.txt"), "Hello\n--flag\n").unwrap();

        let (found, out) = run_str(&["-i", "hello"], &s);
        assert!(found);
        assert!(out.contains("a.txt:1:Hello"), "{out}");

        let (found, out) = run_str(&["-e", "--flag"], &s);
        assert!(found);
        assert!(out.contains("a.txt:2:--flag"), "{out}");

        let (found, out) = run_str(&["--", "--flag"], &s);
        assert!(found);
        assert!(out.contains("a.txt:2:--flag"), "{out}");
    }

    #[test]
    fn negated_and_recursive_globs_filter_paths() {
        let s = scratch_dir("grep", "neg_glob");
        fs::create_dir_all(s.join("src/sub")).unwrap();
        fs::create_dir_all(s.join("tests")).unwrap();
        fs::write(s.join("src/sub/mod.rs"), "token\n").unwrap();
        fs::write(s.join("tests/it.rs"), "token\n").unwrap();

        let (found, out) = run_str(&["-g", "*.rs", "-g", "!tests/**", "token"], &s);
        assert!(found);
        assert!(out.contains("mod.rs:1:token"), "{out}");
        assert!(!out.contains("it.rs"), "{out}");
    }

    #[test]
    fn per_file_cap_unlimited_and_context_separator() {
        let s = scratch_dir("grep", "caps");
        fs::write(s.join("a.txt"), "hit 1\nmid\nmid\nmid\nhit 2\nhit 3\n").unwrap();

        let (found, out) = run_str(&["-m", "2", "-A", "0", "-B", "0", "hit"], &s);
        assert!(found);
        assert!(out.contains("hit 1") && out.contains("hit 2") && !out.contains("hit 3"), "{out}");
        assert!(out.contains("... truncated (showing 2 of 3"), "{out}");

        let (found, out) = run_str(&["-m", "0", "--max-total", "0", "--max-line", "0", "-C", "1", "hit"], &s);
        assert!(found);
        assert!(out.contains("--\n"), "non-adjacent context blocks should be separated: {out}");
        assert!(out.contains("hit 3"), "{out}");
        assert!(!out.contains("truncated"), "{out}");
    }

    #[test]
    fn respects_gitignore_unless_no_ignore_is_set() {
        let s = scratch_dir("grep", "gitignore");
        assert!(Command::new("git").arg("-C").arg(&s).args(["init", "-q"]).status().unwrap().success());
        fs::write(s.join(".gitignore"), "ignored.txt\n").unwrap();
        fs::write(s.join("tracked.txt"), "secret_needle\n").unwrap();
        fs::write(s.join("ignored.txt"), "secret_needle\n").unwrap();

        let (found, out) = run_str(&["secret_needle"], &s);
        assert!(found);
        assert!(out.contains("tracked.txt:1:secret_needle"), "{out}");
        assert!(!out.contains("ignored.txt"), "gitignored file must be skipped: {out}");

        let (found, out) = run_str(&["--no-ignore", "secret_needle"], &s);
        assert!(found);
        assert!(out.contains("ignored.txt:1:secret_needle"), "{out}");
    }

    #[test]
    fn invalid_cli_and_regex_errors_are_reported() {
        let parse = |items: &[&str]| {
            let owned: Vec<String> = items.iter().map(|s| s.to_string()).collect();
            parse_args(&owned)
        };
        assert!(parse(&[]).unwrap_err().contains("missing PATTERN"));
        assert!(parse(&["--bogus", "x"]).unwrap_err().contains("unknown option"));
        assert!(parse(&["-Z", "x"]).unwrap_err().contains("unknown option"));
        assert!(parse(&["-g"]).unwrap_err().contains("missing value"));
        assert!(parse(&["-m", "abc", "x"]).unwrap_err().contains("invalid number"));

        let opts = GrepOptions { patterns: vec!["[unclosed".into()], ..GrepOptions::default() };
        let mut buf = Vec::new();
        assert!(run_to_writer(&opts, &mut buf).unwrap_err().contains("invalid pattern"));
    }
}
