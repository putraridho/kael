//! Which plugins and which of their parts each provider takes, and from where.

use serde_json::{json, Value};

use super::*;

const ON: &str = "[plugins.\"demo@market\"]\nenabled = true\n";

fn commands(text: &str) -> Value {
    json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": text}]}]}})
}

fn in_codex(world: &World) -> PathBuf {
    let folder = world.at(".codex/plugins/cache/market/demo/1.2.0");
    demo(&folder);
    world.write(".codex/config.toml", ON);
    folder
}

/// One of the person's own in Grok, switched on.
fn in_grok(world: &World) -> PathBuf {
    let folder = world.at(".grok/plugins/demo");
    demo(&folder);
    world.write(".grok/config.toml", "[plugins]\nenabled = [\"demo\"]\n");
    folder
}

fn runs_of(listed: &Listed, provider: Provider) -> Vec<String> {
    parts(listed, provider).hooks.iter().map(|hook| command(hook).to_string()).collect()
}

fn installs(world: &World, installs: &Value) {
    world.write(".claude/plugins/installed_plugins.json", &json!({"plugins": {"demo@market": installs}}).to_string());
}

fn stands(read: &Read, provider: Provider) -> Vec<(&str, Place, &State)> {
    read.plugins.iter().filter_map(|listed| Some((listed.name.as_str(), listed.place, state(listed, provider)?))).collect()
}

fn is_broken(state: Option<&State>, words: &str) -> bool {
    matches!(state, Some(State::Broken(why)) if why.contains(words))
}

fn trust(world: &World) {
    world.write(".grok/trusted_folders.toml", &format!("[folders.{:?}]\ntrusted = true\n", kael_shared::infrastructure::project_folders::real(&world.at("project"))));
}

#[test]
fn codex_takes_no_hook_of_a_file_with_one_that_it_cannot_read() {
    let one = json!({"type": "command", "command": "x"});
    let file = |hook: Value| json!({"hooks": {"Stop": [{"hooks": [one.clone(), hook]}]}});
    for (text, waits) in [
        (file(one.clone()), true),
        (json!({"description": "d", "hooks": {"Stop": [{"hooks": [one.clone()]}]}}), true),
        (json!({"hooks": {"Later": [{"hooks": [one.clone()]}], "Stop": [{"matcher": "("}, {"other": 1, "matcher": "(", "hooks": [one.clone()]}]}}), true),
        (json!({"hooks": {"PreToolUse": [{"matcher": "Edit|Bash", "hooks": [one.clone()]}]}}), true),
        (json!({"hooks": {"PreToolUse": [{"matcher": "*", "hooks": [one.clone()]}]}}), true),
        (file(json!({"type": "prompt", "prompt": "done?"})), true),
        (file(json!({"command": "x"})), false),
        (file(json!({"type": "http", "url": "https://x"})), false),
        (file(json!({"type": "command"})), false),
        (file(json!({"type": "command", "command": "x", "timeout": 1.5})), false),
        (file(json!({"type": "command", "command": "x", "timeout": "5"})), false),
        (json!({"version": 1, "hooks": {"Stop": [{"hooks": [one.clone()]}]}}), false),
        (json!({"Stop": [{"hooks": [one.clone()]}]}), false),
        (json!({"hooks": {"Stop": [one.clone()]}}), false),
        (json!({"hooks": {"Stop": [{"hooks": [{"type": "command", "command": " "}]}]}}), false),
        (json!({"hooks": {"PreToolUse": [{"matcher": "(", "hooks": [one.clone()]}]}}), false),
        (json!({"hooks": {"SessionStart": [{"matcher": "(", "hooks": [one.clone()]}]}}), false),
        (json!({"hooks": {"SessionStart": [{"matcher": "a.*", "hooks": [one.clone()]}]}}), true),
    ] {
        let world = World::new();
        write(&in_codex(&world).join("hooks/hooks.json"), &text.to_string());
        let listed = world.one();
        assert_eq!(listed.needs_you(), waits, "{text}");
        let left = &listed.by(Provider::Codex).unwrap().without;
        assert!(waits || left.iter().any(|left| left.contains("hook")), "it says so: {text} {left:?}");
    }
}

