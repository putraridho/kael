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

use super::saved::{self, Known};
use super::key_home::{real_home, settle_all, sync_mirror_without, HOME_ENV};
use crate::infrastructure::plugin_list::OF_GROKS_ORGANIZATION;
use crate::infrastructure::toml_tables::whole;

pub(super) const CONFIG: &str = "config.toml";
const REQUIRED: &str = "requirements.toml";
const MANAGED: &str = "managed_config.toml";
const SESSIONS: &str = "sessions";
const LOGIN_ENV: &str = "GROK_AUTH_PATH";
const HOMES: &str = "grok-plugin-homes";
/// What a home doesn't get a link for: the way to a Grok that runs already.
const RUNNING: [&str; 3] = ["leader", "daemon", ".sock"];
/// Whether the file is a copy that Kael makes in a home, or what a crash left of one.
fn is_a_copy(name: &str) -> bool {
    [CONFIG, REQUIRED].iter().any(|own| Path::new(name).file_stem() == Path::new(own).file_stem())
}

fn is_running(name: &str) -> bool {
    RUNNING.iter().any(|part| name.starts_with(part) || name.ends_with(part))
}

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

pub(super) fn read(file: PathBuf) -> Option<toml::Table> {
    std::fs::read_to_string(file).ok()?.parse().ok()
}

/// What Grok's environment gets so that it goes without the plugins called `names`; nothing
/// when there are none, and an error when it can't. `known`: what tells their servers. `env` is what it
/// gets otherwise.
pub(super) fn without(names: &[String], known: &Known, env: &[(String, String)]) -> Result<Vec<(String, String)>, String> {
    let Some((state, real)) = places(env) else { return Ok(Vec::new()) };
    let has_login = env.iter().any(|(name, _)| name == LOGIN_ENV) || std::env::var(LOGIN_ENV).is_ok();
    without_in(&state, names, (&real, Path::new(OF_GROKS_ORGANIZATION)), has_login, known)
}

/// Kael's own folder with the homes, and the home that Grok has with `env`.
fn places(env: &[(String, String)]) -> Option<(PathBuf, PathBuf)> {
    let lookup = |name: &str| env.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone()).or_else(|| std::env::var(name).ok());
    let home = std::env::var_os("HOME").map(PathBuf::from);
    Some((kael_shared::infrastructure::jsonl_log::state_dir().unwrap_or_else(std::env::temp_dir), real_home(&lookup, home.as_deref())?))
}

/// What to tell once such a turn is over: of what Grok saved in its copy of the config, an MCP server goes to
/// the person's own, and the rest doesn't. `env` is what Grok got.
pub(super) fn told(env: &[(String, String)]) -> Option<String> {
    let (state, real) = places(env)?;
    told_in(&state, &real)
}

pub(super) fn told_in(state: &Path, real: &Path) -> Option<String> {
    let homes = std::fs::read_dir(state.join(HOMES)).into_iter().flatten().flatten().filter(|home| home.file_name().to_string_lossy().starts_with(&homes_of(real)));
    let homes: Vec<PathBuf> = homes.map(|home| home.path()).collect();
    homes.iter().for_each(|home| saved::keep(home, real));
    saved::lost(&homes)
}

/// The start of the names of the homes that stand for `real`.
fn homes_of(real: &Path) -> String {
    sha256::hex(real.display().to_string().as_bytes())[..16].to_string()
}

