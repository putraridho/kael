//! How a `codex app-server` starts, so that the person's plugins stay in the versions that they said
//! yes to.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::Path;

use kael_approval::application::extensions::Places;
use serde_json::Value;

use super::codex_plan::codex_home;
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::{codex_feature_is_off, other_codex_configs, own_codex_config};
use crate::infrastructure::plugin_list::Yeses;

/// The longest words about marketplaces: Windows takes 8 thousand characters for the command of a script,
/// which `codex.cmd` is, and each quote in it counts twice.
const LONGEST: usize = if cfg!(windows) { 3 * 1024 } else { 16 * 1024 };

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
        starts(&own_codex_config(), other_codex_configs(dir), &auth())
    } else {
        Starts::AsCodexDoes
    };
    starts.words()
}

/// The login that Codex keeps, or nothing where another one from the environment goes before it.
/// FOUND with codex 0.180.0 (2026-12-26): OpenAI's list is fetched then, as without a login.
fn auth() -> String {
    that_counts(kept_login(), std::env::var_os("CODEX_ACCESS_TOKEN"))
}

fn that_counts(kept: String, token: Option<OsString>) -> String {
    if token.is_none_or(|token| token.is_empty()) { kept } else { String::new() }
}

fn kept_login() -> String {
    codex_home().and_then(|home| std::fs::read_to_string(home.join("auth.json")).ok()).unwrap_or_default()
}

/// Whether Codex takes OpenAI's plugins from the person's ChatGPT account, so far as its files tell.
pub(in crate::infrastructure) fn has_an_account() -> bool {
    is_with_chatgpt(&own_codex_config(), &auth())
}

/// Which of the person's plugins a turn in `dir` goes without, though Codex by itself would have them, and
/// why.
pub(in crate::infrastructure) fn misses_the_account(dir: &Path) -> Option<&'static str> {
    if keeps_versions(dir) { misses(&own_codex_config(), other_codex_configs(dir), &auth()) } else { None }
}

fn misses(config: &toml::Table, others: Option<Vec<toml::Table>>, auth: &str) -> Option<&'static str> {
    let Some(others) = others else {
        return (!codex_feature_is_off(config, "plugins")).then_some("your plugins, because Kael can't read one of the settings files that Codex reads here");
    };
    let has_none = std::iter::once(config).chain(&others).any(|config| codex_feature_is_off(config, "plugins"));
    match starts(config, Some(others), auth) {
        Starts::WithFolders(_) if has_none => None,
        starts @ Starts::WithFolders(_) if starts.clone().words() == WITHOUT_PLUGINS => Some("the plugins of your ChatGPT account, because the settings files that Codex reads here name too many marketplaces"),
        _ => None,
    }
}

