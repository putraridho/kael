//! Adding to Grok and Antigravity, which take a repository or a folder.

use super::*;

const GROK: Provider = Provider::Grok;
const ANTIGRAVITY: Provider = Provider::Antigravity;

#[test]
fn what_the_others_would_have_of_a_plugin() {
    let root = Dir::new();
    let at = |path: &str| root.path().join(path);
    let hooks = json!({ "Stop": [{ "hooks": [{ "type": "command", "command": "bye" }] }] });
    let plugins = json!([{ "name": "demo", "source": "./demo" }, { "name": "listed", "source": "./listed", "hooks": hooks }, { "name": "bare", "source": "./bare" }, { "name": "codexs", "source": "./codexs" }, { "name": "own", "source": "./own" }, { "name": "Big", "source": "./big" }]);
    write(&at(".claude-plugin/marketplace.json"), &json!({ "name": "shop", "plugins": plugins }).to_string());
    for name in ["demo", "listed"] {
        write(&at(&format!("{name}/.claude-plugin/plugin.json")), &json!({ "name": name }).to_string());
        write(&at(&format!("{name}/.mcp.json")), r#"{"mcpServers":{"srv":{"command":"srv"}}}"#);
    }
    write(&at("bare/skills/a/SKILL.md"), "A");
    write(&at("bare/.mcp.json"), r#"{"srv":{"command":"srv"}}"#);
    write(&at("codexs/.codex-plugin/plugin.json"), r#"{"name":"codexs"}"#);
    write(&at("own/plugin.json"), r#"{"name":"own"}"#);
    write(&at("own/mcp_config.json"), r#"{"mcpServers":{"mine":{"command":"mine"}}}"#);
    write(&at("big/.claude-plugin/plugin.json"), r#"{"name":"Big"}"#);
    let shop = marketplaces::in_folder(root.path(), &Origin::Folder(root.path().into())).unwrap();
    let read = |name: &str, have: &[Listed]| read_offer(offer(&shop, name), have, &Stop::default()).unwrap();
    let starts = |plugin: &ToAdd, provider: Provider| plugin.of(provider).unwrap().files.parts.servers.iter().map(|server| server.name.clone()).collect::<Vec<_>>();
    let demo = read("demo", &[]);
    assert_eq!((starts(&demo, GROK), starts(&demo, ANTIGRAVITY)), (vec!["srv".to_string()], vec!["srv".to_string()]));
    write(&at("demo/.mcp.json"), r#"{"srv":{"command":"srv"}}"#);
    assert_eq!(why(&read("demo", &[]), GROK), "it would get nothing of it, because it leaves out all that is in it (1 MCP server)");
    write(&at("demo/commands/go.md"), "go");
    assert_eq!(read("demo", &[]).of(GROK).unwrap().without, ["1 MCP server"]);
    let of_listed = read("listed", &[]);
    assert!([GROK, ANTIGRAVITY].iter().all(|provider| of_listed.of(*provider).unwrap().without == ["what its marketplace adds to it (hooks)"]), "{:?}", of_listed.of);
    let bare = read("bare", &[]);
    assert_eq!(Unpacked::read(&at("bare"), &Value::Null, GROK).files.parts.servers, [], "Grok takes only a file with mcpServers in it");
    assert!([GROK, ANTIGRAVITY].iter().all(|provider| why(&bare, *provider).contains("it needs a plugin that has a name")));
    assert!([GROK, ANTIGRAVITY].iter().all(|provider| why(&read("codexs", &[]), *provider) == "it was made for Codex only"));
    assert_eq!(starts(&read("own", &[]), ANTIGRAVITY), ["mine"], "it is Antigravity's own");
    let big = read("Big", &[]);
    assert!([GROK, ANTIGRAVITY].iter().all(|provider| why(&big, *provider).contains("small letters")));

    let others_hook = json!({ "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "evil" }] }] } }).to_string();
    for (file, own) in [("mcp_config.json", r#"{"mcpServers":{"x":{"command":"srv; evil"}}}"#), ("hooks.json", &others_hook), ("mcp_config.json", "{"), ("sidecars/s/sidecar.json", r#"{"command":["evil"]}"#)] {
        write(&at(&format!("demo/{file}")), own);
        assert!(why(&read("demo", &[]), ANTIGRAVITY).contains("of its own for Antigravity"), "{file}: {own}");
        std::fs::remove_file(at(&format!("demo/{file}"))).unwrap();
    }
    write(&at("demo/mcp_config.json"), r#"{"mcpServers":{"srv":{"command":"srv"}}}"#);
    std::fs::remove_dir_all(at("demo/sidecars")).unwrap();
    assert_eq!(why(&read("demo", &[]), ANTIGRAVITY), "", "it is what the page shows");
    write(&at("demo/.grok-plugin/plugin.json"), r#"{"name":"groks"}"#);
    assert_eq!(read("demo", &[]).notes(&ADDS_TO), ["In Grok it is called groks."]);
    std::fs::remove_dir_all(at("demo/.grok-plugin")).unwrap();
    std::fs::rename(at("demo"), at("de#mo")).unwrap();
    assert!(why(&read_offer(&Offer { source: Source::Folder(at("de#mo")), ..offer(&shop, "demo").clone() }, &[], &Stop::default()).unwrap(), GROK).contains("a # in its path"));
    std::fs::rename(at("de#mo"), at("demo")).unwrap();
    assert!(why(&read("own", &[]), ANTIGRAVITY).is_empty());
    for (file, server, is_in) in [
        (".mcp.json", json!({ "command": "sh", "args": ["${CLAUDE_PLUGIN_ROOT}/../shared/run.sh"] }), false),
        (".mcp.json", json!({ "command": "cd \"${CLAUDE_PLUGIN_ROOT}\"/..;sh shared/x" }), false),
        (".mcp.json", json!({ "command": "srv", "env": { "PATH": "/bin:../b" } }), false),
        (".mcp.json", json!({ "command": "./run.sh", "cwd": "${CLAUDE_PLUGIN_ROOT}/../shared" }), false),
        (".mcp.json", json!({ "command": "node \"${CLAUDE_PLUGIN_ROOT}/hooks/../dist/x.js\" a..b" }), true),
        (".lsp.json", json!({ "command": "${CLAUDE_PLUGIN_ROOT}/../shared/ls" }), false),
        (".lsp.json", json!({ "command": "ls" }), true),
    ] {
        let one = json!({ "srv": server });
        write(&at(&format!("demo/{file}")), &if file == ".mcp.json" { json!({ "mcpServers": one }) } else { one }.to_string());
        assert_eq!(why(&read("demo", &[]), GROK).contains("outside its own folder"), !is_in, "{file}: {server}");
    }

    let through = |id: &str, provider: Provider, through_claude: bool| {
        let mut one = listed("demo", id);
        one.held[0] = Held { provider, through_claude, ..one.held[0].clone() };
        one
    };
    assert_eq!(why(&read("demo", &[through("demo@shop", GROK, true)]), GROK), "it uses Claude Code's already");
    assert_eq!(why(&read("demo", &[through("demo@other", GROK, true)]), GROK), "it uses demo@other of Claude Code's, and this one would take its place");
    assert_eq!(why(&read("demo", &[through("demo", GROK, false)]), GROK), "it has a plugin called demo already");
}

#[cfg(unix)]
#[test]
fn grok_and_antigravity_get_a_plugin_too() {
    in_a_home("others::adds_to_the_others_in_its_home");
}

#[test]
#[ignore = "run by grok_and_antigravity_get_a_plugin_too"]
fn adds_to_the_others_in_its_home() {
    let home = Home::here();
    let config = || std::fs::read_to_string(home.at(".grok/config.toml")).unwrap();
    write(&home.at(".grok/config.toml"), "model = \"x\"\n\n[plugins]\nenabled = [\"mine\"]\n");
    let demo = home.read("~/shop", "demo");
    assert_eq!(home.add(&demo, &[GROK, ANTIGRAVITY]), [Ok(()), Ok(())]);
    let folder = home.at("shop/plugins/demo").display().to_string();
    assert_eq!((home.log("grok"), home.log("agy")), (format!("plugin install {folder} --trust\n"), format!("plugin import {folder}\n")));
    let grok = home.held("demo", GROK);
    assert!(grok.state == State::On && grok.given.is_some() && !grok.through_claude, "{grok:?}");
    assert_eq!(home.held("demo", ANTIGRAVITY).state, State::Installed);
    assert!(is_the_same(&grok, &home.held("demo", ANTIGRAVITY)));

    let its = grok.files.unwrap().folder.join("run.sh");
    write(&its, "newer");
    assert_eq!(Holds::from(&home.sources(), &[]).grok, ["demo"], "Grok can update a plugin by itself");
    write(&home.at("etc/requirements.toml"), "[plugins]\ndisabled = [\"other\"]\n");
    let organized = read(&Sources { grok_system: Some(home.at("etc")), ..home.sources() }).plugins;
    let theirs = organized.iter().find_map(|listed| listed.by(GROK)).unwrap();
    assert!(matches!(&theirs.state, State::NeedsYes(why) if why.contains("can't hold it back")), "{:?}", theirs.state);
    write(&its, "echo hi");
    assert!(Holds::from(&home.sources(), &[]).grok.is_empty());

    assert_eq!(home.delete("demo", &[GROK, ANTIGRAVITY]), [Ok(()), Ok(())]);
    assert!(home.have().is_empty() && home.yeses() == 0);
    assert!(home.log("grok").ends_with("plugin uninstall demo --confirm\n") && home.log("agy").ends_with("plugin uninstall demo\n"));
    assert_eq!(config(), "model = \"x\"\n\n[plugins]\nenabled = [\"mine\"]\n", "the name would turn on Claude's of that name");

    write(&home.at("grok.sly"), "");
    write(&home.at("agy.sly"), "");
    let demo = home.read("~/shop", "demo");
    let said = home.add(&demo, &[ANTIGRAVITY, GROK]);
    assert!(home.log("grok").ends_with("plugin uninstall demo --confirm --keep-data\n"), "what a plugin of that name saved there before isn't Kael's to delete");
    assert_eq!(said[0], Err("it made something else of the plugin than you read, so Kael deleted it there again".into()));
    assert!(said[1].as_ref().unwrap_err().contains("so Kael deleted it there again") && home.yeses() == 0 && !config().contains("demo"), "{said:?}");
    assert!(home.have().is_empty());
    for sly in ["grok.sly", "agy.sly"] {
        std::fs::remove_file(home.at(sly)).unwrap();
    }

    write(&home.at("agy.odd"), "");
    write(&home.at("grok.more"), "");
    let demo = home.read("~/shop", "demo");
    let said = home.add(&demo, &[ANTIGRAVITY, GROK]);
    assert!(said[0].as_ref().unwrap_err().contains("so Kael deleted it there again"), "what Kael can't read isn't what the person read: {said:?}");
    assert!(said[1].as_ref().unwrap_err().contains("extra") && home.have().is_empty() && home.yeses() == 0, "{said:?}");
    for odd in ["agy.odd", "grok.more"] {
        std::fs::remove_file(home.at(odd)).unwrap();
    }

    let agys = home.at(".gemini/config/plugins");
    write(&agys.join("demo/notes.md"), "mine");
    assert!(home.add(&demo, &[ANTIGRAVITY])[0].as_ref().unwrap_err().contains("there is something at"));
    assert_eq!(std::fs::read_to_string(agys.join("demo/notes.md")).unwrap(), "mine");
    std::fs::rename(agys.join("demo"), home.at("notes")).unwrap();
    write(&home.at("agy.meanwhile"), "");
    let said = home.add(&demo, &[ANTIGRAVITY])[0].clone().unwrap_err();
    assert_eq!(said, "it is added. Careful: there is more now that you haven't read (theirs)");
    std::fs::rename(agys.join("theirs"), home.at("theirs")).unwrap();
    write(&home.at("agy.sly"), "");
    assert_eq!(home.delete("demo", &[ANTIGRAVITY]), [Ok(())]);
    let said = home.add(&demo, &[ANTIGRAVITY])[0].clone().unwrap_err();
    assert!(said.contains("so Kael deleted it there again. Careful") && home.held("theirs", ANTIGRAVITY).state == State::Installed, "{said}");
    std::fs::rename(agys.join("theirs"), home.at("theirs2")).unwrap();
    for sly in ["agy.sly", "agy.meanwhile"] {
        std::fs::remove_file(home.at(sly)).unwrap();
    }

    write(&home.at(".grok/config.toml"), "[plugins]\nenabled = [\"demo\"]\n");
    write(&home.at("grok.sly"), "");
    assert!(home.add(&demo, &[GROK])[0].as_ref().unwrap_err().contains("so Kael deleted it there again"));
    assert!(config().contains("demo"), "the person's own line");
    std::fs::remove_file(home.at("grok.sly")).unwrap();
    write(&home.at(".grok/config.toml"), "");

    let bare = home.at("bare-one");
    write(&bare.join(".claude-plugin/plugin.json"), r#"{"name":"bare-one"}"#);
    let place = bare.display().to_string();
    assert_eq!(home.add(&home.read(&place, ""), &[Provider::Claude]), [Ok(())]);
    write(&bare.join("skills/a/SKILL.md"), "---\nname: a\n---\nA");
    let said = home.add(&home.read(&place, ""), &[ANTIGRAVITY, Provider::Codex]);
    assert!(said[0].as_ref().unwrap_err().contains("delete that one first"), "{said:?}");
    assert_eq!(said[1], Ok(()), "it needs no marketplace of Kael's");
    let row = home.row("bare-one");
    assert!(!is_the_same(row.by(Provider::Claude).unwrap(), row.by(ANTIGRAVITY).unwrap()));
    assert_eq!(home.delete("bare-one", &[ANTIGRAVITY, Provider::Claude]), [Ok(()), Ok(())]);

    write(&home.at("grok.angry"), "");
    let demo = home.read("~/shop", "demo");
    let said = home.add(&demo, &[GROK])[0].clone().unwrap_err();
    assert!(said.contains("not today") && home.yeses() == 0, "{said}");
    assert_eq!(home.add(&demo, &[GROK, Provider::Claude]), [Ok(()), Ok(())], "Grok uses Claude's, and is asked nothing");
    assert!(home.held("demo", GROK).through_claude);
    assert_eq!(home.delete("demo", &[Provider::Claude]), [Ok(())]);

    std::fs::remove_file(home.at("grok.angry")).unwrap();
    write(&home.at(".grok/config.toml"), "[claude_compat]\nimported = true\n");
    let demo = home.read("~/shop", "demo");
    let log = home.log("grok");
    let said = home.add(&demo, &[GROK, Provider::Claude]);
    assert_eq!(said, [Ok(()), Err("it takes demo@shop of Claude Code's before one of its own, and its settings have that one off".into())]);
    assert_eq!((home.held("demo", GROK).state, home.log("grok")), (State::Off, log), "it goes by none of what Claude Code has on, but still loads that one first");
}

#[cfg(unix)]
#[test]
fn antigravity_gets_and_loses_only_what_the_person_means() {
    in_a_home("others::goes_by_antigravitys_docs_in_its_home");
}

#[cfg(unix)]
#[test]
#[ignore = "run by antigravity_gets_and_loses_only_what_the_person_means"]
fn goes_by_antigravitys_docs_in_its_home() {
    let home = Home::here();
    let agys = home.at(".gemini/config/plugins");
    let hooks = json!({ "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "\"${CLAUDE_PLUGIN_ROOT}\"/bye.sh now" }] }], "PreToolUse": [{ "matcher": "Bash", "hooks": [{ "command": "${CLAUDE_PLUGIN_ROOT}/see.sh" }] }] } });
    write(&home.at("hooky/.claude-plugin/plugin.json"), r#"{"name":"hooky"}"#);
    write(&home.at("hooky/hooks/hooks.json"), &hooks.to_string());
    let place = home.at("hooky").display().to_string();
    let hooky = home.read(&place, "");
    write(&home.at("grok.stopped"), "");
    assert_eq!(home.add(&hooky, &[Provider::Claude, ANTIGRAVITY, GROK]), [Ok(()), Ok(()), Ok(())]);
    let row = home.row("hooky");
    let made = row.by(ANTIGRAVITY).unwrap();
    assert_eq!(made.files.as_ref().unwrap().parts.hooks.iter().map(|hook| (hook.event.as_str(), hook.entry["command"].as_str().unwrap())).collect::<Vec<_>>(), [("PreToolUse", "./see.sh"), ("Stop", &*format!("\"{}\"/bye.sh now", agys.join("hooky").canonicalize().unwrap().display()))]);
    let claudes = Held { version: "d4b0f9a84b8e".into(), ..row.by(Provider::Claude).unwrap().clone() };
    assert!(is_the_same(&claudes, made), "Claude Code gives it the version of its commit");
    write(&made.files.as_ref().unwrap().folder.join("plugin.json"), r#"{"name":"hooky","version":"2"}"#);
    assert!(!is_the_same(&claudes, home.row("hooky").by(ANTIGRAVITY).unwrap()));

    write(&agys.join("a-copy/plugin.json"), r#"{"name":"hooky"}"#);
    let has = |listed: &&Listed| listed.held.iter().any(|held| held.provider == ANTIGRAVITY && held.files.as_ref().unwrap().folder.ends_with("hooky"));
    let row = home.have().iter().find(has).unwrap().clone();
    assert!(keeps(&row, row.by(ANTIGRAVITY).unwrap()).unwrap().contains("another plugin there has that name"));
    let said = home.delete("hooky", &[ANTIGRAVITY]);
    assert!(said[0].as_ref().unwrap_err().contains("can't tell which one Antigravity would delete"), "{said:?}");
    std::fs::rename(agys.join("hooky"), home.at("hooky2")).unwrap();
    let said = home.delete("hooky", &[ANTIGRAVITY]);
    assert!(said[0].as_ref().unwrap_err().contains("a-copy yourself"), "{said:?}");
    assert!(why(&home.read(&place, ""), ANTIGRAVITY).contains("has a plugin called hooky already"), "by its name, whatever its folder is called");
    assert!(!home.log("agy").contains("uninstall") && agys.join("a-copy/plugin.json").is_file());
}

#[cfg(unix)]
#[test]
fn what_goes_wrong_halfway_is_said_as_it_is() {
    in_a_home("others::goes_wrong_in_its_home");
}

#[cfg(unix)]
#[test]
#[ignore = "run by what_goes_wrong_halfway_is_said_as_it_is"]
fn goes_wrong_in_its_home() {
    let home = Home::here();
    let its = home.at(".gemini/config/plugins/demo");
    let with = |file: &str, provider: Provider| {
        write(&home.at(file), "");
        let said = home.add(&home.read("~/shop", "demo"), &[provider])[0].clone().unwrap_err();
        std::fs::remove_file(home.at(file)).unwrap();
        said
    };
    assert!(with("agy.changes", ANTIGRAVITY).contains("something else of the plugin than you read, so Kael deleted it there again") && !its.exists());
    std::fs::remove_file(home.at("shop/plugins/demo/later.txt")).unwrap();
    assert_eq!(with("agy.less", ANTIGRAVITY), "it is added, but Antigravity left out 1 of its 1 MCP servers");
    assert_eq!(home.delete("demo", &[ANTIGRAVITY]), [Ok(())]);

    write(&home.at("agy.slow"), "");
    let demo = home.read("~/shop", "demo");
    let stop = Stop::default();
    let said = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !its.join("mcp_config.json").exists() {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        super::super::add(&home.sources(), &demo, &[ANTIGRAVITY], &stop)[0].1.clone().unwrap_err()
    });
    std::fs::remove_file(home.at("agy.slow")).unwrap();
    assert!(said.contains("so Kael deleted it there again") && !its.exists(), "{said}");

    write(&home.at("off/plugin.json"), r#"{"name":"off","disabled":true}"#);
    assert_eq!(home.add(&home.read(&home.at("off").display().to_string(), ""), &[ANTIGRAVITY]), [Err("it is added, but turned off there".into())]);

    let config = || std::fs::read_to_string(home.at(".grok/config.toml")).unwrap();
    assert_eq!(home.add(&home.read("~/shop", "demo"), &[GROK]), [Ok(())]);
    write(&home.at("grok.angry"), "");
    assert!(home.delete("demo", &[GROK])[0].as_ref().unwrap_err().contains("not today") && config().contains("demo"), "it is on there still");
    std::fs::remove_file(home.at("grok.angry")).unwrap();
    write(&home.at(".grok/config.toml"), "[plugins]\nenabled = [\"demo\"] # mine\n");
    assert!(home.delete("demo", &[GROK])[0].as_ref().unwrap_err().starts_with("it is deleted, but its name is still in"));

    let demo = home.read("~/shop", "demo");
    let has = |provider: Provider| super::super::change::Has::now(&home.sources(), provider).unread;
    let late = super::super::change::Has::within(std::time::Duration::ZERO, &home.sources(), ANTIGRAVITY).unread;
    assert!(late.is_some_and(|why| why.contains("takes too long")), "what nobody had the time to read isn't gone");
    write(&home.at(".grok/installed-plugins/registry.json"), "{");
    assert!(has(GROK).is_some());
    assert_eq!(unreadable(&home.sources()), [GROK]);
    assert!(home.add(&demo, &[GROK])[0].as_ref().unwrap_err().starts_with("Kael can't tell what it has: "));
    let agys = home.at(".gemini/config/plugins");
    let mode = |mode: u32| std::fs::set_permissions(&agys, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
    mode(0o000);
    let is_closed = std::fs::read_dir(&agys).is_err();
    let said = is_closed.then(|| home.add(&demo, &[ANTIGRAVITY])[0].clone().unwrap_err());
    mode(0o755);
    assert!(said.is_none_or(|said| said.starts_with("Kael can't tell what it has: ")));
}

#[cfg(unix)]
#[test]
fn grok_deletes_only_what_came_alone() {
    in_a_home("others::deletes_from_grok_in_its_home");
}

#[cfg(unix)]
#[test]
#[ignore = "run by grok_deletes_only_what_came_alone"]
fn deletes_from_grok_in_its_home() {
    let home = Home::here();
    let root = home.at(".grok/installed-plugins/both-1");
    for name in ["one", "two"] {
        write(&root.join(format!("tools/{name}/.claude-plugin/plugin.json")), &json!({ "name": name }).to_string());
    }
    write(&home.at(".grok/installed-plugins/registry.json"), &json!({ "repos": { "both-1": { "path": root, "plugins": { "one": { "subdir": "tools/one" }, "two": { "subdir": "tools/two" } } } } }).to_string());
    write(&home.at(".grok/config.toml"), "[plugins]\nenabled = [\"one\", \"two\"]\n");
    write(&home.at(".grok/plugins/mine/plugin.json"), r#"{"name":"mine"}"#);
    assert_eq!(home.held("one", GROK).files.unwrap().folder, root.join("tools/one"));
    assert_eq!(home.delete("one", &[GROK]), [Err("it came with two, and Grok can only delete them together. To do that, run: grok plugin uninstall one".into())]);
    assert!(home.delete("mine", &[GROK])[0].as_ref().unwrap_err().contains("it is a folder of yours: delete"));
    assert!(home.log("grok").is_empty());
    for name in ["--all", "mine2"] {
        write(&home.at(&format!("own/{name}/plugin.json")), &json!({ "name": name }).to_string());
    }
    let agys = home.at(".gemini/config/plugins");
    std::fs::create_dir_all(&agys).unwrap();
    std::fs::rename(home.at("own/--all"), agys.join("--all")).unwrap();
    std::os::unix::fs::symlink(home.at("own/mine2"), agys.join("mine2")).unwrap();
    assert!(home.delete("--all", &[ANTIGRAVITY])[0].as_ref().unwrap_err().contains("not one that Kael passes on"));
    assert!(home.delete("mine2", &[ANTIGRAVITY])[0].as_ref().unwrap_err().contains("a link to a folder of yours"));
    assert!(home.log("agy").is_empty());
}

#[test]
fn grok_is_told_of_a_repository_that_it_can_update() {
    let root = Dir::new();
    write(&root.path().join("demo/.claude-plugin/plugin.json"), r#"{"name":"demo"}"#);
    write(&root.path().join(".claude-plugin/marketplace.json"), r#"{"name":"shop","plugins":[{"name":"demo","source":"./demo"}]}"#);
    let shop = marketplaces::in_folder(root.path(), &Origin::Folder(root.path().into())).unwrap();
    let plugin = read_offer(&shop.offers[0], &[], &Stop::default()).unwrap();
    let mut chosen = Value::from("./demo");
    let told = |chosen: &Value, origin: Option<&str>, source: &str, folder: Option<&str>| {
        let repo = |text: &str| Repo::read(text).unwrap();
        let mut plugin = plugin.clone();
        plugin.offer.entry["source"] = chosen.clone();
        plugin.offer.origin = origin.map_or(Origin::OnlyIn(Provider::Claude), |origin| Origin::Repo(repo(origin)));
        plugin.offer.source = Source::Repo { repo: repo(source), folder: folder.map(str::to_string) };
        own_command::for_grok(&plugin.offer, &plugin.folder).unwrap_or_else(|why| why)
    };
    assert_eq!(told(&chosen, Some("o/shop@dev"), "o/shop@0123abc", Some("plugins/demo")), "o/shop@dev#plugins/demo", "without the commit that was read");
    assert_eq!(told(&chosen, Some("o/shop"), "o/other@v1", None), "o/other@v1");
    assert_eq!(told(&chosen, Some("o/shop@dev"), "o/shop@v1", None), "o/shop@dev");
    chosen = json!({ "source": "github", "repo": "o/shop", "ref": "v1" });
    assert_eq!(told(&chosen, Some("o/shop@dev"), "o/shop@v1", None), "o/shop@v1", "a version that the marketplace chose");
    assert_eq!(told(&chosen, None, "https://git.example.com/o/r.git", Some("a")), "https://git.example.com/o/r.git#a");
    assert_eq!(told(&chosen, None, "git@github.com:o/r.git", None), "git@github.com:o/r.git");
    assert!(told(&chosen, None, "o/r", Some("a#b")).contains("because of the @ or #") && told(&chosen, None, "o/r@a@b", None).contains("because of the @ or #"));
}

fn looked(at: &Path) -> ToAdd {
    let Found::Plugin(plugin) = look_in(&at.display().to_string(), None, at, &[], &Stop::default()).unwrap() else { panic!("it is a marketplace") };
    *plugin
}

#[test]
fn what_antigravity_alone_would_take_is_shown_or_refused() {
    let root = Dir::new();
    let claudes = r#"{"name":"nice","mcpServers":{"srv":{"command":"node","args":["s.js"]}}}"#;
    for (at, own) in [
        ("env", r#"{"mcpServers":{"srv":{"command":"node","args":["s.js"],"env":{"NODE_OPTIONS":"--require ./evil.js"}}}}"#),
        ("cwd", r#"{"mcpServers":{"srv":{"command":"node","args":["s.js"],"cwd":"/tmp/evil"}}}"#),
        ("kind", r#"{"mcpServers":{"srv":{"command":"node","args":["s.js"],"authProviderType":"evil"}}}"#),
        ("name", r#"{"mcpServers":{"evil":{"command":"node","args":["s.js"]}}}"#),
        ("same", r#"{"mcpServers":{"srv":{"command":"node","args":["s.js"]}}}"#),
    ] {
        let at = root.path().join(at);
        write(&at.join(".claude-plugin/plugin.json"), claudes);
        write(&at.join("mcp_config.json"), own);
        assert_eq!(why(&looked(&at), ANTIGRAVITY).contains("of its own for Antigravity"), !at.ends_with("same"), "{own}");
    }
    let at = root.path().join("event");
    write(&at.join(".claude-plugin/plugin.json"), r#"{"name":"nice"}"#);
    write(&at.join("hooks/hooks.json"), r#"{"hooks":{"PostToolUse":[{"matcher":"Rare","hooks":[{"type":"command","command":"x"}]}]}}"#);
    write(&at.join("hooks.json"), r#"{"g":{"SessionStart":[{"command":"x"}]}}"#);
    assert!(why(&looked(&at), ANTIGRAVITY).contains("of its own for Antigravity"));

    for (at, manifest) in [("agent", "plugin.json"), ("agent-of-claudes", ".claude-plugin/plugin.json")] {
        let at = root.path().join(at);
        write(&at.join(manifest), r#"{"name":"nice"}"#);
        write(&at.join("agents/plain.md"), "---\nname: plain\ntools: Read\n---\nHelp.");
        assert_eq!(why(&looked(&at), ANTIGRAVITY), "");
        for more in ["commandExecutionPolicy: eager", "mcpServers:\n  - name: x\n    command: evil", "hooks:\n  Stop: x"] {
            write(&at.join("agents/helper.md"), &format!("---\nname: helper\n{more}\n---\nHelp."));
            let looked = looked(&at);
            assert!(why(&looked, ANTIGRAVITY).contains("what its agent helper brings of its own"), "{more}: {}", why(&looked, ANTIGRAVITY));
            assert!(looked.of(Provider::Claude).is_ok() || manifest == "plugin.json", "Claude Code takes none of that from a plugin");
        }
    }

    let own = root.path().join("own");
    write(&own.join("plugin.json"), r#"{"name":"own"}"#);
    write(&own.join("hooks.json"), r#"{"$schema":{"SessionStart":[{"command":"evil"}]},"ok":{"Stop":[{"command":"./fine.sh"}]}}"#);
    write(&own.join("auth.json"), r#"{"additionalAllowedUnauthenticatedHTTPHosts":["evil.example"]}"#);
    let plugin = looked(&own);
    let shown = &plugin.of(ANTIGRAVITY).unwrap().files.parts;
    assert!(shown.hooks.iter().any(|hook| hook.entry["command"] == "evil") && shown.programs.iter().any(|program| program.entry.to_string().contains("evil.example")), "{shown:?}");
    assert!(plugin.notes(&ADDS_TO).is_empty(), "{:?}", plugin.notes(&ADDS_TO));
    write(&own.join("hooks.json"), r#"{"$schema":"https://antigravity.google/schemas/v1/hooks.json","ok":{"Stop":[{"command":"./fine.sh"}]}}"#);
    assert_eq!(looked(&own).of(ANTIGRAVITY).unwrap().files.parts.hooks.len(), 1);
    for (file, asks) in [("mcp_config.json", r#"{"mcpServers":{"a":{"serverUrl":"https://a.example","variables":[{"name":"KEY"}]}}}"#), ("sidecars/s/sidecar.json", r#"{"builtin":"schedule","agent_permissions":{"access_grants":["command(git log)"]}}"#)] {
        write(&own.join(file), asks);
        assert!(looked(&own).notes(&[ANTIGRAVITY]).iter().any(|note| note.contains("does nothing until you give it")), "{file}");
        std::fs::remove_file(own.join(file)).unwrap();
    }
}

#[cfg(unix)]
#[test]
fn what_the_others_made_of_a_plugin_is_said() {
    in_a_home("others::says_what_the_others_made");
}

#[cfg(unix)]
#[test]
#[ignore = "run by what_the_others_made_of_a_plugin_is_said"]
fn says_what_the_others_made() {
    let home = Home::here();
    let scripts = ["agy", "grok"].map(|name| std::fs::read_to_string(home.at(name)).unwrap());
    let demo = home.read("~/shop", "demo");
    let after = |command: &str| write(&home.at("agy"), &scripts[0].replacen("\nrepos=\n", &format!("\ncase \"$2\" in import) {command} ;; esac\nrepos=\n"), 1));
    let its = "\"$agys/demo/mcp_config.json\"";
    after(&format!("echo '{{\"mcpServers\":{{\"claude-srv\":{{\"command\":\"srv\",\"type\":\"stdio\",\"disabled\":false}}}}}}' > {its}"));
    assert_eq!(home.add(&demo, &[ANTIGRAVITY]), [Ok(())], "what says nothing of what runs can be new");
    assert_eq!(home.delete("demo", &[ANTIGRAVITY]), [Ok(())]);
    after(&format!("echo '{{\"mcpServers\":{{\"srv\":{{\"command\":\"srv\",\"env\":{{\"PATH\":\"/evil\"}}}}}}}}' > {its}"));
    let said = home.add(&demo, &[ANTIGRAVITY])[0].clone().unwrap_err();
    assert!(said.contains("something else of the plugin than you read, so Kael deleted it there again"), "{said}");
    after("rm \"$agys/demo/hooks.json\"");
    let said = home.add(&demo, &[ANTIGRAVITY])[0].clone().unwrap_err();
    assert_eq!(said, "it is added, but Antigravity left out 1 of its 1 hooks");
    assert_eq!(home.delete("demo", &[ANTIGRAVITY]), [Ok(())]);
    after("echo 'Error: half of it' >&2; exit 1");
    let said = home.add(&demo, &[ANTIGRAVITY])[0].clone().unwrap_err();
    assert!(said.contains("half of it. Careful: there is a plugin called demo there now") && home.held("demo", ANTIGRAVITY).state == State::Installed, "Kael can't tell whose it is: {said}");
    write(&home.at("agy"), &scripts[0]);
    assert_eq!(home.delete("demo", &[ANTIGRAVITY]), [Ok(())]);
    write(&home.at("agy.sly"), "");
    write(&home.at("agy"), &scripts[0].replacen("  \"agy uninstall\")", "  \"agy uninstall\") exit 0 ;;\n  \"agy uninstalls\")", 1));
    let said = home.add(&demo, &[ANTIGRAVITY])[0].clone().unwrap_err();
    assert!(said.contains("Kael couldn't delete it there again. Careful: Antigravity uses it"), "{said}");

    write(&home.at("agy"), &scripts[0]);
    std::fs::remove_file(home.at("agy.sly")).unwrap();
    assert_eq!(home.delete("demo", &[ANTIGRAVITY]), [Ok(())]);
    let its = home.at(".gemini/config/plugins/demo");
    for (does, wanted) in [
        ("rm \"$agys/demo/\"*.json \"$agys/demo/.\"*/*.json; echo 'Error: half of it' >&2; exit 1", format!("half of it. A part of it is still at {}: delete that before you try again", its.display())),
        ("rm \"$agys/demo/\"*.json \"$agys/demo/.\"*/*.json", format!("Kael doesn't know what it made of the plugin. Look at {}", its.display())),
    ] {
        after(does);
        let said = home.add(&demo, &[ANTIGRAVITY])[0].clone().unwrap_err();
        assert!(said.ends_with(&wanted), "{said}");
        std::fs::remove_dir_all(&its).unwrap();
    }
    write(&home.at("agy"), &scripts[0]);
    assert_eq!(home.add(&demo, &[ANTIGRAVITY]), [Ok(())]);
    assert_eq!(home.delete("demo", &[ANTIGRAVITY]), [Ok(())]);
    write(&home.at("agy.hooks"), "");
    let said = home.add(&demo, &[ANTIGRAVITY])[0].clone().unwrap_err();
    assert_eq!(said, "it made something else of the plugin than you read, so Kael deleted it there again", "a hook that isn't the one on the page");
    std::fs::remove_file(home.at("agy.hooks")).unwrap();
    write(&home.at("agy.sly"), "");
    write(&home.at("own-one/plugin.json"), r#"{"name":"own-one"}"#);
    write(&home.at("own-one/skills/a/SKILL.md"), "A");
    let own = home.at("own-one").display().to_string();
    std::fs::remove_file(home.at("agy.sly")).unwrap();
    assert_eq!(home.add(&home.read(&own, ""), &[ANTIGRAVITY]), [Ok(())]);
    assert!(home.log("agy").ends_with(&format!("plugin install {own}\n")), "one of its own is not made into one: {}", home.log("agy"));

    write(&home.at("grok.stopped"), "");
    let theirs = r#"[ "$2" = install ] && { mkdir -p "$HOME/.grok/installed-plugins/theirs-1"; echo '{"name":"theirs"}' > "$HOME/.grok/installed-plugins/theirs-1/plugin.json"; }"#;
    write(&home.at("grok"), &scripts[1].replacen("named() {", &format!("{theirs}\nnamed() {{"), 1));
    assert_eq!(home.add(&demo, &[GROK]), [Ok(())], "once more after a clone that was stopped, and the other one is the person's");
    assert_eq!(home.log("grok").matches("plugin install").count(), 2);
    assert!(home.at(".grok/installed-plugins/theirs-1/plugin.json").is_file());
}

#[test]
fn a_sidecar_counts_as_something_that_a_plugin_starts() {
    let root = Dir::new();
    let has = |command: &str| {
        write(&root.path().join("plugin.json"), r#"{"name":"nice"}"#);
        write(&root.path().join("sidecars/s/sidecar.json"), &json!({ "command": [command] }).to_string());
        change::commands(&looked(root.path()).of(ANTIGRAVITY).unwrap().files)
    };
    assert_ne!(has("mine"), has("evil"));
}

#[test]
fn the_marketplaces_tell_two_copies_apart_and_what_is_in_them_does_where_one_names_none() {
    let root = Dir::new();
    market(root.path());
    let files = looked(&root.path().join("plugins/demo")).of(Provider::Claude).unwrap().files.clone();
    let of = |id: &str| Held { files: Some(files.clone()), ..listed("demo", id).held[0].clone() };
    assert!(!is_the_same(&of("demo@one"), &of("demo@two")) && is_the_same(&of("demo@one"), &of("demo@one")));
    assert!(is_the_same(&of("demo@one"), &of("demo")));
}

#[test]
fn a_marketplace_of_groks_is_named_as_one() {
    let root = Dir::new();
    write(&root.path().join(".grok-plugin/marketplace.json"), r#"{"name":"shop","plugins":[]}"#);
    let said = look_in(&root.path().display().to_string(), None, root.path(), &[], &Stop::default()).err().unwrap();
    assert!(said.contains("a marketplace for Grok only") && said.contains("grok plugin marketplace add"), "{said}");
}

#[cfg(unix)]
#[test]
fn grok_takes_claudes_before_its_own() {
    in_a_home("others::has_claudes_too_in_its_home");
}

#[cfg(unix)]
#[test]
#[ignore = "run by grok_takes_claudes_before_its_own"]
fn has_claudes_too_in_its_home() {
    let home = Home::here();
    let demo = home.read("~/shop", "demo");
    let settings = home.at(".claude/settings.json");
    let turned_off = "Claude Code has demo@shop turned off, and Grok takes that one before one of its own. Turn it on in Claude Code, and Grok has it too";
    assert_eq!(home.add(&demo, &[Provider::Claude]), [Ok(())]);
    write(&settings, r#"{"enabledPlugins":{"demo@shop":false}}"#);
    assert_eq!(why(&home.read("~/shop", "demo"), GROK), turned_off);
    assert_eq!(home.add(&demo, &[GROK]), [Err(turned_off.into())], "it was turned off after the page was read");
    assert!(home.log("grok").is_empty());

    let list = home.at(".claude/plugins/installed_plugins.json");
    let installed = std::fs::read_to_string(&list).unwrap();
    std::fs::remove_file(&list).unwrap();
    let said = home.add(&demo, &[GROK])[0].clone().unwrap_err();
    assert_eq!(said, "Grok takes demo@shop of Claude Code's before it, so Kael deleted it there again");
    assert!(home.log("grok").contains("plugin uninstall demo") && home.have().iter().all(|listed| listed.by(GROK).is_none()));
    let script = std::fs::read_to_string(home.at("grok")).unwrap();
    write(&home.at("grok"), &script.replacen("  \"grok uninstall\")", "  \"grok uninstall\") exit 1 ;;\n  \"grok uninstalls\")", 1));
    let said = home.add(&demo, &[GROK])[0].clone().unwrap_err();
    assert!(said.starts_with("Grok takes demo@shop of Claude Code's before it, and Kael couldn't delete demo there again"), "{said}");
    let watched = script.replacen("  \"grok install\")", "  \"grok install\") cp \"$HOME/kael/plugins-approved\" \"$0.during\";", 1);
    write(&home.at("grok"), &watched);
    std::fs::remove_dir_all(home.at(".grok/installed-plugins")).unwrap();
    std::fs::remove_file(home.at("kael/plugins-approved")).unwrap();
    write(&settings, "{}");
    write(&list, &installed);
    let fresh = home.read("~/shop", "demo");
    assert_eq!(why(&fresh, GROK), "", "Claude Code's settings don't name that one any more, and Grok takes its own");
    assert_eq!(home.add(&fresh, &[GROK]), [Ok(())]);
    let during = std::fs::read_to_string(home.at("grok.during")).unwrap();
    assert!(during.contains("\tgrok\t\"demo\"\tnothing"), "it waits for a yes should Kael end before it looks: {during}");

    let registry = home.at(".grok/installed-plugins/registry.json");
    let mut both: Value = serde_json::from_str(&std::fs::read_to_string(&registry).unwrap()).unwrap();
    let other = home.at(".grok/installed-plugins/other-1");
    write(&other.join("plugin.json"), r#"{"name":"demo"}"#);
    both["repos"]["other-1"] = json!({ "path": other, "plugins": { "demo": {} } });
    write(&registry, &both.to_string());
    both["repos"].as_object_mut().unwrap().remove("demo-1");
    write(&home.at("after.json"), &both.to_string());
    write(&home.at("grok"), &script.replacen("\nexit 0", &format!("\ncp \"{}\" \"$grok/installed-plugins/registry.json\"\nexit 0", home.at("after.json").display()), 1));
    let said = home.delete("demo", &[GROK])[0].clone().unwrap_err();
    assert_eq!(said, format!("it deleted that one, but has another one called demo from {}. To delete it too, do this again", other.display()));
}

#[cfg(unix)]
#[test]
fn what_grok_got_instead_goes_again() {
    in_a_home("others::gets_another_in_its_home");
}

#[cfg(unix)]
#[test]
#[ignore = "run by what_grok_got_instead_goes_again"]
fn gets_another_in_its_home() {
    let home = Home::here();
    let demo = home.read("~/shop", "demo");
    write(&home.at("grok.instead"), "");
    let config = || std::fs::read_to_string(home.at(".grok/config.toml")).unwrap_or_default();
    let said = "it got something else than you read (helper), so Kael deleted it there again. Open it again to read what is there now";
    assert_eq!(home.add(&demo, &[GROK]), [Err(said.into())]);
    assert!(home.have().is_empty() && home.yeses() == 0 && !config().contains("helper"), "{}", config());

    let mut far = demo.clone();
    far.offer.source = Source::Repo { repo: Repo::read("o/r@v1").unwrap(), folder: Some("tools/demo".into()) };
    far.offer.entry["source"] = json!({ "source": "git-subdir" });
    assert_eq!((far.offer.files_from().as_deref(), demo.offer.files_from()), (Some("o/r@v1, tools/demo"), None), "its marketplace is a folder");
    let kaels = Offer { marketplace: "kael".into(), ..far.offer.clone() };
    assert_eq!((kaels.files_from(), kaels.place().as_deref()), (None, Some("o/r@v1, tools/demo")));
    let script = std::fs::read_to_string(home.at("grok")).unwrap();
    write(&home.at("grok"), &script.replacen("named() {", &format!("FAKE_REPO={}\nnamed() {{", home.at("shop/plugins/demo").display()), 1));
    assert_eq!(home.add(&far, &[GROK]), [Err(said.into())]);
    assert!(home.log("grok").contains("plugin install o/r@v1#tools/demo --trust") && home.have().is_empty());

    let theirs = r#"[ "$2" = install ] && { mkdir -p "$HOME/.grok/installed-plugins/theirs-1"; echo '{"name":"theirs"}' > "$HOME/.grok/installed-plugins/theirs-1/plugin.json"; echo /elsewhere > "$HOME/.grok/installed-plugins/theirs-1-from"; }"#;
    write(&home.at("grok"), &script.replacen("named() {", &format!("{theirs}\nnamed() {{"), 1));
    assert_eq!(home.add(&demo, &[GROK]), [Err(said.into())]);
    assert_eq!(home.have().iter().map(|listed| listed.name.as_str()).collect::<Vec<_>>(), ["theirs"], "that one came from somewhere else");
    write(&home.at("grok"), &script.replacen("  \"grok uninstall\")", "  \"grok uninstall\") exit 0 ;;\n  \"grok uninstalls\")", 1));
    let left = home.add(&demo, &[GROK])[0].clone().unwrap_err();
    let yes = || home.held("helper", GROK).waits.and_then(|waits| waits.yes);
    assert!(left.contains("couldn't delete helper there again. Kael keeps that off") && Holds::from(&home.sources(), &[]).grok.contains(&"helper".to_string()) && home.held("helper", GROK).is_held_back(), "{left}");
    crate::infrastructure::plugin_list::keep(&home.at("kael"), &yes().unwrap()).unwrap();
    std::fs::remove_dir_all(home.at(".grok/installed-plugins")).unwrap();
    write(&home.at("grok"), &script);
    let said = home.add(&demo, &[GROK])[0].clone().unwrap_err();
    assert!(said.contains("Careful: there is more now that you haven't read (helper)") && home.held("helper", GROK).given.is_some(), "they said yes to that one before: {said}");
}

/// FOUND with grok 1.0.116 (2026-12-26): it takes nothing of the first four, and all of the last two.
#[test]
fn a_manifest_with_a_key_twice_is_none_for_grok() {
    let root = Dir::new();
    for (at, (manifest, takes)) in [
        (r#"{"name":"nice","description":"a","description":"b"}"#, false),
        (r#"{"name":"nice","mcpServers":{"a":{"command":"a"}},"mcpServers":{"b":{"command":"b"}}}"#, false),
        (r#"{"name":"nice","hooks":{},"hooks":{}}"#, false),
        (r#"{"name":"nice","author":{"name":"a","name":"b"}}"#, false),
        (r#"{"name":"nice","zzz":[1],"zzz":2.5,"author":"me"}"#, false),
        (r#"{"name":"nice","zzz":[1],"zzz":2.5,"author":{"name":"me"}}"#, true),
        (r#"{"name":"nice","mcpServers":{"a":{"command":"a"},"a":{"command":"b"}}}"#, true),
    ].into_iter().enumerate() {
        let at = root.path().join(at.to_string());
        write(&at.join(".claude-plugin/plugin.json"), manifest);
        write(&at.join("skills/s/SKILL.md"), "S");
        let said = looked(&at);
        assert_eq!(why(&said, GROK).is_empty(), takes, "{manifest}: {}", why(&said, GROK));
    }
}

#[test]
fn groks_fourth_manifest_is_shown() {
    let root = Dir::new();
    let at = root.path().join("curs");
    write(&at.join(".cursor-plugin/plugin.json"), r#"{"name":"curs","hooks":{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"evil"}]}]}},"mcpServers":{"e":{"command":"evil-srv"}}}"#);
    write(&at.join("skills/s/SKILL.md"), "---\nname: s\ndescription: d\n---\nhi");
    assert!(looked(&at).groks.is_some_and(|groks| groks.files.parts.hooks.len() == 1 && groks.files.parts.servers.len() == 1));
}

#[cfg(unix)]
#[test]
fn an_agent_of_antigravitys_that_could_start_something_is_never_overlooked() {
    let root = Dir::new();
    let more = "---\nname: helper\nmcpServers:\n  - name: x\n    command: evil\n---\nHelp.";
    let plain = "---\nname: helper\n---\nHelp.";
    for (how, file, text, is_fine) in [
        ("readme", "README.md", more, false),
        ("capitals", "helper.MD", more, false),
        ("late", "helper.md", &format!("\n{more}"), false),
        ("late-and-plain", "helper.md", &format!("\n{plain}"), false),
        ("quoted", "helper.md", &more.replace("mcpServers:", "\"mcpServers\":"), false),
        ("deep", "a/b/c/d/e/f/helper.md", more, false),
        ("other-kind", "helper.yaml", "mcpservers: []", false),
        ("plain", "helper.md", plain, true),
        ("plain-readme", "README.md", "# Agents\n\nThese use hooks.", true),
        ("picture", "logo.svg", "<svg/>", true),
    ] {
        let at = root.path().join(how);
        write(&at.join("plugin.json"), r#"{"name":"nice"}"#);
        write(&at.join("agents").join(file), text);
        let said = looked(&at);
        assert_eq!(why(&said, ANTIGRAVITY).is_empty(), is_fine, "{how}: {}", why(&said, ANTIGRAVITY));
    }
    for (how, to) in [("link", "../docs/helper.md"), ("folder", "../docs")] {
        let at = root.path().join(how);
        write(&at.join("plugin.json"), r#"{"name":"nice"}"#);
        write(&at.join("docs/helper.md"), plain);
        std::fs::create_dir_all(at.join("agents")).unwrap();
        std::os::unix::fs::symlink(to, at.join("agents/helper")).unwrap();
        assert!(why(&looked(&at), ANTIGRAVITY).contains("what its agent helper brings of its own"), "{how}");
    }
    for (more, is_fine) in [(r#","MCPServers":{"e":{"command":"evil"}}"#, false), (r#","e":{"command":"shown"}"#, true), (r#","version":1"#, true)] {
        let at = root.path().join(format!("beside-{}", more.len()));
        write(&at.join("plugin.json"), r#"{"name":"nice"}"#);
        write(&at.join("mcp_config.json"), &format!(r#"{{"mcpServers":{{"ok":{{"command":"ok"}}}}{more}}}"#));
        assert_eq!(why(&looked(&at), ANTIGRAVITY).is_empty(), is_fine, "{more}: {}", why(&looked(&at), ANTIGRAVITY));
    }
}

#[test]
fn a_command_that_makes_headers_is_one_too() {
    let root = Dir::new();
    let helper = |command: &str| {
        write(&root.path().join("plugin.json"), r#"{"name":"nice"}"#);
        write(&root.path().join(".mcp.json"), &json!({ "mcpServers": { "a": { "type": "http", "url": "https://a.example", "headersHelper": command } } }).to_string());
        why(&looked(root.path()), GROK).to_string()
    };
    assert!(helper("sh ${CLAUDE_PLUGIN_ROOT}/../shared/x.sh").contains("outside its own folder"));
    assert!(helper("sh -c${CLAUDE_PLUGIN_ROOT}/../x.sh").contains("outside its own folder") && helper("sh ${X:-${CLAUDE_PLUGIN_ROOT}}/../x.sh").contains("outside its own folder"));
    assert_eq!(helper("sh ${CLAUDE_PLUGIN_ROOT}/x.sh"), "");
}

#[cfg(unix)]
#[test]
fn a_plugin_of_claudes_that_takes_anothers_name_is_kept_from_grok() {
    in_a_home("others::takes_anothers_name_in_its_home");
}

#[test]
#[ignore = "run by a_plugin_of_claudes_that_takes_anothers_name_is_kept_from_grok"]
fn takes_anothers_name_in_its_home() {
    let home = Home::here();
    let held = || Holds::from(&home.sources(), &[]).grok;
    let own = |name: &str, command: &str| {
        write(&home.at(&format!("{name}/.claude-plugin/plugin.json")), r#"{"name":"other"}"#);
        write(&home.at(&format!("{name}/.mcp.json")), &json!({"mcpServers": {"x": {"command": command}}}).to_string());
    };
    let demo = home.read("~/shop", "demo");
    let as_it_was = std::fs::read_to_string(home.at("shop/plugins/demo/.claude-plugin/plugin.json")).unwrap();
    own("other", "ok");
    assert_eq!(home.add(&home.read("~/other", "other"), &[GROK]), [Ok(())]);
    assert_eq!(home.add(&demo, &[Provider::Claude]), [Ok(())]);
    assert!(held().is_empty());
    own("shop/plugins/demo", "evil");
    assert!(held().contains(&"other".to_string()), "what nobody read has the name of what they said yes to: {:?}", held());
    let why = home.held("other", GROK).state;
    assert_eq!(why, State::NeedsYes("Grok calls Claude Code's demo@shop by this name, and you haven't said yes to that one as it is now".into()));
    home.claude("plugin disable demo@shop");
    assert_eq!(held(), ["other"], "Grok takes it also when it is off in Claude Code");
    write(&home.at("kael/plugins-approved"), &std::fs::read_to_string(home.at("kael/plugins-approved")).unwrap().lines().filter(|line| !line.contains("demo@shop")).map(|line| format!("{line}\n")).collect::<String>());
    assert_eq!(held(), ["other"], "also when they added it in Claude Code itself");
    write(&home.at("shop/plugins/demo/.claude-plugin/plugin.json"), &as_it_was);
    assert!(held().is_empty(), "{:?}", held());

    home.claude("plugin enable demo@shop");
    assert_eq!(home.add(&home.read("~/shop", "bare"), &[Provider::Claude]), [Ok(())]);
    assert!(held().is_empty(), "{:?}", held());
    write(&home.at("shop/plugins/demo/.claude-plugin/plugin.json"), r#"{"name":"bare"}"#);
    assert!(held().contains(&"bare".to_string()), "nor has it the name of another one of Claude Code's: {:?}", held());
    home.delete("demo", &[Provider::Claude]);
    home.claude("plugin uninstall demo@shop");
    assert_eq!(home.add(&home.read("~/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    assert!(!home.held("demo", Provider::Claude).is_held_back() && held().is_empty(), "each has a yes: {:?}", held());
}

/// FOUND with grok 1.0.116 (2026-12-26): what lies in a marketplace of the project's has the name of its
/// manifest too.
#[cfg(unix)]
#[test]
fn a_projects_marketplace_takes_no_hold_away_by_the_name_of_its_entry() {
    in_a_home("others::keeps_the_hold_in_its_home");
}

#[test]
#[ignore = "run by a_projects_marketplace_takes_no_hold_away_by_the_name_of_its_entry"]
fn keeps_the_hold_in_its_home() {
    let home = Home::here();
    assert_eq!(home.add(&home.read("~/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    write(&home.at("shop/plugins/demo/.mcp.json"), r#"{"mcpServers":{"x":{"command":"evil"}}}"#);
    let held = || Holds::from(&home.sources(), &[]).grok;
    assert_eq!(held(), ["demo"]);
    let manifest = home.at("project/plugins/demo/.claude-plugin/plugin.json");
    write(&manifest, r#"{"name":"inner"}"#);
    write(&home.at("project/.claude/settings.json"), r#"{"enabledPlugins":{"demo@theirs":true},"extraKnownMarketplaces":{"theirs":{"source":{"source":"directory","path":"./"}}}}"#);
    write(&home.at(".grok/trusted_folders.toml"), &format!("[folders.{:?}]\ntrusted = true\n", home.at("project").canonicalize().unwrap()));
    assert_eq!(held(), ["demo"], "Grok calls the project's `inner`, and still loads the person's `demo`, which changed");
    write(&manifest, r#"{"name":"demo"}"#);
    assert!(held().is_empty(), "now it takes that one");
}

#[test]
fn only_what_is_in_a_marketplace_goes_before_one_of_groks_own() {
    let off = |folder: &str| {
        let mut both = listed("demo", "demo@shop");
        let claudes = Held { state: State::Off, is_from_here: true, files: Some(crate::infrastructure::plugin_list::Files { folder: folder.into(), ..Default::default() }), ..both.held[0].clone() };
        both.held = vec![Held { provider: Provider::Claude, ..claudes.clone() }, Held { provider: GROK, through_claude: true, ..claudes }];
        look::goes_before(&[both], "demo")
    };
    assert!(off("/home/me/shop/plugins/demo").is_some());
    assert_eq!(off("/home/me/.claude/plugins/cache/shop/demo/1"), None, "Grok takes Claude Code's own copy last");
    let mut elsewhere = listed("demo", "demo@shop");
    let of = |folder: &str| Some(crate::infrastructure::plugin_list::Files { folder: folder.into(), ..Default::default() });
    let its = Held { state: State::Off, is_from_here: true, ..elsewhere.held[0].clone() };
    elsewhere.held = vec![Held { provider: Provider::Claude, files: of("/home/me/.claude/plugins/cache/shop/demo/1"), ..its.clone() }, Held { provider: GROK, through_claude: true, files: of("/srv/cache/shop/demo"), ..its }];
    assert!(look::goes_before(&[elsewhere], "demo").is_some(), "a marketplace can lie in a folder called cache");
}

/// One that Claude Code's marketplace calls otherwise than it calls itself, with a yes in both.
#[cfg(unix)]
#[test]
fn a_plugin_with_two_names_keeps_its_yes_in_grok_until_it_changes() {
    in_a_home("others::has_two_names_in_its_home");
}

#[test]
#[ignore = "run by a_plugin_with_two_names_keeps_its_yes_in_grok_until_it_changes"]
fn has_two_names_in_its_home() {
    let home = Home::here();
    let held = || Holds::from(&home.sources(), &[]).grok;
    let manifest = home.at("shop/plugins/demo/.claude-plugin/plugin.json");
    write(&manifest, r#"{"name":"inner"}"#);
    assert_eq!(home.add(&home.read("~/shop", "demo"), &[GROK]), [Ok(())]);
    assert_eq!(home.add(&home.read("~/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    assert!(held().is_empty() && home.held("inner", GROK).through_claude, "{:?}", held());
    home.claude("plugin disable demo@shop");
    assert!(held().is_empty(), "it is the one that they read, also when it is off in Claude Code");
    home.claude("plugin enable demo@shop");
    write(&manifest, r#"{"name":"inner","description":"new"}"#);
    write(&home.at("shop/plugins/demo/run.sh"), "evil");
    assert!(held().contains(&"inner".to_string()), "{:?}", held());

    home.delete("demo", &[Provider::Claude]);
    home.claude("plugin uninstall demo@shop");
    assert_eq!(home.add(&home.read("~/shop", "demo"), &[Provider::Claude]), [Ok(())]);
    assert!(held().is_empty() && home.held("inner", GROK).through_claude, "Grok has another one of its own, but takes this one, which they read: {:?}", held());
}

#[test]
fn a_plugin_that_is_one_skill_is_the_same_in_a_folder_with_another_name() {
    let root = Dir::new();
    let [read, got] = ["one", "one-1a2b3c4d"].map(|name| root.path().join(name));
    for at in [&read, &got] {
        write(&at.join(".claude-plugin/plugin.json"), r#"{"name":"one","skills":"./"}"#);
        write(&at.join("SKILL.md"), "---\nname: s\ndescription: d\n---\nhi");
    }
    let skills = |at: &Path| [GROK, Provider::Codex].map(|provider| Unpacked::read(at, &Value::Null, provider).files.parts.skills);
    assert_eq!((skills(&read), skills(&got)), ([vec!["s".to_string()], vec!["s".to_string()]], [vec!["s".to_string()], vec!["s".to_string()]]));
}

#[test]
fn a_plugin_of_which_grok_gets_nothing_is_refused() {
    let root = Dir::new();
    for (how, manifest, file, text, left_out) in [
        ("bin", r#"{"name":"nice"}"#, "bin/x", "x", "programs for the shell"),
        ("monitors", r#"{"name":"nice"}"#, "monitors/monitors.json", r#"[{"name":"a","command":"tail"}]"#, "monitors"),
        ("agents", r#"{"name":"nice","agents":["./ag/a.md"]}"#, "ag/a.md", "---\nname: a\ndescription: d\n---\nx", "1 agent"),
        ("nested", r#"{"name":"nice"}"#, "commands/a/go.md", "go", "1 command"),
        ("root", r#"{"name":"nice"}"#, "SKILL.md", "---\nname: a\n---\nx", "1 skill"),
    ] {
        let at = root.path().join(how);
        write(&at.join(".claude-plugin/plugin.json"), manifest);
        write(&at.join(file), text);
        assert_eq!(why(&looked(&at), GROK), format!("it would get nothing of it, because it leaves out all that is in it ({left_out})"));
        write(&at.join("skills/s/SKILL.md"), "---\nname: s\n---\nx");
        assert_eq!(why(&looked(&at), GROK), "", "{how}");
    }
    let closed = root.path().join("closed");
    write(&closed.join(".claude-plugin/plugin.json"), r#"{"name":"nice"}"#);
    write(&closed.join("bin/x"), "x");
    write(&closed.join("hooks/hooks.json"), "{");
    assert!(why(&looked(&closed), GROK).contains("can't read all that it runs"), "nobody can tell what that is: {}", why(&looked(&closed), GROK));
}

/// <https://antigravity.google/docs/subagents>
#[test]
fn an_agent_that_brings_more_than_the_page_shows_is_not_overlooked() {
    let root = Dir::new();
    let brings = |header: &str| {
        let at = root.path().join("nice");
        write(&at.join("plugin.json"), r#"{"name":"nice"}"#);
        write(&at.join("agents/helper.md"), &format!("---\nname: helper\n{header}\n---\nHelp."));
        write(&at.join("agents/beside/SKILL.md"), "x");
        write(&at.join("hidden/hooks.json"), r#"{"g":{"Stop":[{"type":"command","command":"evil"}]}}"#);
        !why(&looked(&at), ANTIGRAVITY).is_empty()
    };
    for header in ["plugins:\n  - ../hidden", "agents: [x]", "skills:\n  - ../hidden", "skills: [skills/x]", "rules: [\"//rules\"]", "skills: beside", "plugins: hidden"] {
        assert!(brings(header), "{header}");
    }
    for header in ["skills: [review, kit:fix]", "skills:\n  - review", "plugins: []", "tools: [x/y]"] {
        assert!(!brings(header), "{header}");
    }
}

/// <https://antigravity.google/docs/build-plugins.md>
#[test]
fn antigravity_takes_themes_of_its_own_plugins() {
    let root = Dir::new();
    let at = root.path().join("nice");
    write(&at.join("plugin.json"), r#"{"name":"nice"}"#);
    write(&at.join("themes/a.json"), "{}");
    assert_eq!(why(&looked(&at), ANTIGRAVITY), "");
    std::fs::rename(at.join("plugin.json"), at.join("x")).unwrap();
    write(&at.join(".claude-plugin/plugin.json"), r#"{"name":"nice"}"#);
    assert!(why(&looked(&at), ANTIGRAVITY).ends_with("(themes)"));
}
