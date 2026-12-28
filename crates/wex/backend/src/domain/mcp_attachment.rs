//! An MCP server attached to one turn.

use std::path::PathBuf;

/// An MCP server to attach to one turn (orchestration's delegate tool). One value
/// carries both spellings the CLIs need: Claude reads a JSON config FILE
/// (`--mcp-config`), Codex takes the server as `-c mcp_servers.<name>.*` overrides.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpAttachment {
    /// The server's name; tools reach the model as `mcp__<name>__<tool>`.
    pub name: String,
    pub command: PathBuf,
    pub args: Vec<String>,
    /// The JSON config file Claude Code is pointed at; the caller writes it before the turn.
    pub config_path: PathBuf,
    /// The one tool of Kael's own that shows what it does by itself (the plan beside the chat):
    /// allowed in every mode, and its calls get no tool row, only [`crate::Event::Quiet`]. The
    /// tool, not the server: another server's name may begin with this one's.
    pub quiet: Option<String>,
}

impl McpAttachment {
    /// The quiet tool as the model calls it: `mcp__<name>__<tool>`.
    pub fn quiet_tool(&self) -> Option<String> {
        self.quiet.as_ref().map(|tool| format!("mcp__{}__{tool}", self.name))
    }

    /// Whether this server is safe to mount in Plan mode: either a quiet tool or a read-only
    /// party inspection server (`--party-read-only`) that exposes no mutating tools.
    pub fn allows_in_plan(&self) -> bool {
        self.quiet.is_some() || self.args.iter().any(|a| a == "--party-read-only")
    }
}
