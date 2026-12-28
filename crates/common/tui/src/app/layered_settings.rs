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

use crate::render::Notice;
use crate::render::look::Look;
use std::collections::BTreeMap;
use std::path::Path;

use kael_approval::application::extensions::Places;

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

/// `KEY=VALUE` lines: `#` comments, a leading `export `, one layer of quotes.
fn parse_pairs(text: &str) -> Vec<Result<(String, String), String>> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|line| {
            let line = line.strip_prefix("export ").unwrap_or(line).trim();
            let (key, value) = line.split_once('=').ok_or_else(|| format!("not KEY=VALUE: {line}"))?;
            let key = key.trim();
            if !valid_key(key) {
                return Err(format!("`{key}` is not a setting name (UPPER_CASE letters, digits, _)"));
            }
            Ok((key.to_string(), value.trim().trim_matches(|c| c == '"' || c == '\'').to_string()))
        })
        .collect()
}

/// The text of a file of settings; one that is there and can't be read is one of the `notes`.
fn read_layer(path: &Path, notes: &mut Vec<String>) -> Option<String> {
    use std::io::ErrorKind;
    match kael_shared::application::file_of_anybody::read_to_string(path) {
        Ok(text) => Some(text),
        Err(why) => {
            if !matches!(why.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) {
                notes.push(format!("{} is left out: {why}", path.display()));
            }
            None
        }
    }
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
    /// is not valid or not there is a problem, not an error.
    pub fn load(places: &Places, profile: Option<&str>) -> Self {
        let mut notes = Vec::new();
        let user = places.user.as_deref();
        let user_text = user.and_then(|u| read_layer(&u.join("config.env"), &mut notes));
        let profile_text = match (profile, user) {
            (Some(name), _) if !kael_approval::application::extension_library::valid_name(name) => {
                notes.push(format!("profile `{name}` is not a usable name (lowercase letters, digits, - and _)"));
                None
            }
            (Some(name), Some(u)) => {
                let known = notes.len();
                let text = read_layer(&u.join("profiles").join(format!("{name}.env")), &mut notes);
                if text.is_none() && notes.len() == known {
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
        let project_text = read_layer(&kael_shared::application::kael_paths::project_file(&places.project, "config.env"), &mut notes);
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
        merged.problems.splice(0..0, notes);
        merged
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

    /// Apply to this process's environment. Call before anything reads a setting.
    pub fn apply_to_process(&self) -> usize {
        self.apply(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()), |k, v| std::env::set_var(k, v))
    }
}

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

/// `/settings`: a directory of controls, followed by file settings and profiles.
pub fn settings_text(layered: &Layered, active: Option<&str>, available: &[String], style: crate::render::Style) -> String {
    let mut lines = vec![style.bold("settings"), style.dim("  Choose a command to view or change a setting.")];
    for (heading, rows) in [
        ("models and routing", &[("Model and effort", "/model · /effort"), ("Providers and failover", "/provider · /providers · /failover"), ("Workers and checks", "/agents · /verify")][..]),
        ("permissions and privacy", &[("Permission mode and rules", "/mode · /profile · /permissions"), ("Privacy", "/privacy"), ("Project instructions and hooks", "/init · /hooks")][..]),
        ("connections and display", &[("MCP servers, skills and plugins", "/mcp · /skill · /plugins"), ("Reasoning, tool calls and terminal keys", "/thinking · /tools · /terminal-setup · /keys"), ("Current values and files", "/config")][..]),
    ] {
        lines.push(String::new());
        lines.push(style.bold(heading));
        for (label, commands) in rows {
            lines.push(format!("  {}  {}", label, Look::new(style).ink(commands)));
        }
    }
    lines.push(String::new());
    lines.push(style.bold("settings from files"));
    lines.push(style.dim("  Environment variables win; keys stay in ~/.kael.env."));
    if layered.settings.is_empty() {
        lines.push(style.dim("  none (config.env, profiles/<name>.env, .kael/config.env)"));
    }
    let width = layered.settings.iter().map(|s| s.key.len()).max().unwrap_or(0);
    for s in &layered.settings {
        lines.push(format!("  {:<width$}  {}  {}", Look::new(style).ink(&crate::render::clean(&s.key)), crate::render::clean(&s.value), style.dim(&format!("({})", s.source))));
    }
    let profile_row = match (active, available.is_empty()) {
        (Some(name), _) => format!("  active profile {}", Look::new(style).ink(&crate::render::clean(name))),
        (None, true) => style.dim("  no profiles (profiles/<name>.env in the config folder, then --profile <name>)"),
        (None, false) => style.dim("  no profile active (--profile <name> or JEV_PROFILE)"),
    };
    lines.push(style.bold("profiles"));
    lines.push(profile_row);
    if !available.is_empty() {
        lines.push(format!("  available: {}", crate::render::clean(&available.join(", "))));
    }
    for problem in &layered.problems {
        lines.push(format!("{} {}", Notice::NeedsYou.paint(style), crate::render::clean(problem)));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Style;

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
        for needle in ["JEV_API_KEY is a secret", "SOME_TOKEN is a secret", "JEV_CHAINS may not be set by a project", "JEV_DELEGATE_BIN may not", "not KEY=VALUE: broken line", "`1X`"] {
            assert!(all.contains(needle), "{needle} in {all}");
        }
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
        for needle in ["KAEL_CHAINS may not be set by a project (allowed: KAEL_BELL, DOWNGRADE_AFTER, KAEL_STRONG_THRESHOLD)", "KAEL_PROVIDERS is no longer read", "KAEL_API_KEY is a secret"] {
            assert!(all.contains(needle), "{needle} in {all}");
        }
        let mut set = Vec::new();
        let n = l.apply(|k| k == "JEV_CHAINS", |k, v| set.push(format!("{k}={v}")));
        assert_eq!(n, 2);
        assert_eq!(set, ["JEV_BELL=off", "KAEL_BELL=off", "JEV_THEME=light", "KAEL_THEME=light"]);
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
        for file in [user.join("profiles/quiet.env"), places.project.join(".jev/config.env")] {
            std::fs::File::create(file).unwrap().set_len(17 << 20).unwrap();
        }
        let refused = Layered::load(&places, Some("quiet")).problems;
        assert!(refused.len() == 2 && refused[0].contains("quiet.env is left out: it is larger") && refused[1].replace('\\', "/").contains(".jev/config.env is left out: it is larger"), "{refused:?}");
    }

    #[test]
    fn the_settings_screen_lists_values_sources_and_profiles() {
        let l = Layered::merge(&[(Source::Profile("ci".into()), "JEV_BELL=off\nPASSWORD=x")]);
        let text = settings_text(&l, Some("ci"), &["ci".into(), "work".into()], Style::off());
        assert!(text.contains("JEV_BELL  off  (profile ci)") && text.contains("active profile ci") && text.contains("available: ci, work"), "{text}");
        assert!(text.contains("◆ profile ci: PASSWORD is a secret"), "{text}");
        for command in ["/model", "/permissions", "/privacy", "/mcp", "/config"] {
            assert!(text.contains(command), "missing {command}: {text}");
        }
        assert!(settings_text(&Layered::default(), None, &[], Style::off()).contains("no profiles"));
    }

    #[test]
    fn values_and_problems_from_project_files_print_no_escapes() {
        let l = Layered::merge(&[(Source::Project, "JEV_BELL=on\x1b]52;c;cm0=\x07\x1b[?1049l\nbad line \x1b]0;owned\x07")]);
        let text = settings_text(&l, None, &[], Style::on());
        assert!(!text.contains("]52") && !text.contains("]0;") && !text.contains("?1049"), "{text:?}");
    }
}
