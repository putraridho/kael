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
//!
//! The person's own Grok can run as a leader or a daemon that others join. That one has the plugin,
//! so nothing of it is linked, and the copy says not to use it.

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
const HOMES: &str = "grok-plugin-homes";
/// What a home doesn't get a link for: the way to a Grok that runs already.
const RUNNING: [&str; 3] = ["leader", "daemon", ".sock"];
/// Signed by an organization: its rules count only as they are.
const SIGNATURE: &str = "managed_config.sig.json";
/// The copies in a home that no turn used for this long go: a key can be in them.
const UNUSED: Duration = Duration::from_secs(24 * 60 * 60);

/// Why Grok can't start with a home of links: under a sandbox it refuses a link among its own files.
/// FOUND with grok 1.0.116 (2026-12-26): "hook source path contains a symlink component".
pub(super) fn sandbox(env: &[(String, String)]) -> Option<String> {
    let lookup = |name: &str| env.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone()).or_else(|| std::env::var(name).ok());
    let home = std::env::var_os("HOME").map(PathBuf::from);
    sandbox_in(&real_home(&|name| std::env::var(name).ok(), home.as_deref())?, Path::new(OF_GROKS_ORGANIZATION), lookup("GROK_SANDBOX"))
}

/// The first of them that names a profile counts.
fn sandbox_in(real: &Path, system: &Path, variable: Option<String>) -> Option<String> {
    let of = |file: PathBuf| Some(read(file)?.get("sandbox")?.get("profile")?.as_str()?.to_string());
    let required = [real, system].into_iter().rev().find_map(|folder| of(folder.join(REQUIRED)));
    let own = || of(real.join(CONFIG)).or_else(|| [real, system].into_iter().find_map(|folder| of(folder.join(MANAGED))));
    required.or(variable.filter(|name| !name.is_empty())).or_else(own).filter(|name| !["off", "devbox"].contains(&name.as_str()))
}

fn read(file: PathBuf) -> Option<toml::Table> {
    std::fs::read_to_string(file).ok()?.parse().ok()
}

/// What Grok's environment gets so that it goes without the plugins called `names`; nothing
/// when there are none, and an error when it can't. `env` is what it gets otherwise.
pub(super) fn without(names: &[String], env: &[(String, String)]) -> Result<Vec<(String, String)>, String> {
    let lookup = |name: &str| env.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone()).or_else(|| std::env::var(name).ok());
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let state = kael_shared::infrastructure::jsonl_log::state_dir().unwrap_or_else(std::env::temp_dir);
    let Some(real) = real_home(&lookup, home.as_deref()).filter(|_| !names.is_empty()) else {
        clean(&state.join(HOMES), None);
        return Ok(Vec::new());
    };
    without_in(&state, names, (&real, Path::new(OF_GROKS_ORGANIZATION)), lookup(LOGIN_ENV).is_some())
}

/// The home is made anew in `state` for each set of names. Where a link cannot be made Grok misses
/// that part.
fn without_in(state: &Path, names: &[String], (real, system): (&Path, &Path), has_login: bool) -> Result<Vec<(String, String)>, String> {
    let mark = sha256::hex(format!("{}\n{}", real.display(), names.join("\n")).as_bytes());
    let homes = state.join(HOMES);
    let mirror = homes.join(&mark[..16]);
    let put = |file: &str, text: &str| private_file::write_atomic(&mirror.join(file), text).map_err(|why| format!("Kael can't write {}: {why}", mirror.join(file).display()));
    let list = |config: &toml::Table| config.get("plugins")?.get("disabled")?.as_array().cloned();
    let required = read(real.join(REQUIRED)).filter(|required| list(required).is_some() && !real.join(SIGNATURE).exists());
    let is_running = |name: &String| RUNNING.iter().any(|part| name.starts_with(part) || name.ends_with(part));
    let running = std::fs::read_dir(real).into_iter().flatten().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).filter(is_running);
    let own: Vec<String> = [CONFIG].into_iter().chain(required.is_some().then_some(REQUIRED)).map(String::from).chain(running).collect();
    if required.is_none() && mirror.join(REQUIRED).symlink_metadata().is_ok_and(|about| about.is_file()) {
        let _ = std::fs::remove_file(mirror.join(REQUIRED));
    }
    let _ = sync_mirror_without(real, &mirror, &own);
    let mut config = read(real.join(CONFIG)).unwrap_or_default();
    if let Some(cli) = config.entry("cli").or_insert_with(|| toml::Table::new().into()).as_table_mut() {
        cli.insert("use_leader".into(), false.into());
    }
    let known = list(&config).or_else(|| [real, system].into_iter().find_map(|folder| list(&read(folder.join(MANAGED))?))).unwrap_or_default();
    put(CONFIG, &with_disabled(config, known, names)?)?;
    if let Some(required) = required {
        let known = list(&required).unwrap_or_default();
        put(REQUIRED, &with_disabled(required, known, names)?)?;
    }
    clean(&homes, Some(&mirror));
    let login = real.join("auth.json");
    let login = (!has_login && login.exists()).then(|| (LOGIN_ENV.to_string(), login.to_string_lossy().into_owned()));
    Ok(std::iter::once((HOME_ENV.to_string(), mirror.to_string_lossy().into_owned())).chain(login).collect())
}

