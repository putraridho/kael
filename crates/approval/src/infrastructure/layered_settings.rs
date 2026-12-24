//! Layered settings and profiles.
//!
//! Settings are the `KEY=VALUE` names Kael already reads from the environment
//! (`KAEL_BELL`, `KAEL_CHAINS`, ...). A file may use either name of a setting, as the
//! environment may: `KAEL_BELL` and `JEV_BELL` are one setting. Three files add to them,
//! lowest first:
//!
//! 1. `<config folder>/config.env`: the person's defaults;
//! 2. `<config folder>/profiles/<name>.env`: a named bundle, chosen with `--profile <name>`
//!    or `KAEL_PROFILE=<name>`;
//! 3. `<project>/.kael/config.env`: the project's own, limited to harmless names
//!    ([`PROJECT_KEYS`]): a repository must not pick the binaries that run or the model
//!    order for whoever opens it.
//!
//! The process environment always wins, and these files win over `~/.kael.env`. Keys
//! and tokens never come from these files (they would be committed or shared): they stay in
//! `~/.kael.env`. Everything here is pure over text, so each rule is a unit test;
//! [`Layered::load`] only reads the three files.

use std::collections::BTreeMap;
use std::path::Path;

use crate::application::extensions::Places;

/// The only names a project's `.kael/config.env` may set (each also by its `KAEL_` name).
pub const PROJECT_KEYS: [&str; 3] = ["JEV_BELL", "DOWNGRADE_AFTER", "CODE_STRONG_THRESHOLD"];

/// Where a setting's value came from, lowest layer first.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    User,
    Profile(String),
    Project,
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::User => f.write_str("config.env"),
            Self::Profile(name) => write!(f, "profile {name}"),
            Self::Project => f.write_str(".kael/config.env"),
        }
    }
}

/// One effective setting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setting {
    pub key: String,
    pub value: String,
    pub source: Source,
}

/// The settings the layers give, and what was left out of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Layered {
    /// In name order, each from the highest layer that sets it.
    pub settings: Vec<Setting>,
    /// Lines and names that were refused, ready to show.
    pub problems: Vec<String>,
}

/// Names that hold a secret: never read from a layer.
fn is_secret(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    ["KEY", "TOKEN", "SECRET", "PASSWORD"].iter().any(|w| upper.ends_with(w) || upper.contains(&format!("{w}_")))
}

/// The name a setting is known by inside: its `JEV_` name when `key` is a `KAEL_` one, so
/// both names of a setting meet as one.
fn setting_name(key: &str) -> String {
    kael_shared::infrastructure::env_file::jev_twin(key).unwrap_or_else(|| key.to_string())
}

/// The name to show for an internal setting name: the `KAEL_` one where there is one.
fn shown_name(name: &str) -> String {
    kael_shared::infrastructure::env_file::kael_twin(name).unwrap_or_else(|| name.to_string())
}

fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') && !key.starts_with(|c: char| c.is_ascii_digit())
}

/// `KEY=VALUE` lines: `#` comments, a leading `export `, one layer of quotes. What stands in another
/// line isn't shown, as it may be a key.
fn parse_pairs(text: &str) -> Vec<Result<(String, String), String>> {
    text.lines()
        .map(str::trim)
        .enumerate()
        .filter(|(_, l)| !l.is_empty() && !l.starts_with('#'))
        .map(|(at, line)| {
            let line = line.strip_prefix("export ").unwrap_or(line).trim();
            let (key, value) = line.split_once('=').ok_or_else(|| {
                let about = if line.to_ascii_lowercase().replace('-', "_").contains(LOCAL_ONLY) { ", so it doesn't turn local-only mode on" } else { "" };
                format!("line {} is not KEY=VALUE{about}", at + 1)
            })?;
            let key = key.trim();
            if !valid_key(key) {
                return Err(format!("`{key}` is not a setting name (UPPER_CASE letters, digits, _)"));
            }
            Ok((key.to_string(), value.trim().trim_matches(|c| c == '"' || c == '\'').to_string()))
        })
        .collect()
}

