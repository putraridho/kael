//! What Grok saves in the copy of the person's `config.toml` that a turn without a plugin has: an MCP
//! server that is new goes to their own file, and the rest is told, since the next turn's copy has none of it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kael_approval::domain::visible_text::visible;
use kael_shared::domain::sha256;
use kael_shared::infrastructure::{private_file, settings_file};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::plugin_home::{read, CONFIG};
use crate::infrastructure::toml_tables;

/// The copy as Kael wrote it. Called like the copy, so that it goes with it: a key can be in it.
const WRITTEN: &str = "config.written";
/// What wasn't kept and is still to be told, a line for each.
const LOST: &str = "config.lost";
/// The marks of all that was told: Grok can write the same thing in each turn by itself, but for a server.
const TOLD: &str = "config.told";
/// What Kael knows of the plugins that the turns in a home go without.
const HELD: &str = "config.held";
const SERVERS: &str = "mcp_servers";
/// Why something wasn't kept, as the notice goes on.
const WAITS: &str = "while a plugin waits (/plugins)";
const TAKEN: &str = "because yours has another one";
const UNREAD: &str = "because Kael can't read yours";
const UNWRITTEN: &str = "because Kael can't write yours";
/// What a folder has that is a plugin.
const MANIFESTS: [&str; 5] = ["plugin.json", ".grok-plugin", ".claude-plugin", ".cursor-plugin", ".codex-plugin"];

/// What tells a server of a plugin that a turn goes without, and the folders that such turns were in.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct Known {
    /// A mark of each command and address: a key can be in those.
    servers: BTreeSet<String>,
    folders: BTreeSet<PathBuf>,
}

impl Known {
    /// Of a turn in `dir`. `servers`: those that the plugins have, as their files say it.
    pub fn of(dir: &Path, servers: &[Value]) -> Self {
        let folder = dir.canonicalize().unwrap_or_else(|_| dir.into());
        Self { servers: servers.iter().flat_map(|entry| addresses(entry).into_iter().chain(command(entry))).collect(), folders: [folder].into() }
    }

    fn read(home: &Path) -> Option<Self> {
        serde_json::from_str(&std::fs::read_to_string(home.join(HELD)).ok()?).ok()
    }
}

fn address(url: &str) -> String {
    sha256::hex(format!("address {}", url.trim().trim_end_matches('/').to_ascii_lowercase()).as_bytes())
}

fn addresses(entry: &Value) -> Vec<String> {
    ["url", "serverUrl", "httpUrl"].iter().filter_map(|key| entry[*key].as_str()).map(address).collect()
}

/// The mark of the command with its words, also where they are all in one text.
fn command(entry: &Value) -> Option<String> {
    let texts = |value: &Value| value.as_array().cloned().unwrap_or_else(|| vec![value.clone()]);
    let texts = [texts(&entry["command"]), texts(&entry["args"])].concat();
    let words: Vec<&str> = texts.iter().filter_map(Value::as_str).flat_map(str::split_whitespace).collect();
    (!words.is_empty()).then(|| sha256::hex(format!("command {}", words.join(" ")).as_bytes()))
}

