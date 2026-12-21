//! The real adapters an [`Engine`](crate::application::engine::Engine) is built with:
//! the session-keeping provider backends, `git status`, the JSON-lines turn log, the idle
//! timeout from the environment and the MCP config file.

use std::sync::Arc;

use kael_backend::idle_timeout_from_env;
use kael_backend::infrastructure::claude::claude_cli::mcp_config::write_mcp_config;
use kael_providers::infrastructure::backend_factory::session_backend_for;
use kael_session::infrastructure::session_file::DbSessions;
use kael_shared::infrastructure::system_host::SystemHost;
use crate::application::ports::Adapters;

use super::git_status::git_status_short;
use super::turn_log::FileTurnLog;

pub fn real() -> Adapters {
    Adapters {
        mcp_discovery: Box::new(super::mcp_access::discover),
        backend_factory: Box::new(session_backend_for),
        git_status: Box::new(git_status_short),
        turn_log: Arc::new(FileTurnLog),
        idle_timeout: idle_timeout_from_env(),
        write_mcp: Box::new(write_mcp_config),
        host: Arc::new(SystemHost),
        sessions: Arc::new(DbSessions),
        path_facts: Arc::new(kael_approval::infrastructure::path_facts::SystemPathFacts),
        remembered_rules: Arc::new(kael_approval::infrastructure::claude_settings_file::ClaudeSettingsFiles { host: Arc::new(SystemHost) }),
        privacy_audit: Arc::new(super::privacy_audit::FilePrivacyAudit),
        usage_ledger: Arc::new(super::usage_ledger_file::FileUsageLedger),
        liveness: Arc::new(kael_orchestration::infrastructure::process_liveness::ProcLiveness),
    }
}
