//! The MCP config files for the plan's tool in the state directory, one per conversation:
//! `mcp-plan-<conversation>.json`. An attempt writes its own again before it starts.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How long one is kept after it was last written; no CLI reads it longer than it starts.
const KEEP: Duration = Duration::from_secs(24 * 60 * 60);

pub fn path(state_dir: &Path, conversation: &str) -> PathBuf {
    let name: String = conversation.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    state_dir.join(format!("mcp-plan-{name}.json"))
}

/// Remove those no CLI starts with any more. Best effort: IO errors are ignored.
pub fn remove_stale(state_dir: &Path, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(state_dir) else { return };
    for entry in entries.flatten() {
        let ours = entry.file_name().to_str().is_some_and(|n| n.starts_with("mcp-plan-") && n.ends_with(".json"));
        let age = || entry.metadata().and_then(|m| m.modified()).ok().and_then(|at| now.duration_since(at).ok());
        if ours && age().is_some_and(|age| age > KEEP) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_day_old_config_goes_and_nothing_else_does() {
        let dir = kael_testkit::scratch_dir::scratch_dir("session", "plan-configs");
        let now = SystemTime::now();
        let write = |path: PathBuf, hours: u64| {
            std::fs::File::create(path).unwrap().set_modified(now - Duration::from_secs(hours * 3600)).unwrap();
        };
        write(path(&dir, "170-1"), 1);
        write(path(&dir, "../160/2"), 25);
        write(dir.join("other.json"), 25);
        remove_stale(&dir, now);
        let mut left: Vec<String> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        left.sort();
        assert_eq!(left, ["mcp-plan-170-1.json", "other.json"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
