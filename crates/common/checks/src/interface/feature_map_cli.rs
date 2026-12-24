//! `feature-map`: fail when the project's feature map drifts from its source of truth.

use super::Outcome;
use crate::domain::feature_map::{feature_names, mapped_names, Drift, Settings, CONFIG};
use crate::infrastructure::project_files::read_text;
use std::path::Path;

/// Check the feature map of the project at `root`.
pub fn run(root: &Path) -> Outcome {
    let settings = read_text(&root.join(CONFIG)).map(|t| Settings::parse(&t)).unwrap_or_default();
    let Ok(source) = read_text(&root.join(&settings.source)) else {
        return Outcome { stdout: String::new(), stderr: format!("missing feature source: {}\n", settings.source), code: 1 };
    };
    let pattern = match regex::Regex::new(&settings.pattern) {
        Ok(p) => p,
        Err(e) => return Outcome { stdout: String::new(), stderr: format!("bad feature pattern in {CONFIG}: {e}\n"), code: 1 },
    };
    let map = read_text(&root.join(&settings.map)).map(|t| mapped_names(&t)).unwrap_or_default();
    let drift = Drift::between(&feature_names(&pattern, &source), &map);
    let report = drift.report(&settings.map);
    if drift.in_sync() { Outcome::ok(report) } else { Outcome::failed(report) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(files: &[(&str, &str)]) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("jev-checks-fm-{}-{}", std::process::id(), files.len()));
        let _ = std::fs::remove_dir_all(&dir);
        for (name, body) in files {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        }
        dir
    }

    #[test]
    fn a_project_in_sync_passes_and_drift_fails() {
        let dir = project(&[(CONFIG, "source = list.txt\npattern = \\* (\\w+)\n"), ("list.txt", "* alpha\n* beta\n"), ("docs/features.md", "`/alpha`\n")]);
        let out = run(&dir);
        assert_eq!(out.code, 1);
        assert!(out.stdout.contains("missing 1 feature(s): beta"), "{}", out.stdout);
        std::fs::write(dir.join("docs/features.md"), "`/alpha` `/beta`\n").unwrap();
        assert_eq!(run(&dir), Outcome::ok("feature map covers all 2 features\n".into()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_source_says_which() {
        let dir = project(&[(CONFIG, "source = nope.rs\n"), ("x", "")]);
        let out = run(&dir);
        assert_eq!((out.code, out.stderr.as_str()), (1, "missing feature source: nope.rs\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
