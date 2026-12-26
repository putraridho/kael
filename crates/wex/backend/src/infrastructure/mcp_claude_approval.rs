//! Approving a project's `.mcp.json` server for Claude Code: Claude starts a project server only
//! once it is approved, which it keeps as `enabledMcpjsonServers` in the project's
//! `.claude/settings.local.json` (local to this machine, never committed). A server the person
//! added or approved here goes into that list; what else the file holds is kept.

use super::json_file::{self, Json};
use kael_approval::infrastructure::claude_settings_file::while_kael_writes;
use std::path::{Path, PathBuf};

/// The project's local Claude settings.
pub fn path(project_dir: &Path) -> PathBuf {
    project_dir.join(".claude/settings.local.json")
}

/// Let Claude start the project server `name`. On failure nothing changes.
pub fn approve(project_dir: &Path, name: &str) -> Result<(), String> {
    let file = path(project_dir);
    let change = || json_file::update(&file, false, |root| {
        let list = root.entry("enabledMcpjsonServers".to_string()).or_insert_with(|| Json::Array(Vec::new()));
        let list = list.as_array_mut().ok_or_else(|| format!("enabledMcpjsonServers in {} is not a list", file.display()))?;
        if !list.iter().any(|v| v.as_str() == Some(name)) {
            list.push(Json::from(name));
        }
        Ok(())
    });
    while_kael_writes(project_dir, change)
}

/// Whether [`approve`] can change the file: why not, before anything else is changed.
pub(super) fn can_approve(project_dir: &Path) -> Result<(), String> {
    let file = path(project_dir);
    let Ok(text) = kael_shared::application::file_of_anybody::read_to_string(&file) else { return Ok(()) };
    let mut root = if text.trim().is_empty() { Json::object() } else { serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| format!("{} is not valid JSON: {e}", file.display()))? };
    let root = root.as_object_mut().ok_or_else(|| format!("{} is not a JSON object", file.display()))?;
    match root.get_mut("enabledMcpjsonServers").map(Json::as_array_mut) {
        Some(None) => Err(format!("enabledMcpjsonServers in {} is not a list", file.display())),
        _ => Ok(()),
    }
}

/// Take back [`approve`]: a server of this name that comes later is asked about again.
pub fn forget(project_dir: &Path, name: &str) -> Result<(), String> {
    let file = path(project_dir);
    if !kael_shared::application::file_of_anybody::read_to_string(&file).is_ok_and(|text| text.contains("enabledMcpjsonServers")) {
        return Ok(());
    }
    let change = || json_file::update(&file, false, |root| {
        if let Some(list) = root.get_mut("enabledMcpjsonServers").and_then(Json::as_array_mut) {
            list.retain(|v| v.as_str() != Some(name));
        }
        Ok(())
    });
    while_kael_writes(project_dir, change)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approving_adds_the_name_once_and_keeps_the_rest() {
        let dir = std::env::temp_dir().join(format!("jev-mcp-claude-approve-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join(".claude")).unwrap();
        std::fs::write(path(&dir), r#"{"permissions":{"allow":["Bash(ls)"]}}"#).unwrap();
        approve(&dir, "linear").unwrap();
        approve(&dir, "linear").unwrap();
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path(&dir)).unwrap()).unwrap();
        assert_eq!(v["enabledMcpjsonServers"], serde_json::json!(["linear"]));
        assert_eq!(v["permissions"]["allow"][0], "Bash(ls)");
        forget(&dir, "linear").unwrap();
        forget(&dir.join("elsewhere"), "linear").unwrap();
        assert!(!std::fs::read_to_string(path(&dir)).unwrap().contains("linear") && !dir.join("elsewhere").exists());
        std::fs::write(path(&dir), "[1]").unwrap();
        assert!(approve(&dir, "x").is_err());
        assert_eq!(std::fs::read_to_string(path(&dir)).unwrap(), "[1]", "nothing changes on failure");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