/// `others`: the configs that Codex reads beside the person's. Each marketplace there counts, whatever
/// it is; `None` when nobody can tell which there are.
fn starts(config: &toml::Table, others: Option<Vec<toml::Table>>, auth: &str) -> Starts {
    let has_no_remote = |config: &toml::Table| codex_feature_is_off(config, "remote_plugin");
    let is_as_the_person_says = |others: &Vec<toml::Table>| !others.iter().any(|other| has_no_remote(other) || !keeps_the_login(other, auth));
    let Some(others) = others.filter(|others| !has_no_remote(config) && is_with_chatgpt(config, auth) && is_as_the_person_says(others)) else {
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
/// only a key allowed, what `auth.json` says counts for nothing. Without a mode, a key goes before the
/// tokens.
fn is_with_chatgpt(config: &toml::Table, auth: &str) -> bool {
    if !keeps_the_login(config, auth) {
        return false;
    }
    let auth: Value = serde_json::from_str(auth).unwrap_or_default();
    match auth["auth_mode"].as_str().map(|mode| mode.to_ascii_lowercase().replace('_', "")).as_deref() {
        Some("apikey") => false,
        Some("chatgpt") => true,
        _ => auth["tokens"].is_object() && !auth["OPENAI_API_KEY"].is_string(),
    }
}

/// Whether `config`, the person's or another that Codex reads, lets a ChatGPT login in `auth.json` count.
/// FOUND with codex 0.180.0 (2026-12-26): a trusted project's config can say each of these too, and
/// OpenAI's list is then fetched as without a login.
fn keeps_the_login(config: &toml::Table, auth: &str) -> bool {
    let says = |key: &str, value: &str| config.get(key).and_then(toml::Value::as_str) == Some(value);
    let is_the_account = |forced: &toml::Value| {
        let auth: Value = serde_json::from_str(auth).unwrap_or_default();
        let is_it = |id: &toml::Value| id.as_str().is_some() && id.as_str() == auth["tokens"]["account_id"].as_str();
        forced.as_array().map_or_else(|| is_it(forced), |ids| ids.iter().any(is_it))
    };
    let store = ["keyring", "ephemeral"].iter().any(|store| says("cli_auth_credentials_store", store));
    !store && !says("forced_login_method", "api") && config.get("forced_chatgpt_workspace_id").is_none_or(is_the_account)
}

impl Starts {
    fn words(self) -> Vec<String> {
        let plain = vec![WITHOUT_PLUGINS[0].to_string()];
        match self {
            Self::AsCodexDoes => plain,
            Self::WithoutPlugins => WITHOUT_PLUGINS.map(str::to_string).into(),
            Self::WithFolders(names) if names.is_empty() => plain,
            Self::WithFolders(names) => {
                let each: Vec<String> = names.into_iter().map(|name| format!("{}={{source_type=\"local\"}}", quoted(&name))).collect();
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
        starts(&config.parse().unwrap(), Some(Vec::new()), auth).words()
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
        assert_eq!(starts(&own, Some(vec![project]), CHATGPT), Starts::WithFolders(vec!["kael".into(), "other".into()]));
        assert_eq!(starts(&own, None, CHATGPT), Starts::WithoutPlugins, "nobody can tell what the project names");
    }

    #[test]
    fn a_login_from_the_environment_goes_before_the_one_that_codex_keeps() {
        let words = |token: Option<&str>| words_with("", &that_counts(CHATGPT.into(), token.map(OsString::from)));
        assert_eq!((words(None), words(Some(""))), (vec!["app-server".into()], vec!["app-server".into()]));
        assert_eq!(words(Some("at-x")), WITHOUT_PLUGINS);
    }

    #[test]
    fn that_the_accounts_plugins_are_missing_is_told_where_only_kael_leaves_them_out() {
        let table = |text: &str| text.parse::<toml::Table>().unwrap();
        let many = table(&(0..2000).map(|n| format!("[marketplaces.m{n}]\n")).collect::<String>());
        let of = |config: &str, others: Option<Vec<toml::Table>>, auth: &str| misses(&table(config), others, auth);
        for auth in [CHATGPT, KEY] {
            assert_eq!(of("", None, auth), Some("your plugins, because Kael can't read one of the settings files that Codex reads here"));
        }
        assert_eq!(of("", Some(vec![many.clone()]), CHATGPT), Some("the plugins of your ChatGPT account, because the settings files that Codex reads here name too many marketplaces"));
        let no_remote = "[features]\nremote_plugin = false\n";
        for none in [of("", Some(Vec::new()), CHATGPT), of("", Some(vec![many.clone()]), ""), of(no_remote, Some(Vec::new()), CHATGPT), of("[features]\nplugins = false\n", None, CHATGPT), of("", Some(vec![many, table(no_remote)]), CHATGPT)] {
            assert_eq!(none, None, "Codex by itself has them in none of these, or Kael keeps them");
        }
    }

    #[test]
    fn without_a_chatgpt_login_that_it_can_see_it_starts_without_plugins() {
        for (config, auth) in [("", KEY), ("", r#"{"auth_mode":"apikey","tokens":{"access_token":"x"}}"#), ("", r#"{"OPENAI_API_KEY":"sk-x"}"#), ("", r#"{"OPENAI_API_KEY":"sk-x","tokens":{"access_token":"x"}}"#), ("", ""), ("", "{"), ("cli_auth_credentials_store = \"keyring\"", CHATGPT), ("forced_login_method = \"api\"", CHATGPT)] {
            assert_eq!(words_with(config, auth), WITHOUT_PLUGINS, "{config} {auth}");
        }
        let no_remote = "[features]\nremote_plugin = false\n";
        assert_eq!(words_with(no_remote, CHATGPT), WITHOUT_PLUGINS, "OpenAI's list is fetched then");
        assert_eq!(starts(&toml::Table::new(), Some(vec![no_remote.parse().unwrap()]), CHATGPT), Starts::WithoutPlugins, "also where another config says so");
        assert_eq!(words_with("cli_auth_credentials_store = \"auto\"", CHATGPT), ["app-server"]);
        let account = r#"{"auth_mode":"chatgpt","tokens":{"access_token":"x","account_id":"acc"}}"#;
        let beside = |other: &str| starts(&toml::Table::new(), Some(vec![other.parse().unwrap()]), account).words();
        for other in ["cli_auth_credentials_store = \"keyring\"", "cli_auth_credentials_store = \"ephemeral\"", "forced_login_method = \"api\"", "forced_chatgpt_workspace_id = \"other\""] {
            assert_eq!(beside(other), WITHOUT_PLUGINS, "a project or this computer says {other}");
        }
        assert_eq!(beside("forced_chatgpt_workspace_id = [\"other\", \"acc\"]"), ["app-server"]);
    }
}