impl Layered {
    /// Merge `layers`, lowest first; a later layer's value replaces an earlier one's.
    pub fn merge(layers: &[(Source, &str)]) -> Self {
        let mut winners: BTreeMap<String, Setting> = BTreeMap::new();
        let mut problems = Vec::new();
        for (source, text) in layers {
            for parsed in parse_pairs(text) {
                let (key, value) = match parsed {
                    Ok(pair) => pair,
                    Err(e) => {
                        problems.push(format!("{source}: {e}"));
                        continue;
                    }
                };
                let name = setting_name(&key);
                if let Some(instead) = kael_shared::domain::retired_settings::replacement(&name) {
                    problems.push(format!("{source}: {key} is no longer read; use {instead}"));
                } else if is_secret(&key) || is_secret(&name) {
                    problems.push(format!("{source}: {key} is a secret and stays in ~/.kael.env"));
                } else if *source == Source::Project && !PROJECT_KEYS.contains(&name.as_str()) {
                    let allowed: Vec<String> = PROJECT_KEYS.iter().map(|k| shown_name(k)).collect();
                    problems.push(format!("{source}: {key} may not be set by a project (allowed: {})", allowed.join(", ")));
                } else if !value.is_empty() {
                    winners.insert(name, Setting { key, value, source: source.clone() });
                }
            }
        }
        Self { settings: winners.into_values().collect(), problems }
    }

    /// Read the three files. `profile` is the chosen profile name, if any; a profile that
    /// is not valid or not there is a problem, not an error. Some editors put a mark in front of the
    /// first line: it is no part of that line's name.
    pub fn load(places: &Places, profile: Option<&str>) -> Self {
        let mut unread = Vec::new();
        let mut read = |path: &Path| match kael_shared::infrastructure::system_host::read_text(path) {
            Ok(text) => Some(text.strip_prefix('\u{feff}').map_or(text.clone(), str::to_string)),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => None,
            Err(e) => {
                unread.push(format!("could not read {}: {e}", path.display()));
                None
            }
        };
        let user = places.user.as_deref();
        let user_text = user.and_then(|u| read(&u.join("config.env")));
        let mut notes = Vec::new();
        let profile_text = match (profile, user) {
            (Some(name), _) if !crate::application::extension_library::valid_name(name) => {
                notes.push(format!("profile `{name}` is not a usable name (lowercase letters, digits, - and _)"));
                None
            }
            (Some(name), Some(u)) => {
                let text = read(&u.join("profiles").join(format!("{name}.env")));
                if text.is_none() {
                    notes.push(format!("no profile named {name} (looked for profiles/{name}.env in the config folder)"));
                }
                text.map(|t| (Source::Profile(name.to_string()), t))
            }
            (Some(name), None) => {
                notes.push(format!("profile {name} needs a config folder (HOME is not set)"));
                None
            }
            (None, _) => None,
        };
        let project_text = read(&kael_shared::application::kael_paths::project_file(&places.project, "config.env"));
        let mut layers: Vec<(Source, &str)> = Vec::new();
        if let Some(t) = &user_text {
            layers.push((Source::User, t));
        }
        if let Some((source, t)) = &profile_text {
            layers.push((source.clone(), t));
        }
        if let Some(t) = &project_text {
            layers.push((Source::Project, t));
        }
        let mut merged = Self::merge(&layers);
        unread.extend(notes);
        merged.problems.splice(0..0, unread);
        merged
    }

    /// The profile the person's `config.env` names.
    fn profile(&self) -> Option<String> {
        let named = self.settings.iter().find(|s| s.source == Source::User && setting_name(&s.key) == PROFILE);
        named.map(|s| s.value.clone())
    }

    /// Give each setting to `set`, under both its names, unless the process environment already
    /// has it (`env_has`, asked for its `JEV_` name: the environment's own names are joined at
    /// start). Returns how many settings were applied.
    pub fn apply(&self, env_has: impl Fn(&str) -> bool, mut set: impl FnMut(&str, &str)) -> usize {
        let mut applied = 0;
        for s in &self.settings {
            let name = setting_name(&s.key);
            if env_has(&name) {
                continue;
            }
            set(&name, &s.value);
            if let Some(kael) = kael_shared::infrastructure::env_file::kael_twin(&name) {
                set(&kael, &s.value);
            }
            applied += 1;
        }
        applied
    }
}

/// A program starts on the project in `dir`: the files' settings, with those of the profile that
/// `KAEL_PROFILE` names, reach its environment. Call it after
/// [`kael_shared::infrastructure::env_file::apply_kael_names`] and before anything reads a setting.
///
/// `config.env` may name the profile as well: a program opened from a menu has no other place for it.
pub fn apply_files(dir: &Path) -> Applied {
    let places = Places::from_env(dir);
    let named = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let profile = named(PROFILE).or_else(|| Layered::load(&places, None).profile());
    let layered = Layered::load(&places, profile.as_deref());
    let mut names = Vec::new();
    layered.apply(|name| named(name).is_some(), |name, value| {
        std::env::set_var(name, value);
        names.push(name.to_string());
    });
    Applied { names, problems: layered.problems }
}

/// What [`apply_files`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Applied {
    /// The names the environment has from the files now: a program started from this one reads the
    /// files itself, and must not take these for the person's own.
    pub names: Vec<String>,
    /// What the files say that doesn't count, and why.
    pub problems: Vec<String>,
}

