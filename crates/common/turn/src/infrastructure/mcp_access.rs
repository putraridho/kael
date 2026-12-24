//! Translate provider MCP configuration into routing facts.

use std::path::Path;

use crate::domain::mcp_access::McpAccess;
use kael_backend::infrastructure::mcp_discovery::{discover as discover_rows, McpScope};
use kael_backend::infrastructure::mcp_project_servers::{self, Approval, ProjectFile};
use kael_shared::ProviderId;

/// The providers that read a scope's servers.
pub fn readers(scope: McpScope) -> &'static [ProviderId] {
    match scope {
        McpScope::Claude | McpScope::Project => &[ProviderId::Claude, ProviderId::DeepSeek],
        McpScope::Codex => &[ProviderId::Codex],
        McpScope::Gemini => &[ProviderId::Gemini],
        McpScope::Orchestrate => &[],
    }
}

/// Every server configured for `dir`, with the providers that can use it. A project's server
/// the person has not said yes to is not there for anyone.
pub fn discover(dir: &Path) -> Vec<McpAccess> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let mut servers: Vec<McpAccess> = Vec::new();
    let project = mcp_project_servers::read(dir, &[]);
    let approved = |name: &str| project.of(ProjectFile::Shared).any(|s| s.name == name && s.approval == Approval::Approved);
    for row in discover_rows(dir, home.as_deref(), false).into_iter().filter(|r| r.scope != McpScope::Project || approved(&r.name)) {
        let providers = readers(row.scope);
        match servers.iter_mut().find(|s| s.name == row.name) {
            Some(server) => {
                let new: Vec<ProviderId> = providers.iter().copied().filter(|p| !server.providers.contains(p)).collect();
                server.providers.extend(new);
            }
            None => servers.push(McpAccess { name: row.name, providers: providers.to_vec() }),
        }
    }
    servers
}
