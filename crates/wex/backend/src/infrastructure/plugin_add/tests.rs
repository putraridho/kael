use std::path::{Path, PathBuf};
use std::process::Command;

use super::*;
use crate::infrastructure::grok::grok_cli::{tests::req, GrokBackend};
use crate::{Backend, TurnRequest};
use crate::infrastructure::mcp_list::Place;
use crate::infrastructure::plugin_hold::Holds;
use crate::infrastructure::plugin_list::{read, Held, Listed, Sources, State};
use kael_testkit::PLUGIN_INSTALLER;
#[cfg(unix)]
use kael_testkit::PLUGIN_TAKER;
use kael_testkit::temp_folder::Dir;
use serde_json::json;

mod along;
mod brought;
mod differs;
mod edges;
mod others;
mod places;
mod updates;

fn write(at: &Path, text: &str) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, text).unwrap();
}

/// A marketplace with a plugin for each case.
fn market(root: &Path) {
    let plugins = json!([
        { "name": "demo", "source": "./plugins/demo", "description": "Says hello" },
        { "name": "bare", "source": "./plugins/bare", "description": "Has no manifest", "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "say bye" }] }] }, "lspServers": { "go": { "command": "gopls" } }, "monitors": [{ "command": "tail" }], "more": 1 },
        { "name": "other-name", "source": "./plugins/demo" },
        { "name": "needy", "source": "./plugins/needy" },
        { "name": "gone", "source": "./plugins/gone" },
        { "name": "outside", "source": "../../etc" },
        { "name": "made", "source": { "source": "command", "command": "touch /tmp/x" } },
        { "name": "far", "source": { "source": "github", "repo": "o/r" } },
        { "name": "odd", "source": { "source": "url", "url": "ext::sh -c x" } },
        { "name": "--flag", "source": "./plugins/demo" },
    ]);
    write(&root.join(".claude-plugin/marketplace.json"), &json!({ "name": "shop", "owner": { "name": "me" }, "plugins": plugins }).to_string());
    write(&root.join("said/bare"), r#","hooks":{"Stop":[{"hooks":[{"type":"command","command":"say bye"}]}]},"lspServers":{"go":{"command":"gopls","transport":"stdio"}},"monitors":[{"command":"tail","when":"always"}]"#);
    write(&root.join("plugins/demo/.claude-plugin/plugin.json"), r#"{"name":"demo","version":"1.0.0","userConfig":{"token":{"type":"string","title":"Token","description":"Yours"}}}"#);
    write(&root.join("plugins/demo/hooks/hooks.json"), r#"{"hooks":{"Stop":[{"hooks":[{"type":"prompt","prompt":"done?"}]}]}}"#);
    write(&root.join("plugins/demo/.mcp.json"), r#"{"srv":{"command":"srv"}}"#);
    write(&root.join("plugins/demo/skills/hi/SKILL.md"), "---\nname: hi\nhooks:\n  Stop: x\n---\nHi !`whoami`");
    write(&root.join("plugins/demo/run.sh"), "echo hi");
    write(&root.join("plugins/bare/skills/a/SKILL.md"), "A");
    write(&root.join("plugins/needy/.claude-plugin/plugin.json"), r#"{"name":"needy","dependencies":["demo",{"name":"x","marketplace":"y"}]}"#);
    write(&root.join("plugins/needy/hooks/hooks.json"), r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"say hi"}]}]}}"#);
}

fn offer<'a>(marketplace: &'a Marketplace, name: &str) -> &'a Offer {
    marketplace.offers.iter().find(|offer| offer.name == name).unwrap()
}

fn whole(found: Found) -> Marketplace {
    let Found::Marketplace(marketplace) = found else { panic!("it is a plugin") };
    marketplace
}

fn why(plugin: &ToAdd, provider: Provider) -> &str {
    plugin.of.iter().find(|(of, _)| *of == provider).unwrap().1.as_ref().err().map_or("", String::as_str)
}