#[test]
fn codex_takes_hooks_of_a_manifest_or_looks_where_it_does_by_itself() {
    let bad = json!({"Stop": []});
    for (named, runs) in [
        (commands("inline"), vec!["inline"]),
        (json!([commands("a"), commands("b")]), vec!["a", "b"]),
        (json!("./other.json"), vec!["other"]),
        (json!(["./other.json"]), vec!["other"]),
        (json!("./gone.json"), vec![]),
        (json!("other.json"), vec!["say done"]),
        (commands("x")["hooks"].clone(), vec!["say done"]),
        (json!([commands("a"), bad]), vec!["say done"]),
        (json!([]), vec!["say done"]),
        (json!(5), vec!["say done"]),
    ] {
        let world = World::new();
        let folder = in_codex(&world);
        write(&folder.join("other.json"), &commands("other").to_string());
        write(&folder.join(".codex-plugin/plugin.json"), &json!({"name": "demo", "hooks": named}).to_string());
        assert_eq!(runs_of(&world.one(), Provider::Codex), runs, "{named}");
    }
}

#[test]
fn codex_goes_by_paths_that_start_in_the_plugin_and_looks_below_skills() {
    let world = World::new();
    let folder = in_codex(&world);
    write(&folder.join("skills/deep/er/SKILL.md"), "Deeper");
    write(&folder.join("more/extra/SKILL.md"), "Extra");
    write(&folder.join("own.json"), r#"{"mcpServers":{"own":{"command":"x"}}}"#);
    let now = |manifest: Value| {
        write(&folder.join(".codex-plugin/plugin.json"), &manifest.to_string());
        let one = world.one();
        let holds = parts(&one, Provider::Codex);
        (holds.skills.join(" "), holds.servers.iter().map(|server| server.name.clone()).collect::<Vec<_>>().join(" "))
    };
    let own = |skills: &str, servers: &str| (skills.to_string(), servers.to_string());
    assert_eq!(now(json!({"name": "demo"})), own("er hello", "srv"));
    assert_eq!(now(json!({"name": "demo", "skills": "./more", "mcpServers": "./own.json"})), own("extra", "own"));
    assert_eq!(now(json!({"name": "demo", "skills": ["more"], "mcpServers": "own.json"})), own("er hello", "srv"));
    assert_eq!(now(json!({"name": "demo", "skills": ["./more", "skills"], "mcpServers": ["./own.json"]})), own("extra", "srv"));
    assert_eq!(now(json!({"name": "demo", "skills": [], "mcpServers": {"in": {"command": "x"}}})), own("er hello", "in"));
}

#[test]
fn codex_asks_for_no_hook_that_its_features_turn_off() {
    for (features, waits) in [("", true), ("plugin_hooks = false", true), ("hooks = false", false), ("codex_hooks = false", false)] {
        let world = World::new();
        in_codex(&world);
        world.write(".codex/config.toml", &format!("{ON}[features]\n{features}\n"));
        assert_eq!(world.one().needs_you(), waits, "{features}");
    }
    let world = World::new();
    in_codex(&world);
    world.write(".codex/config.toml", &format!("{ON}[features]\nplugins = false\n"));
    assert!(matches!(state(&world.one(), Provider::Codex), Some(State::Unused(why)) if why.contains("turn off all plugins")));
}

#[test]
fn codex_loads_nothing_with_a_manifest_that_it_cannot_read() {
    let world = World::new();
    let folder = in_codex(&world);
    std::fs::remove_file(folder.join("hooks/hooks.json")).unwrap();
    assert_eq!(state(&world.one(), Provider::Codex), Some(&State::On));
    write(&folder.join(".codex-plugin/plugin.json"), "{");
    assert!(is_broken(state(&world.one(), Provider::Codex), "can't read its plugin.json"), "nor does it go on to the next one");
}

#[test]
fn a_projects_config_turns_plugins_of_codex_on_and_off_unless_the_folder_was_turned_down() {
    let off = ON.replace("true", "false");
    for (own, projects, trust, stands) in [
        (ON, off.as_str(), "", State::Off),
        (ON, off.as_str(), "trusted", State::Off),
        (ON, off.as_str(), "untrusted", State::On),
        (off.as_str(), ON, "untrusted", State::Off),
    ] {
        let world = World::new();
        std::fs::remove_file(in_codex(&world).join("hooks/hooks.json")).unwrap();
        let root = kael_shared::infrastructure::project_folders::real(&world.at("project"));
        let level = if trust.is_empty() { String::new() } else { format!("[projects.{root:?}]\ntrust_level = \"{trust}\"\n") };
        world.write(".codex/config.toml", &format!("{own}{level}"));
        world.write("project/.codex/config.toml", projects);
        assert_eq!(state(&world.one(), Provider::Codex), Some(&stands), "{own} {projects} {trust}");
    }
    for (own, trust, asks) in [("", "", 1), ("", "untrusted", 0), (off.as_str(), "", 1), (off.as_str(), "trusted", 1), (off.as_str(), "untrusted", 0)] {
        let world = World::new();
        in_codex(&world);
        let level = format!("[projects.{:?}]\ntrust_level = \"{trust}\"\n", kael_shared::infrastructure::project_folders::real(&world.at("project")));
        world.write(".codex/config.toml", &format!("{own}{}", if trust.is_empty() { "" } else { &level }));
        world.write("project/.codex/config.toml", ON);
        assert_eq!(read(&world.sources()).plugins.iter().map(|listed| listed.takes_a_yes().len()).sum::<usize>(), asks, "{own} {trust}");
    }
    let world = World::new();
    world.write(".codex/config.toml", "");
    world.write("project/.codex/config.toml", ON);
    let one = world.one();
    assert!(one.place == Place::Project && is_broken(state(&one, Provider::Codex), "haven't installed"));
}

#[test]
fn grok_takes_only_plain_names() {
    let long = "x".repeat(64);
    for (name, takes) in [("demo", true), ("a--b", true), ("1a", true), (long.as_str(), true), ("My_Demo", false), ("a.b", false), ("Demo", false), ("-a", false), ("a-", false), ("é", false), (&format!("{long}x"), false)] {
        let world = World::new();
        let folder = in_grok(&world);
        write(&folder.join(".claude-plugin/plugin.json"), &json!({"name": name}).to_string());
        world.write(".grok/config.toml", &format!("[plugins]\nenabled = [{name:?}]\n"));
        let one = world.one();
        let stands = state(&one, Provider::Grok);
        assert!(if takes { stands == Some(&State::On) } else { is_broken(stands, "no plugin with this name") }, "{name} {stands:?}");
    }
    let world = World::new();
    demo(&world.at(".grok/plugins/My Fold.a"));
    std::fs::remove_file(world.at(".grok/plugins/My Fold.a/.claude-plugin/plugin.json")).unwrap();
    assert_eq!(world.one().name, "my-fold-a", "it makes a name of a folder's");
}

#[test]
fn grok_takes_no_manifest_with_a_word_of_the_wrong_kind_and_the_next_plugin_of_the_name_counts() {
    for (key, value, takes) in [
        ("other", json!(5), true),
        ("author", json!({"name": "x"}), true),
        ("skills", json!(null), true),
        ("commands", json!("./more"), true),
        ("hooks", json!(5), true),
        ("author", json!("x"), false),
        ("name", json!(""), false),
        ("name", json!(" demo "), false),
        ("version", json!(5), false),
        ("homepage", json!(5), false),
        ("keywords", json!("x"), false),
        ("skills", json!([5]), false),
        ("commands", json!([{"a": 1}]), false),
        ("agents", json!({"a": 1}), false),
    ] {
        let world = World::new();
        world.in_claude(true);
        let mut manifest = json!({"name": "demo"});
        manifest[key] = value.clone();
        write(&in_grok(&world).join("plugin.json"), &manifest.to_string());
        let all = read(&world.sources());
        let on = all.plugins.iter().filter_map(|listed| listed.by(Provider::Grok)).filter(|held| held.state == State::On).map(|held| held.through_claude).collect::<Vec<_>>();
        assert_eq!(on, [!takes], "{key} {value}");
    }
}

#[test]
fn groks_parts_are_those_that_grok_finds() {
    let world = World::new();
    let folder = in_grok(&world);
    for file in ["commands/sub/deep.md", "agents/sub/deep.md", "agents/README.md", "more/one.md"] {
        write(&folder.join(file), "Text");
    }
    write(&folder.join("skills/x/y/SKILL.md"), "Deeper");
    write(&folder.join("other.json"), &commands("other").to_string());
    write(&folder.join("own.json"), r#"{"mcpServers":{"own":{"command":"x"}}}"#);
    let one = world.one();
    let holds = parts(&one, Provider::Grok);
    assert_eq!((holds.commands.join(" "), holds.agents.join(" "), holds.skills.join(" ")), ("README greet plain".into(), "checker".into(), "hello y".into()));
    let now = |manifest: Value| {
        write(&folder.join("plugin.json"), &manifest.to_string());
        let one = world.one();
        (runs_of(&one, Provider::Grok).join(" "), parts(&one, Provider::Grok).servers.iter().map(|server| server.name.clone()).collect::<Vec<_>>().join(" "), parts(&one, Provider::Grok).commands.join(" "))
    };
    let own = |hooks: &str, servers: &str, commands: &str| (hooks.to_string(), servers.to_string(), commands.to_string());
    let all = "README greet plain";
    assert_eq!(now(json!({"name": "demo", "hooks": "./other.json", "mcpServers": "own.json", "commands": "./more"})), own("other", "own", "one"));
    assert_eq!(now(json!({"name": "demo", "hooks": ["./other.json"], "mcpServers": ["./own.json"], "commands": ["./more/one.md"]})), own("", "srv", ""));
    assert_eq!(now(json!({"name": "demo", "hooks": commands("in"), "mcpServers": {"in": {"command": "x"}}})), own("in", "srv in", all));
    assert_eq!(now(json!({"name": "demo", "hooks": 5})), own("", "srv", all));
    write(&folder.join(".mcp.json"), r#"{"srv":{"command":"x"}}"#);
    assert_eq!(now(json!({"name": "demo"})), own("say done", "", all), "its servers need the outer word");
}

#[test]
fn of_two_installs_grok_takes_the_first_and_claude_lists_one_place_once() {
    let world = World::new();
    world.in_claude(true);
    demo(&world.at("cache/newer"));
    let (user, newer) = (json!({"scope": "user", "installPath": world.at("cache/demo"), "version": "1.2.0"}), json!({"scope": "project", "projectPath": world.at("project"), "installPath": world.at("cache/newer"), "version": "2.0.0"}));
    for (list, first) in [(json!([user, newer]), "1.2.0"), (json!([newer, user]), "2.0.0")] {
        installs(&world, &list);
        let all = read(&world.sources());
        let versions = |provider| all.plugins.iter().filter_map(|listed| Some(listed.by(provider)?.version.clone())).collect::<Vec<_>>();
        assert_eq!((versions(Provider::Grok), versions(Provider::Claude)), (vec![first.to_string()], vec!["2.0.0".to_string(), "1.2.0".into()].into_iter().rev().collect::<Vec<_>>()));
    }
    installs(&world, &json!([user, user]));
    assert_eq!(read(&world.sources()).plugins.len(), 1);
}

/// FOUND with claude 2.1.358 and 2.1.260 (2026-12-26): an install for any folder of the repository counts in
/// all of it.
#[test]
fn an_install_for_a_folder_counts_below_it_and_above_only_in_claude_code() {
    let world = World::new();
    world.in_claude(true);
    std::fs::create_dir_all(world.at("project/.git")).unwrap();
    std::fs::create_dir_all(world.at("project/a")).unwrap();
    for (install, runs_in, counts) in [("project", "project", [true; 2]), ("project", "project/a", [true; 2]), ("project/a", "project", [true, false]), ("nowhere", "project", [false; 2])] {
        installs(&world, &json!([{"scope": "project", "projectPath": world.at(install), "installPath": world.at("cache/demo")}]));
        let all = read(&Sources { dir: world.at(runs_in), ..world.sources() });
        let has = |provider| all.plugins.iter().any(|listed| listed.place == Place::Project && state(listed, provider) == Some(&State::On));
        assert_eq!([has(Provider::Claude), has(Provider::Grok)], counts, "{install} in {runs_in}");
    }
}

#[test]
fn only_the_person_turns_on_what_a_project_has_in_a_marketplace_of_its_own() {
    let world = World::new();
    demo(&world.at("project/mk/plugins/demo"));
    let says = |on: Value| world.write("project/.claude/settings.json", &json!({"extraKnownMarketplaces": {"market": {"source": {"source": "directory", "path": "./mk"}}}, "enabledPlugins": {"demo@market": on}}).to_string());
    let now = || stands(&read(&world.sources()), Provider::Grok).into_iter().map(|(name, place, state)| (name.to_string(), place, state.clone())).collect::<Vec<_>>();
    says(json!(true));
    assert_eq!(now(), [], "Grok doesn't trust the folder");
    trust(&world);
    world.write("project/.grok/config.toml", "[plugins]\nenabled = [\"demo\"]\n");
    assert_eq!(now(), [("demo".into(), Place::Project, State::Off)]);
    world.write(".grok/config.toml", "[plugins]\nenabled = [\"demo\"]\n");
    assert_eq!(now(), [("demo".into(), Place::Project, State::On)]);
    for not_on in [json!(false), json!(["^1"])] {
        says(not_on);
        assert_eq!(now(), []);
    }
}

#[test]
fn a_switch_with_versions_is_off_in_both() {
    let world = World::new();
    world.in_claude(true);
    world.write(".claude/settings.json", r#"{"enabledPlugins":{"demo@market":["^1"]}}"#);
    let one = world.one();
    assert_eq!((state(&one, Provider::Claude), state(&one, Provider::Grok)), (Some(&State::Off), Some(&State::Off)));
}

#[cfg(unix)]
#[test]
fn the_id_of_a_plugin_in_grok_is_of_the_folder_that_a_link_leads_to() {
    use kael_shared::domain::sha256;
    let world = World::new();
    demo(&world.at("out/demo"));
    std::fs::create_dir_all(world.at(".grok/plugins")).unwrap();
    std::os::unix::fs::symlink(world.at("out/demo"), world.at(".grok/plugins/demo")).unwrap();
    let id = |folder: PathBuf| format!("user/{}/demo", &sha256::hex(folder.display().to_string().as_bytes())[..8]);
    for (folder, stands) in [(world.at("out/demo").canonicalize().unwrap(), State::On), (world.at(".grok/plugins/demo"), State::Off)] {
        world.write(".grok/config.toml", &format!("[plugins]\nenabled = [{:?}]\n", id(folder)));
        assert_eq!(state(&world.one(), Provider::Grok), Some(&stands));
    }
}

#[test]
fn an_installed_plugin_of_grok_goes_by_its_manifest_and_can_be_in_a_folder_of_the_repository() {
    let world = World::new();
    let root = world.at(".grok/installed-plugins/r-1");
    demo(&root.join("plugins/demo"));
    demo(&root);
    write(&root.join("plugins/demo/.claude-plugin/plugin.json"), r#"{"name":"zeta"}"#);
    world.write(".grok/installed-plugins/registry.json", &json!({"repos": {"r-1": {"path": root, "plugins": {"demo": {"version": "1.3.0"}}}}}).to_string());
    world.write(".grok/config.toml", "[plugins]\nenabled = [\"zeta\"]\n");
    let one = world.one();
    let grok = one.by(Provider::Grok).unwrap();
    assert_eq!((one.name.as_str(), &grok.state, grok.version.as_str()), ("zeta", &State::On, "1.3.0"));
    assert!(grok.files.as_ref().unwrap().folder.ends_with("plugins/demo"));
}

#[test]
fn the_paths_of_a_project_count_in_grok_once_it_is_trusted_and_loose_ones_of_claude_always() {
    let world = World::new();
    demo(&world.at("project/tools/demo"));
    world.write("project/.grok/config.toml", "[plugins]\npaths = [\"tools/demo\", \"./tools/demo\"]\n");
    assert_eq!(read(&world.sources()).plugins, []);
    trust(&world);
    assert_eq!(stands(&read(&world.sources()), Provider::Grok), [("demo", Place::Project, &State::On)]);

    let world = World::new();
    demo(&world.at(".claude/plugins/demo"));
    assert_eq!(state(&world.one(), Provider::Grok), Some(&State::Off));
    world.write(".grok/config.toml", "[plugins]\nenabled = [\"demo\"]\n");
    let one = world.one();
    assert_eq!((one.place, state(&one, Provider::Grok), state(&one, Provider::Claude)), (Place::Everywhere, Some(&State::On), None));
}

#[test]
fn the_nearest_of_a_projects_plugins_counts_in_grok_and_the_home_folder_needs_no_trust() {
    let world = World::new();
    std::fs::create_dir_all(world.at("project/.git")).unwrap();
    for at in ["project", "project/a"] {
        demo(&world.at(&format!("{at}/.grok/plugins/demo")));
    }
    world.write(".grok/config.toml", "[plugins]\nenabled = [\"demo\"]\n");
    let from = Sources { dir: world.at("project/a"), ..world.sources() };
    let all = read(&from);
    assert_eq!(all.plugins.len(), 1);
    assert!(all.plugins[0].needs_you() && all.plugins[0].by(Provider::Grok).unwrap().files.as_ref().unwrap().folder.starts_with(world.at("project/a")));
    let at_home = read(&Sources { home: Some(world.at("project")), ..from });
    assert_eq!(state(&at_home.plugins[0], Provider::Grok), Some(&State::On));
}

#[test]
fn an_organizations_off_goes_before_a_project_and_a_settings_file_is_read_as_one_persons() {
    let world = World::new();
    world.in_claude(false);
    world.write("project/.claude/settings.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
    assert_eq!(world.one().takes_a_yes().len(), 1);
    world.write("managed.json", r#"{"enabledPlugins":{"demo@market":false}}"#);
    for shared_counts in [true, false] {
        let one = read(&Sources { shared_counts, ..world.sources() }).plugins.remove(0);
        assert_eq!((state(&one, Provider::Claude), one.takes_a_yes().len()), (Some(&State::Off), 0), "there is nothing to say yes to");
    }

    let world = World::new();
    world.in_claude(true);
    demo(&world.at(".claude/skills/other"));
    write(&world.at(".claude/skills/other/.claude-plugin/plugin.json"), r#"{"name":"other"}"#);
    let at_home = read(&Sources { dir: world.0.path().into(), ..world.sources() });
    assert_eq!(stands(&at_home, Provider::Claude), [("demo", Place::Everywhere, &State::On), ("other", Place::Everywhere, &State::On)], "the home folder is no project");
}

#[test]
fn of_two_in_a_project_with_one_name_each_waits_for_a_yes() {
    let world = World::new();
    for folder in ["one", "two"] {
        demo(&world.at(&format!("project/.claude/skills/{folder}")));
    }
    let all = read(&world.sources());
    let of = |wanted: fn(&State) -> bool| all.plugins.iter().filter_map(|listed| state(listed, Provider::Claude)).filter(|state| wanted(state)).count();
    assert_eq!((of(|state| matches!(state, State::NeedsYes(_))), of(|state| matches!(state, State::Unused(_)))), (2, 0), "nobody knows which of them Claude Code takes");
}

#[test]
fn a_marketplace_can_be_one_file_have_a_folder_for_plugins_and_be_one_of_the_account() {
    let world = World::new();
    world.in_claude(true);
    let known = |file: &str, entry: Value| {
        world.write(".claude/plugins/known_marketplaces.json", "{}");
        world.write(&format!(".claude/plugins/{file}"), &json!({"market": entry}).to_string());
    };
    let loaded_from = |folder: &str| {
        let one = world.one();
        let files = one.by(Provider::Claude).unwrap().files.clone().unwrap();
        assert!(files.folder.ends_with(folder), "{:?} is not {folder}", files.folder);
        files.parts.unread
    };
    let list = |file: &str, mut list: Value| {
        (list["name"], list["owner"]) = ("market".into(), json!({"name": "me"}));
        world.write(file, &list.to_string());
    };
    for at in ["mine/tools/demo", "mine/demo", "list/tools/demo"] {
        demo(&world.at(at));
    }
    list("mine/.claude-plugin/marketplace.json", json!({"metadata": {"pluginRoot": "./tools"}, "plugins": [{"name": "demo", "source": "demo"}]}));
    known("known_marketplaces.json", json!({"source": {"source": "directory"}, "installLocation": world.at("mine")}));
    assert!(loaded_from("mine/tools/demo").is_empty());
    known("known_marketplaces.json", json!({"source": {"source": "file"}, "installLocation": world.at("mine/.claude-plugin/marketplace.json")}));
    loaded_from("mine/tools/demo");
    list("mine/.claude-plugin/marketplace.json", json!({"metadata": {"pluginRoot": "./tools"}, "plugins": [{"name": "demo", "source": "./demo"}]}));
    loaded_from("mine/demo");
    list("list/all.json", json!({"plugins": [{"name": "demo", "source": "./tools/demo"}]}));
    known("known_marketplaces.json", json!({"source": {"source": "file", "path": "all.json"}, "installLocation": world.at("list")}));
    loaded_from("list/tools/demo");
    known("known_marketplaces.json", json!({"source": {"source": "file"}, "installLocation": world.at("list/all.json")}));
    loaded_from("list/tools/demo");
    list("list/all.json", json!({"plugins": [{"name": "demo", "source": "../mine/demo"}]}));
    loaded_from("cache/demo");
    assert!(matches!(state(&world.one(), Provider::Claude), Some(State::Broken(why)) if why.contains("names a folder outside of itself")));
    known("known_marketplaces_claudeai.json", json!({"source": {"source": "github"}, "installLocation": world.at("mine")}));
    assert!(loaded_from("cache/demo").is_empty());
}

#[test]
fn the_entry_says_what_the_manifest_does_not() {
    let world = World::new();
    world.in_claude(true);
    installs(&world, &json!([{"scope": "user", "installPath": world.at("cache/demo")}]));
    world.write("cache/demo/.claude-plugin/plugin.json", r#"{"name":"demo","description":"Its own"}"#);
    world.market("market", "github", &json!([{"name": "demo", "source": "./x", "version": "4.0.0", "description": "Of the entry"}]));
    let one = world.one();
    assert_eq!((one.description.as_str(), one.by(Provider::Claude).unwrap().version.as_str()), ("Its own", "4.0.0"));
}

#[test]
fn a_skill_can_be_the_whole_plugin_and_a_repository_cannot_make_the_list_wait() {
    let world = World::new();
    world.in_claude(true);
    std::fs::remove_dir_all(world.at("cache/demo/skills")).unwrap();
    world.write("cache/demo/SKILL.md", "Say hello");
    assert_eq!(parts(&world.one(), Provider::Claude).skills, ["demo"]);
    world.write("cache/demo/.claude-plugin/plugin.json", r#"{"name":"demo","skills":"./more"}"#);
    world.write("cache/demo/more/one/SKILL.md", "One");
    assert_eq!(parts(&world.one(), Provider::Claude).skills, ["demo", "one"], "its own counts too while there is no folder `skills`");
    world.write("cache/demo/skills/two/SKILL.md", "Two");
    assert_eq!(parts(&world.one(), Provider::Claude).skills, ["one", "two"]);

    let world = World::new();
    let folder = in_grok(&world);
    for name in (0..1100).map(|n| format!("commands/c{n}.md")).chain((0..40).flat_map(|a| (0..30).map(move |b| format!("skills/a{a}/b{b}/x.md")))) {
        write(&folder.join(name), "Text");
    }
    let one = world.one();
    let holds = parts(&one, Provider::Grok);
    assert!(holds.unread.contains(&"more than the first files of a kind".into()) && holds.unread.contains(&"more than 1000 files of commands".into()), "{:?}", holds.unread);
    assert!(holds.commands.len() <= 1000);
}

#[cfg(unix)]
#[test]
fn a_link_among_the_files_is_no_command() {
    let world = World::new();
    world.in_claude(true);
    std::os::unix::fs::symlink(world.at("cache/demo/commands/plain.md"), world.at("cache/demo/commands/link.md")).unwrap();
    assert_eq!(parts(&world.one(), Provider::Claude).commands, ["README", "greet", "plain"]);
}

#[test]
fn two_of_one_name_stand_in_the_row_of_their_own_marketplace() {
    let world = World::new();
    for market in ["a", "b"] {
        demo(&world.at(&format!(".codex/plugins/cache/{market}/demo/1.0.0")));
        demo(&world.at(&format!("cache/{market}")));
    }
    world.write(".codex/config.toml", "[plugins.\"demo@b\"]\n[plugins.\"demo@a\"]\n");
    let install = |market: &str| json!([{"scope": "user", "installPath": world.at(&format!("cache/{market}"))}]);
    world.write(".claude/plugins/installed_plugins.json", &json!({"plugins": {"demo@a": install("a"), "demo@b": install("b")}}).to_string());
    let all = read(&world.sources());
    let pairs: Vec<_> = all.plugins.iter().map(|listed| [Provider::Claude, Provider::Codex].map(|provider| listed.by(provider).unwrap().from.clone().unwrap())).collect();
    assert_eq!(pairs, [["a", "a"], ["b", "b"]].map(|pair| pair.map(String::from)));
}

#[test]
fn a_plugin_in_a_hidden_folder_is_listed() {
    let world = World::new();
    demo(&world.at("project/.grok/plugins/.x"));
    world.write("project/.grok/config.toml", "[plugins]\nenabled = [\"demo\"]\n");
    assert!(world.one().needs_you());

    let world = World::new();
    demo(&world.at(".codex/plugins/cache/market/demo/.2.0.0"));
    world.write(".codex/config.toml", ON);
    assert!(world.one().needs_you());
}

/// Grok's config, `managed_config.toml` and `requirements.toml`, and what it then does.
#[test]
fn what_an_organization_sets_for_grok_counts_around_the_config() {
    let on = "[plugins]\nenabled = [\"demo\"]\n";
    let other = "[plugins]\nenabled = []\n";
    let off = "[plugins]\ndisabled = [\"demo\"]\n";
    let none_off = "[plugins]\nenabled = [\"demo\"]\ndisabled = []\n";
    for (own, managed, required, stands) in [
        ("", on, "", State::On),
        (other, on, "", State::Off),
        ("", "", on, State::On),
        (other, "", on, State::On),
        (on, "", other, State::Off),
        (on, off, "", State::Off),
        (none_off, off, "", State::On),
        (on, "", off, State::Off),
        ("", on, off, State::Off),
        (on, "x = [", "", State::Installed),
    ] {
        for folder in [".grok", "etc"] {
            let world = World::new();
            demo(&world.at(".grok/plugins/demo"));
            for (file, text) in [(".grok/config.toml", own), (&format!("{folder}/managed_config.toml"), managed), (&format!("{folder}/requirements.toml"), required)] {
                world.write(file, text);
            }
            assert_eq!(state(&read(&world.sources()).plugins[0], Provider::Grok), Some(&stands), "{folder}: {own} | {managed} | {required}");
        }
    }
    let world = World::new();
    demo(&world.at("mine/demo"));
    world.write(".grok/managed_config.toml", "[plugins]\npaths = [\"~/mine/demo\"]\n");
    assert_eq!(state(&world.one(), Provider::Grok), Some(&State::On));

    let world = World::new();
    demo(&world.at("project/.grok/plugins/demo"));
    world.write(".grok/config.toml", on);
    let trusting = "[folder_trust]\nenabled = false\n";
    for (file, trusts) in [(".grok/requirements.toml", false), (".grok/managed_config.toml", true), ("etc/requirements.toml", true)] {
        world.write(file, trusting);
        assert_eq!(world.one().needs_you(), !trusts, "{file}");
        world.write(file, "");
    }
}

#[test]
fn parts_that_only_some_know_are_named_and_said_to_be_left_out() {
    let world = World::new();
    world.in_claude(true);
    let folder = in_codex(&world);
    for at in [&world.at("cache/demo"), &folder] {
        write(&at.join(".claude-plugin/plugin.json"), r#"{"name":"demo","experimental":{"monitors":[{"name":"m","command":"tail x"}],"themes":"./t"},"lspServers":{"go":{"command":"gopls"}}}"#);
        write(&at.join("bin/tool"), "");
        write(&at.join(".mcp.json"), r#"{"srv":{"command":"node","args":["${CLAUDE_PLUGIN_ROOT}/x.js"]},"plain":{"command":"x"}}"#);
    }
    let one = world.one();
    assert_eq!(parts(&one, Provider::Claude).others.iter().map(|other| other.kind).collect::<Vec<_>>(), ["language servers", "monitors", "themes", "programs for the shell"]);
    assert_eq!(one.by(Provider::Claude).unwrap().without, Vec::<String>::new());
    assert_eq!(one.by(Provider::Grok).unwrap().without, ["2 MCP servers", "monitors", "themes", "programs for the shell"]);
    assert_eq!(one.by(Provider::Codex).unwrap().without, ["1 agent", "1 command", "1 MCP server", "language servers", "monitors", "themes", "programs for the shell"]);
}

#[test]
fn many_hard_patterns_in_hooks_do_not_make_the_list_wait() {
    let world = World::new();
    let groups: Vec<Value> = (0..200).map(|n| json!({"matcher": format!(r"(?:\w{{50}}){{50}}{n}"), "hooks": [{"type": "command", "command": "x"}]})).collect();
    write(&in_codex(&world).join("hooks/hooks.json"), &json!({"hooks": {"PreToolUse": groups}}).to_string());
    let started = std::time::Instant::now();
    let listed = read(&world.sources()).plugins;
    assert!(listed.len() == 1 && listed[0].needs_you() && started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
}

#[test]
fn a_path_that_leads_out_of_a_plugin_is_said() {
    let world = World::new();
    world.in_claude(true);
    world.write("cache/out.json", "{}");
    world.write("cache/demo/.claude-plugin/plugin.json", r#"{"name":"demo","hooks":"../out.json"}"#);
    assert_eq!(parts(&world.one(), Provider::Claude).unread, ["../out.json"]);
}

#[test]
fn where_to_look_goes_by_the_environment_and_a_new_project_does_not_count() {
    let world = World::new();
    world.write("project/.claude/settings.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
    world.write("project/.claude/settings.local.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
    let with = |set: &'static [(&str, &str)]| Sources::with(&world.at("project"), Some(world.0.path()), move |name| set.iter().find(|(known, _)| *known == name).map(|(_, value)| value.to_string()));
    let plain = with(&[]);
    assert_eq!((plain.shared_counts, plain.local_counts, plain.grok_trusts_all, plain.claude_plugins), (false, false, false, None));
    assert!(plain.claude_managed.is_some_and(|file| file.ends_with("managed-settings.json")) && plain.grok_system.is_some());
    assert!(with(&[("GROK_FOLDER_TRUST", "0")]).grok_trusts_all && !with(&[("GROK_FOLDER_TRUST", "1")]).grok_trusts_all);
    assert_eq!(with(&[("CLAUDE_CODE_PLUGIN_CACHE_DIR", "/x")]).claude_plugins, Some("/x".into()));
    assert_eq!(with(&[("CLAUDE_CODE_PLUGIN_CACHE_DIR", "")]).claude_plugins, None);
}

#[test]
fn a_plugin_of_a_marketplace_in_a_folder_here_can_be_the_persons_own() {
    let world = World::new();
    world.in_claude(true);
    in_codex(&world);
    let is_from_here = || Provider::ALL.map(|provider| world.one().by(provider).is_some_and(|held| held.is_from_here));
    assert_eq!(is_from_here(), [false; 4]);
    world.market("market", "directory", &json!([{"name": "demo", "source": "./demo"}]));
    demo(&world.at("markets/market/demo"));
    world.write(".codex/config.toml", &format!("{ON}[marketplaces.market]\nsource_type = \"local\"\nsource = {:?}\n", world.at("markets/market")));
    assert_eq!(is_from_here(), Provider::ALL.map(|provider| matches!(provider, Provider::Claude | Provider::Codex)));
}
