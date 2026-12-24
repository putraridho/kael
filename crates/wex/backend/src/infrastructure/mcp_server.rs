//! One MCP server as the person thinks of it: a name, configured under one or more
//! providers, each of which can see it in its own state. [`mcp_discovery`] finds one row
//! per provider config; [`group`] folds those rows into servers.
//!
//! [`mcp_discovery`]: super::mcp_discovery

use super::mcp_discovery::{McpOrigin, McpRow, McpScope, McpTransport};

/// How one provider sees a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpHealth {
    /// The check has not answered yet.
    Checking,
    /// The provider connected to it.
    Connected,
    /// It needs an OAuth sign-in (`<provider> mcp login <name>`).
    NeedsLogin,
    /// A project's server that no turn gets until the person says yes (`/mcp approve`).
    NeedsApproval,
    /// The provider could not use it; the reason, as the provider said it.
    Failed(String),
    /// Configured but switched off in the provider's config.
    Disabled,
    /// Nothing checks this provider's servers (gemini, the project file, orchestrate).
    Unknown,
}

impl McpHealth {
    /// Which state wins when providers disagree: the one that needs the person most.
    pub(super) fn urgency(&self) -> u8 {
        match self {
            Self::NeedsLogin => 7,
            Self::NeedsApproval => 6,
            Self::Failed(_) => 5,
            Self::Checking => 4,
            Self::Connected => 3,
            Self::Disabled => 2,
            Self::Unknown => 1,
        }
    }

    /// A short word for the state, as shown in lists.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Checking => "checking",
            Self::Connected => "connected",
            Self::NeedsLogin => "needs login",
            Self::NeedsApproval => "needs approval",
            Self::Failed(_) => "failed",
            Self::Disabled => "disabled",
            Self::Unknown => "not checked",
        }
    }
}

/// One provider's view of a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpPresence {
    pub scope: McpScope,
    pub health: McpHealth,
}

/// A server, with every provider it is configured under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServer {
    pub name: String,
    /// From the first provider config that names it.
    pub transport: McpTransport,
    pub target: String,
    /// Who manages it: a config file, a Claude plugin or a claude.ai connector.
    pub origin: McpOrigin,
    /// In discovery order; one entry per provider.
    pub presences: Vec<McpPresence>,
}

impl McpServer {
    /// The state to show for the server as a whole: the most urgent of its providers'.
    pub fn health(&self) -> &McpHealth {
        self.presences.iter().map(|p| &p.health).max_by_key(|h| h.urgency()).unwrap_or(&McpHealth::Unknown)
    }

    /// The providers that can sign in to this server with `<provider> mcp login`, the ones
    /// that say it needs a sign-in first. A claude.ai connector signs in on claude.ai.
    pub fn login_scopes(&self) -> Vec<McpScope> {
        if self.transport == McpTransport::Stdio || self.origin == McpOrigin::Connector {
            return Vec::new();
        }
        let mut able: Vec<&McpPresence> = self.presences.iter().filter(|p| matches!(p.scope, McpScope::Claude | McpScope::Codex)).collect();
        able.sort_by_key(|p| p.health != McpHealth::NeedsLogin);
        able.into_iter().map(|p| p.scope).collect()
    }

    /// The places it can be removed from here. A plugin's or connector's server is turned off
    /// where it comes from, and the built-in one with `/orchestrate off`.
    pub fn removable_scopes(&self) -> Vec<McpScope> {
        if self.origin != McpOrigin::Config {
            return Vec::new();
        }
        self.presences.iter().map(|p| p.scope).filter(|s| matches!(s, McpScope::Project | McpScope::Claude | McpScope::Codex)).collect()
    }

    /// Set what `scope` reports for this server; a scope it is not configured under is ignored.
    pub fn set_health(&mut self, scope: McpScope, health: McpHealth) {
        if let Some(p) = self.presences.iter_mut().find(|p| p.scope == scope) {
            p.health = health;
        }
    }
}

/// Fold per-provider rows into servers, in the order each name first appears. Claude,
/// Codex and project servers start as [`McpHealth::Checking`] (a check will answer), the
/// rest as [`McpHealth::Unknown`].
pub fn group(rows: &[McpRow]) -> Vec<McpServer> {
    let mut servers: Vec<McpServer> = Vec::new();
    for row in rows {
        let health = match row.scope {
            _ if row.disabled => McpHealth::Disabled,
            McpScope::Claude | McpScope::Codex | McpScope::Project => McpHealth::Checking,
            McpScope::Gemini | McpScope::Orchestrate => McpHealth::Unknown,
        };
        let presence = McpPresence { scope: row.scope, health };
        match servers.iter_mut().find(|s| s.name == row.name) {
            Some(s) if !s.presences.iter().any(|p| p.scope == row.scope) => s.presences.push(presence),
            Some(_) => {}
            None => servers.push(McpServer { name: row.name.clone(), transport: row.transport, target: row.target.clone(), origin: row.origin, presences: vec![presence] }),
        }
    }
    servers
}

