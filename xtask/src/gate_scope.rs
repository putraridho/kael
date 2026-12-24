//! Decide what the local gate has to run for the files a branch changed.
//!
//! scripts/check.sh runs this outside CI. It prints shell assignments:
//!
//!     full=1           run every step (the gate itself, the toolchain or the root package changed)
//!     engine="..."     engine packages to clippy and test (touched crates and their dependents)
//!     pty=1            the terminal UX suite has to run
//!
//! With --ci it scopes a pull request's CI run (.github/workflows/ci.yml) by whole areas: any
//! engine change runs the whole gate.
//!
//! Usage: cargo xtask gate-scope [--ci] [file ...]   (no files: read them from git)
//!
//! Without files it reads the branch's changes since it left JEV_SCOPE_BASE (default origin/main).
//! CI sets it to the pull request's own base: a pull request stacked on another branch is scoped
//! by what it adds to that branch, not by everything the branch below it changed since main.
//!
//! Any change to the xtask runs everything, except the terminal UX suite's own files
//! (xtask/src/pty_ux/), which run only that suite.

use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

const FULL_PREFIXES: &[&str] = &[
    "Cargo.toml",
    "Cargo.lock",
    ".cargo/",
    "rust-toolchain",
    "src/",
    "tests/",
    "crates/common/testkit/",
    "scripts/check.sh",
    "xtask/",
    "scripts/cached-test.sh",
    ".github/workflows/ci.yml",
    ".github/actions/",
    ".github/workflows/release",
];

const PTY_PREFIXES: &[&str] = &["xtask/src/pty_ux/"];

/// The keys a scope assigns, in the order they are printed.
type Assignments = Vec<(&'static str, String)>;

/// Each workspace package's folder (`""` for the root, else ending in `/`) and the packages that depend on each one.
struct Workspace {
    folders: BTreeMap<String, String>,
    dependents: BTreeMap<String, BTreeSet<String>>,
}

fn starts_with_any(file: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|p| file.starts_with(p))
}

fn git_lines(args: &[&str]) -> Vec<String> {
    crate::util::lines("git", args).unwrap_or_default()
}

/// Files changed on this branch since it left its base (JEV_SCOPE_BASE, default origin/main), committed or not.
fn changed_files() -> Vec<String> {
    let base_ref = std::env::var("JEV_SCOPE_BASE").ok().filter(|b| !b.is_empty()).unwrap_or_else(|| "origin/main".to_string());
    let base = git_lines(&["merge-base", "HEAD", &base_ref]);
    let mut files = match base.first() {
        Some(base) => git_lines(&["diff", "--name-only", base]),
        None => Vec::new(),
    };
    files.extend(git_lines(&["diff", "--name-only", "HEAD"]));
    files.extend(git_lines(&["ls-files", "-o", "--exclude-standard"]));
    files.into_iter().collect::<BTreeSet<_>>().into_iter().collect()
}

