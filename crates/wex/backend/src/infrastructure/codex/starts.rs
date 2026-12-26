//! How a `codex app-server` starts, so that the person's plugins stay in the versions that they said
//! yes to.

use std::path::Path;

use kael_approval::application::extensions::Places;
use serde_json::Value;

use super::codex_plan::codex_home;
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::{feature_is_off, own_codex_config};
use crate::infrastructure::plugin_list::Yeses;

/// What starts a server without plugins. A thread that is to have them says so in its config.
pub(in crate::infrastructure) const WITHOUT_PLUGINS: [&str; 3] = ["app-server", "--disable", "plugins"];

/// How the server of a turn starts.
///
/// VERIFIED against codex 0.180.0 (2026-12-26): a server that starts with plugins on gets each
/// marketplace anew that is a repository, and OpenAI's list for whoever isn't signed in with ChatGPT,
/// and puts the new versions in place of the installed ones. One that starts with them off leaves the
/// versions as they are, and its threads have the skills, servers and hooks of those, but for the
/// plugins that OpenAI keeps in a ChatGPT account: it never asks for these. A marketplace that is
/// `local` there is not fetched, and its plugins work. The same with 0.167.0 and 0.175.0, but 0.150.0
/// takes no `local` from there. `plugins` is a known feature since 0.150.0 at least.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Starts {
    /// No plugin of Codex's has a yes in Kael, so there is no version to keep.
    AsCodexDoes,
    /// With each of these marketplaces as if it were a folder here.
    WithFolders(Vec<String>),
    WithoutPlugins,
}

/// Whether Kael keeps the versions of any plugin of Codex's, in any project.
pub(super) fn keeps_versions(dir: &Path) -> bool {
    Yeses::any_was_given(Places::from_env(dir).user.as_deref(), Provider::Codex)
}

/// `name` as a key of a table in the words for Codex.
pub(in crate::infrastructure) fn quoted(name: &str) -> String {
    let plain = |c: char| if c.is_ascii_alphanumeric() || "@-_. ".contains(c) { c.to_string() } else { format!("\\U{:08X}", u32::from(c)) };
    format!("\"{}\"", name.chars().map(plain).collect::<String>())
}

/// The words that start the server of a turn in `dir`.
pub(super) fn words(dir: &Path) -> Vec<String> {
    let starts = if keeps_versions(dir) {
        starts(&own_codex_config(), &auth(), feature_is_off(dir, "remote_plugin"))
    } else {
        Starts::AsCodexDoes
    };
    starts.words()
}

fn auth() -> String {
    codex_home().and_then(|home| std::fs::read_to_string(home.join("auth.json")).ok()).unwrap_or_default()
}

/// Whether Codex takes OpenAI's plugins from the person's ChatGPT account, so far as its files tell.
pub(in crate::infrastructure) fn has_an_account() -> bool {
    is_with_chatgpt(&own_codex_config(), &auth())
}

fn starts(config: &toml::Table, auth: &str, has_no_remote: bool) -> Starts {
    if has_no_remote || !is_with_chatgpt(config, auth) {
        return Starts::WithoutPlugins;
    }
    let is_fetched = |known: &toml::Value| known.get("source_type").and_then(toml::Value::as_str) != Some("local");
    let markets = config.get("marketplaces").and_then(toml::Value::as_table).into_iter().flatten();
    Starts::WithFolders(markets.filter(|(_, known)| is_fetched(known)).map(|(name, _)| name.clone()).collect())
}

/// Whether Codex is signed in with ChatGPT; no where nobody can tell from its files.
/// FOUND with codex 0.180.0 (2026-12-26, `account/read`): with a login in the system's keyring, or with
/// only a key allowed, what `auth.json` says counts for nothing.
fn is_with_chatgpt(config: &toml::Table, auth: &str) -> bool {
    let says = |key: &str, value: &str| config.get(key).and_then(toml::Value::as_str) == Some(value);
    if says("cli_auth_credentials_store", "keyring") || says("forced_login_method", "api") {
        return false;
    }
    let auth: Value = serde_json::from_str(auth).unwrap_or_default();
    match auth["auth_mode"].as_str().map(|mode| mode.to_ascii_lowercase().replace('_', "")).as_deref() {
        Some("apikey") => false,
        Some("chatgpt") => true,
        _ => auth["tokens"].is_object(),
    }
}

impl Starts {
    /// A name can have a dot in it, so that it has to stand in quotes in a table.
    fn words(self) -> Vec<String> {
        let plain = vec![WITHOUT_PLUGINS[0].to_string()];
        match self {
            Self::AsCodexDoes => plain,
            Self::WithoutPlugins => WITHOUT_PLUGINS.map(str::to_string).into(),
            Self::WithFolders(names) if names.is_empty() => plain,
            Self::WithFolders(names) => {
                let each: Vec<String> = names.into_iter().map(|name| format!("{}={{source_type=\"local\"}}", quoted(&name))).collect();
                [plain, vec!["-c".into(), format!("marketplaces={{{}}}", each.join(","))]].concat()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHATGPT: &str = r#"{"auth_mode":"chatgpt","tokens":{"access_token":"x"}}"#;
    const KEY: &str = r#"{"auth_mode":"apikey","OPENAI_API_KEY":"sk-x"}"#;

    fn words_with(config: &str, auth: &str) -> Vec<String> {
        starts(&config.parse().unwrap(), auth, false).words()
    }

    #[test]
    fn a_marketplace_is_read_as_it_is_here_with_a_chatgpt_login() {
        let two = "[marketplaces.\"my.shop\"]\nsource_type = \"git\"\n[marketplaces.'q\"uo te']\nsource_type = \"git\"\n[marketplaces.mine]\nsource_type = \"local\"\n";
        let words = words_with(two, CHATGPT);
        assert_eq!(words[..2], ["app-server", "-c"]);
        let said: toml::Table = words[2].parse().unwrap();
        let names: Vec<&String> = said["marketplaces"].as_table().unwrap().keys().collect();
        assert_eq!(names, ["my.shop", "q\"uo te"], "{}", words[2]);
        assert!(said["marketplaces"].as_table().unwrap().values().all(|known| known["source_type"].as_str() == Some("local")));
        assert_eq!(words_with("", CHATGPT), ["app-server"], "the account's own plugins are asked for");
        assert_eq!(words_with("", r#"{"tokens":{"access_token":"x"},"OPENAI_API_KEY":null}"#), ["app-server"]);
    }

    #[test]
    fn without_a_chatgpt_login_that_it_can_see_it_starts_without_plugins() {
        for (config, auth) in [("", KEY), ("", r#"{"OPENAI_API_KEY":"sk-x"}"#), ("", ""), ("", "{"), ("cli_auth_credentials_store = \"keyring\"", CHATGPT), ("forced_login_method = \"api\"", CHATGPT)] {
            assert_eq!(words_with(config, auth), WITHOUT_PLUGINS, "{config} {auth}");
        }
        assert_eq!(starts(&toml::Table::new(), CHATGPT, true), Starts::WithoutPlugins, "OpenAI's list is fetched then");
        assert_eq!(words_with("cli_auth_credentials_store = \"auto\"", CHATGPT), ["app-server"]);
    }
}