/// Take the copies out of the homes that are not in use any more, and what a crash left of one.
fn clean(homes: &Path, used: Option<&Path>) {
    let is_old = |file: &PathBuf| file.symlink_metadata().is_ok_and(|about| about.is_file() && about.modified().is_ok_and(|at| at.elapsed().is_ok_and(|age| age > UNUSED)));
    let others = std::fs::read_dir(homes).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|home| Some(home.as_path()) != used);
    let is_ours = |file: &PathBuf| [CONFIG, REQUIRED].iter().any(|own| file.file_stem() == Path::new(own).file_stem());
    for file in others.flat_map(|home| std::fs::read_dir(home).into_iter().flatten().flatten().map(|entry| entry.path())).filter(is_ours).filter(is_old) {
        let _ = std::fs::remove_file(file);
    }
}

/// `config` as text, with the `known` plugins and those called `names` disabled.
fn with_disabled(mut config: toml::Table, known: Vec<toml::Value>, names: &[String]) -> Result<String, String> {
    let disabled: Vec<toml::Value> = known.into_iter().chain(names.iter().map(|name| name.as_str().into())).collect();
    let mut plugins = config.get("plugins").and_then(toml::Value::as_table).cloned().unwrap_or_default();
    plugins.insert("disabled".into(), disabled.into());
    config.insert("plugins".into(), plugins.into());
    whole(&config)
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
            let env = without_in(&state, &names, (&real, &etc), false).unwrap();
            let mirror = Path::new(&env[0].1);
            assert_eq!((env[0].0.as_str(), &env[1]), (HOME_ENV, &(LOGIN_ENV.to_string(), real.join("auth.json").to_string_lossy().into_owned())));
            let config: toml::Table = std::fs::read_to_string(mirror.join(CONFIG)).unwrap().parse().unwrap();
            assert_eq!((config["model"].as_str(), config["plugins"]["disabled"].as_array().unwrap().len()), (Some("x"), 2));
            assert!(mirror.join("sessions").is_symlink() && !mirror.join(CONFIG).is_symlink() && !mirror.join("auth.json").exists());
        }
        assert!(std::fs::read_to_string(real.join(CONFIG)).unwrap().contains("[\"old\"]"), "the person's own stays as it is");
        assert_eq!(without_in(&state, &names, (&real, &etc), true).unwrap().len(), 1, "a login that they moved stays there");
        assert!(without(&[], &[]).unwrap().is_empty());
        std::fs::create_dir_all(real.join("skills")).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for round in 0..50 {
                        let mirror = without_in(&state.join((round / 2).to_string()), &names, (&real, &etc), false).unwrap()[0].1.clone();
                        let config = std::fs::read_to_string(Path::new(&mirror).join(CONFIG)).unwrap();
                        assert!(config.contains("model") && config.contains("demo") && Path::new(&mirror).join("skills").exists(), "{config}");
                    }
                });
            }
        });
        assert_eq!(std::fs::read_dir(state.join("0/grok-plugin-homes")).unwrap().count(), 1);
        std::fs::write(real.join(CONFIG), "not toml").unwrap();
        let env = without_in(&state, &names, (&real, &etc), false).unwrap();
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
            PathBuf::from(&without_in(&state, &names, (&real, &etc), false).unwrap()[0].1)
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
        assert_eq!(std::fs::read_to_string(real.join("trusted.toml")).unwrap(), "new", "Grok can be at it still");
        let set = |file: &Path, ago: Duration| std::fs::File::options().write(true).open(file).unwrap().set_modified(std::time::SystemTime::now() - ago).unwrap();
        set(&mine, Duration::from_secs(90));
        set(&real.join("trusted.toml"), Duration::from_secs(99));
        assert!(home(&["demo"]).join("trusted.toml").is_symlink());
        assert_eq!(std::fs::read_to_string(real.join("trusted.toml")).unwrap(), "of grok", "it is kept where Grok has it");
        std::fs::remove_file(&mine).unwrap();
        std::fs::write(&mine, "older").unwrap();
        set(&mine, 2 * UNUSED);
        assert_eq!(std::fs::read_to_string(home(&["demo"]).join("trusted.toml")).unwrap(), "of grok", "the later one counts");
    }

    #[cfg(unix)]
    #[test]
    fn folders_that_grok_made_in_the_turn_dont_hide_the_persons_own() {
        let folder = Dir::new();
        let (real, state, etc) = (folder.path().join("grok"), folder.path().join("state"), folder.path().join("etc"));
        std::fs::create_dir_all(&real).unwrap();
        let home = || PathBuf::from(&without_in(&state, &["demo".to_string()], (&real, &etc), false).unwrap()[0].1);
        let mine = home();
        ["hooks", "sessions", "skills"].iter().for_each(|name| std::fs::create_dir_all(mine.join(name)).unwrap());
        ["sessions", "skills"].iter().for_each(|name| std::fs::write(mine.join(name).join("one"), "").unwrap());
        ["hooks", "skills"].iter().for_each(|name| std::fs::create_dir_all(real.join(name)).unwrap());
        std::fs::write(real.join("hooks/guard.json"), "{}").unwrap();
        assert!(home().join("hooks/guard.json").exists() && !real.join("sessions").exists(), "a turn can be at the others");
        ["sessions", "skills"].iter().for_each(|name| std::fs::File::open(mine.join(name)).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(90)).unwrap());
        home();
        assert!(real.join("sessions/one").exists() && mine.join("sessions").is_symlink(), "the first session of all is kept");
        assert!(mine.join("skills").is_symlink() && mine.join("skills.aside/one").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_held_turn_has_a_grok_of_its_own_and_leaves_a_signed_file_alone() {
        let folder = Dir::new();
        let (real, state, etc) = (folder.path().join("grok"), folder.path().join("state"), folder.path().join("etc"));
        std::fs::create_dir_all(real.join("daemon")).unwrap();
        std::fs::write(real.join("leader.sock"), "").unwrap();
        std::fs::write(real.join(CONFIG), "at = 2026-12-26T10:00:00Z\nx = nan\ny = -inf\n[cli]\nuse_leader = true\nother = 1.0\n").unwrap();
        std::fs::write(real.join(REQUIRED), "[plugins]\ndisabled = [\"other\"]\n").unwrap();
        std::fs::write(real.join(SIGNATURE), "{}").unwrap();
        let without = |state: &Path| without_in(state, &["demo".to_string()], (&real, &etc), false);
        let mirror = PathBuf::from(&without(&state).unwrap()[0].1);
        assert!(!mirror.join("daemon").exists() && !mirror.join("leader.sock").exists() && mirror.join(REQUIRED).is_symlink());
        let config = std::fs::read_to_string(mirror.join(CONFIG)).unwrap();
        for part in ["use_leader = false", "other = 1.0", "at = 2026-12-26T10:00:00Z", "x = nan", "y = -inf", "\"demo\""] {
            assert!(config.contains(part), "{part}: {config}");
        }
        let long_ago = std::time::SystemTime::now() - 2 * UNUSED;
        std::fs::File::options().write(true).open(mirror.join(CONFIG)).unwrap().set_modified(long_ago).unwrap();
        std::fs::write(mirror.join("config.tmp-1-1"), "key").unwrap();
        std::fs::File::options().write(true).open(mirror.join("config.tmp-1-1")).unwrap().set_modified(long_ago).unwrap();
        without(&state).unwrap();
        clean(&state.join(HOMES), None);
        assert!(mirror.join(CONFIG).is_file() && !mirror.join("config.tmp-1-1").exists(), "a turn uses it now");
        std::fs::write(folder.path().join("file"), "").unwrap();
        assert!(without(&folder.path().join("file")).unwrap_err().contains("Kael can't write"), "the turn must not start");
    }

    #[test]
    fn a_sandbox_is_found_where_grok_takes_it_from() {
        let folder = Dir::new();
        let (real, etc) = (folder.path().join("grok"), folder.path().join("etc"));
        [&real, &etc].into_iter().for_each(|folder| std::fs::create_dir_all(folder).unwrap());
        let set = |file: PathBuf, name: &str| std::fs::write(file, format!("[sandbox]\nprofile = \"{name}\"\n")).unwrap();
        let found = |variable: &str| sandbox_in(&real, &etc, Some(variable.into()));
        assert_eq!((found(""), found("off"), found("strict").as_deref()), (None, None, Some("strict")));
        set(etc.join(MANAGED), "read-only");
        assert_eq!(found("").as_deref(), Some("read-only"));
        set(real.join(CONFIG), "workspace");
        assert_eq!((found("").as_deref(), found("off")), (Some("workspace"), None));
        set(etc.join(REQUIRED), "corp");
        assert_eq!(found("off").as_deref(), Some("corp"));
    }
}
