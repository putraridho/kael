//! What kind of project a folder is (Cargo, npm, Python, Go) and the commands that test,
//! lint and build it. Detection reads a few marker files; nothing is run here.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use kael_checks::domain::builtin::Builtin;
use kael_checks::infrastructure::project_files::keeps;
use serde::Deserialize;

/// A kind of project, by its marker file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Cargo,
    Npm,
    Python,
    Go,
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Cargo => "Rust (cargo)",
            Self::Npm => "JavaScript/TypeScript (package.json)",
            Self::Python => "Python",
            Self::Go => "Go",
        })
    }
}

/// What a check does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    Test,
    Lint,
    Build,
    FeatureMap,
    Comments,
}

impl Check {
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "test" | "tests" => Some(Self::Test),
            "lint" => Some(Self::Lint),
            "build" => Some(Self::Build),
            "feature_map" | "features" | "featuremap" => Some(Self::FeatureMap),
            "comments" | "comment" => Some(Self::Comments),
            _ => None,
        }
    }
}

impl fmt::Display for Check {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Test => "test",
            Self::Lint => "lint",
            Self::Build => "build",
            Self::FeatureMap => "feature_map",
            Self::Comments => "comments",
        })
    }
}

/// A detected project and its commands; a check the project has no command for is `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    pub kind: Kind,
    pub test: Option<String>,
    pub lint: Option<String>,
    pub build: Option<String>,
    /// The cheapest command that still catches a broken change: a compile check or a fast,
    /// fail-early test run. `None` when the project has no such command.
    pub quick: Option<String>,
    /// `kael check feature-map` when the project keeps a feature map.
    pub feature_map: Option<String>,
    /// `kael check comments` when the project bans non-doc `//` comments.
    pub comments: Option<String>,
}

impl Project {
    pub fn command(&self, check: Check) -> Option<&str> {
        match check {
            Check::Test => &self.test,
            Check::Lint => &self.lint,
            Check::Build => &self.build,
            Check::FeatureMap => &self.feature_map,
            Check::Comments => &self.comments,
        }
        .as_deref()
    }
}

#[derive(Deserialize, Default)]
struct PackageJson {
    #[serde(default)]
    scripts: BTreeMap<String, String>,
}

fn read(dir: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(name)).ok()
}

/// The command of a check Kael ships, when the project keeps it.
fn shipped_check(dir: &Path, check: Builtin) -> Option<String> {
    keeps(dir, check).then(|| check.command())
}

fn cargo(dir: &Path) -> Project {
    Project { kind: Kind::Cargo, test: Some("cargo test".into()), lint: Some("cargo clippy --all-targets".into()), build: Some("cargo build --all-targets".into()), quick: Some("cargo check".into()), feature_map: shipped_check(dir, Builtin::FeatureMap), comments: shipped_check(dir, Builtin::Comments) }
}

fn npm(dir: &Path) -> Project {
    let scripts = read(dir, "package.json").and_then(|t| serde_json::from_str::<PackageJson>(&t).ok()).unwrap_or_default().scripts;
    let runner = if dir.join("pnpm-lock.yaml").is_file() {
        "pnpm"
    } else if dir.join("yarn.lock").is_file() {
        "yarn"
    } else {
        "npm"
    };
    let script = |name: &str| {
        scripts.contains_key(name).then(|| if name == "test" && runner == "npm" { "npm test".to_string() } else { format!("{runner} run {name}") })
    };
    Project { kind: Kind::Npm, test: script("test"), lint: script("lint"), build: script("build"), quick: script("test"), feature_map: shipped_check(dir, Builtin::FeatureMap), comments: None }
}

fn python(dir: &Path) -> Project {
    let pyproject = read(dir, "pyproject.toml").unwrap_or_default();
    let ruff = pyproject.contains("[tool.ruff") || dir.join("ruff.toml").is_file() || dir.join(".ruff.toml").is_file();
    Project { kind: Kind::Python, test: Some("python3 -m pytest -q".into()), lint: ruff.then(|| "ruff check .".to_string()), build: None, quick: Some("python3 -m pytest -x -q".into()), feature_map: shipped_check(dir, Builtin::FeatureMap), comments: None }
}

fn go(dir: &Path) -> Project {
    Project { kind: Kind::Go, test: Some("go test ./...".into()), lint: Some("go vet ./...".into()), build: Some("go build ./...".into()), quick: Some("go build ./...".into()), feature_map: shipped_check(dir, Builtin::FeatureMap), comments: None }
}