/// Write the copy of a new turn, and keep how it was. What was `known` in the turns before stays: one of
/// them can still go on in the same home.
pub(super) fn begin(home: &Path, text: &str, known: &Known) -> std::io::Result<()> {
    let _ = std::fs::remove_file(home.join(WRITTEN));
    let mut all = Known::read(home).unwrap_or_default();
    all.servers.extend(known.servers.iter().cloned());
    all.folders.extend(known.folders.iter().cloned());
    let is_kept = serde_json::to_string(&all).is_ok_and(|all| private_file::write_atomic(&home.join(HELD), &all).is_ok());
    if !is_kept {
        let _ = std::fs::remove_file(home.join(HELD));
    }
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
    let known = Known::read(home);
    let kept = |at: &(String, Option<String>)| match (&at.1, after.get(at), &known) {
        (Some(name), Some(value), Some(known)) if at.0 == SERVERS && !before.contains_key(at) && !is_of_a_plugin(name, value, &held, known) => put(real, name, value),
        _ => Err(WAITS),
    };
    let told = std::fs::read_to_string(home.join(TOLD)).unwrap_or_default();
    let (mut lost, mut marks) = (std::fs::read_to_string(home.join(LOST)).unwrap_or_default(), told.clone());
    let shown = |value: Option<&&toml::Value>| value.map(|value| format!("{value:?}")).unwrap_or_default();
    let changed: BTreeSet<_> = before.keys().chain(after.keys()).filter(|at| shown(before.get(at)) != shown(after.get(at))).collect();
    for (at, why) in changed.into_iter().filter_map(|at| Some((at, kept(at).err()?))) {
        let name = [Some(&at.0), at.1.as_ref()].into_iter().flatten().map(|key| visible(key)).collect::<Vec<_>>().join(".");
        let mark = sha256::hex(format!("{name}\n{}", shown(after.get(at))).as_bytes());
        let is_told = told.lines().any(|known| known == mark);
        if !is_told || at.0 == SERVERS {
            lost.push_str(&format!("{why}\t{name}\n"));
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
    let texts = texts.collect::<String>();
    let mut all: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for (why, name) in texts.lines().map(|line| line.split_once('\t').unwrap_or((WAITS, line))) {
        all.entry(why).or_default().insert(name);
    }
    let said: Vec<String> = all.into_iter().map(|(why, names)| {
        let more = names.len().saturating_sub(3);
        format!("{why}: {}{}", names.into_iter().take(3).collect::<Vec<_>>().join(", "), if more > 0 { format!(" and {more} more") } else { String::new() })
    }).collect();
    (!said.is_empty()).then(|| format!("not kept of Grok's config.toml {}", said.join("; ")))
}

/// What `config` says, by its table and the key in that.
fn said(config: &toml::Table) -> BTreeMap<(String, Option<String>), &toml::Value> {
    config.iter().flat_map(|(key, value)| match value {
        toml::Value::Table(table) => table.iter().map(|(name, value)| ((key.clone(), Some(name.clone())), value)).collect::<Vec<_>>(),
        value => vec![((key.clone(), None), value)],
    }).collect()
}

/// Add the server to the person's own config, where there is none of its name; or why it isn't there.
fn put(real: &Path, name: &str, value: &toml::Value) -> Result<(), &'static str> {
    let file = real.join(CONFIG);
    let own = || read(file.clone()).and_then(|own| own.get(SERVERS)?.get(name).cloned());
    if let Some(own) = own() {
        return if own == *value { Ok(()) } else { Err(TAKEN) };
    }
    let entry: Map<String, Value> = serde_json::to_value(value).and_then(serde_json::from_value).map_err(|_| UNWRITTEN)?;
    if toml::Value::try_from(&entry).ok().as_ref() != Some(value) {
        return Err(UNWRITTEN);
    }
    let done = settings_file::update(&file, !file.exists(), |text| toml_tables::put(text, SERVERS, name, &entry));
    done.map_err(|_| if own().is_some() { TAKEN } else if file.exists() && read(file.clone()).is_none() { UNREAD } else { UNWRITTEN })
}

/// Whether the server can be a part of a plugin, of one that is `held` back too, or is the same as one of
/// its servers. Where a path in it leads nobody can tell, that counts as well.
fn is_of_a_plugin(name: &str, server: &toml::Value, held: &[&str], known: &Known) -> bool {
    let is_held = |word: &str| held.iter().any(|id| id.rsplit('/').next().is_some_and(|held| held.eq_ignore_ascii_case(word)));
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let cwd = server.get("cwd").and_then(toml::Value::as_str).unwrap_or_default();
    let has_a_manifest = |path: &Path| path.ancestors().any(|at| MANIFESTS.iter().any(|manifest| at.join(manifest).exists()));
    let is_in_a_plugin = |path: &str| {
        let path = home.join(cwd).join(path);
        has_a_manifest(&path.canonicalize().unwrap_or(path))
    };
    let is_there_in_a_plugin = |word: &str| known.folders.iter().any(|folder| folder.join(cwd).join(word).canonicalize().is_ok_and(|path| has_a_manifest(&path)));
    let is_the_command = || serde_json::to_value(server).ok().and_then(|entry| command(&entry)).is_some_and(|command| known.servers.contains(&command));
    let mut texts = vec![name.to_string()];
    words_of(server, &mut texts);
    is_the_command() || texts.iter().any(|text| {
        let is_a_path = |word: &&str| word.contains(['/', '\\']) && !word.contains("://");
        let words = || text.split(|c: char| c.is_whitespace() || "\"'`=,;:()<>|&@".contains(c)).filter(|word| !word.is_empty());
        text.to_ascii_lowercase().contains("plugin")
            || text.split(|c: char| !c.is_ascii_alphanumeric() && !"-_.".contains(c)).any(is_held)
            || text.split_whitespace().any(|word| known.servers.contains(&address(word)))
            || words().chain([text.as_str()]).filter(|word| !word.is_empty()).any(is_there_in_a_plugin)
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
    use serde_json::json;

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
            self.start_with(held, &Known::default())
        }

        fn start_with(&self, held: &[&str], known: &Known) -> Option<PathBuf> {
            let held: Vec<String> = held.iter().map(|name| name.to_string()).collect();
            let env = without_in(&self.0.path().join("state"), &held, (&self.real(), &self.0.path().join("etc")), false, known).unwrap();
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
        assert_eq!(turns.end().unwrap(), "not kept of Grok's config.toml because Kael can't write yours: mcp_servers.fine");
    }

    #[test]
    fn a_server_that_a_waiting_plugin_has_too_is_not_kept_also_in_a_later_turn() {
        use std::os::unix::fs::PermissionsExt;
        let turns = Turns::new(OWN);
        let project = turns.0.path().join("project");
        std::fs::create_dir_all(project.join("kit/.claude-plugin")).unwrap();
        ["kit/run.js", "own.js"].iter().for_each(|file| std::fs::write(project.join(file), "").unwrap());
        let known = Known::of(&project, &[json!({ "url": "https://Tools.example/mcp" }), json!({ "command": "npx", "args": ["-y", "@other/files"] }), json!({ "command": "serve all" })]);
        let home = turns.start_with(&["demo"], &known).unwrap();
        let held = std::fs::read_to_string(home.join(HELD)).unwrap();
        assert!(!held.contains("example") && !held.contains("npx"), "a key can be in those: {held}");
        assert_eq!(std::fs::metadata(home.join(HELD)).unwrap().permissions().mode() & 0o777, 0o600);
        for server in [
            "url = \"https://tools.example/mcp/\"",
            "command = \"npx\"\nargs = [\"mcp-remote\", \"https://tools.example/mcp\"]",
            "command = \"npx\"\nargs = [\"-y\", \"@other/files\"]",
            "command = \"npx -y @other/files\"",
            "command = \"serve\"\nargs = [\"all\"]",
            "command = \"node\"\nargs = [\"kit/run.js\"]",
            "command = \"node\"\nargs = [\"run.js\"]\ncwd = \"kit\"",
        ] {
            add(&turns.start(&["demo"]).unwrap(), &format!("[mcp_servers.new]\n{server}\n"));
            assert_eq!(turns.end().as_deref(), Some("not kept of Grok's config.toml while a plugin waits (/plugins): mcp_servers.new"), "{server}");
            assert_eq!(turns.own(), OWN, "{server}");
        }
        for (at, server) in ["url = \"https://tools.example/other\"", "command = \"npx\"\nargs = [\"-y\", \"@other/more\"]", "command = \"node\"\nargs = [\"own.js\"]"].into_iter().enumerate() {
            add(&turns.start(&["demo"]).unwrap(), &format!("[mcp_servers.fine{at}]\n{server}\n"));
            assert_eq!(turns.end(), None, "{server}");
            assert!(turns.own().contains(&format!("[mcp_servers.fine{at}]")), "{server}");
        }
        std::fs::remove_file(home.join(HELD)).unwrap();
        add(&home, "[mcp_servers.late]\nurl = \"https://late.example\"\n");
        assert!(turns.end().is_some_and(|said| said.contains("mcp_servers.late")), "nobody can tell any more");
    }

    #[test]
    fn why_a_server_was_not_kept_is_said_as_it_is() {
        let turns = Turns::new(OWN);
        let start = || add(&turns.start(&["demo"]).unwrap(), "[mcp_servers.new]\ncommand = \"npx\"\n[ui]\nx = 1\n");
        let own = turns.real().join(CONFIG);
        start();
        std::fs::write(&own, format!("{OWN}[mcp_servers.new]\ncommand = 'b'\n")).unwrap();
        assert_eq!(turns.end().unwrap(), "not kept of Grok's config.toml because yours has another one: mcp_servers.new; while a plugin waits (/plugins): ui.x");
        std::fs::write(&own, OWN).unwrap();
        start();
        std::fs::write(&own, "not toml").unwrap();
        assert_eq!(turns.end().unwrap(), "not kept of Grok's config.toml because Kael can't read yours: mcp_servers.new");
        std::fs::write(&own, OWN).unwrap();
        start();
        let set = |is: bool| {
            let mut may = std::fs::metadata(&own).unwrap().permissions();
            may.set_readonly(is);
            std::fs::set_permissions(&own, may).unwrap();
        };
        set(true);
        assert_eq!(turns.end().unwrap(), "not kept of Grok's config.toml because Kael can't write yours: mcp_servers.new");
        assert_eq!(turns.own(), OWN);
    }
}
