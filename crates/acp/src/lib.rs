//! Jev as an Agent Client Protocol (ACP) agent: an editor starts `kael-acp`, and each prompt
//! it sends is routed and run by the same engine as `kael`, in the folder the editor
//! names. No worktrees, no server, no orchestration: the editor owns the workspace.

pub mod interface;