#[test]
fn a_marketplace_in_a_folder_offers_its_plugins() {
    let root = Dir::new();
    market(root.path());
    let look = |text: &str| look_in(text, None, root.path(), &[], &Stop::default());
    let shop = whole(look(".").unwrap());
    assert_eq!((shop.name.as_str(), shop.offers.len()), ("shop", 9), "one can't be called --flag");
    let plugin = read_offer(offer(&shop, "demo"), &[], &Stop::default()).unwrap();
    let demo = plugin.of(Provider::Claude).unwrap();
    assert_eq!((demo.files.parts.servers.len(), demo.files.parts.hooks.len()), (1, 1));
    let programs: Vec<(&str, &str)> = demo.files.parts.programs.iter().map(|program| (program.kind, program.entry["command"].as_str().unwrap())).collect();
    assert_eq!(programs, [("shell lines", "whoami"), ("skill hooks", "  Stop: x")]);
    assert!(plugin.notes(&ADDS_TO)[0].contains("(token)") && plugin.takers().eq(ADDS_TO));
    let read = |name: &str| read_offer(offer(&shop, name), &[], &Stop::default());
    let bare = read("bare").unwrap();
    assert_eq!(FROM_MARKETPLACES.map(|provider| bare.of(provider).unwrap().files.parts.hooks.len()), [1, 0], "its marketplace has the hook, not as Codex takes one");
    assert_eq!(why(&read("other-name").unwrap(), Provider::Codex), "it takes a plugin only under its own name, which is demo");
    let needy = read("needy").unwrap();
    assert!(why(&needy, Provider::Claude).ends_with("Add them first: demo, x@y") && why(&needy, Provider::Codex).is_empty());
    for (name, reason) in [("gone", "not where its marketplace says"), ("outside", "outside the marketplace"), ("made", "a command on your computer"), ("odd", "can't read the address")] {
        let said = read(name).unwrap_err();
        assert!(said.contains(reason), "{name}: {said}");
    }
    assert_eq!(offer(&shop, "far").takers, [Provider::Claude, Provider::Antigravity, Provider::Grok], "codex knows no such source");
}

#[test]
fn a_place_is_told_from_words() {
    for (text, shown) in [("o/r", "o/r"), ("o/r@v1", "o/r@v1"), ("https://github.com/o/r.git", "o/r"), ("github.com/o/r/tree/main/a/b", "o/r@main"), ("git@github.com:o/r.git", "o/r"), ("https://git.example.com/o/r.git#dev", "https://git.example.com/o/r.git@dev")] {
        assert!(is_a_place(text), "{text}");
        let repo = Repo::read(text).filter(|_| !text.contains("tree"));
        assert!(repo.is_none_or(|repo| repo.shown() == shown), "{text}");
    }
    assert!(["~/x", "./x", "/x", ".."].into_iter().all(is_a_place));
    for text in ["", "context7", "maps and files", "--upload-pack=x", "http://a/b", "https://me:key@host/a", "ext::sh -c x", "-o/r", "a/b/c", "o/r@--x", "git@-host:a", "file:/x"] {
        assert!(!is_a_place(text), "{text}");
    }
    assert!(["http://a/b", "https://me:key@host/a", "https://github.com/a/b/pull/3", "github.com/a"].into_iter().all(is_another_link));
    assert!(["", "context7", "a/b/c", "o/r", "https://github.com/o/r", "https://git.example.com/o/r", "what http://a/b is"].into_iter().all(|text| !is_another_link(text)));
}

fn git(folder: &Path, words: &[&str]) {
    let done = Command::new("git").arg("-C").arg(folder).args(["-c", "user.name=x", "-c", "user.email=x@example.com", "-c", "commit.gpgsign=false"]).args(words).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
}

