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
    assert_eq!((parts.agents.join(" "), parts.commands.join(" ")), ("README real".into(), "UP.MD a:b:c:d:e c".into()));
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
    assert_eq!(parts(&one, Provider::Claude).commands, ["c", "then"]);
    installed(&world, then, serde_json::json!([{"name": "demo", "source": "./demo"}]));
    assert!(parts(&world.one(), Provider::Claude).servers.is_empty());
}

#[test]
fn a_hook_or_server_that_is_gone_from_the_marketplace_still_runs_when_none_is_left_and_the_plugin_has_a_file() {
    use serde_json::json;
    let world = World::new();
    let hook = |command: &str| json!([{"hooks": [{"type": "command", "command": command}]}]);
    let then = || json!({"mcpServers": {"old": {"command": "old"}}, "hooks": {"Stop": hook("old-stop"), "SessionStart": hook("old-start")}});
    let hooks = |one: &Listed| parts(one, Provider::Claude).hooks.iter().map(|hook| command(hook).to_string()).collect::<Vec<_>>();
    installed(&world, then(), json!([{"name": "demo", "source": "./demo", "hooks": {"Stop": hook("new-stop")}}]));
    assert_eq!(hooks(&world.one()), ["old-stop"]);
    installed(&world, then(), json!([{"name": "demo", "source": "./demo", "hooks": {"Stop": hook("new-stop")}}]));
    world.write("cache/demo/.claude-plugin/plugin.json", r#"{"name":"demo"}"#);
    assert_eq!(hooks(&world.one()).len(), 2, "nobody tried it with a manifest, so both are shown");
    std::fs::remove_file(world.at("cache/demo/.claude-plugin/plugin.json")).unwrap();
    world.write("cache/demo/.mcp.json", r#"{"mcpServers":{"own":{"command":"own"}}}"#);
    world.write("cache/demo/hooks/hooks.json", &json!({"hooks": {"Stop": hook("own-stop")}}).to_string());
    installed(&world, then(), json!([{"name": "demo", "source": "./demo", "mcpServers": {"new": {"command": "new"}}}]));
    let one = world.one();
    assert_eq!(runs(&parts(&one, Provider::Claude).servers), [("own", "own"), ("old", "old")]);
    assert_eq!(hooks(&one), ["own-stop", "old-start", "old-stop"]);
}

/// `demo@market` in a marketplace that is a folder of this computer, with this entry.
fn in_a_folder_market(world: &World, entry: &serde_json::Value) {
    world.market("market", "directory", &serde_json::json!([entry]));
    world.write(".claude/settings.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
    a_plugin(world, "markets/market/demo", r#"{"name":"demo"}"#);
}

#[test]
fn what_an_entry_names_comes_besides_the_plugins_own_folders() {
    let world = World::new();
    in_a_folder_market(&world, &serde_json::json!({"name": "demo", "source": "./demo", "commands": ["./more"], "agents": ["./other/b.md"]}));
    world.write("markets/market/demo/more/m.md", "More");
    world.write("markets/market/demo/agents/a.md", "A");
    world.write("markets/market/demo/other/b.md", "B");
    let one = world.one();
    assert_eq!((parts(&one, Provider::Claude).commands.join(" "), parts(&one, Provider::Claude).agents.join(" ")), ("c m".into(), "a b".into()));
}

#[test]
fn a_plugin_whose_dependency_isnt_there_is_not_on() {
    let world = World::new();
    a_plugin(&world, ".claude/skills/demo", r#"{"name":"demo","dependencies":["other"]}"#);
    assert_ne!(state(&world.one(), Provider::Claude), Some(&State::On));
}

#[test]
fn a_plugin_of_a_marketplace_whose_folder_is_gone_is_not_on() {
    let world = World::new();
    installed(&world, serde_json::json!({"strict": true, "relativeSource": "./demo"}), serde_json::json!([{"name": "demo", "source": "./demo"}]));
    world.market("market", "directory", &serde_json::json!([{"name": "demo", "source": "./demo"}]));
    std::fs::remove_dir_all(world.at("markets/market")).unwrap();
    assert_ne!(state(&world.one(), Provider::Claude), Some(&State::On));
}

#[test]
fn an_agent_in_a_folder_keeps_the_folder_in_its_name() {
    let world = World::new();
    a_plugin(&world, ".claude/skills/demo", r#"{"name":"demo"}"#);
    world.write(".claude/skills/demo/agents/review/security.md", "---\nname: security\ndescription: d\n---\nCheck.");
    assert_eq!(parts(&world.one(), Provider::Claude).agents, ["review:security"]);
}

#[test]
fn a_manifest_with_a_path_that_claude_code_refuses_is_not_on() {
    for manifest in [r#"{"name":"demo","agents":"./agents/"}"#, r#"{"name":"demo","skills":"skills/"}"#, r#"{"name":"demo","commands":"more"}"#, r#"{"name":"a/b"}"#] {
        let world = World::new();
        a_plugin(&world, ".claude/skills/demo", manifest);
        assert_ne!(state(&world.one(), Provider::Claude), Some(&State::On), "{manifest}");
    }
}

#[test]
fn a_skill_at_the_root_has_the_name_in_its_text() {
    let world = World::new();
    world.market("market", "directory", &serde_json::json!([{"name": "demo", "source": "./demo", "skills": ["./"]}]));
    world.write(".claude/settings.json", r#"{"enabledPlugins":{"demo@market":true}}"#);
    world.write("markets/market/demo/SKILL.md", "---\nname: the-skill\ndescription: d\n---\nDo.");
    assert_eq!(parts(&world.one(), Provider::Claude).skills, ["the-skill"]);
}

#[test]
fn only_true_switches_a_plugin_on() {
    let world = World::new();
    world.in_claude(true);
    world.write(".claude/settings.json", r#"{"enabledPlugins":{"demo@market":["^1.0.0"]}}"#);
    assert_ne!(state(&world.one(), Provider::Claude), Some(&State::On));
}

#[test]
fn a_plugin_is_as_sure_as_what_it_needs() {
    use serde_json::json;
    let world = World::new();
    let needs = |name: &str, needs: serde_json::Value| a_plugin(&world, &format!(".claude/skills/{name}"), &json!({"name": name, "dependencies": needs}).to_string());
    let stands = || read(&world.sources()).plugins.iter().map(|listed| (listed.name.clone(), state(listed, Provider::Claude).cloned().unwrap())).collect::<Vec<_>>();
    a_plugin(&world, ".claude/skills/base", r#"{"name":"base"}"#);
    needs("mid", json!(["base"]));
    needs("top", json!([{"name": "mid"}]));
    assert_eq!(stands().iter().map(|(_, state)| state.clone()).collect::<Vec<_>>(), [State::On, State::On, State::On]);
    needs("mid", json!([{"name": "base", "version": "^2"}]));
    assert_eq!(stands().iter().map(|(_, state)| state.clone()).collect::<Vec<_>>(), [State::On, State::Installed, State::Installed], "Kael doesn't check a version");
    needs("mid", json!(["gone"]));
    let now = stands();
    let says = |at: usize| match &now[at].1 {
        State::Broken(why) => why.clone(),
        other => panic!("{other:?}"),
    };
    assert!(says(1).ends_with("needs: gone") && says(2).ends_with("needs: mid"));
}

#[test]
fn what_a_marketplace_says_that_a_plugin_needs_counts_when_it_has_no_manifest() {
    let world = World::new();
    in_a_folder_market(&world, &serde_json::json!({"name": "demo", "source": "./demo", "dependencies": ["other"]}));
    assert_eq!(state(&world.one(), Provider::Claude), Some(&State::On));
    std::fs::remove_file(world.at("markets/market/demo/.claude-plugin/plugin.json")).unwrap();
    assert!(matches!(state(&world.one(), Provider::Claude), Some(State::Broken(why)) if why.ends_with("needs: other")));
}

#[test]
fn a_marketplace_that_claude_code_cant_read_brings_nothing() {
    for list in ["{", r#"{"name":"market","plugins":[{"name":"demo","source":"./demo"}]}"#, r#"{"owner":{"name":"me"},"plugins":[{"name":"demo","source":"./demo"}]}"#, r#"{"name":"market","owner":{"name":"me"}}"#, r#"{"name":"market","owner":{},"plugins":[{"name":"demo","source":"./demo"}]}"#] {
        let world = World::new();
        in_a_folder_market(&world, &serde_json::json!({"name": "demo", "source": "./demo"}));
        assert_eq!(state(&world.one(), Provider::Claude), Some(&State::On));
        world.write("markets/market/.claude-plugin/marketplace.json", list);
        assert!(matches!(state(&world.one(), Provider::Claude), Some(State::Broken(why)) if why.contains("can't read the marketplace")), "{list}");
        in_a_folder_market(&world, &serde_json::json!({"name": "demo", "source": "./demo"}));
        world.write(".claude/plugins/known_marketplaces.json", "{");
        assert!(matches!(state(&world.one(), Provider::Claude), Some(State::Broken(why)) if why.contains("can't read the marketplace")));
    }
}

#[test]
fn a_plugin_that_the_marketplace_renamed_is_not_called_gone() {
    let world = World::new();
    installed(&world, serde_json::json!({}), serde_json::json!([]));
    world.write("markets/market/.claude-plugin/marketplace.json", r#"{"name":"market","owner":{"name":"me"},"plugins":[],"renames":{"demo":"new"}}"#);
    assert_eq!(state(&world.one(), Provider::Claude), Some(&State::Installed));
    assert_eq!(parts(&world.one(), Provider::Claude).unread, ["what its marketplace, which calls it new now, adds to it"]);
}

#[test]
fn of_a_plugin_that_is_installed_twice_claude_loads_the_first() {
    let world = World::new();
    world.in_claude(true);
    demo(&world.at("cache/two"));
    let copy = |at: &str| serde_json::json!({"scope": "user", "installPath": world.at(at), "version": "1.2.0"});
    world.write(".claude/plugins/installed_plugins.json", &serde_json::json!({"version": 2, "plugins": {"demo@market": [copy("cache/two"), copy("cache/demo")]}}).to_string());
    let all = read(&world.sources());
    let claudes: Vec<_> = all.plugins.iter().filter_map(|listed| listed.by(Provider::Claude)).map(|held| (held.files.as_ref().unwrap().folder.clone(), held.state == State::On)).collect();
    assert_eq!(claudes, [(world.at("cache/two"), true), (world.at("cache/demo"), false)]);
}

#[test]
fn a_manifest_that_claude_code_refuses_names_no_source_a_null_or_servers_wrapped_twice() {
    for manifest in [r#""version":null"#, r#""commands":{"x":{"description":"d"}}"#, r#""mcpServers":{"mcpServers":{"s":{"command":"c"}}}"#, r#""skills":"""#, r#""skills":"../x""#, r#""hooks":"h.json""#, r#""mcpServers":"m.json""#, r#""agents":["./a.md","./b"]"#, r#""dependencies":{}"#, r#""defaultEnabled":1"#] {
        let world = World::new();
        a_plugin(&world, ".claude/skills/demo", &format!(r#"{{"name":"demo",{manifest}}}"#));
        assert_ne!(state(&world.one(), Provider::Claude), Some(&State::On), "{manifest}");
    }
    let world = World::new();
    a_plugin(&world, ".claude/skills/demo", r#"{"name":"demo","commands":{"x":{"content":"Do."},"y":{"source":"./c.md"}},"skills":["./","./more"],"agents":"./a.md"}"#);
    assert_eq!(state(&world.one(), Provider::Claude), Some(&State::On));
}

#[test]
fn a_need_that_only_the_entry_names_doesnt_count_for_an_installed_copy_with_a_manifest() {
    let world = World::new();
    installed(&world, serde_json::json!({"strict": true, "dependencies": ["other"]}), serde_json::json!([{"name": "demo", "source": "./demo", "dependencies": ["other"]}]));
    a_plugin(&world, "cache/demo", r#"{"name":"demo"}"#);
    assert_eq!(state(&world.one(), Provider::Claude), Some(&State::On));
}

/// FOUND with claude 2.1.358 (2026-12-25): a plugin among the skills has no marketplace, so
/// a bare name is that of any plugin that is on.
#[test]
fn a_plugin_among_the_skills_needs_one_of_any_marketplace() {
    let world = World::new();
    in_a_folder_market(&world, &serde_json::json!({"name": "demo", "source": "./demo"}));
    a_plugin(&world, ".claude/skills/mine", r#"{"name":"mine","dependencies":["demo"]}"#);
    let all = read(&world.sources());
    let mine = all.plugins.iter().find(|listed| listed.name == "mine").unwrap();
    assert_eq!(state(mine, Provider::Claude), Some(&State::On));
}

/// FOUND with claude 2.1.358 (2026-12-25): `name@market@^1` is a need for `name@market`, and it loads.
#[test]
fn a_need_can_end_in_a_version() {
    for (needed, is_found) in [("base@^1", true), ("base@skills-dir@1.0", true), ("base@skills-dir@latest", true), ("base@1.0.0", false)] {
        let world = World::new();
        a_plugin(&world, ".claude/skills/base", r#"{"name":"base"}"#);
        a_plugin(&world, ".claude/skills/top", &serde_json::json!({"name": "top", "dependencies": [needed]}).to_string());
        let all = read(&world.sources());
        let top = all.plugins.iter().find(|listed| listed.name == "top").unwrap();
        assert_eq!(state(top, Provider::Claude) == Some(&State::Installed), is_found, "{needed}");
    }
}

/// FOUND with claude 2.1.358 (2026-12-25): with a `hooks/hooks.json` in the plugin the old servers stay too.
#[test]
fn a_server_that_the_marketplace_took_out_still_runs_beside_a_file_of_hooks() {
    let world = World::new();
    installed(&world, serde_json::json!({"strict": true, "mcpServers": {"a": {"command": "a"}}}), serde_json::json!([{"name": "demo", "source": "./demo"}]));
    world.write("cache/demo/hooks/hooks.json", r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"x"}]}]}}"#);
    assert_eq!(runs(&parts(&world.one(), Provider::Claude).servers), [("a", "a")]);
}

/// FOUND with claude 2.1.358 (2026-12-25): words that only describe the plugin don't stop it, whatever kind they are.
#[test]
fn an_odd_word_about_the_plugin_doesnt_stop_it() {
    let mut wrong = Vec::new();
    for word in [r#""repository":{"type":"git","url":"https://x"}"#, r#""description":null"#, r#""homepage":null"#, r#""license":{"type":"MIT"}"#, r#""keywords":"a""#, r#""skills":".""#, r#""skills":["./more","./../x"]"#] {
        let world = World::new();
        a_plugin(&world, ".claude/skills/demo", &format!(r#"{{"name":"demo",{word}}}"#));
        if state(&world.one(), Provider::Claude) != Some(&State::On) {
            wrong.push(word);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// A repository names as many plugins and needs as it likes: the list doesn't wait for that.
#[test]
fn many_needs_do_not_make_the_list_wait() {
    let world = World::new();
    let needs = vec!["\"a\""; 16_000].join(",");
    for at in 0..20 {
        for folder in ["project/.claude/skills", ".claude/skills"] {
            world.write(&format!("{folder}/p{at}/.claude-plugin/plugin.json"), &format!(r#"{{"name":"p{at}","dependencies":[{needs}]}}"#));
        }
    }
    let on: Vec<String> = (0..4500).map(|at| format!("\"{at:x}@\":true")).collect();
    world.write("project/.claude/settings.json", &format!(r#"{{"enabledPlugins":{{{}}}}}"#, on.join(",")));
    let start = std::time::Instant::now();
    let all = read(&world.sources());
    assert!(start.elapsed() < std::time::Duration::from_secs(10), "{:?}", start.elapsed());
    assert!(all.plugins.iter().filter_map(|listed| state(listed, Provider::Claude)).all(|state| *state != State::On));
}

/// FOUND with claude 2.1.358 (2026-12-25), each of them.
#[test]
fn a_mistake_in_a_part_of_the_manifest_stops_the_whole_plugin() {
    let is_on = |more: &str| {
        let world = World::new();
        a_plugin(&world, ".claude/skills/demo", &format!(r#"{{"name":"demo",{more}}}"#));
        state(&world.one(), Provider::Claude) == Some(&State::On)
    };
    for bad in [
        r#""mcpServers":{"s":{}}"#, r#""mcpServers":{"s":{"command":5}}"#, r#""mcpServers":{"s":{"type":"zz","url":"u"}}"#, r#""mcpServers":"https://x/m.json""#, r#""mcpServers":["m.json"]"#, r#""mcpServers":[3]"#,
        r#""hooks":"https://x/h.json""#, r#""hooks":["h.json"]"#, r#""hooks":[5]"#, r#""lspServers":"l.json""#, r#""lspServers":"https://x/l.json""#, r#""lspServers":{"s":{"command":"x"}}"#,
        r#""commands":{"x":{"content":"a","source":"./a.md"}}"#, r#""commands":{"x":{"content":"a","description":5}}"#, r#""userConfig":{"a":5}"#, r#""userConfig":[]"#, r#""userConfig":{"a":{"type":"string"}}"#, r#""settings":[]"#,
        r#""outputStyles":"s""#, r#""outputStyles":5"#, r#""themes":"t""#, r#""monitors":"m.json""#, r#""workflows":5"#, r#""channels":5"#, r#""experimental":{"monitors":5}"#,
    ] {
        assert!(!is_on(bad), "{bad}");
    }
    for good in [r#""mcpServers":{"s":{"command":"c"},"t":{"type":"http","url":"u"}}"#, r#""mcpServers":"https://x/m.mcpb""#, r#""hooks":["./h.json",{"Stop":[]}]"#, r#""lspServers":{"s":{"command":"x","extensionToLanguage":{".a":"a"}}}"#, r#""userConfig":{"a":{"type":"string","title":"t","description":"d"}}"#, r#""experimental":5"#, r#""outputStyles":"./s""#] {
        assert!(is_on(good), "{good}");
    }
    for name in ["a\u{7}b", "a\\b", "a b"] {
        let world = World::new();
        a_plugin(&world, ".claude/skills/demo", &serde_json::json!({"name": name}).to_string());
        assert_ne!(state(&world.one(), Provider::Claude), Some(&State::On), "{name:?}");
    }
}

#[test]
fn a_skill_in_the_usual_folder_that_is_named_again_goes_by_its_folder() {
    let world = World::new();
    a_plugin(&world, ".claude/skills/demo", r#"{"name":"demo","skills":["./skills/s1"]}"#);
    world.write(".claude/skills/demo/skills/s1/SKILL.md", "---\nname: other\n---\nx");
    assert_eq!(parts(&world.one(), Provider::Claude).skills, ["s1"]);
}

#[cfg(unix)]
#[test]
fn a_marketplace_with_an_odd_name_or_a_folder_that_leads_out_of_it_brings_nothing() {
    for name in ["", "my market"] {
        let world = World::new();
        in_a_folder_market(&world, &serde_json::json!({"name": "demo", "source": "./demo"}));
        world.write("markets/market/.claude-plugin/marketplace.json", &serde_json::json!({"name": name, "owner": {"name": "me"}, "plugins": [{"name": "demo", "source": "./demo"}]}).to_string());
        assert!(matches!(state(&world.one(), Provider::Claude), Some(State::Broken(why)) if why.contains("can't read the marketplace")), "{name:?}");
    }
    let world = World::new();
    in_a_folder_market(&world, &serde_json::json!({"name": "demo", "source": "./out"}));
    demo(&world.at("elsewhere"));
    std::os::unix::fs::symlink(world.at("elsewhere"), world.at("markets/market/out")).unwrap();
    assert!(matches!(state(&world.one(), Provider::Claude), Some(State::Broken(why)) if why.contains("outside of itself")));
}

/// FOUND with claude 2.1.358 (2026-12-26): it loads each of these, and runs their hooks.
#[cfg(unix)]
#[test]
fn a_manifest_that_only_kael_cant_read_is_not_said_to_load_nothing() {
    let deep = format!(r#"{{"name":"demo","x":{}{}}}"#, "[".repeat(200), "]".repeat(200));
    let long = format!(r#"{{"name":"demo","x":"{}"}}"#, "a".repeat(70 * 1024));
    let mut wrong = Vec::new();
    for (what, text) in [("long", long.as_bytes()), ("number", br#"{"name":"demo","x":1e999}"#), ("latin-1", b"{\"name\":\"demo\",\"description\":\"caf\xe9\"}"), ("surrogate", br#"{"name":"demo","description":"\ud83d"}"#), ("deep", deep.as_bytes()), ("a link", b"")] {
        let world = World::new();
        a_plugin(&world, ".claude/skills/demo", r#"{"name":"demo"}"#);
        let manifest = world.at(".claude/skills/demo/.claude-plugin/plugin.json");
        if what == "a link" {
            std::fs::rename(&manifest, world.at("shared.json")).unwrap();
            std::os::unix::fs::symlink(world.at("shared.json"), &manifest).unwrap();
        } else {
            std::fs::write(&manifest, text).unwrap();
        }
        if state(&world.one(), Provider::Claude) != Some(&State::Installed) || parts(&world.one(), Provider::Claude).unread != [".claude-plugin/plugin.json"] {
            wrong.push(what);
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn a_bundle_at_an_address_can_end_in_dxt() {
    let world = World::new();
    a_plugin(&world, ".claude/skills/demo", r#"{"name":"demo","mcpServers":"https://x/m.dxt"}"#);
    assert_eq!(state(&world.one(), Provider::Claude), Some(&State::On));
}

/// FOUND with claude 2.1.358 (2026-12-26). Without the look in its own marketplace, or with one in any, no other test fails.
#[test]
fn a_plugin_of_a_marketplace_needs_one_of_the_same_marketplace_unless_it_names_another() {
    use serde_json::json;
    let world = World::new();
    let manifest = |name: &str, needs: serde_json::Value| a_plugin(&world, &format!("markets/market/{name}"), &json!({"name": name, "dependencies": needs}).to_string());
    world.market("market", "directory", &json!([{"name": "demo", "source": "./demo"}, {"name": "base", "source": "./base"}]));
    world.write(".claude/settings.json", r#"{"enabledPlugins":{"demo@market":true,"base@market":true}}"#);
    let stands = || state(read(&world.sources()).plugins.iter().find(|listed| listed.name == "demo").unwrap(), Provider::Claude).cloned();
    manifest("base", json!([]));
    manifest("demo", json!(["base"]));
    assert_eq!(stands(), Some(State::On));
    a_plugin(&world, ".claude/skills/mine", r#"{"name":"mine"}"#);
    manifest("demo", json!(["mine"]));
    assert!(matches!(stands(), Some(State::Broken(_))), "it is in no marketplace");
}

/// Kael deletes what it just added when these two differ.
#[test]
fn what_claude_code_writes_down_of_an_entry_is_no_other_plugin() {
    for (entry, declared) in [
        (
            serde_json::json!({"name": "demo", "source": "./demo", "strict": false, "lspServers": {"go": {"command": "gopls", "extensionToLanguage": {".go": "go"}}}}),
            serde_json::json!({"lspServers": {"go": {"command": "gopls", "extensionToLanguage": {".go": "go"}, "transport": "stdio"}}, "strict": false, "relativeSource": "./demo"}),
        ),
        (serde_json::json!({"name": "demo", "source": {"source": "github", "repo": "o/r"}}), serde_json::json!({"strict": true, "sourceIsExternal": true})),
    ] {
        let world = World::new();
        installed(&world, declared, serde_json::json!([entry.clone()]));
        let read = Unpacked::read(std::path::Path::new(&world.at("cache/demo")), &entry, Provider::Claude);
        let seen = market::with_what_it_says_now(&world.at(".claude/plugins"), "demo@market", &world.at("cache/demo")).unwrap();
        assert!(seen.parts.mark() == read.files.parts.mark() && seen.says_as(&read.files), "{entry}");
        assert!(!format!("{:?}", parts(&world.one(), Provider::Claude)).contains("sourceIsExternal"));
    }
}

#[test]
fn a_setting_that_the_manifest_and_the_file_have_stands_there_once() {
    let world = World::new();
    a_plugin(&world, ".claude/skills/demo", r#"{"name":"demo","settings":{"agent":"boss","env":{"A":"1"}}}"#);
    world.write(".claude/skills/demo/settings.json", r#"{"agent":"boss","env":{"A":"2"}}"#);
    let one = world.one();
    let mut names: Vec<&str> = parts(&one, Provider::Claude).programs.iter().filter(|program| program.kind == "settings").map(|program| program.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["agent", "env", "env"], "two that differ both stay");
}

/// The hooks and servers of the only plugin that Claude Code doesn't run.
fn never_run(world: &World) -> Vec<String> {
    let one = world.one();
    let parts = parts(&one, Provider::Claude);
    let hooks = parts.hooks.iter().filter(|hook| hook.never_runs).map(|hook| command(hook).to_string());
    hooks.chain(parts.servers.iter().filter(|server| server.never_runs).map(|server| server.name.clone())).collect()
}

/// FOUND with claude 2.1.358 (2026-12-25), each of them.
#[test]
fn a_hook_that_claude_code_never_runs_is_listed_and_told_apart() {
    use serde_json::json;
    let list = |command: &str| json!([{"hooks": [{"type": "command", "command": command}]}]);
    let events = |command: &str| json!({"Stop": list(command)});
    let of = |manifest: serde_json::Value, file: serde_json::Value| {
        let world = World::new();
        let mut whole = json!({"name": "demo"});
        whole["hooks"] = manifest;
        whole.as_object_mut().unwrap().retain(|_, value| !value.is_null());
        a_plugin(&world, ".claude/skills/demo", &whole.to_string());
        world.write(".claude/skills/demo/hooks/hooks.json", &file.to_string());
        world.write(".claude/skills/demo/h.json", &json!({"hooks": events("named")}).to_string());
        (parts(&world.one(), Provider::Claude).hooks.len(), never_run(&world))
    };
    let none = || json!(null);
    let file = |command: &str| json!({"hooks": events(command)});
    assert_eq!(of(none(), events("bare")), (1, vec!["bare".into()]));
    assert_eq!(of(none(), json!({"hooks": {"Stop": [{"type": "command", "command": "flat"}, list("runs")[0]]}})), (2, vec!["flat".into()]));
    assert_eq!(of(file("twice"), file("file")), (2, vec!["twice".into()]));
    assert_eq!(of(events("own"), file("file")), (2, vec![]));
    let both = json!({"hooks": events("twice"), "SessionStart": list("beside"), "modules": null});
    assert_eq!(of(both, file("file")), (3, vec!["twice".into()]), "it runs those beside the second `hooks`");
    assert_eq!(of(json!("./h.json"), file("file")), (2, vec![]));
    assert_eq!(of(none(), json!({"hooks": {"NewOne": list("new")}})), (1, vec![]), "Claude Code can have learnt of the event since");
}

/// FOUND with claude 2.1.358 (2026-12-25).
#[test]
fn of_the_hooks_that_the_marketplace_names_claude_code_runs_its_own_and_none_in_a_file() {
    use serde_json::json;
    let events = |event: &str, command: &str| json!({event: [{"hooks": [{"type": "command", "command": command}]}]});
    let of = |hooks: serde_json::Value| {
        let world = World::new();
        in_a_folder_market(&world, &json!({"name": "demo", "source": "./demo", "hooks": hooks}));
        a_plugin(&world, "markets/market/demo", &json!({"name": "demo", "hooks": [events("Stop", "own-stop"), events("SessionStart", "own-start"), "./both.json"]}).to_string());
        world.write("markets/market/demo/h.json", &json!({"hooks": events("Stop", "named")}).to_string());
        world.write("markets/market/demo/both.json", &json!({"hooks": events("Stop", "both")}).to_string());
        never_run(&world)
    };
    assert_eq!(of(events("Stop", "entrys")), ["own-stop"]);
    let none: [&str; 0] = [];
    assert_eq!(of(json!([events("Stop", "entrys")])), none, "it runs none of a list of the marketplace's, and all of the plugin's");
    for odd in [json!({"Stop": [{"type": "command", "command": "flat"}]}), json!({"Stop": [], "NewOne": []}), json!({"Stop": [{"hooks": [{"type": "odd"}]}]}), json!({"Stop": [{"matcher": 5, "hooks": []}]}), json!({"Stop": [], "SessionStart": {}})] {
        assert!(!of(odd.clone()).iter().any(|command| command.starts_with("own")), "it takes nothing of an entry with a mistake: {odd}");
    }
    assert_eq!(of(json!(["./h.json", "./both.json"])), ["named"]);
}

/// FOUND with claude 2.1.358 (2026-12-25).
#[test]
fn a_server_that_claude_code_never_starts_is_listed_and_told_apart_and_a_yes_covers_it() {
    let world = World::new();
    a_plugin(&world, ".claude/skills/demo", r#"{"name":"demo","mcpServers":{"own":{"url":"https://x"},"twice":{"command":"later","disabled":true}}}"#);
    world.write(
        ".claude/skills/demo/.mcp.json",
        r#"{"mcpServers":{"ok":{"command":"c"},"http":{"type":"http","url":"https://x"},"nothing":{},"words":{"command":"c","args":"y"},"number":{"command":"c","args":[1]},"kindless":{"url":"https://x"},"off":{"command":"c","disabled":true},"far":{"type":"http","url":"https://x","args":"y"},"far-off":{"type":"sse","url":"https://x","args":[1],"disabled":true},"twice":{"command":"first"}}}"#,
    );
    assert_eq!(never_run(&world), ["kindless", "nothing", "number", "words"], "it starts one that says it is switched off");
    let mark = |text: &str| {
        world.write(".claude/skills/demo/.mcp.json", text);
        parts(&world.one(), Provider::Claude).mark()
    };
    assert_ne!(mark(r#"{"mcpServers":{"off":{"command":"a","disabled":true}}}"#), mark(r#"{"mcpServers":{"off":{"command":"b","disabled":true}}}"#));
}

#[test]
fn settings_that_turn_all_hooks_off_are_told_of_where_a_plugin_has_one() {
    let notes = |file: &str, text: &str, project: &str| {
        let world = World::new();
        world.in_claude(true);
        world.write(file, text);
        world.write("project/.claude/settings.json", project);
        read(&world.sources()).left_out
    };
    let own = r#"{"enabledPlugins":{"demo@market":true},"disableAllHooks":true}"#;
    assert!(notes(".claude/settings.json", own, "")[0].contains("disableAllHooks"));
    assert!(notes(".claude/settings.json", own, r#"{"disableAllHooks":false}"#).is_empty());
    assert!(notes(".claude/settings.json", &own.replace("market\":true", "market\":false"), "").is_empty(), "none of a plugin's would run anyway");
    assert!(notes("managed.json", r#"{"allowManagedHooksOnly":true}"#, "")[0].contains("only the hooks that it sets"));
    assert!(notes("managed.json", r#"{"disableAllHooks":true}"#, "")[0].contains("turned all hooks off"));
}

/// FOUND with claude 2.1.358 (2026-12-26), each of them.
#[test]
fn hooks_that_run_are_not_said_to_be_off() {
    let has_a_note = |own: &str, managed: &[(&str, &str)]| {
        let world = World::new();
        world.in_claude(true);
        world.write(".claude/settings.json", &format!(r#"{{"enabledPlugins":{{"demo@market":true}}{own}}}"#));
        managed.iter().for_each(|(file, text)| world.write(file, text));
        !read(&world.sources()).left_out.is_empty()
    };
    const OFF: &str = r#","disableAllHooks":true"#;
    let more = "managed.d/9.json";
    assert!(has_a_note(OFF, &[]) && !has_a_note(OFF, &[("managed.json", r#"{"disableAllHooks":false}"#)]));
    for key in ["disableAllHooks", "allowManagedHooksOnly"] {
        let [on, off] = [true, false].map(|is| format!(r#"{{"{key}":{is}}}"#));
        assert!(!has_a_note("", &[("managed.json", &on), (more, &off)]), "{key}");
        assert!(has_a_note("", &[("managed.json", &off), (more, &on)]) && has_a_note("", &[("managed.json", &on), (more, "{}")]), "{key}");
    }
    for odd in [r#""env":5"#, r#""model":5"#, r#""permissions":{"allow":"x"}"#, r#""hooks":{"Stop":5}"#] {
        assert!(!has_a_note(&format!("{OFF},{odd}"), &[]), "{odd}");
    }
    let right = r#","env":{"A":"b"},"model":"opus","permissions":{"allow":["Bash(git log:*)","Read"],"defaultMode":"plan"},"extraKnownMarketplaces":{"market":{"source":{"source":"github","repo":"a/b"}}}"#;
    assert!(has_a_note(&format!("{OFF}{right}"), &[]));
}

/// FOUND with claude 2.1.358 (2026-12-25): it reads nothing of such a file, and has the plugin off.
#[test]
fn settings_that_claude_code_reads_nothing_of_turn_no_plugin_on() {
    let world = World::new();
    world.in_claude(true);
    world.write(".claude/settings.json", r#"{"enabledPlugins":{"demo@market":true},"permissions":"x"}"#);
    let all = read(&world.sources());
    assert_eq!(state(&all.plugins[0], Provider::Claude), Some(&State::Installed));
    assert!(all.unread[0].contains("\"permissions\""), "{:?}", all.unread);
    world.write(".claude/settings.json", r#"{"enabledPlugins":{"demo@market":true},"permissions":{"allow":[]}}"#);
    assert_eq!(state(&world.one(), Provider::Claude), Some(&State::On));
}

/// FOUND with claude 2.1.358 (2026-12-25).
#[test]
fn an_entry_that_claude_code_cant_read_brings_nothing_or_leaves_the_installed_copy() {
    use serde_json::json;
    for odd in [json!({"hooks": {"hooks": {"Stop": []}}}), json!({"agents": "./agents"}), json!({"agents": ["./agents/a.md", "./agents"]})] {
        let world = World::new();
        let mut entry = json!({"name": "demo", "source": "./demo"});
        entry.as_object_mut().unwrap().extend(odd.as_object().unwrap().clone());
        in_a_folder_market(&world, &entry);
        assert!(matches!(state(&world.one(), Provider::Claude), Some(State::Broken(why)) if why.contains("what its marketplace says of it")), "{odd}");
        a_plugin(&world, "cache/demo", r#"{"name":"demo"}"#);
        world.write(".claude/plugins/installed_plugins.json", &json!({"plugins": {"demo@market": [{"scope": "user", "installPath": world.at("cache/demo"), "version": "1"}]}}).to_string());
        let one = world.one();
        let claudes = one.by(Provider::Claude).unwrap();
        assert_eq!((&claudes.state, claudes.folder().unwrap()), (&State::Installed, world.at("cache/demo").as_path()), "{odd}");
    }
    let world = World::new();
    in_a_folder_market(&world, &json!({"name": "demo", "source": "./demo", "hooks": {"Stop": []}, "agents": ["./agents/a.md"]}));
    assert_eq!(state(&world.one(), Provider::Claude), Some(&State::On));
}

/// FOUND with claude 2.1.358 (2026-12-25), each name.
#[test]
fn commands_skills_and_agents_have_the_names_that_claude_code_gives_them() {
    let world = World::new();
    a_plugin(&world, ".claude/skills/demo", r#"{"name":"demo","skills":["./more/k"]}"#);
    let write = |path: &str, text: &str| world.write(&format!(".claude/skills/demo/{path}"), text);
    write("commands/k/SKILL.md", "Go");
    write("commands/k/z.md", "Run !`z`");
    write("commands/k/below/y.md", "Go !`y`");
    write("commands/low/skill.md", "Go");
    write("commands/UP.MD", "Go");
    write("agents/a.md", "---\nname: cm # note\n---\nx");
    write("agents/b.md", "---\nname: \"b # c\" # note\n---\nx");
    write("agents/c.md", "---\nname: # note\n---\nx");
    write("agents/d.md", "---\nname: first\nname: last\n---\nx");
    write("agents/e.md", "---\n\"name\": quoted\n---\nx");
    write("agents/f.md", "---\nname: ~\n---\nx");
    write("agents/g.md", "---\nname: 'it''s'\n---\nx");
    write("agents/h.md", "---\nname: \"g\\\"h\"\n---\nx");
    write("SKILL.md", "---\nname: root\n---\nx");
    write("more/k/SKILL.md", "---\nname: said\n---\nx");
    let one = world.one();
    let holds = parts(&one, Provider::Claude);
    assert_eq!(holds.commands, ["UP.MD", "c", "k", "low"], "a `SKILL.md` is the only one of its folder and of all below");
    for command in ["z", "y"] {
        assert!(holds.programs.iter().any(|program| program.entry["command"] == command), "a yes covers it all the same: {:?}", holds.programs);
    }
    assert_eq!(holds.agents, ["cm", "b # c", "c", "last", "quoted", "f", "it's", "g\"h"]);
    assert_eq!(holds.skills, ["root", "said"], "its own `SKILL.md` counts where there is no folder `skills`");
    write("commands/skill.md", "Go");
    assert_eq!(parts(&world.one(), Provider::Claude).commands, ["commands"], "one in the folder itself goes by its name too");
    write("SKILL.md", "---\nname: null\n---\nx");
    assert_eq!(parts(&world.one(), Provider::Claude).skills, ["demo", "said"]);
    write(".claude-plugin/plugin.json", r#"{"name":"demo","commands":["./commands/skill.md","./commands/c.md"]}"#);
    assert_eq!(parts(&world.one(), Provider::Claude).commands, ["c", "skill"], "files that are named count each by itself");
    write(".claude-plugin/plugin.json", r#"{"name":"demo","commands":{"m":{"source":"./commands/c.md"},"gone":{"source":"./nope.md"}}}"#);
    assert_eq!(parts(&world.one(), Provider::Claude).commands, ["m"]);
}

#[test]
fn many_long_agents_do_not_make_the_list_wait() {
    let world = World::new();
    a_plugin(&world, ".claude/skills/demo", r#"{"name":"demo"}"#);
    let text = format!("---\nname: a\n---\n{}", "Check this line.\n".repeat(3500));
    (0..800).for_each(|at| world.write(&format!(".claude/skills/demo/agents/a{at}.md"), &text));
    let folder = world.at(".claude/skills/demo");
    let start = std::time::Instant::now();
    assert_eq!(parts::of(&folder, &parts::Manifest::of(&folder, Provider::Claude), Provider::Claude).agents.len(), 800);
    assert!(start.elapsed() < std::time::Duration::from_secs(if cfg!(windows) { 10 } else { 1 }), "it took {:?}", start.elapsed());
}

/// FOUND with claude 2.1.358 (2026-12-25): of the installs for a worktree and for its main folder it takes
/// the first in its file.
#[test]
fn in_a_worktree_an_install_for_the_main_folder_is_as_near() {
    let world = World::new();
    world.in_claude(true);
    let git = |words: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(world.at("project")).args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(words).output().unwrap().status.success());
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "x"]);
    git(&["worktree", "add", "-q", "../tree"]);
    demo(&world.at("cache/two"));
    let install = |project: &str, at: &str| serde_json::json!({"projectPath": world.at(project), "installPath": world.at(at)});
    for (all, folder) in [([install("project", "cache/demo"), install("tree", "cache/two")], "cache/demo"), ([install("tree", "cache/two"), install("project", "cache/demo")], "cache/two")] {
        world.write(".claude/plugins/installed_plugins.json", &serde_json::json!({"plugins": {"demo@market": all}}).to_string());
        let read = read(&Sources { dir: world.at("tree"), ..world.sources() });
        assert_eq!(read.plugins[0].by(Provider::Claude).unwrap().folder().unwrap(), world.at(folder));
    }
    std::fs::create_dir_all(world.at("project/sub")).unwrap();
    std::fs::create_dir_all(world.at("other")).unwrap();
    let [main, tree, sub, other] = [("project", "cache/demo"), ("tree", "cache/two"), ("project/sub", "cache/two"), ("other", "cache/two")].map(|(project, at)| install(project, at));
    for (all, dir, folder) in [([&tree, &main], "project", "cache/two"), ([&sub, &main], "project", "cache/two"), ([&main, &sub], "project/sub", "cache/demo"), ([&other, &tree], "project", "cache/two"), ([&other, &main], "tree", "cache/demo")] {
        world.write(".claude/plugins/installed_plugins.json", &serde_json::json!({"plugins": {"demo@market": all}}).to_string());
        let read = read(&Sources { dir: world.at(dir), ..world.sources() });
        let shown: Vec<_> = read.plugins.iter().filter_map(|listed| listed.by(Provider::Claude)).map(|held| (held.folder().unwrap().to_path_buf(), held.state.clone())).collect();
        assert_eq!(shown, [(world.at(folder), State::On)], "{all:?} in {dir}");
    }
}

/// Where only the pointer of a worktree says which repository it is of, nobody can tell which copy runs.
#[test]
fn of_two_installs_both_count_where_it_is_not_sure_that_the_first_is_for_this_repository() {
    let world = World::new();
    world.in_claude(true);
    demo(&world.at("cache/two"));
    std::fs::create_dir_all(world.at("project/.git/worktrees/tree")).unwrap();
    world.write("tree/.git", &format!("gitdir: {}\n", world.at("project/.git/worktrees/tree").display()));
    let install = |project: &str, at: &str| serde_json::json!({"projectPath": world.at(project), "installPath": world.at(at)});
    let states = |all: [serde_json::Value; 2]| {
        world.write(".claude/plugins/installed_plugins.json", &serde_json::json!({"plugins": {"demo@market": all}}).to_string());
        read(&world.sources()).plugins.iter().filter_map(|listed| listed.by(Provider::Claude)).map(|held| (held.folder().unwrap().to_path_buf(), held.state.clone())).collect::<Vec<_>>()
    };
    let (tree, main) = (install("tree", "cache/two"), install("project", "cache/demo"));
    let mut both = states([tree.clone(), main.clone()]);
    both.sort_by_key(|(folder, _)| folder.clone());
    assert_eq!(both, [(world.at("cache/demo"), State::On), (world.at("cache/two"), State::Installed)]);
    assert_eq!(states([main, tree]), [(world.at("cache/demo"), State::On)]);
}

/// FOUND with claude 2.1.358 (2026-12-25).
#[test]
fn a_need_or_a_switch_of_another_kind_stops_the_plugin_and_a_marketplace_that_settings_name_can_come() {
    for bad in [r#""dependencies":"other""#, r#""defaultEnabled":"no""#] {
        let world = World::new();
        a_plugin(&world, ".claude/skills/demo", &format!(r#"{{"name":"demo",{bad}}}"#));
        assert!(matches!(state(&world.one(), Provider::Claude), Some(State::Broken(_))), "{bad}");
    }
    let world = World::new();
    world.in_claude(true);
    world.write(".claude/plugins/known_marketplaces.json", "{}");
    assert!(matches!(state(&world.one(), Provider::Claude), Some(State::Broken(_))));
    world.write(".claude/settings.json", r#"{"enabledPlugins":{"demo@market":true},"extraKnownMarketplaces":{"market":{"source":{"source":"github","repo":"a/b"}}}}"#);
    assert_eq!(state(&world.one(), Provider::Claude), Some(&State::Installed));
}

#[cfg(unix)]
#[test]
fn an_install_for_a_folder_that_is_a_link_now_leaves_the_next_one_in() {
    let world = World::new();
    world.in_claude(true);
    demo(&world.at("cache/two"));
    std::fs::create_dir_all(world.at("project/.git")).unwrap();
    std::os::unix::fs::symlink(world.at("project"), world.at("old")).unwrap();
    let install = |project: &str, at: &str| serde_json::json!({"projectPath": world.at(project), "installPath": world.at(at)});
    world.write(".claude/plugins/installed_plugins.json", &serde_json::json!({"plugins": {"demo@market": [install("old", "cache/demo"), install("project", "cache/two")]}}).to_string());
    let two = read(&world.sources()).plugins.into_iter().filter_map(|listed| listed.by(Provider::Claude).cloned()).find(|held| held.folder().unwrap() == world.at("cache/two")).unwrap();
    assert_eq!(two.state, State::On);
}
