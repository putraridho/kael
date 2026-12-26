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
