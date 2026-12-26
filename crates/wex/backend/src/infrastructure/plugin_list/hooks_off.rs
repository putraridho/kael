//! Why Claude Code runs no hooks of plugins, though they are on.

use serde_json::Value;

use super::parts::are_surely_hooks;

const BY_THE_PERSON: &str = "Your settings for Claude Code have \"disableAllHooks\" on, so it runs no hooks of your plugins";
const BY_THEIR_ORGANIZATION: &str = "Your organization turned all hooks off in Claude Code, so those of your plugins don't run there";
const ONLY_THE_ORGANIZATIONS: &str = "Your organization lets Claude Code run only the hooks that it sets, so those of your plugins don't run there unless it turns the plugin on itself";

/// The reason, in a sentence; `None` where the hooks run or nobody can tell. Of the organization's files the
/// last one that says it counts, whatever the person's `own` file says. `managed`: those files in their
/// order, `None` for one that can't be read. `project_has_them`: a file of the project turns hooks on.
/// FOUND with claude 2.1.358 (2026-12-26). <https://code.claude.com/docs/en/settings.md>
pub(super) fn why(own: Option<&Value>, managed: &[Option<Value>], project_has_them: bool) -> Option<&'static str> {
    let is_on = |file: &Value, key: &str| file[key] == true && is_surely_read(file);
    let last = |key: &str| managed.iter().fold(None, |last, file| match file {
        Some(file) if file[key].is_null() => last,
        Some(file) => Some(is_on(file, key)),
        None => last.map(|_| false),
    });
    match (last("disableAllHooks"), last("allowManagedHooksOnly")) {
        (Some(true), _) => Some(BY_THEIR_ORGANIZATION),
        (_, Some(true)) => Some(ONLY_THE_ORGANIZATIONS),
        (None, _) if !project_has_them && own.is_some_and(|own| is_on(own, "disableAllHooks")) => Some(BY_THE_PERSON),
        _ => None,
    }
}

/// Whether Claude Code surely reads a settings file: one mistake in it, and it reads nothing of all the rest.
/// Only the keys that anybody can tell are right count, and any other makes it unsure.
fn is_surely_read(file: &Value) -> bool {
    const SCHEMA: &str = "https://json.schemastore.org/claude-code-settings.json";
    const MODES: [&str; 4] = ["default", "acceptEdits", "plan", "bypassPermissions"];
    let is_text = |value: &Value| value.as_str().is_some_and(|text| !text.is_empty());
    let are = |value: &Value, takes: &dyn Fn(&Value) -> bool| value.as_array().is_some_and(|all| all.iter().all(takes));
    let is_a_map = |value: &Value, takes: &dyn Fn(&str, &Value) -> bool| value.as_object().is_some_and(|all| all.iter().all(|(key, value)| takes(key, value)));
    let is_a_rule = |rule: &Value| {
        let rule = rule.as_str().unwrap_or_default();
        let name = rule.split('(').next().unwrap_or_default();
        let is_named = name.starts_with(|c: char| c.is_ascii_uppercase()) || name.starts_with("mcp__");
        is_named && name.chars().all(|c| c.is_ascii_alphanumeric() || "_-".contains(c)) && (name == rule || rule.ends_with(')') && rule.len() > name.len() + 2)
    };
    let are_permissions = |key: &str, value: &Value| match key {
        "allow" | "deny" | "ask" => are(value, &is_a_rule),
        "additionalDirectories" => are(value, &is_text),
        "defaultMode" => value.as_str().is_some_and(|mode| MODES.contains(&mode)),
        _ => false,
    };
    let is_a_source = |source: &Value| source.as_object().is_some_and(|all| all.len() == 2) && match source["source"].as_str() {
        Some("github") => source["repo"].as_str().is_some_and(|repo| repo.split('/').filter(|part| !part.is_empty()).count() == 2),
        Some("directory") => is_text(&source["path"]),
        _ => false,
    };
    let is_a_market = |market: &Value| is_a_map(market, &|key, value| key == "source" && is_a_source(value) || key == "autoUpdate" && value.is_boolean());
    is_a_map(file, &|key, value| match key {
        "$schema" => value == SCHEMA,
        "disableAllHooks" | "allowManagedHooksOnly" | "allowManagedPermissionRulesOnly" | "includeCoAuthoredBy" | "alwaysThinkingEnabled" | "enableAllProjectMcpServers" | "spinnerTipsEnabled" => value.is_boolean(),
        "model" | "language" | "outputStyle" | "apiKeyHelper" => is_text(value),
        "cleanupPeriodDays" => value.as_u64().is_some_and(|days| days > 0),
        "env" => is_a_map(value, &|_, value| value.is_string()),
        "enabledPlugins" => is_a_map(value, &|id, on| id.contains('@') && on.is_boolean()),
        "enabledMcpjsonServers" | "disabledMcpjsonServers" => are(value, &is_text),
        "extraKnownMarketplaces" => is_a_map(value, &|_, market| market["source"].is_object() && is_a_market(market)),
        "strictKnownMarketplaces" | "blockedMarketplaces" => are(value, &is_a_source),
        "permissions" => is_a_map(value, &are_permissions),
        "statusLine" => is_a_map(value, &|key, value| if key == "type" { value == "command" } else { key == "command" && is_text(value) }) && value["type"].is_string() && value["command"].is_string(),
        "hooks" => are_surely_hooks(value),
        _ => false,
    })
}
