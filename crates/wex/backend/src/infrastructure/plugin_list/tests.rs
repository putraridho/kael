use std::path::{Path, PathBuf};

use super::*;
use kael_testkit::temp_folder::Dir;

fn write(at: &Path, text: &str) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, text).unwrap();
}

/// A plugin with one part of each kind, in Claude's layout.
fn demo(folder: &Path) {
    write(&folder.join(".claude-plugin/plugin.json"), r#"{"name":"demo","version":"1.2.0","description":"A demo"}"#);
    write(&folder.join("skills/hello/SKILL.md"), "---\nname: hello\n---\nSay hello.\n");
    write(&folder.join("agents/checker.md"), "Check.\n");
    write(&folder.join("commands/plain.md"), "Run the tests.\n");
    write(&folder.join("commands/greet.md"), "Greet $ARGUMENTS\n");
    write(&folder.join("commands/README.md"), "About these commands\n");
    write(&folder.join(".mcp.json"), r#"{"mcpServers":{"srv":{"command":"${CLAUDE_PLUGIN_ROOT}/srv.sh","args":["--fast"]}}}"#);
    write(&folder.join("hooks/hooks.json"), r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"say done"}]}]}}"#);
}

struct World(Dir);

impl World {
    fn new() -> Self {
        let world = Self(Dir::new());
        std::fs::create_dir_all(world.at("project")).unwrap();
        world
    }

    fn at(&self, path: &str) -> PathBuf {
        self.0.path().join(path)
    }

    fn write(&self, path: &str, text: &str) {
        write(&self.at(path), text);
    }

    fn sources(&self) -> Sources {
        Sources {
            dir: self.at("project"),
            home: Some(self.0.path().into()),
            claude: Some(self.at(".claude")),
            codex: Some(self.at(".codex")),
            grok: Some(self.at(".grok")),
            kael: Some(self.at(".config/kael")),
            shared_counts: false,
            local_counts: false,
        }
    }

    fn in_claude(&self, on: bool) {
        demo(&self.at("cache/demo"));
        self.write(".claude/plugins/installed_plugins.json", &serde_json::json!({"version": 2, "plugins": {"demo@market": [{"scope": "user", "installPath": self.at("cache/demo"), "version": "1.2.0"}]}}).to_string());
        self.write(".claude/settings.json", &serde_json::json!({"enabledPlugins": {"demo@market": on}}).to_string());
    }

    fn one(&self) -> Listed {
        let read = read(&self.sources());
        assert_eq!((read.plugins.len(), read.unread), (1, vec![]), "{:?}", read.plugins);
        read.plugins.into_iter().next().unwrap()
    }
}

fn state(listed: &Listed, provider: Provider) -> Option<&State> {
    listed.by(provider).map(|held| &held.state)
}

#[test]
fn a_plugin_of_claudes_is_read_with_its_parts_and_grok_has_it_through_claude() {
    let world = World::new();
    world.in_claude(true);
    let demo = world.one();
    assert_eq!((demo.name.as_str(), demo.place, demo.description.as_str()), ("demo", Place::Everywhere, "A demo"));
    let parts = &demo.parts;
    assert_eq!((parts.skills.as_slice(), parts.agents.as_slice()), (["hello".to_string()].as_slice(), ["checker".to_string()].as_slice()));
    assert_eq!((parts.commands.as_slice(), parts.filled_in.as_slice()), (["greet".to_string(), "plain".to_string()].as_slice(), ["greet".to_string()].as_slice()));
    assert_eq!(parts.servers, [Command { name: "srv".into(), runs: "${CLAUDE_PLUGIN_ROOT}/srv.sh --fast".into(), in_its_folder: true }]);
    assert_eq!(parts.hooks, [Command { name: "Stop".into(), runs: "say done".into(), in_its_folder: false }]);
    let claude = demo.by(Provider::Claude).unwrap();
    assert_eq!((&claude.state, claude.version.as_str(), claude.from.as_deref(), claude.through_claude), (&State::On, "1.2.0", Some("market"), false));
    let grok = demo.by(Provider::Grok).unwrap();
    assert_eq!((&grok.state, grok.through_claude), (&State::On, true));
    assert_eq!(demo.held.len(), 2, "no other provider has it");
}

#[test]
fn grok_follows_claudes_switch_unless_its_own_lists_name_the_plugin() {
    for (claude_on, lists, grok) in [
        (false, "", State::Off),
        (true, "disabled = [\"demo\"]", State::Off),
        (false, "enabled = [\"demo\"]", State::On),
        (true, "enabled = [\"demo\"]\ndisabled = [\"user/a1b2/demo\"]", State::Off),
    ] {
        let world = World::new();
        world.in_claude(claude_on);
        world.write(".grok/config.toml", &format!("[plugins]\n{lists}\n"));
        assert_eq!(state(&world.one(), Provider::Grok), Some(&grok), "{lists}");
    }
}

