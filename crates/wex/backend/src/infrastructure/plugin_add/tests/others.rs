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
    assert_eq!(read("demo", &[]).of(GROK).unwrap().without, ["1 MCP server"]);
    let of_listed = read("listed", &[]);
    assert!([GROK, ANTIGRAVITY].iter().all(|provider| of_listed.of(*provider).unwrap().without == ["what its marketplace adds to it (hooks)"]), "{:?}", of_listed.of);
    let bare = read("bare", &[]);
    assert_eq!(Unpacked::read(&at("bare"), &Value::Null, GROK).files.parts.servers, [], "Grok takes only a file with mcpServers in it");
    assert!([GROK, ANTIGRAVITY].iter().all(|provider| why(&bare, *provider).contains("it needs a plugin that has a name")));
    assert!([GROK, ANTIGRAVITY].iter().all(|provider| why(&read("codexs", &[]), *provider) == "it was made for Codex only"));
    assert_eq!(starts(&read("own", &[]), ANTIGRAVITY), ["mine"], "it is Antigravity's own");
    let big = read("Big", &[]);
    assert!(why(&big, GROK).contains("small letters") && why(&big, ANTIGRAVITY).is_empty());

    for (file, name) in [("mcp_config.json", "demo"), ("hooks.json", "listed")] {
        write(&at(&format!("{name}/{file}")), "{}");
        assert!(why(&read(name, &[]), ANTIGRAVITY).contains(&format!("has a {file} that Antigravity may take as its own")));
    }
    assert!(why(&read("own", &[]), ANTIGRAVITY).is_empty());
    write(&at("demo/.mcp.json"), r#"{"mcpServers":{"srv":{"command":"sh","args":["${CLAUDE_PLUGIN_ROOT}/../shared/run.sh"]}}}"#);
    assert!(why(&read("demo", &[]), GROK).contains("outside its own folder"));
    write(&at("demo/.mcp.json"), r#"{"mcpServers":{"srv":{"command":"srv","args":["a..b"]}}}"#);
    assert_eq!(why(&read("demo", &[]), GROK), "");

    let through = |id: &str, provider: Provider, through_claude: bool| {
        let mut one = listed("demo", id);
        one.held[0] = Held { provider, through_claude, ..one.held[0].clone() };
        one
    };
    assert_eq!(why(&read("demo", &[through("demo@shop", GROK, true)]), GROK), "it uses Claude's already");
    assert_eq!(why(&read("demo", &[through("demo@other", GROK, true)]), GROK), "it uses Claude's demo@other, and this one would take its place");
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

    let its = grok.files.unwrap().folder.join("run.sh");
    write(&its, "newer");
    assert_eq!(Holds::from(&home.sources(), &[]).grok, ["demo"], "Grok can update a plugin by itself");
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
    assert_eq!(said[0], Err("it made something else of it than you read, so Kael deleted it there again".into()));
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
    assert_eq!(home.add(&demo, &[GROK, Provider::Claude]), [Ok(()), Ok(())]);
    assert!(!home.held("demo", GROK).through_claude, "Grok reads none of Claude's");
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
