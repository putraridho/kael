//! Check that a commit only moves code, apart from migration scaffolding.
//!
//! Run: `cargo xtask move-check [rev] [--items]`

use regex::Regex;
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

#[cfg(test)]
mod tests;

const SCAFFOLD: [&str; 5] = ["mod.rs", "lib.rs", "legacy.rs", "Cargo.toml", "README.md"];
const USAGE: &str = "usage: move-check [-h] [--items] [rev]";

fn allowed_line() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\s*(?:mod\s|pub\s+mod\s|use\s|pub\s+use\s|pub\(crate\)\s+use\s|#\[cfg\(|#\[path|#\[macro_use\])").unwrap())
}

fn visibility() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^(\s*)pub(?:\(crate\)|\(super\))?\s+").unwrap())
}

fn module_path() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\b(?:crate|kael|super)(?:::[a-z_][a-z0-9_]*)+::([A-Za-z_{])").unwrap())
}

/// A failed `git` run, with its exit code.
#[derive(Debug)]
struct GitFailed(i32);

impl std::fmt::Display for GitFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "git failed ({})", self.0)
    }
}

impl std::error::Error for GitFailed {}

/// Where `git` runs: a repository folder, or the current one.
struct Git {
    dir: Option<PathBuf>,
}

impl Git {
    fn run(&self, args: &[&str]) -> Result<Vec<u8>, GitFailed> {
        let mut command = Command::new("git");
        command.args(args).env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", "/dev/null");
        if let Some(dir) = &self.dir {
            command.current_dir(dir);
        }
        let output = command.output().map_err(|_| GitFailed(127))?;
        if output.status.success() {
            Ok(output.stdout)
        } else {
            Err(GitFailed(output.status.code().unwrap_or(-1)))
        }
    }
}

