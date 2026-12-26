pub mod codex_cli;
pub mod codex_context;
pub mod codex_hooks;
pub mod codex_plan;
mod rollout_tail;

/// What starts every `codex app-server`: without plugins, and a thread that is to have them says so
/// in its config.
///
/// VERIFIED against codex 0.180.0 (2026-12-26): a server that starts with them on fetches each
/// marketplace, OpenAI's own too, and puts the new versions in place of the installed ones, also
/// for threads that are open. One that starts with them off leaves the versions as they are, and
/// its threads have the skills, servers and hooks of those. `plugins` is a known feature since
/// 0.150.0 at least.
pub(in crate::infrastructure) const APP_SERVER: [&str; 3] = ["app-server", "--disable", "plugins"];
