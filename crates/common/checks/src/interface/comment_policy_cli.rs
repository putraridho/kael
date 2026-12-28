//! `comment-policy [--count|--max N|--dry-run|--fix] [root]`: list the non-doc `//` comments
//! under a project's `crates`, `src` and `tests` (exit 1 if any), count them, fail only above a
//! ratchet, or remove them.

use super::Outcome;
use crate::domain::comment_scan::{comment_lines, without_lines};
use crate::infrastructure::project_files::{read_text, rust_files, RUST_DIRS};
use std::path::{Path, PathBuf};

/// What the command was asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    List,
    Count,
    Max(usize),
    DryRun,
    Fix,
}

/// How the command names itself in its usage line and in the hint to list the comments.
#[derive(Debug, Clone, Copy)]
pub struct Naming<'a> {
    pub program: &'a str,
}

/// Run the comment policy with `args` (no program name) over `default_root` unless a root is given.
pub fn run(args: &[String], default_root: &Path, naming: Naming<'_>) -> Outcome {
    let mut root = default_root.to_path_buf();
    let mut mode = Mode::List;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--count" => mode = Mode::Count,
            "--max" => match it.next().and_then(|n| n.trim().parse().ok()) {
                Some(n) => mode = Mode::Max(n),
                None => return Outcome::usage("--max needs a number\n".into()),
            },
            "--dry-run" => mode = Mode::DryRun,
            "--fix" => mode = Mode::Fix,
            "--help" => return Outcome::ok(format!("usage: {} [--count|--max N|--dry-run|--fix] [root]\n", naming.program)),
            other => root = PathBuf::from(other),
        }
    }
    match check(&root, mode, naming) {
        Ok(outcome) => outcome,
        Err(e) => Outcome { stdout: String::new(), stderr: format!("{e}\n"), code: 1 },
    }
}

fn relative(path: &Path, root: &Path) -> String {
    path.strip_prefix(root).unwrap_or(path).display().to_string().replace('\\', "/")
}

fn check(root: &Path, mode: Mode, naming: Naming<'_>) -> std::io::Result<Outcome> {
    let mut found = 0;
    let mut out = String::new();
    let mut listed = Vec::new();
    for path in rust_files(root) {
        let text = read_text(&path)?;
        let banned = comment_lines(&text);
        if banned.is_empty() {
            continue;
        }
        found += banned.len();
        let lines: Vec<&str> = text.split('\n').collect();
        for &i in &banned {
            listed.push(format!("{}:{}: {}", relative(&path, root), i + 1, lines[i].trim()));
        }
        match mode {
            Mode::Fix => std::fs::write(&path, without_lines(&text, &banned))?,
            Mode::DryRun => banned.iter().for_each(|&i| out.push_str(&format!("{}:{}: {}\n", relative(&path, root), i + 1, lines[i].trim()))),
            _ => {}
        }
    }
    Ok(match mode {
        Mode::Count => Outcome::ok(format!("{found}\n")),
        Mode::Fix => Outcome::ok(format!("removed {found} non-doc `//` comment line(s)\n")),
        Mode::DryRun => Outcome::ok(format!("{out}{found} non-doc `//` comment line(s) would be removed\n")),
        Mode::Max(allowed) if found <= allowed => Outcome::ok(format!("no new non-doc `//` comments ({found} total, {allowed} allowed)\n")),
        Mode::Max(allowed) => Outcome::failed(format!(
            "{} new non-doc `//` comment(s): {found} total, {allowed} allowed\nrun `{}` to list them\n",
            found - allowed,
            naming.program
        )),
        Mode::List if found == 0 => Outcome::ok(format!("no non-doc `//` comments under {}\n", RUST_DIRS.join(", "))),
        Mode::List => {
            let rows: String = listed.iter().map(|l| format!("  {l}\n")).collect();
            Outcome::failed(format!("{found} non-doc `//` comment(s):\n{rows}Remove them, or make them `///` doc comments (`// SAFETY:` is allowed).\n"))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMING: Naming<'static> = Naming { program: "check comments" };

    fn project(name: &str, body: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jev-checks-cp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("crates")).unwrap();
        std::fs::write(dir.join("crates/a.rs"), body).unwrap();
        dir
    }

    fn run_in(dir: &Path, args: &[&str]) -> Outcome {
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        run(&args, dir, NAMING)
    }

    #[test]
    fn a_bare_comment_fails_and_is_listed() {
        let dir = project("bad", "//! module doc\n/// fn doc\nfn f() {\n    // SAFETY: x\n    // bad\n}\n");
        let out = run_in(&dir, &[]);
        assert_eq!(out.code, 1);
        assert!(out.stdout.contains("  crates/a.rs:5: // bad\n"), "{}", out.stdout);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn doc_comments_safety_and_urls_in_strings_pass() {
        let dir = project("good", "//! module doc\n/// fn doc\nfn f() {\n    // SAFETY: x\n    let url = \"http://example.com\";\n}\n");
        assert_eq!(run_in(&dir, &[]), Outcome::ok("no non-doc `//` comments under crates, src, tests\n".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_ratchet_fails_only_above_the_allowance() {
        let dir = project("max", "// a\n// b\n");
        assert_eq!(run_in(&dir, &["--max", "2"]).code, 0);
        let out = run_in(&dir, &["--max", "1"]);
        assert_eq!(out.stdout, "1 new non-doc `//` comment(s): 2 total, 1 allowed\nrun `check comments` to list them\n");
        assert_eq!(run_in(&dir, &["--count"]).stdout, "2\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fix_removes_the_lines_and_dry_run_only_shows_them() {
        let dir = project("fix", "fn a() {}\n// x\nfn b() {}\n");
        let dry = run_in(&dir, &["--dry-run"]);
        assert_eq!(dry.stdout, "crates/a.rs:2: // x\n1 non-doc `//` comment line(s) would be removed\n");
        assert_eq!(std::fs::read_to_string(dir.join("crates/a.rs")).unwrap(), "fn a() {}\n// x\nfn b() {}\n");
        assert_eq!(run_in(&dir, &["--fix"]).stdout, "removed 1 non-doc `//` comment line(s)\n");
        assert_eq!(std::fs::read_to_string(dir.join("crates/a.rs")).unwrap(), "fn a() {}\nfn b() {}\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_root_argument_replaces_the_default() {
        let dir = project("root", "// x\n");
        let out = run(&[dir.display().to_string(), "--count".into()], Path::new("/nonexistent"), NAMING);
        assert_eq!(out.stdout, "1\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
