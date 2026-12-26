//! The delegate MCP config files sessions leave in the state directory:
//! `mcp-delegate-<pid>.json` or `mcp-delegate-<pid>-<conversation>.json` (Kael, per process or
//! per daemon conversation) and `mcp-delegate-claude-<key>.json` (kael-claude, one per project
//! folder), and the address files `delegate-daemon-<print>.json` that delegate daemons leave
//! when they are killed.

use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::application::ports::Liveness;
use crate::domain::worker::Owner;

use super::process_liveness::ProcLiveness;

/// How long a kael-claude config, which names no process, is kept after it was last written.
const CLAUDE_CONFIG_KEEP: Duration = Duration::from_secs(24 * 60 * 60);

/// Whether the Kael process `pid` still runs. Only unix can tell; elsewhere every
/// process counts as running, so its config is kept.
pub fn config_owner_alive(pid: u32) -> bool {
    !cfg!(unix) || ProcLiveness.alive(&Owner { pid, start: None })
}

/// Remove the configs in `state_dir` nobody needs: those of a process that is gone, and
/// kael-claude's once older than a day. Best effort: IO errors are ignored.
pub fn remove_stale_delegate_configs(state_dir: &Path, is_alive: &dyn Fn(u32) -> bool, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(state_dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if let Some(pid) = name.to_str().filter(|n| n.starts_with("delegate-daemon-") && n.ends_with(".json")).and_then(|_| daemon_pid(&entry.path())) {
            if !is_alive(pid) {
                let _ = std::fs::remove_file(entry.path());
            }
            continue;
        }
        let Some(id) = name.to_str().and_then(|n| n.strip_prefix("mcp-delegate-")?.strip_suffix(".json")) else { continue };
        let stale = if id.starts_with("claude-") {
            let age = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| now.duration_since(t).ok());
            age.is_some_and(|a| a > CLAUDE_CONFIG_KEEP)
        } else {
            let pid_str = id.split_once('-').map_or(id, |(pid, _)| pid);
            !pid_str.is_empty() && pid_str.bytes().all(|b| b.is_ascii_digit()) && pid_str.parse().is_ok_and(|pid| !is_alive(pid))
        };
        if stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The pid a daemon's address file names.
fn daemon_pid(path: &Path) -> Option<u32> {
    let address: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    u32::try_from(address.get("pid")?.as_u64()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_configs_nobody_needs_are_removed() {
        let dir = kael_testkit::scratch_dir::scratch_dir("orch","stale-configs");
        let now = SystemTime::now();
        let write = |name: &str, age_hours: u64| {
            let file = std::fs::File::create(dir.join(name)).unwrap();
            file.set_modified(now - Duration::from_secs(age_hours * 3600)).unwrap();
        };
        write("mcp-delegate-11.json", 0);
        write("mcp-delegate-11-conv1.json", 0);
        write("mcp-delegate-22.json", 48);
        write("mcp-delegate-22-conv2.json", 48);
        write("mcp-delegate-claude-0123456789ab.json", 25);
        write("mcp-delegate-claude-ba9876543210.json", 23);
        write("mcp-delegate-abc.json", 48);
        write("mcp-delegate-+33.json", 48);
        write("audit.jsonl", 48);
        std::fs::write(dir.join("delegate-daemon-aa.json"), r#"{"pid":22,"port":1}"#).unwrap();
        std::fs::write(dir.join("delegate-daemon-bb.json"), r#"{"pid":33,"port":1}"#).unwrap();
        std::fs::write(dir.join("delegate-daemon-cc.json"), "not json").unwrap();

        remove_stale_delegate_configs(&dir, &|pid| pid == 22, now);

        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["audit.jsonl", "delegate-daemon-aa.json", "delegate-daemon-cc.json", "mcp-delegate-+33.json", "mcp-delegate-22-conv2.json", "mcp-delegate-22.json", "mcp-delegate-abc.json", "mcp-delegate-claude-ba9876543210.json"]);
    }
}
