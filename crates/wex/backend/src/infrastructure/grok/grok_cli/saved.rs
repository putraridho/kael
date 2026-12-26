//! What Grok saves in the copy of the person's `config.toml` that a turn without a plugin has: an MCP
//! server that is new goes to their own file, and the rest is told, since the next turn's copy has none of it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kael_approval::domain::visible_text::visible;
use kael_shared::domain::sha256;
use kael_shared::infrastructure::{private_file, settings_file};
use serde_json::{Map, Value};

use super::plugin_home::{read, CONFIG};
use crate::infrastructure::toml_tables;

/// The copy as Kael wrote it. Called like the copy, so that it goes with it: a key can be in it.
const WRITTEN: &str = "config.written";
/// What wasn't kept and is still to be told, a line for each.
const LOST: &str = "config.lost";
/// The marks of all that was told: Grok can write the same thing in each turn by itself, but for a server.
const TOLD: &str = "config.told";
const SERVERS: &str = "mcp_servers";
/// What a folder has that is a plugin.
const MANIFESTS: [&str; 5] = ["plugin.json", ".grok-plugin", ".claude-plugin", ".cursor-plugin", ".codex-plugin"];

/// Write the copy of a new turn, and keep how it was.
pub(super) fn begin(home: &Path, text: &str) -> std::io::Result<()> {
    let _ = std::fs::remove_file(home.join(WRITTEN));
    private_file::write_atomic(&home.join(CONFIG), text)?;
    let _ = private_file::write_atomic(&home.join(WRITTEN), text);
    Ok(())
}

/// Take the servers that Grok saved in `home` to the config in `real`, and note what stays behind.
pub(super) fn keep(home: &Path, real: &Path) {
    let (config, written) = (home.join(CONFIG), home.join(WRITTEN));
    let Ok(text) = std::fs::read_to_string(&config) else { return };
    if !std::fs::read_to_string(&written).is_ok_and(|was| was != text) {
        return;
    }
    let (Some(was), Ok(now)) = (read(written.clone()), text.parse::<toml::Table>()) else { return };
    let held: Vec<&str> = was.get("plugins").and_then(|plugins| plugins.get("disabled")?.as_array()).into_iter().flatten().filter_map(toml::Value::as_str).collect();
    let (before, after) = (said(&was), said(&now));
    let is_kept = |(table, name): &(String, Option<String>)| {
        let name = name.as_deref().filter(|_| table == SERVERS).filter(|_| !before.contains_key(&(table.clone(), name.clone())));
        name.zip(after.get(&(table.clone(), name.map(str::to_string)))).is_some_and(|(name, value)| !is_of_a_plugin(name, value, &held) && put(real, name, value).is_ok())
    };
    let told = std::fs::read_to_string(home.join(TOLD)).unwrap_or_default();
    let (mut lost, mut marks) = (std::fs::read_to_string(home.join(LOST)).unwrap_or_default(), told.clone());
    let shown = |value: Option<&&toml::Value>| value.map(|value| format!("{value:?}")).unwrap_or_default();
    let changed: BTreeSet<_> = before.keys().chain(after.keys()).filter(|at| shown(before.get(at)) != shown(after.get(at))).collect();
    for at in changed.into_iter().filter(|at| !is_kept(at)) {
        let name = [Some(&at.0), at.1.as_ref()].into_iter().flatten().map(|key| visible(key)).collect::<Vec<_>>().join(".");
        let mark = sha256::hex(format!("{name}\n{}", shown(after.get(at))).as_bytes());
        let is_told = told.lines().any(|known| known == mark);
        if !is_told || at.0 == SERVERS {
            lost.push_str(&format!("{name}\n"));
        }
        if !is_told {
            marks.push_str(&format!("{mark}\n"));
        }
    }
    for (file, text) in [(LOST, &lost), (TOLD, &marks), (WRITTEN, &text)].into_iter().filter(|(_, text)| !text.is_empty()) {
        let _ = private_file::write_atomic(&home.join(file), text);
    }
}

/// What to tell the person of what wasn't kept in these `homes`, once.
pub(super) fn lost(homes: &[PathBuf]) -> Option<String> {
    let texts = homes.iter().filter_map(|home| {
        let text = std::fs::read_to_string(home.join(LOST)).ok()?;
        std::fs::remove_file(home.join(LOST)).ok().map(|()| text)
    });
    let mut names: Vec<String> = texts.collect::<String>().lines().map(str::to_string).collect();
    names.sort();
    names.dedup();
    let more = names.len().saturating_sub(3);
    let shown = names.iter().take(3).cloned().collect::<Vec<_>>().join(", ") + &if more > 0 { format!(" and {more} more") } else { String::new() };
    (!names.is_empty()).then(|| format!("not kept of Grok's config.toml while a plugin waits (/plugins): {shown}"))
}

