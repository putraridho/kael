//! Running Grok without a plugin that waits for the person's yes.
//!
//! Grok has no switch for a plugin on its command line, and its `GROK_CONFIG` overlay leaves
//! `plugins` out. So such a turn runs under a `GROK_HOME` of its own, with a link for each entry
//! of the person's, as in [`key_home`](super::key_home), and a copy of their `config.toml` that
//! has the plugin in `[plugins] disabled`.
//! FOUND with grok 1.0.116 (2026-12-25, `grok inspect`): a plugin in `disabled` there is off, also
//! one that Grok takes from Claude Code.
//!
//! `GROK_AUTH_PATH` leaves the login where it is, so that Grok renews it there. From the guide that
//! comes with grok 1.0.116: "a login file moved with `GROK_AUTH_PATH`".

use std::path::{Path, PathBuf};

use kael_shared::domain::sha256;
use kael_shared::infrastructure::private_file;

use super::key_home::{real_home, sync_mirror_without, HOME_ENV};
use crate::infrastructure::toml_tables::whole;

const CONFIG: &str = "config.toml";
const LOGIN_ENV: &str = "GROK_AUTH_PATH";

/// What Grok's environment gets so that it goes without the plugins called `names`; nothing
/// when there are none. `env` is what it gets otherwise.
pub(super) fn without(names: &[String], env: &[(String, String)]) -> Vec<(String, String)> {
    let lookup = |name: &str| env.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone()).or_else(|| std::env::var(name).ok());
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let Some(real) = real_home(&lookup, home.as_deref()).filter(|_| !names.is_empty()) else { return Vec::new() };
    let state = kael_shared::infrastructure::jsonl_log::state_dir().unwrap_or_else(std::env::temp_dir);
    without_in(&state, names, &real, lookup(LOGIN_ENV).is_some())
}

/// The home is made anew in `state` for each set of names. Where a part of it cannot be made
/// Grok misses that part, and never runs the plugin.
fn without_in(state: &Path, names: &[String], real: &Path, has_login: bool) -> Vec<(String, String)> {
    let mark = sha256::hex(format!("{}\n{}", real.display(), names.join("\n")).as_bytes());
    let mirror = state.join("grok-plugin-homes").join(&mark[..16]);
    let config = mirror.join(CONFIG);
    let put = |text: &str| std::fs::read_to_string(&config).is_ok_and(|there| there == text) || private_file::write_atomic(&config, text).is_ok();
    let synced = sync_mirror_without(real, &mirror, Some(CONFIG));
    if !put(&config_of(&std::fs::read_to_string(real.join(CONFIG)).unwrap_or_default(), names)) || synced.is_err() && !config.is_file() {
        let _ = put(&config_of("", names));
    }
    let login = real.join("auth.json");
    let login = (!has_login && login.exists()).then(|| (LOGIN_ENV.to_string(), login.to_string_lossy().into_owned()));
    std::iter::once((HOME_ENV.to_string(), mirror.to_string_lossy().into_owned())).chain(login).collect()
}

/// Grok's config with `names` among its disabled plugins; one that Grok cannot read has nothing
/// that counts.
fn config_of(text: &str, names: &[String]) -> String {
    let mut config: toml::Table = text.parse().unwrap_or_default();
    let plugins = config.entry("plugins").or_insert_with(|| toml::Table::new().into());
    if !plugins.is_table() {
        *plugins = toml::Table::new().into();
    }
    if let Some(plugins) = plugins.as_table_mut() {
        let mut disabled = plugins.get("disabled").and_then(toml::Value::as_array).cloned().unwrap_or_default();
        disabled.extend(names.iter().map(|name| name.as_str().into()));
        plugins.insert("disabled".into(), disabled.into());
    }
    whole(&config).unwrap_or_else(|_| if text.is_empty() { String::new() } else { config_of("", names) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_testkit::temp_folder::Dir;

    #[cfg(unix)]
    #[test]
    fn the_turn_has_the_persons_home_but_for_the_plugin() {
        let folder = Dir::new();
        let (real, state) = (folder.path().join("grok"), folder.path().join("state"));
        std::fs::create_dir_all(real.join("sessions")).unwrap();
        std::fs::write(real.join("auth.json"), "login").unwrap();
        std::fs::write(real.join(CONFIG), "model = \"x\"\n[plugins]\ndisabled = [\"old\"]\nenabled = [\"demo\"]\n").unwrap();
        let names = ["demo".to_string()];
        for _ in 0..2 {
            let env = without_in(&state, &names, &real, false);
            let mirror = Path::new(&env[0].1);
            assert_eq!((env[0].0.as_str(), &env[1]), (HOME_ENV, &(LOGIN_ENV.to_string(), real.join("auth.json").to_string_lossy().into_owned())));
            let config: toml::Table = std::fs::read_to_string(mirror.join(CONFIG)).unwrap().parse().unwrap();
            assert_eq!((config["model"].as_str(), config["plugins"]["disabled"].as_array().unwrap().len()), (Some("x"), 2));
            assert!(mirror.join("sessions").is_symlink() && !mirror.join(CONFIG).is_symlink() && !mirror.join("auth.json").exists());
        }
        assert!(std::fs::read_to_string(real.join(CONFIG)).unwrap().contains("[\"old\"]"), "the person's own stays as it is");
        assert_eq!(without_in(&state, &names, &real, true).len(), 1, "a login that they moved stays there");
        assert!(without(&[], &[]).is_empty());
        std::fs::create_dir_all(real.join("skills")).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for round in 0..50 {
                        let mirror = without_in(&state.join((round / 2).to_string()), &names, &real, false)[0].1.clone();
                        let config = std::fs::read_to_string(Path::new(&mirror).join(CONFIG)).unwrap();
                        assert!(config.contains("model") && config.contains("demo") && Path::new(&mirror).join("skills").exists(), "{config}");
                    }
                });
            }
        });
        std::fs::write(real.join(CONFIG), "not toml").unwrap();
        let env = without_in(&state, &names, &real, false);
        assert!(std::fs::read_to_string(Path::new(&env[0].1).join(CONFIG)).unwrap().contains("demo"));
    }
}
