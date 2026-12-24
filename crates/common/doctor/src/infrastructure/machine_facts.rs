//! Probes of the machine for the doctor: the Jev ping, `git`, the state directory, the key file,
//! Claude Code's effort settings.
//! Every probe is bounded and a failure becomes a fact, never a panic.

use std::path::Path;
use std::time::Duration;

use serde_json::json;

use crate::domain::diagnose::EnvFileFacts;
use kael_judgment::application::ports::JevTransport;
use kael_judgment::application::wire::{choice_question, decode_choice};
use kael_judgment::infrastructure::typesafe_http::TypeSafe;

/// The Jev ping and the `git` check each get this long, so `doctor` never hangs.
const IO_CAP: Duration = Duration::from_secs(3);

/// `(key present, reachable, model asked for)`. Reachable is not asked without a key.
pub async fn jev_status() -> (bool, Option<bool>, Option<String>) {
    let Ok(client) = TypeSafe::from_env() else { return (false, None, None) };
    let model = Some(client.model_name().to_string());
    let question = choice_question("Pick option a.", json!({ "a": "the only real option", "b": "never pick this" }));
    let ping = client.ask_many(json!("ping"), json!({ "q": question }));
    let ok = matches!(tokio::time::timeout(IO_CAP, ping).await, Ok(Ok(answers)) if decode_choice(&answers, "q").is_ok());
    (true, Some(ok), model)
}

/// `Some(true/false)` from `git rev-parse`; `None` when git cannot be run at all.
pub async fn in_git_repo(dir: &Path) -> Option<bool> {
    let run = tokio::process::Command::new("git")
        .args(kael_shared::infrastructure::git_guard::no_repo_programs(dir))
        .args(["rev-parse", "--is-inside-work-tree"])
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .status();
    match tokio::time::timeout(IO_CAP, run).await {
        Ok(Ok(status)) => Some(status.success()),
        _ => None,
    }
}

/// Create the state directory if needed and write then remove a scratch file.
pub fn state_dir_writable() -> bool {
    let Some(dir) = kael_shared::infrastructure::jsonl_log::state_dir() else { return false };
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let probe = dir.join(format!(".doctor-probe-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

pub fn env_file_facts() -> Option<EnvFileFacts> {
    let path = kael_shared::infrastructure::env_file::env_file_path(std::env::var("JEV_ROUTER_ENV").ok(), std::env::var("HOME").ok())?;
    let meta = std::fs::metadata(&path).ok().filter(|m| m.is_file())?;
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    Some(EnvFileFacts { path, mode_bits: mode_bits(&meta), has_keys: file_has_keys(&text) })
}

#[cfg(unix)]
fn mode_bits(meta: &std::fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    Some(meta.permissions().mode() & 0o777)
}

#[cfg(not(unix))]
fn mode_bits(_meta: &std::fs::Metadata) -> Option<u32> {
    None
}

/// True when some `KEY=value` line has a non-empty value (comments and blanks do not count).
fn file_has_keys(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim().trim_start_matches("export ").trim();
        !line.starts_with('#')
            && line.split_once('=').is_some_and(|(k, v)| !k.trim().is_empty() && !v.trim().trim_matches(|c| c == '"' || c == '\'').is_empty())
    })
}


/// Claude Code's managed settings file on this system.
fn managed_claude_settings() -> Option<std::path::PathBuf> {
    if cfg!(target_os = "macos") {
        Some("/Library/Application Support/ClaudeCode/managed-settings.json".into())
    } else if cfg!(windows) {
        Some(r"C:\Program Files\ClaudeCode\managed-settings.json".into())
    } else {
        Some("/etc/claude-code/managed-settings.json".into())
    }
}

/// The effort keys of every Claude Code settings file that sets one: managed, user (in
/// `CLAUDE_CONFIG_DIR` or `~/.claude`), and the project's shared and local files. A file
/// that is missing or not JSON sets nothing.
pub fn claude_effort_settings(dir: &Path) -> Vec<crate::domain::diagnose::claude_effort_checks::ClaudeEffortSettings> {
    let user_dir = std::env::var_os("CLAUDE_CONFIG_DIR").map(std::path::PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".claude")));
    let files = [
        (managed_claude_settings(), true),
        (user_dir.map(|d| d.join("settings.json")), false),
        (Some(dir.join(".claude/settings.json")), false),
        (Some(dir.join(".claude/settings.local.json")), false),
    ];
    files
        .into_iter()
        .filter_map(|(path, managed)| {
            let path = path?;
            let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).ok()?).ok()?;
            let key = |k: &str| json.get(k).and_then(serde_json::Value::as_str).map(str::to_string);
            let (max, locked) = (key("maxEffortLevel"), key("lockedEffortLevel"));
            (max.is_some() || locked.is_some()).then(|| crate::domain::diagnose::claude_effort_checks::ClaudeEffortSettings { source: path.display().to_string(), max, locked, managed })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_has_keys_ignores_comments_blanks_and_empty_values() {
        assert!(file_has_keys("JEV_API_KEY=abc\n"));
        assert!(file_has_keys("# note\nexport X='y'\n"));
        assert!(!file_has_keys(""));
        assert!(!file_has_keys("# A=1\n\nB=\nC=\"\"\nno equals\n"));
    }
}
