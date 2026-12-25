//! What a provider doesn't take of a plugin.

use super::parts::{self, Manifest};
use super::{Files, Hook};
use crate::infrastructure::mcp_list::Provider;

/// How Codex's config names a hook, after its plugin; `None` for one that Codex never
/// runs.
/// FOUND with codex 0.180.0 (2026-12-25): it knows these events, and leaves out a hook that asks
/// a model. The file is as the manifest names it, without `./`.
pub(super) fn hook_key(hook: &Hook) -> Option<String> {
    const KNOWN: [(&str, &str); 11] = [
        ("PreToolUse", "pre_tool_use"),
        ("PostToolUse", "post_tool_use"),
        ("PermissionRequest", "permission_request"),
        ("PreCompact", "pre_compact"),
        ("PostCompact", "post_compact"),
        ("SessionStart", "session_start"),
        ("SessionEnd", "session_end"),
        ("UserPromptSubmit", "user_prompt_submit"),
        ("SubagentStart", "subagent_start"),
        ("SubagentStop", "subagent_stop"),
        ("Stop", "stop"),
    ];
    let (_, event) = KNOWN.iter().find(|(name, _)| hook.is_plain && hook.is_a_command() && *name == hook.event)?;
    Some(format!(":{}:{event}:{}:{}", hook.at.0, hook.at.1, hook.at.2))
}

/// The parts that `provider` leaves out of a plugin with these files.
///
/// FOUND with codex 0.180.0 (2026-12-25): it reads no agents, makes skills of the commands that
/// are not filled in, and doesn't fill in the plugin's folder in a server's command.
pub(super) fn without(provider: Provider, files: &Files, manifest: &Manifest) -> Vec<String> {
    let holds = &files.parts;
    let mut left = Vec::new();
    if provider == Provider::Codex {
        let servers = holds.servers.iter().filter(|server| [&server.entry["command"], &server.entry["args"]].iter().any(|words| words.to_string().contains("PLUGIN_ROOT}"))).count();
        let hooks = holds.hooks.iter().filter(|hook| hook_key(hook).is_none()).count();
        let counts = [(holds.agents.len(), "agent"), (parts::filled_in(&files.folder, manifest), "command"), (servers, "MCP server"), (hooks, "hook")];
        left.extend(counts.into_iter().filter(|(count, _)| *count > 0).map(|(count, kind)| format!("{count} {kind}{}", if count == 1 { "" } else { "s" })));
    }
    left.extend(holds.others.iter().filter(|other| !other.by.contains(&provider)).map(|other| other.kind.to_string()));
    left
}
