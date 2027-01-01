//! Append-only JSON-lines logs under `~/.local/state/kael` (or `$XDG_STATE_HOME/kael`), for
//! later analysis with jq, DuckDB, etc. An older `jev-router` state folder moves there on first
//! use ([`crate::application::kael_paths::moved_folder`]).

use std::io::Write as _;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

/// Directory holding the logs, created on first use.
pub fn state_dir() -> Option<PathBuf> {
    use crate::application::kael_paths::moved_folder;
    use crate::domain::kael_names::{state_base, OLD_STATE_FOLDER, STATE_FOLDER};
    let (xdg, home) = (std::env::var("XDG_STATE_HOME").ok(), std::env::var("HOME").ok());
    #[cfg(any(test, feature = "testing"))]
    let xdg = xdg.filter(|dir| !dir.is_empty()).or_else(|| of_this_test(home.as_deref()));
    let base = state_base(xdg, home)?;
    let dir = moved_folder(&base, OLD_STATE_FOLDER, STATE_FOLDER);
    make_private_dir(&dir).ok()?;
    Some(dir)
}

/// A state folder for this test process alone, so a test neither reads nor fills the person's own.
/// None for a test that was given a home in the temp folder, and for a `kael` that a test built:
/// cargo keeps the tests themselves in `deps`.
#[cfg(any(test, feature = "testing"))]
fn of_this_test(home: Option<&str>) -> Option<String> {
    let temp = std::env::temp_dir();
    let exe = std::env::current_exe().ok()?;
    let is_a_test = exe.parent().and_then(std::path::Path::file_name).is_some_and(|folder| folder == "deps");
    let has_its_own = home.is_some_and(|home| std::path::Path::new(home).starts_with(&temp));
    (is_a_test && !has_its_own).then(|| temp.join(format!("kael-test-state-{}", std::process::id())).to_string_lossy().into_owned())
}

/// Create `dir` (and missing parents) readable by the owner only. The folder holds prompts,
/// sessions and the audit log, so other local users may not even list it; one an earlier
/// version made with the default umask is tightened.
fn make_private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        builder.mode(0o700).create(dir)?;
        let meta = std::fs::symlink_metadata(dir)?;
        if meta.is_dir() && meta.permissions().mode() & 0o077 != 0 {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }
    #[cfg(not(unix))]
    builder.create(dir)
}

/// `env_var` if set, else `file` inside [`state_dir`].
pub fn path_from_env(env_var: &str, file: &str) -> Option<String> {
    crate::infrastructure::env_file::lookup(env_var)
        .or_else(|| Some(state_dir()?.join(file).to_string_lossy().into_owned()))
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Size at which a log is moved aside to `<path>.1` (replacing the previous one);
/// `JEV_LOG_MAX_MB` overrides, 0 disables.
fn max_bytes() -> u64 {
    let mb = crate::infrastructure::env_file::lookup("JEV_LOG_MAX_MB").and_then(|v| v.parse::<u64>().ok()).unwrap_or(50);
    mb * 1024 * 1024
}

fn rotate_if_big(path: &str) {
    let max = max_bytes();
    if max > 0 && std::fs::metadata(path).is_ok_and(|m| m.len() >= max) {
        let _ = std::fs::rename(path, format!("{path}.1"));
    }
}

/// Append one record as a line. Each line goes out in a single write so records
/// from concurrent requests don't interleave. Never fails the caller.
pub fn append(path: &str, record: &Value) {
    append_line(path, &record.to_string());
}

/// [`append`] for a line that is already text (a typed record serialised by its owner).
pub fn append_line(path: &str, text: &str) {
    rotate_if_big(path);
    let mut line = String::with_capacity(text.len() + 1);
    line.push_str(text);
    line.push('\n');
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    if let Ok(mut f) = opts.open(path) {
        let _ = f.write_all(line.as_bytes());
    }
}