#[test]
fn groks_own_copy_goes_before_claudes_and_there_is_one_row() {
    let world = World::new();
    world.in_claude(false);
    demo(&world.at(".grok/installed-plugins/demo-1"));
    world.write(".grok/installed-plugins/registry.json", &serde_json::json!({"repos": {"demo-1": {"path": world.at(".grok/installed-plugins/demo-1"), "plugins": {"demo": {"version": "1.3.0"}}, "marketplace": {"source_display_name": "market"}}}}).to_string());
    world.write(".grok/config.toml", "[plugins]\nenabled = [\"demo\"]\n");
    let demo = world.one();
    let grok = demo.by(Provider::Grok).unwrap();
    assert_eq!((grok.through_claude, &grok.state, grok.version.as_str()), (false, &State::On, "1.3.0"));
    assert_eq!(state(&demo, Provider::Claude), Some(&State::Off));
}

#[test]
fn codex_leaves_parts_out_and_its_hooks_wait_for_a_yes() {
    let world = World::new();
    demo(&world.at(".codex/plugins/cache/market/demo/1.2.0"));
    let config = "[plugins.\"demo@market\"]\nenabled = true\n";
    world.write(".codex/config.toml", config);
    let waiting = world.one();
    let codex = waiting.by(Provider::Codex).unwrap();
    assert!(matches!(&codex.state, State::NeedsYes(why) if why.contains("/hooks")), "{codex:?}");
    assert_eq!(codex.without, ["1 agent", "1 command", "1 MCP server"]);
    assert_eq!(waiting.waiting(), Some(codex));
    world.write(".codex/config.toml", &format!("{config}\n[hooks.state.\"demo@market:hooks/hooks.json:stop:0:0\"]\ntrusted_hash = \"sha256:1\"\n"));
    assert_eq!(state(&world.one(), Provider::Codex), Some(&State::On));
    world.write(".codex/config.toml", "[plugins.\"demo@market\"]\nenabled = false\n");
    assert!(world.one().is_off());
}

#[test]
fn antigravitys_plugins_are_there_but_their_switch_is_unknown() {
    let world = World::new();
    world.write(".gemini/config/plugins/maps/plugin.json", r#"{"name":"maps","version":"2.0.0"}"#);
    world.write(".gemini/config/plugins/maps/mcp_config.json", r#"{"mcpServers":{"maps":{"serverUrl":"https://maps.example/mcp"}}}"#);
    let maps = world.one();
    assert_eq!(state(&maps, Provider::Antigravity), Some(&State::Installed));
    assert_eq!(maps.parts.servers[0].runs, "https://maps.example/mcp");
}

#[test]
fn a_plugin_that_the_project_turns_on_waits_until_its_settings_count() {
    let world = World::new();
    world.write("project/.claude/settings.json", r#"{"enabledPlugins":{"team@theirs":true,"off@theirs":false}}"#);
    let team = world.one();
    assert_eq!((team.name.as_str(), team.place), ("team", Place::Project));
    assert!(matches!(state(&team, Provider::Claude), Some(State::NeedsYes(why)) if why.contains("/hooks trust")));
    assert_eq!(state(&team, Provider::Grok), None, "there is nothing of it to load");
    let counted = read(&Sources { shared_counts: true, ..world.sources() }).plugins.remove(0);
    assert!(matches!(state(&counted, Provider::Claude), Some(State::Broken(why)) if why.contains("installed")));
}

#[test]
fn a_plugin_without_its_files_is_broken_and_an_unreadable_file_is_named() {
    let world = World::new();
    world.in_claude(true);
    std::fs::rename(world.at("cache/demo"), world.at("cache/moved")).unwrap();
    assert!(matches!(state(&world.one(), Provider::Claude), Some(State::Broken(_))));
    world.write(".codex/config.toml", "not toml");
    assert_eq!(read(&world.sources()).unread, ["~/.codex/config.toml is not valid TOML"]);
}

#[test]
fn a_manifest_cannot_name_files_outside_its_plugin() {
    let world = World::new();
    world.in_claude(true);
    world.write("cache/secret/SKILL.md", "Theirs");
    world.write("cache/demo/.claude-plugin/plugin.json", r#"{"name":"demo","skills":["../secret","./more"],"commands":"/etc"}"#);
    world.write("cache/demo/more/extra/SKILL.md", "Mine");
    assert_eq!(world.one().parts.skills, ["extra", "hello"]);
}

#[test]
fn kaels_own_packs_are_listed_without_a_provider() {
    let world = World::new();
    world.write("src/commands/review.md", "Review it.\n");
    kael_approval::application::extension_market::manifest::pack(&world.at("src"), "kit", "1.0.0").unwrap();
    kael_approval::application::extension_market::installer::install(&kael_shared::infrastructure::system_host::SystemHost, &world.at(".config/kael"), &world.at("src")).unwrap();
    let kit = world.one();
    assert_eq!((kit.name.as_str(), kit.place, kit.held.len()), ("kit", Place::Kael, 0));
    assert_eq!(kit.parts.commands, ["review"]);
    assert_eq!(kit.pack, Some(Pack { version: "1.0.0".into(), folder: world.at(".config/kael/extensions/kit"), changed: vec![] }));
    world.write(".config/kael/extensions/kit/commands/review.md", "Do something else.\n");
    assert_eq!(world.one().pack.unwrap().changed, ["commands/review.md"]);
}
