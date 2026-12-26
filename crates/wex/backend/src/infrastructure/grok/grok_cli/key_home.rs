//! Making Grok use `XAI_API_KEY` when the user is also signed in.
//!
//! The Grok CLI prefers a saved login (`<grok home>/auth.json`) over `XAI_API_KEY`: its own
//! rule is "cached_token overrides xai.api_key", and a harness cannot change that. The
//! `GROK_CONFIG` overlay refuses auth settings, and `auth.preferred_method` exists only in the
//! user's `config.toml`. A user who set the key for Kael would otherwise be billed to
//! the free or SuperGrok plan of the login and hit its limit.
//!
//! So a turn with a key runs under `GROK_HOME=<state>/grok-key-home`. That folder holds one
//! symlink per entry of the real Grok home, except `auth.json*`. Grok then finds no login and
//! uses the key, while sessions, config, skills and memory stay the user's own. Writes go
//! through the links, so a session started here can be resumed from plain `grok`.

use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kael_shared::infrastructure::private_file;

use super::API_KEY_ENV;

/// The variable that moves Grok's home folder.
pub const HOME_ENV: &str = "GROK_HOME";
/// The mirror's folder name, under Kael's state folder.
const MIRROR_DIR: &str = "grok-key-home";
/// The end of the name of a folder that was put aside.
const ASIDE: &str = ".aside";
/// How long ago a file was written that nobody is at any more.
const A_MOMENT: Duration = Duration::from_secs(60);

/// Whether `name` is part of the saved login (`auth.json`, its locks and temp files).
fn is_login_file(name: &str) -> bool {
    name.starts_with("auth.json")
}

/// The Grok home the user's `grok` reads: `GROK_HOME` when set, else `<home>/.grok`.
pub fn real_home(lookup: &dyn Fn(&str) -> Option<String>, home: Option<&Path>) -> Option<PathBuf> {
    match lookup(HOME_ENV).filter(|v| !v.trim().is_empty()) {
        Some(dir) => Some(PathBuf::from(dir)),
        None => home.map(|h| h.join(".grok")),
    }
}

/// Whether a turn has to run under the mirror: a key is passed and a saved login would win
/// over it.
pub fn needs_mirror(env: &[(String, String)], real: &Path) -> bool {
    env.iter().any(|(k, _)| k == API_KEY_ENV) && real.join("auth.json").exists()
}

/// Bring `mirror` in line with `real`: a link for every entry of `real` except the login,
/// with no stale links and no login of its own. Run before every turn, which is cheap
/// (one listing of each folder), so an entry Grok added to the real home since the last
/// turn shows up.
pub fn sync_mirror(real: &Path, mirror: &Path) -> io::Result<()> {
    sync_mirror_without(real, mirror, &[])
}

/// [`sync_mirror`] with files called `own` that are the mirror's, not links. Another turn can do the
/// same at the same time, and then what is there already, or gone already, is as it should be. Where Grok put
/// a file or a folder in the place of a link, [`settle`] takes it to the real home.
pub(super) fn sync_mirror_without(real: &Path, mirror: &Path, own: &[String]) -> io::Result<()> {
    std::fs::create_dir_all(mirror)?;
    for entry in std::fs::read_dir(mirror)? {
        let entry = entry?;
        let name = entry.file_name();
        let path = entry.path();
        let Ok(is_link) = entry.file_type().map(|kind| kind.is_symlink()) else { continue };
        let is_own = own.iter().any(|own| name == own.as_str());
        let wanted = !is_login_file(&name.to_string_lossy()) && !is_own && real.join(&name).symlink_metadata().is_ok();
        if is_link && !wanted {
            unless(io::ErrorKind::NotFound, std::fs::remove_file(&path))?;
        } else if !is_link && is_login_file(&name.to_string_lossy()) {
            unless(io::ErrorKind::NotFound, remove_any(&path))?;
        } else if !is_link && !is_own {
            settle(&path, &real.join(&name));
        }
    }
    for entry in std::fs::read_dir(real)? {
        let name = entry?.file_name();
        if is_login_file(&name.to_string_lossy()) || own.iter().any(|own| name == own.as_str()) {
            continue;
        }
        let link = mirror.join(&name);
        if link.symlink_metadata().is_err() {
            unless(io::ErrorKind::AlreadyExists, symlink(&real.join(&name), &link))?;
        }
    }
    Ok(())
}

