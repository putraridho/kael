//! Running Grok without a plugin that waits for the person's yes.
//!
//! Grok has no switch for a plugin on its command line, and its `GROK_CONFIG` overlay leaves
//! `plugins` out. So such a turn runs under a `GROK_HOME` of its own, with a link for each entry
//! of the person's, as in [`key_home`](super::key_home), and a copy of their `config.toml` that
//! has the plugin in `[plugins] disabled`. Their `requirements.toml` goes before that, and
//! `managed_config.toml` counts where the config says nothing: so the copy starts from the list that
//! counts, and there is one of the first file too when it has a list. That of an organization in
//! `/etc/grok` goes before all of them, and Kael says so on the plugin's page.
//! FOUND with grok 1.0.116 (2026-12-25, `grok inspect`): a plugin in `disabled` there is off, also
//! one that Grok takes from Claude Code.
//!
//! `GROK_AUTH_PATH` leaves the login where it is, so that Grok renews it there. From the guide that
//! comes with grok 1.0.116: "a login file moved with `GROK_AUTH_PATH`".

use std::path::{Path, PathBuf};
use std::time::Duration;

use kael_shared::domain::sha256;
use kael_shared::infrastructure::private_file;

use super::key_home::{real_home, sync_mirror_without, HOME_ENV};
use crate::infrastructure::plugin_list::OF_GROKS_ORGANIZATION;
use crate::infrastructure::toml_tables::whole;

const CONFIG: &str = "config.toml";
const REQUIRED: &str = "requirements.toml";
const MANAGED: &str = "managed_config.toml";
const LOGIN_ENV: &str = "GROK_AUTH_PATH";
/// The copies in a home that no turn used for this long go: a key can be in them.
const UNUSED: Duration = Duration::from_secs(24 * 60 * 60);

/// What Grok's environment gets so that it goes without the plugins called `names`; nothing
/// when there are none. `env` is what it gets otherwise.
pub(super) fn without(names: &[String], env: &[(String, String)]) -> Vec<(String, String)> {
    let lookup = |name: &str| env.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone()).or_else(|| std::env::var(name).ok());
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let Some(real) = real_home(&lookup, home.as_deref()).filter(|_| !names.is_empty()) else { return Vec::new() };
    let state = kael_shared::infrastructure::jsonl_log::state_dir().unwrap_or_else(std::env::temp_dir);
    without_in(&state, names, (&real, Path::new(OF_GROKS_ORGANIZATION)), lookup(LOGIN_ENV).is_some())
}

/// The home is made anew in `state` for each set of names. Where a part of it cannot be made
/// Grok misses that part, and never runs the plugin.
fn without_in(state: &Path, names: &[String], (real, system): (&Path, &Path), has_login: bool) -> Vec<(String, String)> {
    let mark = sha256::hex(format!("{}\n{}", real.display(), names.join("\n")).as_bytes());
    let homes = state.join("grok-plugin-homes");
    let mirror = homes.join(&mark[..16]);
    let put = |file: &str, text: &str| std::fs::read_to_string(mirror.join(file)).is_ok_and(|there| there == text) || private_file::write_atomic(&mirror.join(file), text).is_ok();
    let read = |file: PathBuf| std::fs::read_to_string(file).ok().and_then(|text| text.parse::<toml::Table>().ok());
    let list = |config: &toml::Table| config.get("plugins")?.get("disabled")?.as_array().cloned();
    let required = read(real.join(REQUIRED)).filter(|required| list(required).is_some());
    let own = [CONFIG, REQUIRED];
    if required.is_none() && mirror.join(REQUIRED).symlink_metadata().is_ok_and(|about| about.is_file()) {
        let _ = std::fs::remove_file(mirror.join(REQUIRED));
    }
    let synced = sync_mirror_without(real, &mirror, if required.is_some() { &own } else { &own[..1] });
    let config = read(real.join(CONFIG)).unwrap_or_default();
    let known = list(&config).or_else(|| [real, system].into_iter().find_map(|folder| list(&read(folder.join(MANAGED))?))).unwrap_or_default();
    let with = |config: toml::Table, known: Vec<toml::Value>| with_disabled(config, known, names).unwrap_or_else(|| with_disabled(toml::Table::new(), Vec::new(), names).unwrap_or_default());
    if !put(CONFIG, &with(config, known)) || synced.is_err() && !mirror.join(CONFIG).is_file() {
        let _ = put(CONFIG, &with(toml::Table::new(), Vec::new()));
    }
    if let Some(required) = required {
        let known = list(&required).unwrap_or_default();
        let _ = put(REQUIRED, &with(required, known));
    }
    clean(&homes, &mirror);
    let login = real.join("auth.json");
    let login = (!has_login && login.exists()).then(|| (LOGIN_ENV.to_string(), login.to_string_lossy().into_owned()));
    std::iter::once((HOME_ENV.to_string(), mirror.to_string_lossy().into_owned())).chain(login).collect()
}