/// What `config` says, by its table and the key in that.
fn said(config: &toml::Table) -> BTreeMap<(String, Option<String>), &toml::Value> {
    config.iter().flat_map(|(key, value)| match value {
        toml::Value::Table(table) => table.iter().map(|(name, value)| ((key.clone(), Some(name.clone())), value)).collect::<Vec<_>>(),
        value => vec![((key.clone(), None), value)],
    }).collect()
}

/// Add the server to the person's own config, where there is none of its name.
fn put(real: &Path, name: &str, value: &toml::Value) -> Result<(), String> {
    let file = real.join(CONFIG);
    if read(file.clone()).is_some_and(|own| own.get(SERVERS).and_then(|servers| servers.get(name)) == Some(value)) {
        return Ok(());
    }
    let entry: Map<String, Value> = serde_json::to_value(value).and_then(serde_json::from_value).map_err(|why| why.to_string())?;
    if toml::Value::try_from(&entry).ok().as_ref() != Some(value) {
        return Err("it has a value that Kael can't write".into());
    }
    settings_file::update(&file, !file.exists(), |text| toml_tables::put(text, SERVERS, name, &entry))
}

/// Whether the server can be a part of a plugin, of one that is `held` back too. Where a path in it leads
/// nobody can tell, that counts as well.
fn is_of_a_plugin(name: &str, server: &toml::Value, held: &[&str]) -> bool {
    let is_held = |word: &str| held.iter().any(|id| id.rsplit('/').next().is_some_and(|held| held.eq_ignore_ascii_case(word)));
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let folder = home.join(server.get("cwd").and_then(toml::Value::as_str).unwrap_or_default());
    let is_in_a_plugin = |path: &str| {
        let path = folder.join(path);
        let path = path.canonicalize().unwrap_or(path);
        path.ancestors().any(|at| MANIFESTS.iter().any(|manifest| at.join(manifest).exists()))
    };
    let mut texts = vec![name.to_string()];
    words_of(server, &mut texts);
    texts.iter().any(|text| {
        let is_a_path = |word: &&str| word.contains(['/', '\\']) && !word.contains("://");
        let words = || text.split(|c: char| c.is_whitespace() || "\"'`=,;:()<>|&@".contains(c)).filter(|word| !word.is_empty());
        text.to_ascii_lowercase().contains("plugin")
            || text.split(|c: char| !c.is_ascii_alphanumeric() && !"-_.".contains(c)).any(is_held)
            || words().chain([text.as_str()]).filter(is_a_path).any(|path| path.contains(['$', '~', '%']) || path.starts_with("./") || path.starts_with("../") || is_in_a_plugin(path))
    })
}

