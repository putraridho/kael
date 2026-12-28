//! What a provider doesn't take of a plugin.

use std::time::Instant;

use serde_json::Value;

use super::parts::{self, Manifest};
use super::{Files, Hook, Listed, Parts};
use crate::infrastructure::mcp_list::Provider;

/// Whether no one can tell which tools `matcher` is for. One that would take long to read counts
/// as a pattern: a plugin can bring as many as it likes.
fn is_no_pattern(matcher: &str) -> bool {
    const MOST_BYTES: usize = 1 << 16;
    let is_plain = |c: char| c.is_alphanumeric() || "_-| ".contains(c);
    if matcher == "*" || matcher.chars().all(is_plain) || matcher.len() > 1000 {
        return false;
    }
    let read = regex::RegexBuilder::new(matcher).size_limit(MOST_BYTES).build();
    matches!(read, Err(why) if !matches!(why, regex::Error::CompiledTooBig(_)))
}

/// How Codex's config names a hook, after its plugin; `None` for one that Codex never
/// runs.
/// FOUND with codex 0.180.0 (2026-12-25): it knows these events, and leaves out a hook that asks
/// a model, runs nothing, or is for tools that no one can tell. The file is as the manifest names it, without `./`.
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
    let runs = hook.is_plain && hook.is_a_command() && hook.entry["command"].as_str().is_some_and(|command| !command.trim().is_empty());
    let has_a_matcher = !["Stop", "UserPromptSubmit"].contains(&hook.event.as_str());
    let (_, event) = KNOWN.iter().find(|(name, _)| runs && *name == hook.event && !(has_a_matcher && is_no_pattern(&hook.matcher)))?;
    Some(format!(":{}:{event}:{}:{}", hook.at.0, hook.at.1, hook.at.2))
}

/// Whether the server of this `entry` starts from the plugin's own folder.
pub(in crate::infrastructure) fn is_in_its_folder(entry: &Value) -> bool {
    ["command", "args"].iter().any(|words| entry[*words].to_string().contains("PLUGIN_ROOT}"))
}

pub(super) struct Left {
    /// Each kind that is left out, and how many.
    pub parts: Vec<String>,
    /// Nothing is left that the provider takes.
    pub is_all: bool,
}

/// Grok gets nothing of some plugins that it has through Claude Code, such as one whose servers stand in no
/// `mcpServers` or that only its marketplace tells of.
/// FOUND with grok 1.0.116 (2026-12-26, `grok inspect --json`).
pub(super) fn say_where_grok_gets_nothing(listed: &mut Listed) {
    let has_any = |parts: &Parts| !(parts.skills.is_empty() && parts.commands.is_empty() && parts.agents.is_empty() && parts.servers.is_empty() && parts.hooks.is_empty() && parts.programs.is_empty() && parts.unread.is_empty());
    let claudes = listed.by(Provider::Claude).and_then(|held| held.files.as_ref()).is_some_and(|files| has_any(&files.parts));
    let gets_none = |files: &Files| claudes && !has_any(&files.parts);
    if let Some(held) = listed.held.iter_mut().find(|held| held.through_claude && held.without.is_empty() && held.files.as_ref().is_some_and(gets_none)) {
        held.without.push("all that is in it".into());
    }
}

/// The parts that `provider` leaves out of a plugin with these files.
///
/// FOUND with codex 0.180.0 (2026-12-25): it reads no agents, makes skills of the commands that
/// are not filled in, and doesn't fill in the plugin's folder in a server's command. Grok takes the
/// servers of a file only from under its `mcpServers`.
pub(super) fn without(provider: Provider, files: &Files, manifest: &Manifest, end: Instant) -> Left {
    let holds = &files.parts;
    let mut left = Vec::new();
    let mut is_all = holds.are_nothing_to(provider);
    if provider == Provider::Codex {
        let servers = holds.servers.iter().filter(|server| is_in_its_folder(&server.entry)).count();
        let hooks = holds.hooks.iter().filter(|hook| hook_key(hook).is_none()).count();
        let (commands, knows_all) = parts::filled_in(&files.folder, manifest, end);
        let counts = [(holds.agents.len(), "agent"), (commands, "command"), (servers, "MCP server"), (hooks, "hook")];
        left.extend(counts.into_iter().filter(|(count, _)| *count > 0).map(|(count, kind)| format!("{count} {kind}{}", if count == 1 { "" } else { "s" })));
        left.extend((!knows_all).then(|| "maybe more commands".to_string()));
        let takes_one = !holds.skills.is_empty() || commands < holds.commands.len() || servers < holds.servers.len() || hooks < holds.hooks.len() || !holds.unread.is_empty();
        is_all = knows_all && !takes_one && !holds.others.iter().any(|other| other.by.contains(&provider));
    }
    if provider == Provider::Grok && holds.servers.is_empty() {
        let claudes = parts::only_servers(&files.folder, &Manifest::of(&files.folder, Provider::Claude), Provider::Claude).servers.len();
        left.extend((claudes > 0).then(|| format!("{claudes} MCP server{}", if claudes == 1 { "" } else { "s" })));
    }
    left.extend(holds.others.iter().filter(|other| !other.by.contains(&provider)).map(|other| other.kind.to_string()));
    Left { is_all: is_all && !left.is_empty(), parts: left }
}
