//! Translate provider MCP configuration into routing facts.

use std::path::Path;

use crate::domain::mcp_access::McpAccess;
use kael_backend::infrastructure::mcp_list::{self, of_a_plugin, Held, Listed, Place, Provider};
use kael_backend::infrastructure::mcp_project_servers;
use kael_backend::infrastructure::mcp_server::McpHealth;
use kael_shared::ProviderId;

/// Every server configured for `dir`, with the providers that can use it. One that is off, that
/// another takes the place of, or that waits for the person's yes is not there for that provider.
/// Those of plugins are read only where the `prompt` names one: to know which may count takes a look
/// at all files of some, and into git.
pub fn discover(dir: &Path, prompt: &str) -> Vec<McpAccess> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let project = mcp_project_servers::read(dir, &[]);
    let is_named = |name: &str| McpAccess { name: name.into(), providers: Vec::new() }.mentioned(prompt);
    let read = if mcp_list::a_plugin_brings(dir, is_named) { mcp_list::read(dir, home.as_deref(), &project, false) } else { mcp_list::read_without_plugins(dir, home.as_deref(), &project) };
    access(&read.servers)
}

/// The providers that read what `provider` has in its settings.
fn readers(provider: Provider) -> &'static [ProviderId] {
    match provider {
        Provider::Claude => &[ProviderId::Claude, ProviderId::DeepSeek, ProviderId::OpenCodeGo],
        Provider::Codex => &[ProviderId::Codex],
        Provider::Antigravity => &[ProviderId::Gemini],
        Provider::Grok => &[ProviderId::Grok],
    }
}

/// Grok goes without a project's own server until the folder is trusted in Grok, which Kael can't
/// see. So it only counts where no other provider has the server.
fn access(list: &[Listed]) -> Vec<McpAccess> {
    let works = |held: &&Held| held.hidden.is_none() && !matches!(held.health, McpHealth::Disabled | McpHealth::NeedsApproval);
    let unsure = |listed: &Listed, held: &Held| listed.place == Place::Project && held.provider == Provider::Grok;
    let mut servers: Vec<McpAccess> = Vec::new();
    for sure in [true, false] {
        for listed in list {
            let held = listed.held.iter().filter(works).filter(|held| unsure(listed, held) != sure);
            let providers: Vec<ProviderId> = held.flat_map(|held| readers(held.provider)).copied().collect();
            let name = if listed.place == Place::Plugin { of_a_plugin(&listed.name).map_or(listed.name.as_str(), |(_, server)| server) } else { &listed.name };
            match servers.iter_mut().find(|server| server.name == name) {
                Some(server) if sure => {
                    let new: Vec<ProviderId> = providers.into_iter().filter(|p| !server.providers.contains(p)).collect();
                    server.providers.extend(new);
                }
                None if !providers.is_empty() => servers.push(McpAccess { name: name.into(), providers }),
                _ => {}
            }
        }
    }
    servers
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_provider_counts_where_it_can_use_the_server() {
        let held = |provider, health, hidden| Held { provider, file: None, target: String::new(), remote: false, health, values: Vec::new(), hidden };
        let on = |provider| held(provider, McpHealth::Unknown, None);
        let listed = |name: &str, place, held| Listed { name: name.into(), place, held };
        let found = access(&[
            listed("linear", Place::Everywhere, vec![on(Provider::Claude), on(Provider::Grok), held(Provider::Codex, McpHealth::Disabled, None)]),
            listed("docs", Place::Project, vec![held(Provider::Claude, McpHealth::NeedsApproval, None), on(Provider::Grok)]),
            listed("both", Place::Project, vec![on(Provider::Codex), on(Provider::Grok)]),
            listed("both", Place::Everywhere, vec![held(Provider::Claude, McpHealth::Checking, Some("another runs")), on(Provider::Antigravity)]),
            listed("off", Place::Everywhere, vec![held(Provider::Grok, McpHealth::Disabled, None)]),
            listed("plugin:kit:maps", Place::Plugin, vec![held(Provider::Claude, McpHealth::Checking, Some("its plugin is off")), on(Provider::Codex)]),
            listed("plugin:other:linear", Place::Plugin, vec![on(Provider::Codex)]),
        ]);
        let expect = [
            ("linear", vec![ProviderId::Claude, ProviderId::DeepSeek, ProviderId::OpenCodeGo, ProviderId::Grok, ProviderId::Codex]),
            ("both", vec![ProviderId::Codex, ProviderId::Gemini]),
            ("maps", vec![ProviderId::Codex]),
            ("docs", vec![ProviderId::Grok]),
        ];
        assert_eq!(found, expect.map(|(name, providers)| McpAccess { name: name.into(), providers }));
    }
}
