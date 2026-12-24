//! The feature map: a table of the project's features (`docs/features.md`) kept in sync with
//! the file that lists them. The source file and the pattern that reads feature names out of
//! it come from `docs/features.toml`; without it, Kael's own layout.

use regex::Regex;
use std::collections::BTreeSet;

/// Where the feature map's settings live, relative to the project.
pub const CONFIG: &str = "docs/features.toml";

/// Where the features are read from, how, and the map they must match (paths relative to the project).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub source: String,
    pub pattern: String,
    pub map: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { source: "crates/common/tui/src/command_table.rs".into(), pattern: r#"name:\s*"/([a-z0-9-]+)""#.into(), map: "docs/features.md".into() }
    }
}

impl Settings {
    /// Read `key = value` lines (`#` starts a comment line) over the defaults; other keys are ignored.
    pub fn parse(text: &str) -> Settings {
        let mut out = Settings::default();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let value = value.trim().to_string();
            match key.trim() {
                "source" => out.source = value,
                "pattern" => out.pattern = value,
                "map" => out.map = value,
                _ => {}
            }
        }
        out
    }
}

/// The names `pattern` finds in `source`: its first group when it has one, else the whole match.
pub fn feature_names(pattern: &Regex, source: &str) -> BTreeSet<String> {
    pattern
        .captures_iter(source)
        .filter_map(|c| c.get(if c.len() > 1 { 1 } else { 0 }).map(|m| m.as_str().to_string()))
        .collect()
}

/// The names the map lists: each `` `/name` `` in it.
pub fn mapped_names(map: &str) -> BTreeSet<String> {
    let name = Regex::new(r"`/([a-z0-9-]+)`").expect("a valid pattern");
    feature_names(&name, map)
}

/// How the map compares with the source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drift {
    /// Every feature the source has.
    pub features: usize,
    /// Features with no row in the map.
    pub missing: Vec<String>,
    /// Names in the map the source does not have.
    pub stale: Vec<String>,
}

impl Drift {
    pub fn between(source: &BTreeSet<String>, map: &BTreeSet<String>) -> Drift {
        Drift { features: source.len(), missing: source.difference(map).cloned().collect(), stale: map.difference(source).cloned().collect() }
    }

    pub fn in_sync(&self) -> bool {
        self.missing.is_empty() && self.stale.is_empty()
    }

    /// The report: one line when in sync, else what to add and what to remove from `map_file`.
    pub fn report(&self, map_file: &str) -> String {
        if self.in_sync() {
            return format!("feature map covers all {} features\n", self.features);
        }
        let mut out = String::new();
        if !self.missing.is_empty() {
            out.push_str(&format!("feature map is missing {} feature(s): {}\n", self.missing.len(), self.missing.join(", ")));
            out.push_str(&format!("  add a row for each to {map_file}\n"));
        }
        if !self.stale.is_empty() {
            out.push_str(&format!("feature map lists {} unknown feature(s): {}\n", self.stale.len(), self.stale.join(", ")));
            out.push_str(&format!("  remove them or fix the spelling in {map_file}\n"));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn settings_override_the_defaults_and_skip_comments() {
        let s = Settings::parse("# c\nsource = a.rs\n\npattern = x=(\\w+)\nother = 1\n");
        assert_eq!(s, Settings { source: "a.rs".into(), pattern: "x=(\\w+)".into(), map: "docs/features.md".into() });
    }

    #[test]
    fn names_come_from_the_first_group() {
        let p = Regex::new(&Settings::default().pattern).unwrap();
        assert_eq!(feature_names(&p, "Cmd { name: \"/model\" }, Cmd { name:\"/why\" }"), set(&["model", "why"]));
        assert_eq!(feature_names(&Regex::new("[a-z]+").unwrap(), "ab 12 cd"), set(&["ab", "cd"]));
    }

    #[test]
    fn the_map_names_features_in_backticks() {
        assert_eq!(mapped_names("| `/model` | pick | `cargo test` |\n| `/why` |"), set(&["model", "why"]));
    }

    #[test]
    fn the_report_says_what_to_add_and_remove() {
        assert_eq!(Drift::between(&set(&["a", "b"]), &set(&["a", "b"])).report("m.md"), "feature map covers all 2 features\n");
        let drift = Drift::between(&set(&["a", "b", "c"]), &set(&["a", "z"]));
        assert_eq!(
            drift.report("m.md"),
            "feature map is missing 2 feature(s): b, c\n  add a row for each to m.md\nfeature map lists 1 unknown feature(s): z\n  remove them or fix the spelling in m.md\n"
        );
    }
}