fn resolve(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

/// Read the cargo workspace in the current directory out of `cargo metadata --no-deps` output.
fn parse_workspace(metadata: &str) -> Result<Workspace> {
    let meta: Value = serde_json::from_str(metadata)?;
    let root = PathBuf::from(meta["workspace_root"].as_str().context("no workspace_root")?);
    let packages = meta["packages"].as_array().context("no packages")?;
    let mut folders = BTreeMap::new();
    let mut by_path = BTreeMap::new();
    for package in packages {
        let name = package["name"].as_str().context("package without a name")?.to_string();
        let manifest = PathBuf::from(package["manifest_path"].as_str().context("package without a manifest")?);
        let dir = manifest.parent().context("manifest without a folder")?;
        let relative = dir.strip_prefix(&root)?.to_string_lossy().into_owned();
        folders.insert(name.clone(), if relative.is_empty() { String::new() } else { format!("{relative}/") });
        by_path.insert(resolve(dir), name);
    }
    let mut dependents: BTreeMap<String, BTreeSet<String>> = folders.keys().map(|n| (n.clone(), BTreeSet::new())).collect();
    for package in packages {
        let user = package["name"].as_str().unwrap_or_default();
        for dep in package["dependencies"].as_array().into_iter().flatten() {
            let Some(path) = dep["path"].as_str() else { continue };
            if let Some(name) = by_path.get(&resolve(Path::new(path))) {
                dependents.entry(name.clone()).or_default().insert(user.to_string());
            }
        }
    }
    Ok(Workspace { folders, dependents })
}

fn workspace() -> Result<Workspace> {
    let out = Command::new("cargo").args(["metadata", "--format-version", "1", "--no-deps"]).output()?;
    anyhow::ensure!(out.status.success(), "cargo metadata failed");
    parse_workspace(&String::from_utf8(out.stdout)?)
}

/// The workspace package (not the root) whose folder holds the file; the deepest folder wins.
fn owner<'a>(path: &str, folders: &'a BTreeMap<String, String>) -> Option<&'a str> {
    folders
        .iter()
        .filter(|(_, folder)| !folder.is_empty() && path.starts_with(folder.as_str()))
        .max_by_key(|(_, folder)| folder.len())
        .map(|(name, _)| name.as_str())
}

fn with_dependents(names: BTreeSet<String>, dependents: &BTreeMap<String, BTreeSet<String>>) -> BTreeSet<String> {
    let mut seen = names.clone();
    let mut todo: Vec<String> = names.into_iter().collect();
    while let Some(next) = todo.pop() {
        for user in dependents.get(&next).into_iter().flatten() {
            if seen.insert(user.clone()) {
                todo.push(user.clone());
            }
        }
    }
    seen
}

fn scope(files: &[String], ws: &Workspace) -> Assignments {
    let full_file = |f: &String| starts_with_any(f, FULL_PREFIXES) && !starts_with_any(f, PTY_PREFIXES);
    if files.is_empty() || files.iter().any(full_file) {
        return vec![("full", "1".to_string())];
    }
    let touched: BTreeSet<String> = files.iter().filter_map(|f| owner(f, &ws.folders)).map(str::to_string).collect();
    let mut engine: BTreeSet<String> = with_dependents(touched, &ws.dependents);
    if !engine.is_empty() {
        engine.insert("kael".to_string());
    }
    let pty = !engine.is_empty() || files.iter().any(|f| starts_with_any(f, PTY_PREFIXES));
    vec![
        ("full", "0".to_string()),
        ("engine", engine.into_iter().collect::<Vec<_>>().join(" ")),
        ("pty", if pty { "1" } else { "0" }.to_string()),
    ]
}

fn value<'a>(scope: &'a Assignments, key: &str) -> &'a str {
    scope.iter().find(|(k, _)| *k == key).map_or("", |(_, v)| v.as_str())
}

/// Widen a local scope for a pull request's CI run: whole areas only, so the run keeps full coverage of what the branch touches.
fn ci_scope(local: Assignments) -> Assignments {
    if value(&local, "full") == "1" || !value(&local, "engine").is_empty() {
        return vec![("full", "1".to_string())];
    }
    local
}

