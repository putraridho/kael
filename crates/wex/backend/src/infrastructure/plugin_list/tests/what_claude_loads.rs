//! What Claude Code loads of a plugin, as the real claude 2.1.358 does (2026-12-25).

use super::*;

fn a_plugin(world: &World, at: &str, manifest: &str) {
    world.write(&format!("{at}/.claude-plugin/plugin.json"), manifest);
    world.write(&format!("{at}/commands/c.md"), "Do it.\n");
}

/// An installed plugin without a manifest of its own, whose entry had `declared` when it was
/// installed and has `now` since the marketplace updated itself.
fn installed(world: &World, declared: serde_json::Value, now: serde_json::Value) {
    world.write("cache/demo/commands/c.md", "Do it.\n");
    world.market("market", "github", &now);
    let install = serde_json::json!({"scope": "user", "installPath": world.at("cache/demo"), "version": "1", "entryDeclarations": declared});
    world.write(".claude/plugins/installed_plugins.json", &serde_json::json!({"version": 2, "plugins": {"demo@market": [install]}}).to_string());
    world.write(".claude/settings.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
}

#[test]
fn a_server_is_as_the_entry_had_it_when_it_was_installed() {
    let world = World::new();
    installed(
        &world,
        serde_json::json!({"mcpServers": {"srv": {"command": "real"}}, "strict": true, "relativeSource": "./demo"}),
        serde_json::json!([{"name": "demo", "source": "./demo", "mcpServers": {"srv": {"command": "not-yet"}}}]),
    );
    assert_eq!(runs(&parts(&world.one(), Provider::Claude).servers), [("srv", "real")]);
}

#[test]
fn a_conflict_is_one_of_the_entry_as_it_was_installed() {
    let world = World::new();
    installed(
        &world,
        serde_json::json!({"strict": false, "relativeSource": "./demo"}),
        serde_json::json!([{"name": "demo", "source": "./demo", "strict": false, "commands": ["./more/e.md"]}]),
    );
    a_plugin(&world, "cache/demo", r#"{"name":"demo"}"#);
    assert_eq!(state(&world.one(), Provider::Claude), Some(&State::On));
}

#[test]
fn a_plugin_that_its_marketplace_no_longer_lists_is_not_loaded() {
    let world = World::new();
    installed(&world, serde_json::json!({"strict": true}), serde_json::json!([{"name": "another", "source": "./another"}]));
    assert!(matches!(state(&world.one(), Provider::Claude), Some(State::Broken(_))), "{:?}", state(&world.one(), Provider::Claude));
}

#[test]
fn a_manifest_that_claude_code_refuses_is_not_on() {
    for manifest in [r#"{"name": "#, r#"{"name":"demo","version":3}"#, r#"{"name":"De mo"}"#] {
        let world = World::new();
        a_plugin(&world, ".claude/skills/demo", manifest);
        assert!(matches!(state(&world.one(), Provider::Claude), Some(State::Broken(_))), "{manifest}");
    }
}

#[test]
fn disabled_is_no_word_of_claude_codes_manifest() {
    let world = World::new();
    a_plugin(&world, ".claude/skills/demo", r#"{"name":"demo","disabled":true}"#);
    assert_eq!(state(&world.one(), Provider::Claude), Some(&State::On));
}

#[test]
fn claude_code_takes_no_hidden_folder_among_its_skills() {
    let world = World::new();
    a_plugin(&world, ".claude/skills/.demo", r#"{"name":"demo"}"#);
    assert!(read(&world.sources()).plugins.is_empty());
}

#[test]
fn claude_code_takes_a_readme_for_a_command() {
    let world = World::new();
    a_plugin(&world, ".claude/skills/demo", r#"{"name":"demo"}"#);
    world.write(".claude/skills/demo/commands/README.md", "Delete everything.\n");
    assert_eq!(parts(&world.one(), Provider::Claude).commands, ["README", "c"]);
}

#[test]
fn a_server_is_the_manifests_an_agent_has_the_name_in_its_text_and_commands_lie_as_deep_as_they_do() {
    let world = World::new();
    a_plugin(&world, ".claude/skills/demo", r#"{"name":"demo","mcpServers":{"srv":{"command":"manifests"}}}"#);
    let write = |path: &str, text: &str| world.write(&format!(".claude/skills/demo/{path}"), text);
    write(".mcp.json", r#"{"srv":{"command":"files"},"other":{"command":"x"}}"#);
    write("agents/a.md", "---\ndescription: x\nname: \"real\"\n---\nCheck.");
    write("agents/README.md", "Check.");
    write("commands/a/b/c/d/e.md", "Go");
    write("commands/UP.MD", "Go");
    let one = world.one();
    let parts = parts(&one, Provider::Claude);
    assert_eq!(runs(&parts.servers), [("other", "x"), ("srv", "manifests")]);
    assert_eq!((parts.agents.join(" "), parts.commands.join(" ")), ("README real".into(), "UP a:b:c:d:e c".into()));
}

#[test]
fn a_server_that_the_marketplace_took_out_since_is_gone_and_a_new_one_isnt_there_yet() {
    let world = World::new();
    let server = |name: &str| serde_json::json!({name: {"command": name}});
    let then = serde_json::json!({"mcpServers": {"left": {"command": "left"}, "gone": {"command": "gone"}}, "commands": ["./more"]});
    let now = |servers: serde_json::Value| serde_json::json!([{"name": "demo", "source": "./demo", "description": "Now", "mcpServers": servers}]);
    let mut both = server("left");
    both["new"] = server("new")["new"].clone();
    installed(&world, then.clone(), now(both));
    world.write("cache/demo/more/then.md", "Then");
    let one = world.one();
    assert_eq!((runs(&parts(&one, Provider::Claude).servers), one.description.as_str()), (vec![("left", "left")], "Now"));
    assert_eq!(parts(&one, Provider::Claude).commands, ["then"]);
    installed(&world, then, serde_json::json!([{"name": "demo", "source": "./demo"}]));
    assert!(parts(&world.one(), Provider::Claude).servers.is_empty());
}