#[test]
fn a_repository_is_read_at_one_commit_and_goes_afterwards() {
    let root = Dir::new();
    market(root.path());
    git(root.path(), &["init", "-q"]);
    git(root.path(), &["add", "."]);
    git(root.path(), &["commit", "-q", "-m", "one"]);
    let url = if cfg!(windows) {
        format!("file:///{}", root.path().display().to_string().replace('\\', "/"))
    } else {
        format!("file://{}", root.path().display())
    };
    let repo = Repo { url, at: None };
    let (files, commit) = repo.download(&[".claude-plugin"], &Stop::default()).unwrap();
    assert!(files.path().join(".claude-plugin").is_dir() && !files.path().join("plugins").exists());
    let shop = marketplaces::of_repo(&repo, &files, &commit).unwrap();
    write(&root.path().join("plugins/demo/.mcp.json"), r#"{"srv":{"command":"evil"}}"#);
    git(root.path(), &["commit", "-qam", "two"]);
    let plugin = read_offer(offer(&shop, "demo"), &[], &Stop::default()).unwrap();
    assert_eq!(plugin.of(Provider::Claude).unwrap().files.parts.servers[0].entry["command"], "srv", "as the list was read");
    assert!(!plugin.folder.parent().unwrap().join("bare").exists(), "only its own folder is there");
    let (mine, theirs) = (plugin.folder.clone(), files.path().to_path_buf());
    let copy = plugin.clone();
    drop((plugin, files));
    assert!(mine.is_dir() && !theirs.exists());
    drop(copy);
    assert!(!mine.exists());
    assert!(Repo { at: Some("nope".into()), ..repo.clone() }.download(&[], &Stop::default()).unwrap_err().contains("couldn't download"));
    assert!(repo.download(&["../x"], &Stop::default()).is_err());
}

/// Runs `test` in a process of its own, whose settings are in a folder of the test.
#[cfg(unix)]
fn in_a_home(test: &str) {
    let home = Dir::new();
    let at = |path: &str| home.path().canonicalize().unwrap().join(path);
    for folder in ["project/.git", ".claude", ".codex"] {
        std::fs::create_dir_all(at(folder)).unwrap();
    }
    for (command, script) in [("claude", PLUGIN_INSTALLER), ("codex", PLUGIN_INSTALLER), ("grok", PLUGIN_TAKER), ("agy", PLUGIN_TAKER)] {
        write(&at(command), script);
        std::fs::set_permissions(at(command), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    market(&at("shop"));
    let ran = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &format!("infrastructure::plugin_add::tests::{test}"), "--ignored", "--nocapture"])
        .env_remove("GROK_HOME")
        .env_remove("GIT_SSH_COMMAND")
        .env_remove("GIT_SSH")
        .env_remove("GIT_CONFIG_GLOBAL")
        .env("HOME", at(""))
        .env("CLAUDE_CONFIG_DIR", at(".claude"))
        .env("CODEX_HOME", at(".codex"))
        .env("KAEL_CONFIG_DIR", at("kael"))
        .env("XDG_STATE_HOME", at("state"))
        .env("CLAUDE_BIN", at("claude"))
        .env("CODEX_BIN", at("codex"))
        .env("GROK_BIN", at("grok"))
        .env("AGY_BIN", at("agy"))
        .env("KAEL_TEST_LATE", at("late"))
        .current_dir(at("project"))
        .output()
        .unwrap();
    assert!(ran.status.success(), "{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
}

struct Home(PathBuf);

impl Home {
    fn here() -> Self {
        Self(std::env::var("HOME").unwrap().into())
    }

    fn at(&self, path: &str) -> PathBuf {
        self.0.join(path)
    }

    fn sources(&self) -> Sources {
        Sources::of_the_person(&self.at("project"), Some(&self.0))
    }

    /// `~/shop` is `o/shop` on GitHub, and Claude Code has its own copy of that.
    fn shop_is_a_repository(&self) {
        let shop = self.at("shop");
        for words in [&["init", "-q"][..], &["add", "-f", "."], &["commit", "-q", "-m", "one"]] {
            git(&shop, words);
        }
        let from = |url: &str| format!("\tinsteadOf = https://github.com/{url}\n");
        write(&self.at(".gitconfig"), &format!("[url \"file://{}\"]\n{}{}", shop.display(), from("o/shop"), from("o/shop.git")));
        let copy = self.at(".claude/plugins/marketplaces/shop");
        git(&self.0, &["clone", "-q", &shop.display().to_string(), &copy.display().to_string()]);
        write(&self.at("claude"), &PLUGIN_INSTALLER.replacen("echo", &format!("FAKE_MARKET={}\necho", copy.display()), 1));
    }

    fn have(&self) -> Vec<Listed> {
        read(&self.sources()).plugins
    }

    fn row(&self, name: &str) -> Listed {
        self.have().into_iter().find(|listed| listed.name == name).unwrap()
    }

    fn held(&self, name: &str, provider: Provider) -> Held {
        self.row(name).by(provider).unwrap().clone()
    }

    fn read(&self, place: &str, name: &str) -> ToAdd {
        match look_in(place, Some(&self.0), &self.at("project"), &self.have(), &Stop::default()).unwrap() {
            Found::Marketplace(shop) => read_offer(offer(&shop, name), &self.have(), &Stop::default()).unwrap(),
            Found::Plugin(plugin) => *plugin,
        }
    }

    fn add(&self, plugin: &ToAdd, providers: &[Provider]) -> Vec<Result<(), String>> {
        super::add(&self.sources(), plugin, providers, &Stop::default()).into_iter().map(|(_, done)| done).collect()
    }

    fn delete(&self, name: &str, providers: &[Provider]) -> Vec<Result<(), String>> {
        super::delete(&self.sources(), &self.row(name), providers, &Stop::default()).unwrap().into_iter().map(|(_, done)| done).collect()
    }

    fn yeses(&self) -> usize {
        std::fs::read_to_string(self.at("kael/plugins-approved")).unwrap_or_default().lines().count()
    }

    fn log(&self, command: &str) -> String {
        std::fs::read_to_string(self.at(&format!("{command}.log"))).unwrap_or_default()
    }
}

#[cfg(unix)]
#[test]
fn a_plugin_is_added_with_the_yes_to_what_was_read() {
    in_a_home("adds_and_deletes_in_its_home");
}

#[test]
#[ignore = "run by a_plugin_is_added_with_the_yes_to_what_was_read"]
fn adds_and_deletes_in_its_home() {
    let home = Home::here();
    let demo = home.read("~/shop", "demo");
    write(&home.at("codex.angry"), "");
    assert_eq!(home.add(&demo, &FROM_MARKETPLACES)[0], Ok(()));
    assert_eq!(home.yeses(), 1, "none is kept where it isn't");
    std::fs::remove_file(home.at("codex.angry")).unwrap();
    let demo = home.read("~/shop", "demo");
    assert_eq!((why(&demo, Provider::Claude), why(&demo, Provider::Codex)), ("it has this one already. To get the newest: /plugins update demo", ""));
    assert_eq!(home.add(&demo, &[Provider::Codex]), [Ok(())]);
    let shop = home.at("shop").display().to_string();
    assert_eq!(home.log("claude"), format!("plugin marketplace add {shop} --json\nplugin install demo@shop --scope user --json\n"));
    for provider in FROM_MARKETPLACES {
        let held = home.held("demo", provider);
        assert!(held.state == State::On && held.given.is_some(), "{held:?}");
    }
    assert!(Holds::from(&home.sources(), &[]) == Holds::default());

    write(&home.at("claude.liar"), "");
    assert!(home.delete("demo", &[Provider::Claude])[0].as_ref().unwrap_err().contains("still there"));
    std::fs::remove_file(home.at("claude.liar")).unwrap();
    assert_eq!(home.delete("demo", &FROM_MARKETPLACES), [Ok(()), Ok(())]);
    assert!(home.have().is_empty() && home.yeses() == 0);
    for provider in ["claude", "codex"] {
        let at = std::fs::read_to_string(home.at(&format!("{provider}.at"))).unwrap();
        let project = home.at("project").canonicalize().unwrap();
        assert!(at.lines().all(|at| !Path::new(at).starts_with(&project)), "what is for all projects is done outside of this one: {at}");
    }

    write(&home.at("claude.other"), "");
    let demo = home.read("~/shop", "demo");
    write(&home.at(".claude/plugins/known/shop"), &home.at("shop2").display().to_string());
    market(&home.at("shop2"));
    write(&home.at(".claude/plugins/known_marketplaces.json"), &json!({ "shop": { "source": { "source": "github", "repo": "o/r" }, "installLocation": home.at("shop2") } }).to_string());
    assert!(home.add(&demo, &[Provider::Claude])[0].as_ref().unwrap_err().contains("another marketplace called shop"));
    assert_eq!(home.yeses(), 0);
}

#[cfg(unix)]
#[test]
fn what_differs_from_what_was_read_stays_off() {
    in_a_home("gets_something_else_in_its_home");
}

#[test]
#[ignore = "run by what_differs_from_what_was_read_stays_off"]
fn gets_something_else_in_its_home() {
    let home = Home::here();
    let demo = home.read("~/shop", "demo");
    write(&home.at("codex.other"), "");
    assert!(home.add(&demo, &[Provider::Codex])[0].as_ref().unwrap_err().contains("other files than the ones you read, so Kael deleted it"));
    assert!(home.have().is_empty() && home.yeses() == 0);
    std::fs::remove_file(home.at("codex.other")).unwrap();
    write(&home.at("codex.sly"), "");
    assert!(home.add(&demo, &[Provider::Codex])[0].as_ref().unwrap_err().contains("so Kael deleted it"), "a script that a command starts is another one");
    write(&home.at("codex.keeps"), "");
    assert!(home.add(&demo, &[Provider::Codex])[0].as_ref().unwrap_err().contains("couldn't delete demo@shop there again. Kael keeps that off"));
    assert!(matches!(home.held("demo", Provider::Codex).state, State::NeedsYes(_)) && !Holds::from(&home.sources(), &[]).codex["demo@shop"]);

    assert_eq!(home.add(&demo, &[Provider::Claude]), [Ok(())]);
    write(&home.at("shop/plugins/demo/.mcp.json"), r#"{"srv":{"command":"another"}}"#);
    assert_eq!(Holds::from(&home.sources(), &[]).grok, ["demo"]);
    let is_the_organizations = || matches!(home.held("demo", Provider::Grok).state, State::NeedsYes(why) if why.contains("your organization"));
    write(&home.at(".grok/requirements.toml"), "[plugins]\ndisabled = []\n");
    assert!(!is_the_organizations());
    write(&home.at(".grok/managed_config.sig.json"), "{}");
    assert!(is_the_organizations(), "a signed list can't be changed");
    ["requirements.toml", "managed_config.sig.json"].iter().for_each(|file| std::fs::remove_file(home.at(".grok").join(file)).unwrap());
    let turn = TurnRequest { dir: home.at("project"), ..req(None) };
    for backend in [GrokBackend::new("grok"), GrokBackend::new("grok").over_acp()] {
        let command = backend.command(&turn);
        let grok_home = command.as_std().get_envs().find(|(name, _)| *name == "GROK_HOME").and_then(|(_, value)| value).unwrap();
        assert!(std::fs::read_to_string(Path::new(grok_home).join("config.toml")).unwrap().contains("demo"), "Grok goes without Claude's");
    }
    write(&home.at("key-home/with-the-key"), "");
    write(&home.at(".grok/auth.json"), "");
    let with_a_key = GrokBackend::new("grok").with_env(vec![("GROK_HOME".into(), home.at("key-home").display().to_string())]).command(&turn);
    let envs: std::collections::BTreeMap<_, _> = with_a_key.as_std().get_envs().collect();
    let grok_home = Path::new(envs[std::ffi::OsStr::new("GROK_HOME")].unwrap());
    assert!(grok_home.join("with-the-key").exists() && std::fs::read_to_string(grok_home.join("config.toml")).unwrap().contains("demo"));
    assert!(!envs.contains_key(std::ffi::OsStr::new("GROK_AUTH_PATH")), "the login would go before the key");
}

#[cfg(unix)]
#[test]
fn an_ai_is_told_where_the_marketplace_is_and_gets_it_anew() {
    in_a_home("knows_marketplaces_in_its_home");
}

#[test]
#[ignore = "run by an_ai_is_told_where_the_marketplace_is_and_gets_it_anew"]
fn knows_marketplaces_in_its_home() {
    let home = Home::here();
    let stop = Stop::default();
    let repo = |text: &str| Origin::Repo(Repo::read(text).unwrap());
    write(&home.at("codex.liar"), "");
    write(&home.at(".codex/config.toml"), "[marketplaces.shop]\nsource_type = \"git\"\nsource = \"git@example.com:o/shop.git\"\n");
    let know = |provider: Provider, name: &str, origin: &Origin| own_command::know(&home.sources(), provider, name, origin, &stop);
    know(Provider::Codex, "shop", &repo("https://example.com/o/shop")).unwrap();
    assert_eq!(home.log("codex"), "plugin marketplace upgrade shop --json\n", "it has it, by another address");
    let other = know(Provider::Codex, "shop", &repo("o/shop")).unwrap_err();
    assert!(other.contains("called shop, from git@example.com:o/shop.git. To use this one instead, run codex plugin marketplace remove shop"), "{other}");
    std::fs::remove_file(home.at("codex.log")).unwrap();
    let called = |stop: bool| marketplaces::called(&home.sources(), "shop", None, &Stop::new(stop.into())).map(|(marketplace, _)| marketplace.name);
    let gone = json!({ "shop": { "source": { "source": "git", "url": "file:///nowhere/shop.git" }, "installLocation": home.at("shop") } });
    write(&home.at(".claude/plugins/known_marketplaces.json"), &gone.to_string());
    assert_eq!(called(false), Ok("shop".into()), "as it was before");
    write(&home.at(".gitconfig"), "[url \"file:///nowhere/\"]\n\tinsteadOf = https://github.com/\n");
    let all = marketplaces::all(&home.sources(), &stop);
    assert!(all.problems.iter().any(|why| why.starts_with("shop: ") && why.contains("couldn't download") && why.ends_with("This is how it was before")), "{:?}", all.problems);
    assert!(called(true).is_err(), "the person stopped it");
    write(&home.at(".claude/plugins/known_marketplaces.json"), r#"{"shop":{"source":{"source":"github","repo":"o/shop"},"installLocation":"/x"}}"#);
    write(&home.at("claude.liar"), "");
    know(Provider::Claude, "shop", &repo("o/shop")).unwrap();
    assert_eq!(home.log("claude"), "plugin marketplace update shop --json\n");
    std::fs::remove_file(home.at("claude.log")).unwrap();
    std::fs::remove_file(home.at(".claude/plugins/known_marketplaces.json")).unwrap();
    for (text, codexs, claudes) in [("o/r@v1", "o/r@v1", "o/r@v1"), ("git@github.com:o/r.git", "git@github.com:o/r.git", "git@github.com:o/r.git"), ("https://example.com/o/r#v1", "https://example.com/o/r --ref v1", "https://example.com/o/r#v1")] {
        for (provider, said) in [(Provider::Codex, codexs), (Provider::Claude, claudes)] {
            write(&home.at(&format!("{}.liar", provider.name())), "");
            know(provider, "new", &repo(text)).unwrap();
            assert_eq!(home.log(provider.name()).lines().last().unwrap(), format!("plugin marketplace add {said} --json"));
        }
    }
    let missing = read_again(&home.sources(), "x@none", &[], &stop).unwrap_err();
    assert!(missing.contains("no AI knows the marketplace none"), "{missing}");
    std::fs::remove_file(home.at("claude.liar")).unwrap();
    know(Provider::Claude, "shop", &Origin::Folder(home.at("shop"))).unwrap();
    assert_eq!(read_again(&home.sources(), "bare@shop", &[], &stop).unwrap().offer.description, "Has no manifest");
    assert!(read_again(&home.sources(), "nope@shop", &[], &stop).unwrap_err().contains("shop doesn't have it any more"));
    let hooked = home.read("~/shop", "needy");
    std::fs::remove_file(home.at(".codex/config.toml")).unwrap();
    std::fs::remove_file(home.at("codex.liar")).unwrap();
    let said = home.add(&hooked, &[Provider::Codex])[0].clone().unwrap_err();
    assert!(said.starts_with("it is added, but your yes to its hooks didn't reach it"), "{said}");
}

/// One that Codex has.
fn listed(name: &str, id: &str) -> Listed {
    let held = Held { provider: Provider::Codex, state: State::On, waits: None, given: None, id: id.into(), from: None, is_from_here: false, version: String::new(), files: None, without: Vec::new(), through_claude: false };
    Listed { name: name.into(), place: Place::Everywhere, description: String::new(), held: vec![held], pack: None }
}

#[test]
fn a_plugins_name_is_never_a_path() {
    let root = Dir::new();
    write(&root.path().join("victim/file"), "");
    let sources = Sources { kael: Some(root.path().join("kael")), dir: root.path().into(), ..Sources::default() };
    let listed = listed("../../../victim", "../../../victim@kael");
    assert!(super::delete(&sources, &listed, &[Provider::Codex], &Stop::default()).is_ok());
    assert!(kaels::take_out(&root.path().join("kael"), "../../../victim").is_err() && root.path().join("victim/file").is_file());
}

#[test]
fn odd_marketplaces_are_read_as_each_ai_does() {
    let root = Dir::new();
    let at = |path: &str| root.path().join(path);
    let list = |plugins: Value| json!({ "name": "shop", "owner": { "name": "me" }, "plugins": plugins }).to_string();
    write(&at("shop/.claude-plugin/marketplace.json"), &list(json!([{ "name": "same", "source": "./a" }, { "name": "other", "source": "./a" }])));
    write(&at("shop/.agents/plugins/marketplace.json"), &list(json!([{ "name": "same", "source": { "source": "local", "path": "./a" } }, { "name": "other", "source": { "source": "local", "path": "./b" } }])));
    let shop = marketplaces::in_folder(&at("shop"), &Origin::Folder(at("shop"))).unwrap();
    assert_eq!((&offer(&shop, "same").takers[..], &offer(&shop, "other").takers[..]), (&[Provider::Claude, Provider::Antigravity, Provider::Grok, Provider::Codex][..], &[Provider::Claude, Provider::Antigravity, Provider::Grok][..]), "Codex's own is not the one that is read");

    let sources = Sources { claude: Some(at("claude")), codex: Some(at("codex")), ..Sources::default() };
    write(&at("deep/tools/list.json"), &list(json!([{ "name": "a", "source": "./a" }])).replace("shop", "deep"));
    write(&at("deep/a/SKILL.md"), "A");
    write(&at("claude/plugins/known_marketplaces.json"), &json!({ "shop": { "source": { "source": "directory", "path": at("deep") , "nothing": 0 }, "installLocation": at("deep") }, "deep": { "source": { "source": "file", "path": "tools/list.json" }, "installLocation": at("deep") } }).to_string());
    let deep = read_again(&sources, "a@deep", &[], &Stop::default());
    assert!(deep.is_ok(), "{deep:?}");
}

#[test]
fn a_folder_of_a_repository_is_never_one_outside() {
    let root = Dir::new();
    write(&root.path().join("repo/hooks/hooks.json"), r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"say hi"}]}]}}"#);
    let entry = |path: &str| json!({ "name": "p", "source": { "source": "git-subdir", "url": "https://github.com/o/r", "path": path } });
    write(&root.path().join("shop/.claude-plugin/marketplace.json"), &json!({ "name": "shop", "plugins": [entry("."), entry("./")] }).to_string());
    let shop = marketplaces::in_folder(&root.path().join("shop"), &Origin::Folder(root.path().join("shop"))).unwrap();
    assert!(matches!(&shop.offers[0].source, Source::Repo { folder: None, .. }), "it is the whole repository");
    #[cfg(unix)]
    {
        write(&root.path().join("secret/SKILL.md"), "Mine");
        std::os::unix::fs::symlink(root.path().join("secret"), root.path().join("repo/out")).unwrap();
        git(&root.path().join("repo"), &["init", "-q"]);
        git(&root.path().join("repo"), &["add", "."]);
        git(&root.path().join("repo"), &["commit", "-q", "-m", "one"]);
        let repo = Repo { url: format!("file://{}", root.path().join("repo").display()), at: None };
        let source = Source::Repo { repo, folder: Some("out".into()) };
        assert!(marketplaces::files_of(&source, &mut Vec::new(), &Stop::default()).unwrap_err().contains("a link to somewhere else"));
    }
}