pub fn main(args: &[String]) -> Result<i32> {
    let ci = args.first().is_some_and(|a| a == "--ci");
    let given = if ci { &args[1..] } else { args };
    let files = if given.is_empty() { changed_files() } else { given.to_vec() };
    let mut result = workspace().map(|ws| scope(&files, &ws)).unwrap_or_else(|_| vec![("full", "1".to_string())]);
    if ci {
        result = ci_scope(result);
    }
    for (key, value) in result {
        println!("{key}='{value}'");
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Workspace {
        let folders = [
            ("kael", ""),
            ("kael-shared", "crates/shared/"),
            ("kael-turn", "crates/turn/"),
            ("kael-embed", "crates/embed/"),
        ];
        let dependents = [
            ("kael", vec![]),
            ("kael-shared", vec!["kael-turn", "kael"]),
            ("kael-turn", vec!["kael-embed", "kael"]),
            ("kael-embed", vec!["kael"]),
        ];
        Workspace {
            folders: folders.iter().map(|(n, f)| (n.to_string(), f.to_string())).collect(),
            dependents: dependents.iter().map(|(n, d)| (n.to_string(), d.iter().map(|s| s.to_string()).collect())).collect(),
        }
    }

    fn run(files: &[&str]) -> Assignments {
        let files: Vec<String> = files.iter().map(|f| f.to_string()).collect();
        scope(&files, &fixture())
    }

    fn full() -> Assignments {
        vec![("full", "1".to_string())]
    }

    fn get(scope: &Assignments, key: &str) -> String {
        assert!(scope.iter().any(|(k, _)| *k == key), "{key} missing from {scope:?}");
        value(scope, key).to_string()
    }

    #[test]
    fn nothing_changed_runs_everything() {
        assert_eq!(run(&[]), full());
    }

    #[test]
    fn the_gate_or_the_root_package_runs_everything() {
        for path in ["scripts/check.sh", "Cargo.lock", "src/bin/code.rs", "tests/architecture.rs", "xtask/src/gate_scope.rs", "xtask/Cargo.toml"] {
            assert_eq!(run(&[path]), full(), "{path}");
        }
    }

    #[test]
    fn what_ships_runs_everything() {
        assert_eq!(run(&[".github/workflows/release.yml"]), full());
    }

    #[test]
    fn the_terminal_ux_suite_runs_only_itself() {
        let got = run(&["xtask/src/pty_ux/scenarios.rs"]);
        assert_eq!((get(&got, "full"), get(&got, "pty"), get(&got, "engine")), ("0".into(), "1".into(), "".into()));
        assert_eq!(run(&["xtask/src/pty_ux/a.rs", "xtask/src/main.rs"]), full());
    }

    #[test]
    fn docs_only_run_no_build() {
        let got = run(&["docs/guide.md", "CHANGELOG.md"]);
        let keys = ["engine", "pty"].map(|k| get(&got, k));
        assert_eq!(keys, ["", "0"]);
    }

    #[test]
    fn an_engine_crate_brings_its_dependents() {
        let got = run(&["crates/turn/src/lib.rs"]);
        assert_eq!(get(&got, "engine"), "kael kael-embed kael-turn");
        assert_eq!(get(&got, "pty"), "1");
    }

    fn ci(files: &[&str]) -> Assignments {
        ci_scope(run(files))
    }

    #[test]
    fn ci_everything_or_an_engine_crate_runs_the_whole_gate() {
        for files in [&[][..], &["Cargo.toml"], &["crates/turn/src/lib.rs"]] {
            assert_eq!(ci(files), full(), "{files:?}");
        }
    }

    #[test]
    fn ci_docs_only_run_nothing_heavy() {
        let got = ci(&["docs/guide.md", "README.md"]);
        assert_eq!(["full", "engine", "pty"].map(|k| get(&got, k)), ["0", "", "0"]);
    }

    #[test]
    fn reads_the_workspace_from_cargo_metadata() {
        let metadata = r#"{"workspace_root":"/w","packages":[
            {"name":"root","manifest_path":"/w/Cargo.toml","dependencies":[{"name":"a","path":"/w/crates/a"},{"name":"serde"}]},
            {"name":"a","manifest_path":"/w/crates/a/Cargo.toml","dependencies":[]}]}"#;
        let ws = parse_workspace(metadata).unwrap();
        assert_eq!(ws.folders["root"], "");
        assert_eq!(ws.folders["a"], "crates/a/");
        assert!(ws.dependents["a"].contains("root"));
        assert!(parse_workspace("not json").is_err());
    }
}