/// Take the copies out of the homes that are not in use any more.
fn clean(homes: &Path, used: &Path) {
    let is_old = |file: &PathBuf| file.symlink_metadata().is_ok_and(|about| about.is_file() && about.modified().is_ok_and(|at| at.elapsed().is_ok_and(|age| age > UNUSED)));
    let others = std::fs::read_dir(homes).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|home| home != used);
    for file in others.flat_map(|home| [CONFIG, REQUIRED].map(|file| home.join(file))).filter(is_old) {
        let _ = std::fs::remove_file(file);
    }
}

/// `config` as text, with the `known` plugins and those called `names` disabled.
fn with_disabled(mut config: toml::Table, known: Vec<toml::Value>, names: &[String]) -> Option<String> {
    let plugins = config.entry("plugins").or_insert_with(|| toml::Table::new().into());
    if !plugins.is_table() {
        *plugins = toml::Table::new().into();
    }
    let disabled: Vec<toml::Value> = known.into_iter().chain(names.iter().map(|name| name.as_str().into())).collect();
    plugins.as_table_mut()?.insert("disabled".into(), disabled.into());
    whole(&config).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_testkit::temp_folder::Dir;

    #[cfg(unix)]
    #[test]
    fn the_turn_has_the_persons_home_but_for_the_plugin() {
        let folder = Dir::new();
        let (real, state, etc) = (folder.path().join("grok"), folder.path().join("state"), folder.path().join("etc"));
        std::fs::create_dir_all(real.join("sessions")).unwrap();
        std::fs::write(real.join("auth.json"), "login").unwrap();
        std::fs::write(real.join(CONFIG), "model = \"x\"\n[plugins]\ndisabled = [\"old\"]\nenabled = [\"demo\"]\n").unwrap();
        let names = ["demo".to_string()];
        for _ in 0..2 {
            let env = without_in(&state, &names, (&real, &etc), false);
            let mirror = Path::new(&env[0].1);
            assert_eq!((env[0].0.as_str(), &env[1]), (HOME_ENV, &(LOGIN_ENV.to_string(), real.join("auth.json").to_string_lossy().into_owned())));
            let config: toml::Table = std::fs::read_to_string(mirror.join(CONFIG)).unwrap().parse().unwrap();
            assert_eq!((config["model"].as_str(), config["plugins"]["disabled"].as_array().unwrap().len()), (Some("x"), 2));
            assert!(mirror.join("sessions").is_symlink() && !mirror.join(CONFIG).is_symlink() && !mirror.join("auth.json").exists());
        }
        assert!(std::fs::read_to_string(real.join(CONFIG)).unwrap().contains("[\"old\"]"), "the person's own stays as it is");
        assert_eq!(without_in(&state, &names, (&real, &etc), true).len(), 1, "a login that they moved stays there");
        assert!(without(&[], &[]).is_empty());
        std::fs::create_dir_all(real.join("skills")).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for round in 0..50 {
                        let mirror = without_in(&state.join((round / 2).to_string()), &names, (&real, &etc), false)[0].1.clone();
                        let config = std::fs::read_to_string(Path::new(&mirror).join(CONFIG)).unwrap();
                        assert!(config.contains("model") && config.contains("demo") && Path::new(&mirror).join("skills").exists(), "{config}");
                    }
                });
            }
        });
        assert_eq!(std::fs::read_dir(state.join("0/grok-plugin-homes")).unwrap().count(), 1);
        std::fs::write(real.join(CONFIG), "not toml").unwrap();
        let env = without_in(&state, &names, (&real, &etc), false);
        assert!(std::fs::read_to_string(Path::new(&env[0].1).join(CONFIG)).unwrap().contains("demo"));
    }

    #[cfg(unix)]
    #[test]
    fn what_an_organization_turned_off_stays_off_too() {
        let folder = Dir::new();
        let (real, state, etc) = (folder.path().join("grok"), folder.path().join("state"), folder.path().join("etc"));
        [&real, &etc].into_iter().for_each(|folder| std::fs::create_dir_all(folder).unwrap());
        let list = |name: &str| format!("[plugins]\ndisabled = [\"{name}\"]\n");
        std::fs::write(real.join(CONFIG), "[plugins]\nenabled = [\"bad\"]\n").unwrap();
        let home = |names: &[&str]| {
            let names: Vec<String> = names.iter().map(|name| name.to_string()).collect();
            PathBuf::from(&without_in(&state, &names, (&real, &etc), false)[0].1)
        };
        let off = |file: &str| {
            let text = std::fs::read_to_string(home(&["demo"]).join(file)).unwrap();
            let config: toml::Table = text.parse().unwrap();
            config["plugins"]["disabled"].as_array().unwrap().iter().map(|name| name.as_str().unwrap().to_string()).collect::<Vec<_>>()
        };
        std::fs::write(etc.join(MANAGED), list("worse")).unwrap();
        assert_eq!(off(CONFIG), ["worse", "demo"]);
        std::fs::write(real.join(MANAGED), list("bad")).unwrap();
        assert_eq!(off(CONFIG), ["bad", "demo"]);
        std::fs::write(real.join(REQUIRED), "[ui]\nx = 1\n").unwrap();
        assert!(home(&["demo"]).join(REQUIRED).is_symlink());
        std::fs::write(real.join(REQUIRED), list("other")).unwrap();
        assert_eq!(off(REQUIRED), ["other", "demo"]);
        assert!(std::fs::read_to_string(real.join(REQUIRED)).unwrap().contains("[\"other\"]"), "theirs stays as it is");
        std::fs::remove_file(real.join(REQUIRED)).unwrap();
        assert!(!home(&["demo"]).join(REQUIRED).exists());

        let other = home(&["another"]);
        assert_ne!(other, home(&["demo"]), "each set of plugins has a home of its own");
        let long_ago = std::time::SystemTime::now() - 2 * UNUSED;
        std::fs::File::options().write(true).open(other.join(CONFIG)).unwrap().set_modified(long_ago).unwrap();
        home(&["demo"]);
        assert!(!other.join(CONFIG).exists() && home(&["demo"]).join(CONFIG).is_file(), "a key can be in it");

        std::fs::write(real.join("trusted.toml"), "new").unwrap();
        let mine = home(&["demo"]).join("trusted.toml");
        std::fs::remove_file(&mine).unwrap();
        std::fs::write(&mine, "of grok").unwrap();
        assert_eq!(std::fs::read_to_string(home(&["demo"]).join("trusted.toml")).unwrap(), "of grok");
        std::fs::File::options().write(true).open(&mine).unwrap().set_modified(long_ago).unwrap();
        assert_eq!(std::fs::read_to_string(home(&["demo"]).join("trusted.toml")).unwrap(), "new");
    }
}