/// After a check, the claude.ai connectors Claude did not list: Claude's config remembers every
/// connector ever connected, and one removed since stays there. Each is left out, unless Claude
/// said nothing of any server, as in a folder it does not trust.
pub fn without_unlisted_connectors(servers: Vec<McpServer>) -> Vec<McpServer> {
    let of_claude = |s: &McpServer| s.presences.iter().any(|p| p.scope == McpScope::Claude && p.health != McpHealth::Unknown);
    if !servers.iter().any(of_claude) {
        return servers;
    }
    servers.into_iter().filter(|s| !(s.origin == McpOrigin::Connector && *s.health() == McpHealth::Unknown)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str, scope: McpScope, transport: McpTransport) -> McpRow {
        McpRow::new(name, scope, transport, format!("https://{name}.example/mcp"))
    }

    #[test]
    fn plugins_and_connectors_are_changed_where_they_come_from() {
        let connector = McpRow { origin: McpOrigin::Connector, ..row("claude.ai Gmail", McpScope::Claude, McpTransport::Http) };
        let plugin = McpRow { origin: McpOrigin::Plugin, ..row("plugin:p:s", McpScope::Claude, McpTransport::Http) };
        let servers = group(&[connector, plugin, row("mine", McpScope::Project, McpTransport::Http)]);
        assert!(servers[0].login_scopes().is_empty() && servers[0].removable_scopes().is_empty(), "a connector");
        assert_eq!(servers[1].login_scopes(), vec![McpScope::Claude], "a plugin's HTTP server signs in through Claude");
        assert!(servers[1].removable_scopes().is_empty(), "but is turned off with its plugin");
        assert_eq!(servers[2].removable_scopes(), vec![McpScope::Project]);
    }

    #[test]
    fn sign_in_goes_first_to_the_provider_that_asks_for_it() {
        let mut s = group(&[row("luna", McpScope::Claude, McpTransport::Http), row("luna", McpScope::Codex, McpTransport::Http)]).remove(0);
        s.set_health(McpScope::Claude, McpHealth::Connected);
        s.set_health(McpScope::Codex, McpHealth::NeedsLogin);
        assert_eq!(s.login_scopes(), vec![McpScope::Codex, McpScope::Claude]);
    }

    #[test]
    fn a_disabled_server_starts_disabled_and_unlisted_connectors_go_after_a_check() {
        let off = McpRow { disabled: true, ..row("off", McpScope::Gemini, McpTransport::Http) };
        let gone = McpRow { origin: McpOrigin::Connector, ..row("claude.ai Old", McpScope::Claude, McpTransport::Http) };
        let mut servers = group(&[off, gone, row("luna", McpScope::Claude, McpTransport::Http)]);
        assert_eq!(servers[0].health(), &McpHealth::Disabled);
        servers[1].set_health(McpScope::Claude, McpHealth::Unknown);
        let names = |servers: &[McpServer]| -> Vec<String> { without_unlisted_connectors(servers.to_vec()).into_iter().map(|s| s.name).collect() };
        servers[2].set_health(McpScope::Claude, McpHealth::Unknown);
        assert_eq!(names(&servers), ["off", "claude.ai Old", "luna"], "Claude checked nothing");
        servers[2].set_health(McpScope::Claude, McpHealth::Connected);
        assert_eq!(names(&servers), ["off", "luna"]);
    }

    #[test]
    fn rows_of_one_name_become_one_server() {
        let rows = [
            row("luna", McpScope::Claude, McpTransport::Http),
            row("pw", McpScope::Claude, McpTransport::Stdio),
            row("luna", McpScope::Codex, McpTransport::Http),
            row("luna", McpScope::Gemini, McpTransport::Http),
        ];
        let servers = group(&rows);
        assert_eq!(servers.len(), 2);
        assert_eq!(servers[0].name, "luna");
        let scopes: Vec<McpScope> = servers[0].presences.iter().map(|p| p.scope).collect();
        assert_eq!(scopes, vec![McpScope::Claude, McpScope::Codex, McpScope::Gemini]);
        assert_eq!(servers[0].presences[2].health, McpHealth::Unknown);
        assert_eq!(servers[0].login_scopes(), vec![McpScope::Claude, McpScope::Codex]);
        assert!(servers[1].login_scopes().is_empty(), "a stdio server has no login");
    }

    #[test]
    fn the_most_urgent_provider_state_wins() {
        let mut s = group(&[row("luna", McpScope::Claude, McpTransport::Http), row("luna", McpScope::Codex, McpTransport::Http)]).remove(0);
        assert_eq!(s.health(), &McpHealth::Checking);
        s.set_health(McpScope::Claude, McpHealth::Connected);
        s.set_health(McpScope::Codex, McpHealth::NeedsLogin);
        assert_eq!(s.health(), &McpHealth::NeedsLogin);
        s.set_health(McpScope::Codex, McpHealth::Connected);
        assert_eq!(s.health(), &McpHealth::Connected);
        s.set_health(McpScope::Gemini, McpHealth::Failed("x".into()));
        assert_eq!(s.health(), &McpHealth::Connected, "an unconfigured scope is ignored");
    }
}