/// Lines as Python's `str.splitlines` cuts them, with their line breaks kept when `keep_ends`.
pub(crate) fn split_lines(text: &str, keep_ends: bool) -> Vec<&str> {
    let breaks = ['\n', '\r', '\x0b', '\x0c', '\x1c', '\x1d', '\x1e', '\u{85}', '\u{2028}', '\u{2029}'];
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if !breaks.contains(&c) {
            continue;
        }
        let mut end = i + c.len_utf8();
        if c == '\r' && chars.peek().is_some_and(|&(_, next)| next == '\n') {
            chars.next();
            end += 1;
        }
        lines.push(&text[start..if keep_ends { end } else { i }]);
        start = end;
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// A multiset that remembers the order its lines first appeared in.
#[derive(Default)]
struct Counter {
    order: Vec<String>,
    counts: HashMap<String, i64>,
}

impl Counter {
    fn add(&mut self, line: String) {
        match self.counts.get_mut(&line) {
            Some(count) => *count += 1,
            None => {
                self.order.push(line.clone());
                self.counts.insert(line, 1);
            }
        }
    }

    /// The lines this has more of than `other`, each repeated by the surplus.
    fn surplus(&self, other: &Counter) -> Vec<String> {
        let mut lines = Vec::new();
        for line in &self.order {
            let extra = self.counts[line] - other.counts.get(line).copied().unwrap_or(0);
            lines.extend((0..extra.max(0)).map(|_| line.clone()));
        }
        lines
    }
}

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// A line without its `pub`, `pub(crate)` or `pub(super)`.
fn without_visibility(line: &str) -> String {
    visibility().replace(line, "${1}").into_owned()
}

/// The lines only removed and only added by moving `old` to `new`, as `(removed, added)`.
fn unmatched(git: &Git, rev: &str, old: &str, new: &str, copied: bool) -> Result<(Vec<String>, Vec<String>), GitFailed> {
    if base_name(old) == "Cargo.toml" && base_name(new) == "Cargo.toml" {
        return Ok((vec![], vec![]));
    }
    let binary = || (vec!["<binary content differs>".to_string()], vec![]);
    let (mut removed, mut added) = (Counter::default(), Counter::default());
    if copied {
        let before = git.run(&["show", &format!("{rev}~1:{old}")])?;
        let after = git.run(&["show", &format!("{rev}:{new}")])?;
        if before.contains(&0) || after.contains(&0) {
            return Ok(if before == after { (vec![], vec![]) } else { binary() });
        }
        for (bytes, counter) in [(&before, &mut removed), (&after, &mut added)] {
            let text = String::from_utf8_lossy(bytes);
            for line in split_lines(&text, false).into_iter().filter(|l| !allowed_line().is_match(l)) {
                counter.add(without_visibility(line));
            }
        }
        return Ok((removed.surplus(&added), added.surplus(&removed)));
    }
    let parent = format!("{rev}~1");
    let diff = git.run(&["diff", "--no-ext-diff", "--no-color", "--no-textconv", "-M", "--unified=0", &parent, rev, "--", old, new])?;
    let text = String::from_utf8_lossy(&diff);
    let mut in_hunk = false;
    for line in split_lines(&text, false) {
        if line.starts_with("Binary files ") {
            return Ok(binary());
        }
        if line.starts_with("@@ ") {
            in_hunk = true;
            continue;
        }
        if !in_hunk || !(line.starts_with('-') || line.starts_with('+')) {
            continue;
        }
        let content = &line[1..];
        if allowed_line().is_match(content) {
            continue;
        }
        let counter = if line.starts_with('-') { &mut removed } else { &mut added };
        counter.add(without_visibility(content));
    }
    Ok((removed.surplus(&added), added.surplus(&removed)))
}

fn is_scaffold(path: &str) -> bool {
    SCAFFOLD.contains(&base_name(path)) || path.starts_with("tests/architecture_baseline/")
}

/// A line as an item move sees it: visibility dropped, and a module path in front of a name
/// (`crate::backend::ProviderId`, `crate::shared::ProviderId`) reduced to `crate::…::`, since
/// a caller rewritten to the item's new home is part of the move.
fn item_canonical(line: &str) -> String {
    module_path().replace_all(&without_visibility(line), "crate::…::$1").trim().to_string()
}

/// Items moved between files: every line removed anywhere in the commit is added somewhere,
/// and the reverse, apart from `use`/`mod` lines, visibility and module paths. Scaffolding
/// (`mod.rs`, `lib.rs`, baselines, the architecture test's tables) and docs are left out.
fn item_move(git: &Git, rev: &str) -> Result<(Vec<String>, Vec<String>), GitFailed> {
    let parent = format!("{rev}~1");
    let diff = git.run(&["diff", "--no-ext-diff", "--no-color", "--no-textconv", "-M", "--unified=0", &parent, rev, "--", "*.rs", "*.py"])?;
    let text = String::from_utf8_lossy(&diff);
    let (mut removed, mut added) = (Counter::default(), Counter::default());
    let mut path = "";
    for line in split_lines(&text, false) {
        if let Some(name) = line.strip_prefix("+++ b/") {
            path = name;
            continue;
        }
        if ["--- ", "+++ ", "diff ", "index ", "@@ "].iter().any(|p| line.starts_with(p)) {
            continue;
        }
        if !(line.starts_with('-') || line.starts_with('+')) || path == "tests/architecture.rs" {
            continue;
        }
        let content = &line[1..];
        if allowed_line().is_match(content) || content.trim().is_empty() || content.trim_start().starts_with("//!") {
            continue;
        }
        let counter = if line.starts_with('-') { &mut removed } else { &mut added };
        counter.add(item_canonical(content));
    }
    Ok((removed.surplus(&added), added.surplus(&removed)))
}

/// `(status, paths)` for each file the commit changes.
fn changes(git: &Git, rev: &str) -> Result<Vec<(String, Vec<String>)>, GitFailed> {
    let parent = format!("{rev}~1");
    let raw = git.run(&["diff", "--no-ext-diff", "-M", "-C", "--name-status", "-z", &parent, rev, "--"])?;
    let fields: Vec<String> = raw.split(|&b| b == 0).map(|f| String::from_utf8_lossy(f).into_owned()).collect();
    let (mut out, mut index) = (Vec::new(), 0);
    while index + 1 < fields.len() {
        let status = fields[index].clone();
        let count = if status.starts_with(['R', 'C']) { 2 } else { 1 };
        let paths = fields.iter().skip(index + 1).take(count).cloned().collect();
        out.push((status, paths));
        index += count + 1;
    }
    Ok(out)
}

fn print_lines(out: &mut dyn Write, removed: &[String], added: &[String]) -> std::io::Result<()> {
    for line in removed {
        writeln!(out, "- {line}")?;
    }
    for line in added {
        writeln!(out, "+ {line}")?;
    }
    Ok(())
}

fn check_items(git: &Git, rev: &str, out: &mut dyn Write) -> anyhow::Result<i32> {
    let (removed, added) = item_move(git, rev)?;
    print_lines(out, &removed, &added)?;
    if removed.is_empty() && added.is_empty() {
        writeln!(out, "move check: pure item move")?;
        return Ok(0);
    }
    writeln!(out, "move check: {} removed and {} added lines are not part of a move", removed.len(), added.len())?;
    Ok(1)
}

fn check_files(git: &Git, rev: &str, out: &mut dyn Write) -> anyhow::Result<i32> {
    let mut failures = 0;
    for (status, paths) in changes(git, rev)? {
        if status.starts_with(['R', 'C']) {
            let (removed, added) = unmatched(git, rev, &paths[0], &paths[1], status.starts_with('C'))?;
            if !removed.is_empty() || !added.is_empty() {
                failures += 1;
                writeln!(out, "{} -> {}: unmatched lines", paths[0], paths[1])?;
                print_lines(out, &removed, &added)?;
            }
            continue;
        }
        let path = &paths[0];
        let failed = if status.starts_with(['A', 'D']) {
            writeln!(out, "{path}: not a move: added/deleted")?;
            !is_scaffold(path)
        } else {
            writeln!(out, "{path}: not a move: {status}")?;
            true
        };
        if failed {
            failures += 1;
            let (removed, added) = unmatched(git, rev, path, path, false)?;
            print_lines(out, &removed, &added)?;
        }
    }
    if failures > 0 {
        writeln!(out, "move check: {failures} failing file(s)")?;
        return Ok(1);
    }
    writeln!(out, "move check: pure move")?;
    Ok(0)
}

/// Check `rev` in the repository at `dir` (the current folder when `None`), writing the report to `out`.
fn run(dir: Option<PathBuf>, rev: &str, items: bool, out: &mut dyn Write) -> anyhow::Result<i32> {
    let git = Git { dir };
    if items {
        check_items(&git, rev, out)
    } else {
        check_files(&git, rev, out)
    }
}

/// Run `cargo xtask move-check`.
pub fn main(args: &[String]) -> anyhow::Result<i32> {
    let (mut rev, mut items) = (None, false);
    for arg in args {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{USAGE}\n\nCheck that a commit only moves code, apart from migration scaffolding.");
                return Ok(0);
            }
            "--items" => items = true,
            other if !other.starts_with('-') && rev.is_none() => rev = Some(other.to_string()),
            other => {
                eprintln!("{USAGE}\nmove-check: error: unrecognized arguments: {other}");
                return Ok(2);
            }
        }
    }
    let mut stdout = std::io::stdout().lock();
    let result = run(None, rev.as_deref().unwrap_or("HEAD"), items, &mut stdout);
    let _ = stdout.flush();
    match result {
        Err(error) => match error.downcast_ref::<GitFailed>() {
            Some(GitFailed(code)) => {
                eprintln!("move check: git failed ({code})");
                Ok(1)
            }
            None => Err(error),
        },
        ok => ok,
    }
}