/// The home is made anew in `state` for each set of names. Where a link cannot be made Grok misses
/// that part. The folder of sessions is there before the first one, so that a session of this turn can go
/// on in the next one, which can have the plugin.
pub(super) fn without_in(state: &Path, names: &[String], (real, system): (&Path, &Path), has_login: bool, of_them: &Known) -> Result<Vec<(String, String)>, String> {
    let homes = state.join(HOMES);
    if names.is_empty() {
        clean(&homes, real, None);
        return Ok(Vec::new());
    }
    let mark = sha256::hex(names.join("\n").as_bytes());
    let mirror = homes.join(format!("{}-{}", homes_of(real), &mark[..16]));
    let _ = std::fs::create_dir_all(real.join(SESSIONS));
    let cant = |file: &str, why: std::io::Error| format!("Kael can't write {}: {why}", mirror.join(file).display());
    let list = |config: &toml::Table| config.get("plugins")?.get("disabled")?.as_array().cloned();
    let required = read(real.join(REQUIRED)).filter(|required| list(required).is_some() && !real.join(SIGNATURE).exists());
    let running = std::fs::read_dir(real).into_iter().flatten().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned()).filter(|name| is_running(name));
    let own: Vec<String> = [CONFIG].into_iter().chain(required.is_some().then_some(REQUIRED)).map(String::from).chain(running).collect();
    if required.is_none() && mirror.join(REQUIRED).symlink_metadata().is_ok_and(|about| about.is_file()) {
        let _ = std::fs::remove_file(mirror.join(REQUIRED));
    }
    let left = std::fs::read_dir(&mirror).into_iter().flatten().flatten().filter(|entry| entry.file_type().is_ok_and(|kind| !kind.is_symlink())).map(|entry| entry.file_name().to_string_lossy().into_owned()).filter(|name| is_running(name) || is_a_copy(name) && ![CONFIG, REQUIRED].contains(&name.as_str()));
    let own: Vec<String> = own.into_iter().chain(left).collect();
    let _ = sync_mirror_without(real, &mirror, &own);
    saved::keep(&mirror, real);
    let mut config = read(real.join(CONFIG)).unwrap_or_default();
    if let Some(cli) = config.entry("cli").or_insert_with(|| toml::Table::new().into()).as_table_mut() {
        cli.insert("use_leader".into(), false.into());
    }
    let known = list(&config).or_else(|| [real, system].into_iter().find_map(|folder| list(&read(folder.join(MANAGED))?))).unwrap_or_default();
    saved::begin(&mirror, &with_disabled(config, known, names)?, of_them).map_err(|why| cant(CONFIG, why))?;
    if let Some(required) = required {
        let known = list(&required).unwrap_or_default();
        private_file::write_atomic(&mirror.join(REQUIRED), &with_disabled(required, known, names)?).map_err(|why| cant(REQUIRED, why))?;
    }
    clean(&homes, real, Some(&mirror));
    let login = real.join("auth.json");
    let login = (!has_login && login.exists()).then(|| (LOGIN_ENV.to_string(), login.to_string_lossy().into_owned()));
    Ok(std::iter::once((HOME_ENV.to_string(), mirror.to_string_lossy().into_owned())).chain(login).collect())
}