/// Take what Grok made in a `mirror` that no turn starts in now to `real`, but for what `is_own`.
pub(super) fn settle_all(mirror: &Path, real: &Path, is_own: &dyn Fn(&str) -> bool) {
    for entry in std::fs::read_dir(mirror).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_link = entry.file_type().is_ok_and(|kind| kind.is_symlink());
        if !is_link && !is_own(&name) && !is_login_file(&name) && !name.ends_with(ASIDE) {
            settle(&entry.path(), &real.join(&name));
        }
    }
}

/// Take what Grok made at `path` of the mirror to `real`, where it would be without the mirror. Of
/// two files the later one counts; a folder that the person has too is put aside. What was made a
/// moment ago stays, since a turn can be at it. A link takes the place of what goes, for one that
/// is at it still.
fn settle(path: &Path, real: &Path) {
    let changed = |path: &Path| path.metadata().ok()?.modified().ok();
    let Some(at) = changed(path) else { return };
    let is_settled = at.elapsed().is_ok_and(|age| age > A_MOMENT);
    match (path.is_dir(), changed(real)) {
        (_, None) if is_settled && real.symlink_metadata().is_err() && std::fs::rename(path, real).is_ok() => drop(symlink(real, path)),
        (true, Some(_)) if std::fs::remove_dir(path).is_err() => {
            let aside = path.with_file_name(format!("{}{ASIDE}", path.file_name().unwrap_or_default().to_string_lossy()));
            if is_settled && aside.symlink_metadata().is_err() {
                let _ = std::fs::rename(path, aside);
            }
        }
        (false, Some(now)) if real.is_file() => {
            let is_there = || std::fs::read_to_string(path).is_ok_and(|text| private_file::replace(&real.canonicalize().unwrap_or(real.into()), &text).is_ok());
            if at < now || is_settled && is_there() {
                let _ = std::fs::remove_file(path);
            }
        }
        _ => {}
    }
}

fn unless(fine: io::ErrorKind, done: io::Result<()>) -> io::Result<()> {
    done.or_else(|e| if e.kind() == fine { Ok(()) } else { Err(e) })
}

fn remove_any(path: &Path) -> io::Result<()> {
    if path.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) }
}

#[cfg(unix)]
fn symlink(target: &Path, link: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

#[cfg(windows)]
fn symlink(target: &Path, link: &Path) -> io::Result<()> {
    if target.is_dir() {
        std::os::windows::fs::symlink_dir(target, link)
    } else {
        std::os::windows::fs::symlink_file(target, link)
    }
}

/// `env` plus `GROK_HOME=<mirror>` when the key has to beat a saved login. Any failure
/// (no state folder, a folder that cannot be written) leaves `env` as it was: Grok then
/// runs as before, on the login. A home that only `~/.kael.env` names is passed on either way.
pub fn with_key_home(mut env: Vec<(String, String)>, lookup: &dyn Fn(&str) -> Option<String>) -> Vec<(String, String)> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let Some(real) = real_home(lookup, home.as_deref()) else { return env };
    if lookup(HOME_ENV).is_some_and(|v| !v.trim().is_empty()) {
        env.push((HOME_ENV.to_string(), real.to_string_lossy().into_owned()));
    }
    if !needs_mirror(&env, &real) {
        return env;
    }
    let Some(mirror) = kael_shared::infrastructure::jsonl_log::state_dir().map(|d| d.join(MIRROR_DIR)) else { return env };
    if sync_mirror(&real, &mirror).is_ok() {
        env.push((HOME_ENV.to_string(), mirror.to_string_lossy().into_owned()));
    }
    env
}