/// Every kind of project `dir` is, the first being the main one. A folder can be several
/// (a Rust crate with a web front end).
pub fn detect(dir: &Path) -> Vec<Project> {
    let has = |name: &str| dir.join(name).is_file();
    let mut found = Vec::new();
    if has("Cargo.toml") {
        found.push(cargo(dir));
    }
    if has("package.json") {
        found.push(npm(dir));
    }
    if has("pyproject.toml") || has("pytest.ini") || has("setup.py") || has("setup.cfg") || has("requirements.txt") {
        found.push(python(dir));
    }
    if has("go.mod") {
        found.push(go(dir));
    }
    found
}

#[cfg(test)]
mod tests {
    use kael_testkit::temp_folder::Dir;
    use super::*;

    fn dir_with(files: &[(&str, &str)]) -> Dir {
        let d = Dir::new();
        for (name, text) in files {
            d.write(name, text);
        }
        d
    }

    #[test]
    fn cargo_go_and_python_are_found_by_their_marker() {
        let d = dir_with(&[("Cargo.toml", ""), ("go.mod", "")]);
        let kinds: Vec<Kind> = detect(d.path()).iter().map(|p| p.kind).collect();
        assert_eq!(kinds, [Kind::Cargo, Kind::Go]);
        let py = dir_with(&[("pyproject.toml", "[tool.ruff]\nline-length = 100\n")]);
        let found = detect(py.path());
        assert_eq!(found[0].command(Check::Test), Some("python3 -m pytest -q"));
        assert_eq!(found[0].command(Check::Lint), Some("ruff check ."));
        assert_eq!(found[0].command(Check::Build), None);
    }

    #[test]
    fn npm_offers_only_the_scripts_the_package_has_and_follows_the_lockfile() {
        let d = dir_with(&[("package.json", r#"{"scripts":{"test":"jest","build":"tsc"}}"#), ("pnpm-lock.yaml", "")]);
        let p = &detect(d.path())[0];
        assert_eq!(p.test.as_deref(), Some("pnpm run test"));
        assert_eq!(p.lint, None);
        assert_eq!(p.build.as_deref(), Some("pnpm run build"));
        let plain = dir_with(&[("package.json", r#"{"scripts":{"test":"jest"}}"#)]);
        assert_eq!(detect(plain.path())[0].test.as_deref(), Some("npm test"));
        let broken = dir_with(&[("package.json", "{not json")]);
        assert_eq!(detect(broken.path())[0].test, None);
    }

    #[test]
    fn the_quick_check_is_the_cheap_one() {
        let d = dir_with(&[("Cargo.toml", ""), ("pytest.ini", "")]);
        let quick: Vec<_> = detect(d.path()).into_iter().map(|p| p.quick).collect();
        assert_eq!(quick, [Some("cargo check".to_string()), Some("python3 -m pytest -x -q".to_string())]);
        let npm = dir_with(&[("package.json", r#"{"scripts":{"build":"tsc"}}"#)]);
        assert_eq!(detect(npm.path())[0].quick, None);
    }

    #[test]
    fn the_shipped_checks_run_when_the_project_keeps_them() {
        let d = Dir::new();
        d.write("Cargo.toml", "");
        assert_eq!(detect(d.path())[0].command(Check::FeatureMap), None);
        d.write(".jev/checks", "comments\nfeature-map\n");
        let p = &detect(d.path())[0];
        assert_eq!(p.command(Check::FeatureMap), Some("kael check feature-map"));
        assert_eq!(p.command(Check::Comments), Some("kael check comments"));
    }

    #[test]
    fn the_scripts_older_versions_copied_keep_their_checks() {
        let d = Dir::new();
        d.write("Cargo.toml", "");
        std::fs::create_dir_all(d.path().join("scripts")).unwrap();
        std::fs::write(d.path().join("scripts").join("feature_map.py"), "").unwrap();
        std::fs::write(d.path().join("scripts").join("comment_policy.py"), "").unwrap();
        let p = &detect(d.path())[0];
        assert_eq!(p.command(Check::FeatureMap), Some("kael check feature-map"));
        assert_eq!(p.command(Check::Comments), Some("kael check comments"));
    }

    #[test]
    fn the_comment_check_is_rust_only() {
        let py = dir_with(&[("pyproject.toml", "[tool.ruff]\n")]);
        assert_eq!(detect(py.path())[0].command(Check::Comments), None);
    }

    #[test]
    fn an_empty_folder_is_no_project_and_checks_parse() {
        assert!(detect(dir_with(&[]).path()).is_empty());
        assert_eq!(Check::parse("tests"), Some(Check::Test));
        assert_eq!(Check::parse("feature_map"), Some(Check::FeatureMap));
        assert_eq!(Check::parse("comments"), Some(Check::Comments));
        assert_eq!(Check::parse("deploy"), None);
    }
}