/// Take what Grok made in the homes that stand for `real` to it, and the copies out of those that are not in
/// use any more, with what a crash left of one.
fn clean(homes: &Path, real: &Path, used: Option<&Path>) {
    let is_old = |file: &PathBuf| file.symlink_metadata().is_ok_and(|about| about.is_file() && about.modified().is_ok_and(|at| at.elapsed().is_ok_and(|age| age > UNUSED)));
    let others = std::fs::read_dir(homes).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|home| Some(home.as_path()) != used);
    let others: Vec<PathBuf> = others.collect();
    let is_for_real = |home: &&PathBuf| home.file_name().is_some_and(|name| name.to_string_lossy().starts_with(&homes_of(real)));
    for home in others.iter().filter(is_for_real) {
        saved::keep(home, real);
        settle_all(home, real, &|name| is_a_copy(name) || is_running(name));
    }
    for file in others.iter().flat_map(|home| std::fs::read_dir(home).into_iter().flatten().flatten().map(|entry| entry.path())).filter(|file| file.file_name().is_some_and(|name| is_a_copy(&name.to_string_lossy()))).filter(is_old) {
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
            let env = without_in(&state, &names, (&real, &etc), false, &Known::default()).unwrap();
            let mirror = Path::new(&env[0].1);
            assert_eq!((env[0].0.as_str(), &env[1]), (HOME_ENV, &(LOGIN_ENV.to_string(), real.join("auth.json").to_string_lossy().into_owned())));
            let config: toml::Table = std::fs::read_to_string(mirror.join(CONFIG)).unwrap().parse().unwrap();
            assert_eq!((config["model"].as_str(), config["plugins"]["disabled"].as_array().unwrap().len()), (Some("x"), 2));
            assert!(mirror.join("sessions").is_symlink() && !mirror.join(CONFIG).is_symlink() && !mirror.join("auth.json").exists());
        }
        assert!(std::fs::read_to_string(real.join(CONFIG)).unwrap().contains("[\"old\"]"), "the person's own stays as it is");
        assert_eq!(without_in(&state, &names, (&real, &etc), true, &Known::default()).unwrap().len(), 1, "a login that they moved stays there");
        assert!(without(&[], &Known::default(), &[]).unwrap().is_empty());
        std::fs::create_dir_all(real.join("skills")).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| {
                    for round in 0..50 {
                        let mirror = without_in(&state.join((round / 2).to_string()), &names, (&real, &etc), false, &Known::default()).unwrap()[0].1.clone();
                        let config = std::fs::read_to_string(Path::new(&mirror).join(CONFIG)).unwrap();
                        assert!(config.contains("model") && config.contains("demo") && Path::new(&mirror).join("skills").exists(), "{config}");
                    }
                });
            }
        });
        assert_eq!(std::fs::read_dir(state.join("0/grok-plugin-homes")).unwrap().count(), 1);
        std::fs::write(real.join(CONFIG), "not toml").unwrap();
        let env = without_in(&state, &names, (&real, &etc), false, &Known::default()).unwrap();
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
            PathBuf::from(&without_in(&state, &names, (&real, &etc), false, &Known::default()).unwrap()[0].1)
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
        let home = || PathBuf::from(&without_in(&state, &["demo".to_string()], (&real, &etc), false, &Known::default()).unwrap()[0].1);
        let mine = home();
        ["hooks", "memories", "skills"].iter().for_each(|name| std::fs::create_dir_all(mine.join(name)).unwrap());
        ["memories", "skills"].iter().for_each(|name| std::fs::write(mine.join(name).join("one"), "").unwrap());
        ["hooks", "skills"].iter().for_each(|name| std::fs::create_dir_all(real.join(name)).unwrap());
        std::fs::write(real.join("hooks/guard.json"), "{}").unwrap();
        assert!(home().join("hooks/guard.json").exists() && !real.join("memories").exists(), "a turn can be at the others");
        ["memories", "skills"].iter().for_each(|name| std::fs::File::open(mine.join(name)).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(90)).unwrap());
        home();
        assert!(real.join("memories/one").exists() && mine.join("memories").is_symlink(), "what it is the first of is kept");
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
        let without = |state: &Path| without_in(state, &["demo".to_string()], (&real, &etc), false, &Known::default());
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
        clean(&state.join(HOMES), &real, None);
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

    /// After the yes no turn is held any more.
    #[cfg(unix)]
    #[test]
    fn what_grok_made_in_the_last_held_turn_comes_back_after_the_yes() {
        let folder = Dir::new();
        let (real, state, etc) = (folder.path().join("grok"), folder.path().join("state"), folder.path().join("etc"));
        std::fs::create_dir_all(&real).unwrap();
        let held = |name: &str| PathBuf::from(&without_in(&state, &[name.to_string()], (&real, &etc), false, &Known::default()).unwrap()[0].1);
        let mine = held("demo");
        std::fs::create_dir_all(mine.join("sessions/one")).unwrap();
        assert!(real.join("sessions/one").is_dir(), "at once, so that the next turn finds it");
        std::fs::create_dir_all(mine.join("memories")).unwrap();
        ["memories/one", "trusted.toml", "config.tmp-1-1", "auth.json", "leader.sock"].iter().for_each(|file| std::fs::write(mine.join(file), "").unwrap());
        let homes = state.join(HOMES);
        clean(&homes, &real, None);
        assert!(!real.join("memories").exists(), "a turn can be at it");
        ["memories", "trusted.toml", "config.tmp-1-1", "auth.json", "leader.sock"].iter().for_each(|name| std::fs::File::open(mine.join(name)).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(90)).unwrap());
        let another = folder.path().join("another");
        std::fs::create_dir_all(&another).unwrap();
        clean(&homes, &another, None);
        assert!(std::fs::read_dir(&another).unwrap().next().is_none() && !real.join("memories").exists(), "it is of another home");
        assert!(without_in(&state, &[], (&real, &etc), false, &Known::default()).unwrap().is_empty(), "a turn with every plugin has the person's own");
        let is_theirs = |name: &str| real.join(name).exists();
        assert!(!is_theirs("auth.json") && !is_theirs("leader.sock"), "a login and the way to a running Grok stay where they are");
        assert!(real.join("memories/one").exists() && real.join("trusted.toml").exists() && mine.join("memories").is_symlink());
        assert!(mine.join(CONFIG).is_file() && !real.join(CONFIG).exists() && !real.join("config.tmp-1-1").exists(), "a key can be in it");
        held("demo");
        assert!(!is_theirs("config.tmp-1-1") && !is_theirs("auth.json") && !is_theirs("leader.sock"));

        std::fs::create_dir_all(real.join("skills")).unwrap();
        for text in ["first", "second"] {
            let _ = std::fs::remove_file(mine.join("skills"));
            std::fs::create_dir_all(mine.join("skills")).unwrap();
            std::fs::write(mine.join("skills/one"), text).unwrap();
            std::fs::File::open(mine.join("skills")).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(90)).unwrap();
            clean(&homes, &real, None);
        }
        assert_eq!(std::fs::read_to_string(mine.join("skills.aside/one")).unwrap(), "first", "what is aside is never written over");
        assert_eq!(std::fs::read_to_string(mine.join("skills/one")).unwrap(), "second");
    }

    #[cfg(unix)]
    #[test]
    fn a_file_called_almost_like_a_copy_is_there_in_each_turn() {
        let folder = Dir::new();
        let (real, state, etc) = (folder.path().join("grok"), folder.path().join("state"), folder.path().join("etc"));
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("config.json"), "{}").unwrap();
        for turn in 0..3 {
            let mine = PathBuf::from(&without_in(&state, &["demo".to_string()], (&real, &etc), false, &Known::default()).unwrap()[0].1);
            assert!(mine.join("config.json").exists(), "turn {turn}");
        }
    }
}
