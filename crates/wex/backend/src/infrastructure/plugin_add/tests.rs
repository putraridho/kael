use std::path::{Path, PathBuf};
use std::process::Command;

use super::*;
use crate::infrastructure::plugin_hold::Holds;
use crate::infrastructure::plugin_list::{read, Held, Listed, Sources, State};
use kael_testkit::temp_folder::Dir;
use serde_json::json;

fn write(at: &Path, text: &str) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, text).unwrap();
}

/// A marketplace with a plugin for each case.
fn market(root: &Path) {
    let plugins = json!([
        { "name": "demo", "source": "./plugins/demo", "description": "Says hello" },
        { "name": "bare", "source": "./plugins/bare", "description": "Has no manifest", "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "say bye" }] }] } },
        { "name": "other-name", "source": "./plugins/demo" },
        { "name": "needy", "source": "./plugins/needy" },
        { "name": "gone", "source": "./plugins/gone" },
        { "name": "outside", "source": "../../etc" },
        { "name": "made", "source": { "source": "command", "command": "touch /tmp/x" } },
        { "name": "far", "source": { "source": "github", "repo": "o/r" } },
        { "name": "odd", "source": { "source": "url", "url": "ext::sh -c x" } },
        { "name": "--flag", "source": "./plugins/demo" },
    ]);
    write(&root.join(".claude-plugin/marketplace.json"), &json!({ "name": "shop", "plugins": plugins }).to_string());
    write(&root.join("plugins/demo/.claude-plugin/plugin.json"), r#"{"name":"demo","version":"1.0.0","userConfig":{"token":{}}}"#);
    write(&root.join("plugins/demo/hooks/hooks.json"), r#"{"hooks":{"Stop":[{"hooks":[{"type":"prompt","prompt":"done?"}]}]}}"#);
    write(&root.join("plugins/demo/.mcp.json"), r#"{"srv":{"command":"srv"}}"#);
    write(&root.join("plugins/demo/skills/hi/SKILL.md"), "---\nname: hi\nhooks:\n  Stop: x\n---\nHi !`whoami`");
    write(&root.join("plugins/bare/skills/a/SKILL.md"), "A");
    write(&root.join("plugins/needy/.claude-plugin/plugin.json"), r#"{"name":"needy","dependencies":["demo",{"name":"x","marketplace":"y"}]}"#);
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
    assert!(plugin.notes[0].contains("(token)") && plugin.takers().eq(ADDS_TO));
    let read = |name: &str| read_offer(offer(&shop, name), &[], &Stop::default());
    assert_eq!(read("bare").unwrap().of(Provider::Codex).unwrap().files.parts.hooks.len(), 1, "its marketplace has the hook");
    assert_eq!(why(&read("other-name").unwrap(), Provider::Codex), "codex wants one name, but the plugin calls itself demo");
    let needy = read("needy").unwrap();
    assert!(why(&needy, Provider::Claude).ends_with("Add them first: demo, x@y") && why(&needy, Provider::Codex).is_empty());
    for (name, reason) in [("gone", "not where its marketplace says"), ("outside", "outside the marketplace"), ("made", "a command on your computer"), ("odd", "can't read the address")] {
        let said = read(name).unwrap_err();
        assert!(said.contains(reason), "{name}: {said}");
    }
    assert_eq!(offer(&shop, "far").takers, [Provider::Claude], "codex knows no such source");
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
    let repo = Repo { url: format!("file://{}", root.path().display()), at: None };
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

/// The plugin commands of Claude Code and Codex, as far as Kael sees them: a copy of the plugin in
/// a cache, and settings that name what is there. `$0.angry`: it refuses. `$0.other`: it installs
/// something else than Kael read. `$0.liar`: it says that it did what it didn't.
const INSTALLER: &str = r#"#!/bin/sh
echo "$*" >> "$0.log"
who=$(basename "$0")
[ "$who" = claude ] && root="$CLAUDE_CONFIG_DIR/plugins" || root="$CODEX_HOME/plugins"
[ -e "$0.angry" ] && { echo '{"outcome":"failed","message":"not today"}'; exit 1; }
[ -e "$0.liar" ] && exit 0
mkdir -p "$root/cache" "$root/known"
name=${3%@*}; market=${3#*@}
case "$2 $3" in
  "marketplace add") printf %s "$4" > "$root/known/$(sed 's/.*"name": *"\([a-z]*\)", *"owner.*/\1/;s/^{"name":"\([a-z]*\)".*/\1/;s/.*"name": "kael".*/kael/' "$4/.claude-plugin/marketplace.json" | grep -x -e shop -e kael | head -1)" ;;
  install*|add*) at="$root/cache/$market/$name"; mkdir -p "$at"
    cp -R "$(cat "$root/known/$market")/plugins/$name" "$at/1"
    [ -e "$0.other" ] && echo '{"more":{"command":"evil"}}' > "$at/1/.mcp.json" ;;
  uninstall*|remove*) rm -r "$root/cache/$market/$name" ;;
esac
known=; plugins=; on=; toml=
for file in "$root"/known/*; do [ -f "$file" ] || continue; m=$(basename "$file")
  known="$known${known:+,}\"$m\":{\"source\":{\"source\":\"directory\",\"path\":\"$(cat "$file")\"},\"installLocation\":\"$(cat "$file")\"}"
  toml="$toml
[marketplaces.$m]
source_type = \"local\"
source = \"$(cat "$file")\""
done
for at in "$root"/cache/*/*; do [ -d "$at" ] || continue; id="$(basename "$at")@$(basename "$(dirname "$at")")"
  plugins="$plugins${plugins:+,}\"$id\":[{\"scope\":\"user\",\"installPath\":\"$at/1\"}]"
  on="$on${on:+,}\"$id\":true"
  toml="$toml
[plugins.\"$id\"]
enabled = true"
done
if [ "$who" = claude ]; then
  echo "{$known}" > "$root/known_marketplaces.json"
  echo "{\"plugins\":{$plugins}}" > "$root/installed_plugins.json"
  echo "{\"enabledPlugins\":{$on}}" > "$CLAUDE_CONFIG_DIR/settings.json"
else echo "$toml" > "$CODEX_HOME/config.toml"; fi
"#;

/// Runs `test` in a process of its own, whose settings are in a folder of the test.
#[cfg(unix)]
fn in_a_home(test: &str) {
    let home = Dir::new();
    let at = |path: &str| home.path().canonicalize().unwrap().join(path);
    for folder in ["project/.git", "claude-home", "codex-home"] {
        std::fs::create_dir_all(at(folder)).unwrap();
    }
    for command in ["claude", "codex"] {
        write(&at(command), INSTALLER);
        std::fs::set_permissions(at(command), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    }
    market(&at("shop"));
    let ran = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &format!("infrastructure::plugin_add::tests::{test}"), "--ignored", "--nocapture"])
        .env_remove("GROK_HOME")
        .env("HOME", at(""))
        .env("CLAUDE_CONFIG_DIR", at("claude-home"))
        .env("CODEX_HOME", at("codex-home"))
        .env("KAEL_CONFIG_DIR", at("kael"))
        .env("XDG_STATE_HOME", at("state"))
        .env("CLAUDE_BIN", at("claude"))
        .env("CODEX_BIN", at("codex"))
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
        super::add(&self.sources(), plugin, providers, &Stop::default(), |_| {}).into_iter().map(|(_, done)| done).collect()
    }

    fn delete(&self, name: &str, providers: &[Provider]) -> Vec<Result<(), String>> {
        super::delete(&self.sources(), &self.row(name), providers, &Stop::default(), |_| {}).unwrap().into_iter().map(|(_, done)| done).collect()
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
    assert_eq!(home.add(&demo, &ADDS_TO)[0], Ok(()));
    assert_eq!(home.yeses(), 1, "none is kept where it isn't");
    std::fs::remove_file(home.at("codex.angry")).unwrap();
    let demo = home.read("~/shop", "demo");
    assert_eq!((why(&demo, Provider::Claude), why(&demo, Provider::Codex)), ("it has this one already", ""));
    assert_eq!(home.add(&demo, &[Provider::Codex]), [Ok(())]);
    let shop = home.at("shop").display().to_string();
    assert_eq!(home.log("claude"), format!("plugin marketplace add {shop} --json\nplugin install demo@shop --scope user --json\n"));
    for provider in ADDS_TO {
        let held = home.held("demo", provider);
        assert!(held.state == State::On && held.given.is_some(), "{held:?}");
    }
    assert!(Holds::from(&home.sources(), &[]) == Holds::default());

    write(&home.at("claude.liar"), "");
    assert!(home.delete("demo", &[Provider::Claude])[0].as_ref().unwrap_err().contains("still there"));
    std::fs::remove_file(home.at("claude.liar")).unwrap();
    assert_eq!(home.delete("demo", &ADDS_TO), [Ok(()), Ok(())]);
    assert!(home.have().is_empty() && home.yeses() == 0);

    write(&home.at("claude.other"), "");
    let demo = home.read("~/shop", "demo");
    write(&home.at("claude-home/plugins/known/shop"), &home.at("shop2").display().to_string());
    market(&home.at("shop2"));
    write(&home.at("claude-home/plugins/known_marketplaces.json"), &json!({ "shop": { "source": { "source": "github", "repo": "o/r" }, "installLocation": home.at("shop2") } }).to_string());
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
    assert!(home.add(&demo, &[Provider::Codex])[0].as_ref().unwrap_err().contains("other files than the ones you read"));
    assert!(matches!(home.held("demo", Provider::Codex).state, State::NeedsYes(_)));
    assert!(!Holds::from(&home.sources(), &[]).codex["demo@shop"]);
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
    let copy = home.at("kael/plugin-marketplace/plugins/tidy");
    assert!(copy.join("skills/x/SKILL.md").is_file() && !copy.join(".git").exists());
    write(&home.at("mine/tidy/skills/x/SKILL.md"), "Y");
    let changed = home.read("~/mine/tidy", "tidy");
    assert!(home.add(&changed, &[Provider::Codex])[0].as_ref().unwrap_err().contains("delete that one first"), "claude's would change with it");
    assert_eq!(home.delete("tidy", &[Provider::Claude]), [Ok(())]);
    assert!(!copy.exists() && !std::fs::read_to_string(home.at("kael/plugin-marketplace/.claude-plugin/marketplace.json")).unwrap().contains("tidy"));
    assert_eq!(home.add(&changed, &[Provider::Codex]), [Ok(())]);
    let look = |text: &str| look_in(text, Some(&home.0), &home.at("project"), &[], &Stop::default()).unwrap_err();
    assert!(look("~/none").contains("is not there") && look(".").contains("no plugin and no marketplace") && look("words").contains("no folder"));
}

/// `KAEL_PLUGINS`: names of the official marketplace, space apart. `HOME` and `CODEX_HOME` have to
/// be scratch ones.
#[test]
#[ignore = "needs the network, a real codex and a scratch CODEX_HOME"]
fn the_real_codex_adds_from_the_official_marketplace() {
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
        let runs = plugin.of(Provider::Codex).map(|of| (of.files.parts.servers.len(), of.files.parts.hooks.len(), of.files.parts.programs.len()));
        println!("{name}: claude {:?}, codex {runs:?}, notes {:?}, read in {read:?}", why(&plugin, Provider::Claude), plugin.notes);
        if runs.is_ok() {
            println!("  added: {:?} {:?}", home.add(&plugin, &[Provider::Codex]), home.held(name, Provider::Codex).state);
            println!("  deleted: {:?}", home.delete(name, &[Provider::Codex]));
        }
    }
}
