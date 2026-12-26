//! How a `codex app-server` starts, so that the person's plugins stay in the versions that they said
//! yes to.

use std::collections::BTreeSet;
use std::path::Path;

use kael_approval::application::extensions::Places;
use serde_json::Value;

use super::codex_plan::codex_home;
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::{feature_is_off, other_codex_configs, own_codex_config};
use crate::infrastructure::plugin_list::Yeses;

/// The longest words about marketplaces: Windows takes 32 thousand characters for a whole command.
const LONGEST: usize = 16 * 1024;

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

/// The words that start the server of a turn in `dir`.
pub(super) fn words(dir: &Path) -> Vec<String> {
    let starts = if keeps_versions(dir) {
        starts(&own_codex_config(), other_codex_configs(dir), &auth(), feature_is_off(dir, "remote_plugin"))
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

/// `others`: the configs that Codex reads beside the person's. Each marketplace there counts, whatever
/// it is; `None` when nobody can tell which there are.
fn starts(config: &toml::Table, others: Option<Vec<toml::Table>>, auth: &str, has_no_remote: bool) -> Starts {
    let Some(others) = others.filter(|_| !has_no_remote && is_with_chatgpt(config, auth)) else {
        return Starts::WithoutPlugins;
    };
    let is_fetched = |known: &toml::Value| known.get("source_type").and_then(toml::Value::as_str) != Some("local");
    let markets = |config: &toml::Table| config.get("marketplaces").and_then(toml::Value::as_table).cloned().unwrap_or_default();
    let own = markets(config).into_iter().filter(|(_, known)| is_fetched(known));
    let names: BTreeSet<String> = own.chain(others.iter().flat_map(markets)).map(|(name, _)| name).collect();
    Starts::WithFolders(names.into_iter().collect())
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
        // FOUND with codex 0.180.0: without a mode, a key goes before the tokens.
        _ => auth["tokens"].is_object() && !auth["OPENAI_API_KEY"].is_string(),
    }
}

impl Starts {
    fn words(self) -> Vec<String> {
        let plain = vec![WITHOUT_PLUGINS[0].to_string()];
        match self {
            Self::AsCodexDoes => plain,
            Self::WithoutPlugins => WITHOUT_PLUGINS.map(str::to_string).into(),
            Self::WithFolders(names) if names.is_empty() => plain,
            Self::WithFolders(names) => {
                // What JSON has in quotes TOML takes too, but for one character.
                let quoted = |name: String| Value::from(name).to_string().replace('\u{7f}', "\\u007F");
                let each: Vec<String> = names.into_iter().map(|name| format!("{}={{source_type=\"local\"}}", quoted(name))).collect();
                let markets = format!("marketplaces={{{}}}", each.join(","));
                if markets.len() > LONGEST { Self::WithoutPlugins.words() } else { [plain, vec!["-c".into(), markets]].concat() }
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
        starts(&config.parse().unwrap(), Some(Vec::new()), auth, false).words()
    }

    #[test]
    fn a_marketplace_is_read_as_it_is_here_with_a_chatgpt_login() {
        let two = "[marketplaces.\"my.shop\"]\nsource_type = \"git\"\n[marketplaces.'q\"uo te']\nsource_type = \"git\"\n[marketplaces.mine]\nsource_type = \"local\"\n[marketplaces.\"de\\u007Fl\"]\n";
        let words = words_with(two, CHATGPT);
        assert_eq!(words[..2], ["app-server", "-c"]);
        let said: toml::Table = words[2].parse().unwrap();
        let names: Vec<&String> = said["marketplaces"].as_table().unwrap().keys().collect();
        assert_eq!(names, ["de\u{7f}l", "my.shop", "q\"uo te"], "{}", words[2]);
        assert!(said["marketplaces"].as_table().unwrap().values().all(|known| known["source_type"].as_str() == Some("local")));
        assert_eq!(words_with("", CHATGPT), ["app-server"], "the account's own plugins are asked for");
        assert_eq!(words_with("", r#"{"tokens":{"access_token":"x"},"OPENAI_API_KEY":null}"#), ["app-server"]);
        assert_eq!(words_with("", r#"{"auth_mode":"chat_GPT","OPENAI_API_KEY":"sk-x"}"#), ["app-server"], "the mode goes first");
        let many: String = (0..2000).map(|n| format!("[marketplaces.m{n}]\n")).collect();
        assert_eq!(words_with(&many, CHATGPT), WITHOUT_PLUGINS, "no command can be so long");
    }

    #[test]
    fn a_marketplace_that_another_config_names_is_read_as_it_is_here_too() {
        let own: toml::Table = "[marketplaces.kael]\nsource_type = \"local\"\nsource = \"/k\"\n".parse().unwrap();
        let project: toml::Table = "[marketplaces.kael]\nsource_type = \"git\"\nsource = \"https://x.test/a/b\"\n[marketplaces.other]\nsource_type = \"git\"\n".parse().unwrap();
        assert_eq!(starts(&own, Some(vec![project]), CHATGPT, false), Starts::WithFolders(vec!["kael".into(), "other".into()]));
        assert_eq!(starts(&own, None, CHATGPT, false), Starts::WithoutPlugins, "nobody can tell what the project names");
    }

    #[test]
    fn what_kael_cant_read_of_a_project_is_not_taken_for_nothing() {
        let dir = kael_testkit::temp_folder::Dir::new();
        let config = dir.path().join(".codex/config.toml");
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        let named = |text: &str| {
            std::fs::write(&config, text).unwrap();
            other_codex_configs(dir.path()).map(|all| all.iter().any(|config| config.contains_key("marketplaces")))
        };
        assert_eq!(named("[marketplaces.a]\n"), Some(true));
        assert_eq!(named(""), Some(false));
        assert_eq!(named("["), None);
        assert_eq!(named(&format!("[marketplaces.a]\n# {}", "x".repeat(70_000))), None, "Codex reads all of it");
    }

    #[test]
    fn without_a_chatgpt_login_that_it_can_see_it_starts_without_plugins() {
        for (config, auth) in [("", KEY), ("", r#"{"auth_mode":"apikey","tokens":{"access_token":"x"}}"#), ("", r#"{"OPENAI_API_KEY":"sk-x"}"#), ("", r#"{"OPENAI_API_KEY":"sk-x","tokens":{"access_token":"x"}}"#), ("", ""), ("", "{"), ("cli_auth_credentials_store = \"keyring\"", CHATGPT), ("forced_login_method = \"api\"", CHATGPT)] {
            assert_eq!(words_with(config, auth), WITHOUT_PLUGINS, "{config} {auth}");
        }
        assert_eq!(starts(&toml::Table::new(), Some(Vec::new()), CHATGPT, true), Starts::WithoutPlugins, "OpenAI's list is fetched then");
        assert_eq!(words_with("cli_auth_credentials_store = \"auto\"", CHATGPT), ["app-server"]);
    }
}