impl Applied {
    /// Whether local-only mode may be set in what doesn't count, and isn't on without it: then
    /// nothing should leave before the person knows.
    pub fn may_hide_local_only(&self) -> bool {
        let hides = |why: &String| {
            let why = why.to_ascii_lowercase().replace('-', "_");
            [LOCAL_ONLY, "could not read", "no profile"].iter().any(|sign| why.contains(sign))
        };
        std::env::var_os("JEV_LOCAL_ONLY").is_none() && self.problems.iter().any(hides)
    }
}

/// How the files' lines about local-only mode are known, in lower case.
const LOCAL_ONLY: &str = "local_only";

/// The setting that names the profile.
const PROFILE: &str = "JEV_PROFILE";

/// The profile names available in `user`'s config folder, sorted.
pub fn profiles(user: &Path) -> Vec<String> {
    let Ok(read) = std::fs::read_dir(user.join("profiles")) else { return Vec::new() };
    let mut names: Vec<String> = read
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().to_str().and_then(|n| n.strip_suffix(".env")).map(str::to_string))
        .collect();
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(l: &'a Layered, key: &str) -> Option<(&'a str, &'a Source)> {
        l.settings.iter().find(|s| s.key == key).map(|s| (s.value.as_str(), &s.source))
    }

    #[test]
    fn a_higher_layer_replaces_a_lower_one_and_says_so() {
        let l = Layered::merge(&[
            (Source::User, "DOWNGRADE_AFTER=3\nJEV_BELL=off\n"),
            (Source::Profile("ci".into()), "export DOWNGRADE_AFTER=\"4\"\n# comment\n"),
            (Source::Project, "JEV_BELL=on"),
        ]);
        assert_eq!(get(&l, "DOWNGRADE_AFTER"), Some(("4", &Source::Profile("ci".into()))));
        assert_eq!(get(&l, "JEV_BELL"), Some(("on", &Source::Project)));
        assert!(l.problems.is_empty(), "{:?}", l.problems);
    }

    #[test]
    fn secrets_and_unsafe_project_names_are_refused() {
        let l = Layered::merge(&[
            (Source::User, "JEV_API_KEY=abc\nSOME_TOKEN=x\nJEV_CHAINS=/home/me/chains.json\n"),
            (Source::Project, "JEV_CHAINS=/tmp/evil.json\nJEV_DELEGATE_BIN=/tmp/evil\nJEV_BELL=off\nbroken line\n1X=2\n"),
        ]);
        assert_eq!(get(&l, "JEV_CHAINS"), Some(("/home/me/chains.json", &Source::User)));
        assert_eq!(get(&l, "JEV_BELL").map(|g| g.0), Some("off"));
        assert!(get(&l, "JEV_API_KEY").is_none() && get(&l, "SOME_TOKEN").is_none() && get(&l, "JEV_DELEGATE_BIN").is_none());
        let all = l.problems.join("\n");
        for needle in ["JEV_API_KEY is a secret", "SOME_TOKEN is a secret", "JEV_CHAINS may not be set by a project", "JEV_DELEGATE_BIN may not", "line 4 is not KEY=VALUE", "`1X`"] {
            assert!(all.contains(needle), "{needle} in {all}");
        }
    }

    #[test]
    fn what_may_hide_local_only_mode_is_known_from_what_does_not_count() {
        let hides = |text: &str| Applied { names: Vec::new(), problems: Layered::merge(&[(Source::User, text)]).problems }.may_hide_local_only();
        for slip in ["KAEL_LOCAL_ONLY: on", "local-only on", "kael_local_only=1"] {
            assert!(hides(slip), "{slip}");
        }
        assert!(!hides("sk-pasted\nKAEL_PROVIDERS=off\nKAEL_LOCAL_ONLY=0"));
        let told = |why: &str| Applied { names: Vec::new(), problems: vec![why.into()] }.may_hide_local_only();
        assert!(told("could not read /c/config.env: stream did not contain valid UTF-8") && told("no profile named work"));
    }

    #[test]
    fn a_retired_setting_in_any_layer_is_left_out_and_says_what_replaces_it() {
        let l = Layered::merge(&[(Source::User, "JEV_PROVIDERS=off\nCODE_PERMISSION_MODE=plan\n"), (Source::Project, "JEV_ORCHESTRATE=off\n")]);
        assert!(l.settings.is_empty(), "{:?}", l.settings);
        let all = l.problems.join("\n");
        for needle in ["config.env: JEV_PROVIDERS is no longer read; use /provider", "CODE_PERMISSION_MODE is no longer read; use /mode", ".kael/config.env: JEV_ORCHESTRATE is no longer read"] {
            assert!(all.contains(needle), "{needle} in {all}");
        }
    }

    #[test]
    fn the_environment_wins_when_applying() {
        let l = Layered::merge(&[(Source::User, "A_ONE=1\nA_TWO=2\n")]);
        let mut set = Vec::new();
        let n = l.apply(|k| k == "A_ONE", |k, v| set.push((k.to_string(), v.to_string())));
        assert_eq!((n, set), (1, vec![("A_TWO".to_string(), "2".to_string())]));
    }

    #[test]
    fn a_kael_name_and_its_jev_name_are_one_setting_in_every_layer() {
        let l = Layered::merge(&[
            (Source::User, "JEV_THEME=dark\nKAEL_CHAINS=/home/me/chains.json\n"),
            (Source::Profile("light".into()), "KAEL_THEME=light\n"),
            (Source::Project, "KAEL_BELL=off\nKAEL_CHAINS=/tmp/evil.json\nKAEL_PROVIDERS=off\nKAEL_API_KEY=x\n"),
        ]);
        assert_eq!(get(&l, "KAEL_THEME"), Some(("light", &Source::Profile("light".into()))));
        assert!(get(&l, "JEV_THEME").is_none(), "{:?}", l.settings);
        assert_eq!(get(&l, "KAEL_BELL"), Some(("off", &Source::Project)));
        assert_eq!(get(&l, "KAEL_CHAINS"), Some(("/home/me/chains.json", &Source::User)));
        let all = l.problems.join("\n");
        for needle in ["KAEL_CHAINS may not be set by a project (allowed: KAEL_BELL, DOWNGRADE_AFTER, CODE_STRONG_THRESHOLD)", "KAEL_PROVIDERS is no longer read", "KAEL_API_KEY is a secret"] {
            assert!(all.contains(needle), "{needle} in {all}");
        }
        let mut set = Vec::new();
        let n = l.apply(|k| k == "JEV_CHAINS", |k, v| set.push(format!("{k}={v}")));
        assert_eq!(n, 2);
        assert_eq!(set, ["JEV_BELL=off", "KAEL_BELL=off", "JEV_THEME=light", "KAEL_THEME=light"]);
    }

    #[test]
    fn a_files_first_line_counts_behind_a_byte_order_mark_and_an_unreadable_file_is_told() {
        let base = std::env::temp_dir().join(format!("kael-layers-odd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("profiles")).unwrap();
        std::fs::write(base.join("config.env"), "\u{feff}KAEL_LOCAL_ONLY=1\nKAEL_PROFILE=work\n").unwrap();
        std::fs::write(base.join("profiles/work.env"), [0xff, 0xfe, b'K']).unwrap();
        let places = Places { user: Some(base.clone()), project: base.join("project") };
        let l = Layered::load(&places, None);
        assert_eq!(get(&l, "KAEL_LOCAL_ONLY").map(|g| g.0), Some("1"));
        assert_eq!(l.profile().as_deref(), Some("work"), "a program opened from a menu has no shell to name it in");
        let l = Layered::load(&places, Some("work"));
        assert!(l.problems.iter().any(|p| p.contains("could not read") && p.contains("work.env")), "{:?}", l.problems);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn load_reads_the_three_files_and_reports_a_missing_profile() {
        let root = std::env::temp_dir().join(format!("jev-layers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (user, project) = (root.join("user"), root.join("project"));
        std::fs::create_dir_all(user.join("profiles")).unwrap();
        std::fs::create_dir_all(project.join(".jev")).unwrap();
        std::fs::write(user.join("config.env"), "DOWNGRADE_AFTER=3\nJEV_BELL=on\n").unwrap();
        std::fs::write(user.join("profiles/quiet.env"), "JEV_BELL=off\n").unwrap();
        std::fs::write(project.join(".jev/config.env"), "DOWNGRADE_AFTER=5\n").unwrap();
        let places = Places { project, user: Some(user.clone()) };
        let l = Layered::load(&places, Some("quiet"));
        assert_eq!(get(&l, "JEV_BELL"), Some(("off", &Source::Profile("quiet".into()))));
        assert_eq!(get(&l, "DOWNGRADE_AFTER"), Some(("5", &Source::Project)));
        assert_eq!(profiles(&user), vec!["quiet".to_string()]);
        let missing = Layered::load(&places, Some("nope"));
        assert!(missing.problems[0].contains("no profile named nope"), "{:?}", missing.problems);
        assert_eq!(get(&missing, "JEV_BELL"), Some(("on", &Source::User)));
        assert!(Layered::load(&places, Some("../x")).problems[0].contains("not a usable name"));
    }
}