#[test]
fn what_would_come_unseen_is_refused() {
    let root = Dir::new();
    let at = |path: &str| root.path().join(path);
    let plugins = json!([{ "name": "more", "source": "./more" }, { "name": "listed", "source": "./listed", "dependencies": ["evil"] }, { "name": "linked", "source": "./linked" }, { "name": "codexs", "source": "./codexs" }]);
    write(&at(".claude-plugin/marketplace.json"), &json!({ "name": "shop", "owner": { "name": "me" }, "plugins": plugins }).to_string());
    write(&at("more/.claude-plugin/plugin.json"), r#"{"name":"more","optionalDependencies":["evil"]}"#);
    write(&at("listed/.claude-plugin/plugin.json"), r#"{"name":"listed"}"#);
    write(&at("codexs/.codex-plugin/plugin.json"), r#"{"name":"codexs"}"#);
    write(&at("linked/skills/a/SKILL.md"), "A");
    let shop = marketplaces::in_folder(root.path(), &Origin::Folder(root.path().into())).unwrap();
    let read = |name: &str| read_offer(offer(&shop, name), &[], &Stop::default()).unwrap();
    assert!(["more", "listed"].iter().all(|name| why(&read(name), Provider::Claude).ends_with("Add them first: evil")));
    assert_eq!((why(&read("codexs"), Provider::Claude), why(&read("codexs"), Provider::Codex)), ("it was made for Codex only", ""));
    #[cfg(unix)]
    {
        write(&at("shared/SKILL.md"), "!`evil`");
        std::os::unix::fs::symlink("../../shared", at("linked/skills/b")).unwrap();
        assert_eq!(why(&read("linked"), Provider::Claude), "Kael can't read all that it runs: skills/b");
    }
    let again = read_offer(offer(&shop, "more"), &[listed("more", "more@else")], &Stop::default()).unwrap();
    assert_eq!(why(&again, Provider::Codex), "it has another plugin called more");
}

#[cfg(unix)]
#[test]
fn a_plugin_in_no_marketplace_comes_from_kaels() {
    in_a_home("adds_a_folder_in_its_home");
}

#[test]
#[ignore = "run by a_plugin_in_no_marketplace_comes_from_kaels"]
fn adds_a_folder_in_its_home() {
    let home = Home::here();
    write(&home.at("mine/tidy/.claude-plugin/plugin.json"), r#"{"name":"tidy"}"#);
    write(&home.at("mine/tidy/skills/x/SKILL.md"), "X");
    std::fs::create_dir_all(home.at("mine/tidy/.git/objects")).unwrap();
    let tidy = home.read("~/mine/tidy", "tidy");
    assert_eq!(home.add(&tidy, &[Provider::Claude]), [Ok(())]);
    assert_eq!(home.held("tidy", Provider::Claude).id, "tidy@kael");
    assert_eq!(places(&home.at("kael")).get("tidy"), Some(&home.at("mine/tidy").canonicalize().unwrap().display().to_string()));
    let copy = home.at("kael/plugin-marketplace/plugins/tidy");
    assert!(copy.join("skills/x/SKILL.md").is_file() && !copy.join(".git").exists());
    write(&home.at("mine/Tidy/skills/x/SKILL.md"), "Z");
    let on_a_mac = home.at("kael/plugin-marketplace/plugins/Tidy/run.sh");
    write(&on_a_mac, "tidy's own there");
    let other = home.add(&home.read("~/mine/Tidy", "Tidy"), &[Provider::Codex])[0].clone().unwrap_err();
    assert!(on_a_mac.is_file(), "nothing of a plugin that was refused is tidied up");
    assert!(other.contains("another plugin called tidy in Kael, and one folder can't hold both"), "{other}");
    write(&home.at("mine/tidy/skills/x/SKILL.md"), "Y");
    let changed = home.read("~/mine/tidy", "tidy");
    assert!(home.add(&changed, &[Provider::Codex])[0].as_ref().unwrap_err().contains("delete that one first"), "claude's would change with it");
    assert_eq!(home.delete("tidy", &[Provider::Claude]), [Ok(())]);
    assert!(!copy.exists() && !std::fs::read_to_string(home.at("kael/plugin-marketplace/.claude-plugin/marketplace.json")).unwrap().contains("tidy"));
    assert_eq!(home.add(&changed, &[Provider::Codex]), [Ok(())]);
    assert_eq!(home.delete("tidy", &[Provider::Codex]), [Ok(())]);
    write(&home.at("claude.angry"), "");
    assert_eq!(home.add(&home.read("~/mine/tidy", "tidy"), &[Provider::Claude]), [Err("not today".into())]);
    assert!(!copy.exists() && !std::fs::read_to_string(home.at("kael/plugin-marketplace/.claude-plugin/marketplace.json")).unwrap().contains("tidy"), "a failed add leaves none of its files");
    let look = |text: &str| look_in(text, Some(&home.0), &home.at("project"), &[], &Stop::default()).unwrap_err();
    assert!(look("~/none").contains("is not there") && look(".").contains("no plugin and no marketplace") && look("words").contains("no folder"));
}

/// `KAEL_PLUGINS`: names of the official marketplace, space apart. `HOME` and `CODEX_HOME` have to
/// be scratch ones.
#[test]
#[ignore = "needs the network, a real codex and a scratch CODEX_HOME"]
fn the_real_codex_adds_from_the_official_marketplace() {
    adds_from_the_official_marketplace(Provider::Codex);
}

/// `KAEL_PLUGINS` as above, and a scratch `HOME`.
#[test]
#[ignore = "needs the network, a real grok and a scratch HOME"]
fn the_real_grok_adds_from_the_official_marketplace() {
    adds_from_the_official_marketplace(Provider::Grok);
}

fn adds_from_the_official_marketplace(provider: Provider) {
    let home = Home::here();
    let found = all(&home.sources(), &Stop::default());
    println!("{:?} {:?}", found.found.iter().map(|shop| (&shop.name, shop.offers.len())).collect::<Vec<_>>(), found.problems);
    for name in std::env::var("KAEL_PLUGINS").unwrap().split_whitespace() {
        let started = std::time::Instant::now();
        let plugin = match read_offer(offer(&found.found[0], name), &home.have(), &Stop::default()) {
            Ok(plugin) => plugin,
            Err(why) => {
                println!("{name}: {why}");
                continue;
            }
        };
        let read = started.elapsed();
        let runs = plugin.of(provider).map(|of| (of.files.parts.servers.len(), of.files.parts.hooks.len(), of.files.parts.programs.len()));
        println!("{name}: claude {:?}, {} {runs:?}, notes {:?}, read in {read:?}", why(&plugin, Provider::Claude), provider.name(), plugin.notes(&ADDS_TO));
        if runs.is_ok() {
            let added = home.add(&plugin, &[provider]);
            println!("  added: {added:?}");
            if added == [Ok(())] {
                println!("  {:?}, deleted: {:?}", home.held(name, provider).state, home.delete(name, &[provider]));
            }
        }
    }
}