/// Each key and text in `value`.
fn words_of(value: &toml::Value, texts: &mut Vec<String>) {
    match value {
        toml::Value::String(text) => texts.push(text.clone()),
        toml::Value::Array(all) => all.iter().for_each(|one| words_of(one, texts)),
        toml::Value::Table(all) => all.iter().for_each(|(key, one)| {
            texts.push(key.clone());
            words_of(one, texts);
        }),
        _ => {}
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::path::{Path, PathBuf};

    use kael_testkit::temp_folder::Dir;

    use super::super::plugin_home::{told_in, without_in};
    use super::*;

    struct Turns(Dir);

    impl Turns {
        fn new(config: &str) -> Self {
            let turns = Self(Dir::new());
            std::fs::create_dir_all(turns.real()).unwrap();
            std::fs::write(turns.real().join(CONFIG), config).unwrap();
            turns
        }

        fn real(&self) -> PathBuf {
            self.0.path().join("grok")
        }

        fn start(&self, held: &[&str]) -> Option<PathBuf> {
            let held: Vec<String> = held.iter().map(|name| name.to_string()).collect();
            let env = without_in(&self.0.path().join("state"), &held, (&self.real(), &self.0.path().join("etc")), false).unwrap();
            env.first().map(|(_, home)| home.into())
        }

        fn end(&self) -> Option<String> {
            told_in(&self.0.path().join("state"), &self.real())
        }

        fn own(&self) -> String {
            std::fs::read_to_string(self.real().join(CONFIG)).unwrap()
        }
    }

    fn add(home: &Path, text: &str) {
        let config = home.join(CONFIG);
        std::fs::write(&config, format!("{}\n{text}", std::fs::read_to_string(&config).unwrap())).unwrap();
    }

    const OWN: &str = "# mine\nmodel = \"x\"\n\n[mcp_servers.old]\ncommand = 'a'\n";

    #[test]
    fn a_server_that_grok_saves_without_a_plugin_goes_to_the_persons_own_config() {
        let turns = Turns::new(OWN);
        let home = turns.start(&["demo"]).unwrap();
        assert_eq!((turns.end(), turns.own().as_str()), (None, OWN), "nothing changed");
        add(&home, "[mcp_servers.mine]\ncommand = \"npx\"\nargs = [\"-y\", \"@acme/srv\"]\n[mcp_servers.mine.env]\nKEY = \"${KEY}\"\n");
        assert_eq!(turns.end(), None, "it is kept, so there is nothing to tell");
        let with = format!("{OWN}\n[mcp_servers.mine]\nargs = [\"-y\", \"@acme/srv\"]\ncommand = \"npx\"\n\n[mcp_servers.mine.env]\nKEY = \"${{KEY}}\"\n");
        assert_eq!(turns.own(), with);
        std::fs::write(turns.real().join(CONFIG), OWN).unwrap();
        assert_eq!((turns.end(), turns.own().as_str()), (None, OWN), "one that the person deletes doesn't come back");
        assert!(!std::fs::read_to_string(turns.start(&["demo"]).unwrap().join(CONFIG)).unwrap().contains("mine"));

        add(&home, "[mcp_servers.late]\nurl = \"https://late.example\"\n");
        turns.start(&["demo"]);
        assert!(turns.own().contains("[mcp_servers.late]"), "the turn before was stopped: {}", turns.own());
        add(&home, "[mcp_servers.last]\nurl = \"https://last.example\"\n");
        assert_eq!(turns.start(&[]), None);
        assert!(turns.own().contains("[mcp_servers.last]") && !turns.own().contains("disabled"), "no plugin waits any more: {}", turns.own());
    }

    #[test]
    fn what_can_have_to_do_with_a_plugin_is_never_kept_and_the_rest_is_told_once() {
        let turns = Turns::new(OWN);
        let kit = turns.0.path().join("kit");
        std::fs::create_dir_all(kit.join(".claude-plugin")).unwrap();
        std::fs::create_dir_all(kit.join("bin")).unwrap();
        std::fs::write(kit.join("bin/run"), "").unwrap();
        std::os::unix::fs::symlink(kit.join("bin/run"), turns.0.path().join("run")).unwrap();
        let (kit, linked) = (kit.display().to_string(), turns.0.path().join("run").display().to_string());
        let shell = format!("sh -c 'exec {kit}/bin/run'");
        for server in [
            "command = \"demo\"".into(),
            "command = \"npx\"\nargs = [\"-y\", \"@acme/Demo@1\"]".into(),
            "command = \"/home/x/.grok/installed-plugins/other/run\"".into(),
            "command = \"sh\"\nargs = [\"-c\", \"$HOME/run\"]".into(),
            format!("command = \"{kit}/bin/run\""),
            format!("command = \"{linked}\""),
            format!("command = \"x\"\nargs = [\"--at={kit}/bin/run\"]"),
            format!("command = \"node\"\nargs = [\"run\"]\ncwd = \"{kit}/bin\""),
            format!("command = \"{shell}\""),
            "command = \"node\"\nargs = [\"./kit/run.js\"]".into(),
        ] {
            let home = turns.start(&["demo"]).unwrap();
            add(&home, &format!("[mcp_servers.new]\n{server}\n"));
            let said = turns.end().unwrap_or_else(|| panic!("kept: {server}"));
            assert!(said.contains(": mcp_servers.new") && said.contains("/plugins"), "{said}");
            assert_eq!(turns.own(), OWN, "{server}");
        }

        for turn in 0..2 {
            let home = turns.start(&["demo"]).unwrap();
            let config = std::fs::read_to_string(home.join(CONFIG)).unwrap().replace("\"demo\"", "").replace("command = \"a\"", "command = \"b\"");
            std::fs::write(home.join(CONFIG), config).unwrap();
            add(&home, "[marketplace.shop]\nsource = \"acme/shop\"\n[ui]\ntheme = \"dark\"\n");
            let said = turns.end();
            let told = if turn == 0 { ": marketplace.shop, mcp_servers.old, plugins.disabled and 1 more" } else { ": mcp_servers.old" };
            assert!(said.as_ref().is_some_and(|said| said.ends_with(told)), "Grok can do the rest in each turn by itself: {said:?}");
            assert_eq!(turns.own(), OWN);
        }
        let home = turns.start(&["demo"]).unwrap();
        assert!(std::fs::read_to_string(home.join(CONFIG)).unwrap().contains("\"demo\""), "it is held in the next turn too");
        std::fs::write(turns.real().join(CONFIG), "mcp_servers = { old = { command = 'a' } }\n").unwrap();
        let home = turns.start(&["demo"]).unwrap();
        add(&home, "[mcp_servers.fine]\ncommand = \"npx\"\n");
        assert!(turns.end().is_some_and(|said| said.contains("mcp_servers.fine")), "where Kael can't write it, it is told");
    }
}
