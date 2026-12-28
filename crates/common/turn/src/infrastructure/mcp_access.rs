//! Translate provider MCP configuration into routing facts.

use std::path::Path;

use crate::domain::mcp_access::{McpAccess, Prompt};
use kael_backend::infrastructure::mcp_list::{self, Held, Listed, Place, Provider};
use kael_backend::infrastructure::mcp_project_servers;
use kael_backend::infrastructure::mcp_server::McpHealth;
use kael_shared::ProviderId;

/// Every server configured for `dir`, with the providers that can use it. One that is off, that
/// another takes the place of, or that waits for the person's yes is not there for that provider.
/// Those of plugins count only where the `prompt` asks for one: plugins bring many, called after what
/// people write about. To know which may count takes a look at all files of some, and into git, so
/// they are read only then.
pub fn discover(dir: &Path, prompt: &str) -> Vec<McpAccess> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let project = mcp_project_servers::read(dir, &[]);
    let prompt = Prompt::of(prompt);
    let is_asked_for = |name: &str| prompt.asks_for(name);
    let mut read = if mcp_list::a_plugin_brings(dir, is_asked_for) { mcp_list::read(dir, home.as_deref(), &project, false) } else { mcp_list::read_without_plugins(dir, home.as_deref(), &project) };
    read.servers.retain(|listed| listed.place != Place::Plugin || is_asked_for(listed.own_name()));
    access(&read.servers)
}

/// The providers that read what `provider` has in its settings.
pub fn readers(provider: Provider) -> &'static [ProviderId] {
    match provider {
        Provider::Claude => &[ProviderId::Claude, ProviderId::DeepSeek, ProviderId::OpenCodeGo],
        Provider::Codex => &[ProviderId::Codex],
        Provider::Antigravity => &[ProviderId::Gemini],
        Provider::Grok => &[ProviderId::Grok],
    }
}

/// Grok goes without a project's own server until the folder is trusted in Grok, which Kael can't
/// see. So it only counts where no other provider has the server. A plugin's server isn't the
/// person's only because it has the same name.
fn access(list: &[Listed]) -> Vec<McpAccess> {
    let works = |held: &&Held| held.hidden.is_none() && !matches!(held.health, McpHealth::Disabled | McpHealth::NeedsApproval);
    let unsure = |listed: &Listed, held: &Held| listed.place == Place::Project && held.provider == Provider::Grok;
    let mut servers: Vec<McpAccess> = Vec::new();
    for sure in [true, false] {
        for listed in list {
            let held = listed.held.iter().filter(works).filter(|held| unsure(listed, held) != sure);
            let providers: Vec<ProviderId> = held.flat_map(|held| readers(held.provider)).copied().collect();
            let name = listed.own_name();
            if listed.place == Place::Plugin && list.iter().any(|own| own.place != Place::Plugin && own.name == name && own.target() != listed.target()) {
                continue;
            }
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
    use mcp_list::Brought;

    #[test]
    fn each_provider_counts_where_it_can_use_the_server() {
        let held = |provider, health, hidden| Held { provider, file: None, target: String::new(), remote: false, health, values: Vec::new(), hidden };
        let on = |provider| held(provider, McpHealth::Unknown, None);
        let listed = |name: &str, place, held| Listed { name: name.into(), place, held, brought: name.strip_prefix("plugin:").and_then(|of| of.split_once(':')).filter(|_| place == Place::Plugin).map(|(plugin, server)| Brought { plugin: plugin.into(), server: server.into() }) };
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

    #[test]
    fn a_plugins_server_of_the_same_name_is_not_the_persons() {
        let held = |provider, target: &str| Held { provider, file: None, target: target.into(), remote: false, health: McpHealth::Unknown, values: Vec::new(), hidden: None };
        let listed = |name: &str, place, held| Listed { name: name.into(), place, held: vec![held], brought: name.strip_prefix("plugin:").and_then(|of| of.split_once(':')).filter(|_| place == Place::Plugin).map(|(plugin, server)| Brought { plugin: plugin.into(), server: server.into() }) };
        let found = |theirs| access(&[listed("mine", Place::Everywhere, held(Provider::Claude, "a")), listed("plugin:kit:mine", Place::Plugin, held(Provider::Grok, theirs))]);
        assert!(!found("b")[0].providers.contains(&ProviderId::Grok));
        assert!(found("a")[0].providers.contains(&ProviderId::Grok), "the same server");
    }

    /// Set in the child run of [`a_prompt_that_asks_for_a_plugins_server_finds_who_has_it`].
    const CHILD: &str = "JEV_TEST_MCP_ACCESS_IN";

    #[test]
    fn a_prompt_that_asks_for_a_plugins_server_finds_who_has_it() {
        if let Some(dir) = std::env::var_os(CHILD) {
            let found = |prompt| discover(Path::new(&dir), prompt).into_iter().map(|server| format!("{} {:?}", server.name, server.providers)).collect::<Vec<_>>();
            assert_eq!(found("use maps to find it"), ["mine [Codex]", "maps [Codex]"]);
            assert_eq!(found("draw the maps with care"), ["mine [Codex]"], "it only speaks of them");
            assert_eq!(found("use waits for it"), ["mine [Codex]"], "its plugin waits for a yes");
            return;
        }
        let home = kael_testkit::temp_folder::Dir::new();
        let write = |path: &str, text: &str| {
            let at = home.path().join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        };
        write(".codex/config.toml", "[mcp_servers.mine]\ncommand = 'x'\n[plugins.\"kit@m\"]\nenabled = true\n");
        write("project/.codex/config.toml", "[plugins.\"asked@m\"]\nenabled = true\n");
        for (name, server) in [("kit", "maps"), ("asked", "waits")] {
            write(&format!(".codex/plugins/cache/m/{name}/1/.codex-plugin/plugin.json"), &format!(r#"{{"name":"{name}"}}"#));
            write(&format!(".codex/plugins/cache/m/{name}/1/.mcp.json"), &format!(r#"{{"{server}":{{"command":"x"}},"beside":{{"command":"y"}}}}"#));
        }
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "infrastructure::mcp_access::tests::a_prompt_that_asks_for_a_plugins_server_finds_who_has_it", "--test-threads=1"])
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", home.path())
            .env(CHILD, home.path().join("project"))
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}\n{}", String::from_utf8_lossy(&out.stderr));
    }
}
