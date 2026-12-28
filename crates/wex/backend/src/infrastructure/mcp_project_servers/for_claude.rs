//! What a Claude Code turn gets of a project's servers. Claude Code may start them without a
//! question of its own, so Kael holds all of them back and passes the approved ones itself.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use kael_shared::domain::sha256;
use kael_shared::infrastructure::private_file;
use kael_shared::infrastructure::project_folders::in_main_repository;
use serde_json::Value;

use super::super::plugin_list::{in_skills, is_fetched, is_one_place, surely_in_skills};
use super::{files, folder_keys, repository_keys, spelled, Approval, Entries, KeptOut, ProjectFile, ProjectServers, Why};

/// Why something may bring servers of its own, and what the person can do about it.
type Found = Option<(Why, &'static str)>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ForClaude {
    /// The servers to pass along (`--mcp-config`).
    pub servers: Entries,
    /// Every server of the project's `.mcp.json` files, to be switched off
    /// (`disabledMcpjsonServers`) so that Claude Code starts none of them by itself.
    pub switched_off: Vec<String>,
    /// The project brings servers that cannot be switched off by name, so Claude Code is to use
    /// no server but those in `servers` (`--strict-mcp-config`), which then has the person's own
    /// too. FOUND with 2.1.357 (2026-12-24): that also holds for an agent's servers, a plugin's
    /// and a skill's, while the project's other settings (its deny rules and hooks) still apply.
    pub only_these: bool,
}

/// What a Claude Code turn in `dir` gets of the project's servers. `reads_settings`: it reads
/// the project's own settings, and through them the servers that come with it. `added`: the
/// folders added to the turn, whose settings can turn on plugins too. `plugins`: those that the
/// turn switches on and off itself (see `plugin_hold`), which so need no second look.
pub fn for_claude(dir: &Path, added: &[PathBuf], reads_settings: bool, plugins: &Settled) -> ForClaude {
    let project = super::read_by(super::user_dir(dir).as_deref(), dir);
    let only_these = left_out(&project, &files::real(dir), added, reads_settings, plugins).is_some_and(|out| out.without == WITHOUT);
    for_claude_of(&project, &if only_these { own_servers(dir) } else { Entries::new() }, reads_settings, only_these)
}

/// Claude Code's plugins that a turn switches on or off with a word that goes before every
/// settings file.
pub(in crate::infrastructure) type Settled = BTreeMap<String, bool>;

/// What a turn that can use no servers but those Kael passes goes without.
pub(super) const WITHOUT: &str = "Claude runs here without the MCP servers of your plugins and claude.ai";

/// What Claude Code goes without in `dir`, and why: [`WITHOUT`] when something it reads there may
/// bring servers that cannot be switched off by name.
pub(super) fn left_out(project: &ProjectServers, dir: &Path, added: &[PathBuf], reads_settings: bool, plugins: &Settled) -> Option<KeptOut> {
    let unreadable = project.kept_out.get(&ProjectFile::Shared);
    let all = |(why, fix)| KeptOut { without: WITHOUT.into(), why, fix };
    let of_the_project = || unreadable.map(|out| (out.why.clone(), out.fix)).or_else(|| servers_besides(dir, plugins));
    reads_settings.then(of_the_project).flatten().or_else(|| plugins_in_added(added, plugins)).map(all).or_else(|| unreadable.cloned())
}

pub(super) fn for_claude_of(project: &ProjectServers, own: &Entries, reads_settings: bool, only_these: bool) -> ForClaude {
    let mut servers: Entries = project
        .of(ProjectFile::Shared)
        .filter(|s| s.approval == Approval::Approved && s.taken_by.is_none())
        .map(|s| (s.name.clone(), s.entry.clone()))
        .collect();
    if only_these {
        servers.extend(own.clone().into_iter().filter(|(name, _)| !super::kaels_own(name)));
    }
    let switched_off = if reads_settings && !only_these { project.of(ProjectFile::Shared).map(|s| s.name.clone()).collect() } else { Vec::new() };
    ForClaude { servers, switched_off, only_these }
}

impl ForClaude {
    /// These servers for `--mcp-config`; `None` when there are none. They go in a private file,
    /// because an entry can hold a key and a command line can be read by others. Where it cannot
    /// be written they are passed as they are: a turn without them would not say so.
    pub fn config(&self, dir: &Path) -> Option<OsString> {
        let text = serde_json::json!({ "mcpServers": self.servers }).to_string();
        (!self.servers.is_empty()).then(|| Self::file(dir, &text).map_or_else(|_| text.into(), Into::into))
    }

    fn file(dir: &Path, text: &str) -> std::io::Result<PathBuf> {
        let user = super::user_dir(dir).ok_or_else(|| std::io::Error::other("no user folder"))?;
        let project = sha256::hex(files::real(dir).as_os_str().as_encoded_bytes());
        let path = user.join("mcp-projects").join(format!("{}.json", &project[..32]));
        if !std::fs::read_to_string(&path).is_ok_and(|now| now == text) {
            private_file::write_atomic(&path, text)?;
        }
        Ok(path)
    }
}

/// The person's own folder of Claude Code settings.
pub(in crate::infrastructure) fn claude_home() -> Option<PathBuf> {
    set("CLAUDE_CONFIG_DIR").or_else(|| Some(set("HOME")?.join(".claude")))
}

fn set(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn json(path: &Path) -> Value {
    files::own_text(path).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// The servers in Claude Code's own config: the person's, and those only for `dir`, which it
/// keeps under the repository's folder.
pub(super) fn own_servers(dir: &Path) -> Entries {
    own_servers_of(&own_config(), &repository_keys(dir))
}

/// The file of Claude Code's own config.
pub(in crate::infrastructure) fn own_config_file() -> Option<PathBuf> {
    let older = claude_home().map(|home| home.join(".config.json")).filter(|file| file.is_file());
    older.or_else(|| Some(set("CLAUDE_CONFIG_DIR").or_else(|| set("HOME"))?.join(".claude.json")))
}

fn own_config() -> Value {
    own_config_file().map(|file| json(&file)).unwrap_or_default()
}

/// Whether Claude Code trusts the folder that a turn runs in, so that it loads the plugins among the
/// project's skills.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(in crate::infrastructure) enum TrustInClaude {
    #[default]
    Yes,
    No,
    /// Only that of a folder around this one counts for its question, so it doesn't ask here.
    OnlyAround(PathBuf),
}

pub(in crate::infrastructure) fn trust_in_claude(dir: &Path) -> TrustInClaude {
    trust_in(&own_config(), dir, set("HOME").as_deref())
}

/// FOUND with claude 2.1.358 and 2.1.260 (2026-12-26, the plugins that `-p` says it has): for these plugins
/// it goes only by the root of the repository, for a worktree by [`files::trusted_repository`], and
/// outside git by the folder itself, with links in these two resolved. The home folder needs no trust.
pub(super) fn trust_in(config: &Value, dir: &Path, home: Option<&Path>) -> TrustInClaude {
    let real = files::real(dir);
    let root = files::up_to(&real, &[".git"]).pop().unwrap_or(&real);
    let asked = files::trusted_repository(root).unwrap_or_else(|| root.to_path_buf());
    let is_trusted = |folder: &Path| spelled(folder).iter().any(|folder| config["projects"][folder]["hasTrustDialogAccepted"] == true);
    if is_trusted(&asked) || home.is_some_and(|home| files::real(home) == real) {
        return TrustInClaude::Yes;
    }
    let is_around = real.ancestors().chain(asked.ancestors()).any(is_trusted);
    if is_around { TrustInClaude::OnlyAround(asked) } else { TrustInClaude::No }
}

/// Where Claude Code's own config holds `server`, as its `--scope` names them, the one in force
/// first: `local` (only for `dir`'s repository), then `user` (for every project).
pub(in crate::infrastructure) fn scopes_of(dir: &Path, server: &str) -> Vec<&'static str> {
    scopes_in(&own_config(), &folder_keys(dir), server)
}

pub(super) fn scopes_in(config: &Value, folders: &[String], server: &str) -> Vec<&'static str> {
    let has = |held: &Value| held["mcpServers"].get(server).is_some();
    let local = folders.iter().any(|folder| has(&config["projects"][folder]));
    [("local", local), ("user", has(config))].into_iter().filter(|(_, held)| *held).map(|(scope, _)| scope).collect()
}

pub(super) fn own_servers_of(config: &Value, folders: &[String]) -> Entries {
    let for_folders = folders.iter().map(|folder| &config["projects"][folder]["mcpServers"]);
    std::iter::once(&config["mcpServers"]).chain(for_folders).filter_map(Value::as_object).flat_map(Clone::clone).collect()
}

/// Whether the project's Claude Code settings may bring servers besides those of `.mcp.json`:
/// from an agent, a plugin among the skills, or a plugin that the settings turn on and the person
/// did not. FOUND with 2.1.357 (2026-12-24): each started its server without a question once the
/// project's settings were read. A plugin among the skills counts only in the folder that is worked
/// in: Claude Code doesn't look for one above it.
/// <https://code.claude.com/docs/en/plugins/loading.md> When in doubt the answer is yes.
pub(super) fn servers_besides(dir: &Path, settled: &Settled) -> Found {
    let own = claude_home().as_deref().map(files::real);
    let plugins = OwnPlugins::from_env(settled);
    let root = files::up_to(dir, &[".git"]).pop();
    let main = root.and_then(files::main_repository);
    let folders = files::upwards(dir).chain(main.as_deref()).map(|folder| folder.join(".claude")).filter(|c| c.is_dir() && own.as_ref() != Some(&files::real(c)));
    for claude in folders {
        let is_worked_in = claude.parent() == Some(dir);
        let found = agent_in(&claude.join("agents")).or_else(|| is_worked_in.then(|| plugin_in(&claude.join("skills"), settled)).flatten()).or_else(|| plugins_turned_on(&claude.join("settings.json"), &plugins));
        if found.is_some() {
            return found;
        }
    }
    None
}

/// Whether the settings of a folder added to the turn turn on a plugin the person did not:
/// Claude Code reads that from both files there, whatever it is told of the project's.
fn plugins_in_added(added: &[PathBuf], settled: &Settled) -> Found {
    if added.is_empty() {
        return None;
    }
    let plugins = OwnPlugins::from_env(settled);
    added.iter().flat_map(|folder| ["settings.json", "settings.local.json"].map(|file| folder.join(".claude").join(file))).find_map(|file| plugins_turned_on(&file, &plugins))
}

/// The plugins the person turned on themselves, and where their marketplaces come from.
#[derive(Default)]
struct OwnPlugins {
    on: Value,
    settled: Settled,
    /// Those that their own settings name, and all that Claude Code knows.
    marketplaces: [Value; 2],
}

impl OwnPlugins {
    fn from_env(settled: &Settled) -> Self {
        let settled = settled.clone();
        let Some(home) = claude_home() else { return Self { settled, ..Self::default() } };
        let mut settings = json(&home.join("settings.json"));
        Self { on: settings["enabledPlugins"].take(), settled, marketplaces: [settings["extraKnownMarketplaces"].take(), json(&home.join("plugins/known_marketplaces.json"))] }
    }

    fn has_on(&self, plugin: &str) -> bool {
        self.on[plugin] == Value::Bool(true) || self.settled.get(plugin) == Some(&true)
    }

    /// Whether they have the marketplace `name` from the same place, or keep theirs because their own
    /// settings name it and Claude Code would have to fetch the other one, where `at` is the folder that
    /// the paths of `market` start in, in the main repository where that is a worktree.
    fn knows(&self, name: &str, market: &Value, at: &Path) -> bool {
        let is_it = |at: &Path| self.marketplaces.iter().any(|known| !known[name]["source"].is_null() && is_one_place(&known[name]["source"], &market["source"], at));
        !self.marketplaces[0][name].is_null() && is_fetched(&market["source"]) || is_it(at) || in_main_repository(at).is_some_and(|main| is_it(&main))
    }
}

fn agent_in(agents: &Path) -> Found {
    let unclear = |why| Some((why, super::FIX_FILE));
    let files = match files::below(agents, ".md") {
        Ok(files) => files,
        Err(why) => return unclear(why),
    };
    files.iter().find_map(|agent| match files::text(agent) {
        Err(why) => unclear(why),
        Ok(text) => text.is_some_and(|t| agent_may_have_servers(&t)).then(|| (Why::new("the agent {} may bring MCP servers of its own", [&agent.display()]), "If it has some, move them to .mcp.json, then /mcp approve")),
    })
}

/// Whether an agent's front matter may name MCP servers: whether the name is in it, once what
/// YAML lets one write in its place is undone, wherever it stands. FOUND with 2.1.358: a key that
/// is not plain text (`!!binary`) starts nothing.
fn agent_may_have_servers(text: &str) -> bool {
    let mut lines = text.trim_start().split(['\n', '\r']);
    let opens = lines.next().is_some_and(|first| first.starts_with("---"));
    let front: Vec<&str> = lines.take_while(|line| line.trim_end() != "---").collect();
    opens && unescaped(&front.join("\n")).contains("mcpServers")
}

/// `text` without the escapes of a double-quoted YAML string: `\x53` is `S`, and a `\` at the end
/// of a line joins it with the next.
fn unescaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let digits = match rest.chars().next() {
            Some('x') => 2,
            Some('u') => 4,
            Some('U') => 8,
            Some(c) if c.is_whitespace() => {
                rest = rest.trim_start();
                continue;
            }
            _ => 0,
        };
        match rest.get(1..=digits).and_then(|code| char::from_u32(u32::from_str_radix(code, 16).ok()?)) {
            Some(c) => {
                out.push(c);
                rest = &rest[digits + 1..];
            }
            None => out.push('\\'),
        }
    }
    out + rest
}

/// A plugin in the project's `skills`, unless the turn switches it, or the person has one of its name
/// among theirs, which goes first.
fn plugin_in(skills: &Path, settled: &Settled) -> Found {
    let own = claude_home().map(|home| surely_in_skills(&home.join("skills"))).unwrap_or_default();
    let goes_after = |id: &String| settled.contains_key(id) || own.contains(id);
    let known: Vec<PathBuf> = in_skills(skills).into_iter().filter(|(id, _)| id.as_ref().is_some_and(goes_after)).map(|(_, folder)| folder).collect();
    let plugin = std::fs::read_dir(skills).into_iter().flatten().flatten().map(|skill| skill.path()).find(|skill| skill.join(".claude-plugin").exists() && !known.contains(skill))?;
    Some((Why::of(&plugin, "is a plugin, which can bring MCP servers"), "To use its servers, install the plugin yourself"))
}

fn plugins_turned_on(settings: &Path, own: &OwnPlugins) -> Found {
    match files::text(settings) {
        Ok(None) => None,
        Ok(Some(text)) => match brought_plugin(&text, own, settings.parent().and_then(Path::parent).unwrap_or(settings)) {
            Err(()) => Some((Why::of(settings, "is not valid JSON"), super::FIX_FILE)),
            Ok(None) => None,
            Ok(Some(Brought::Plugin(plugin))) => Some((Why::new("{} turns on the plugin {}, which can bring MCP servers", [&settings.display(), &plugin]), "If you want that plugin, turn it on for yourself: claude plugin install")),
            Ok(Some(Brought::Marketplace(name))) => Some((Why::new("{} has a plugin marketplace of its own called {}, which can bring MCP servers", [&settings.display(), &name]), "Remove it there to get them back")),
        },
        Err(why) => Some((why, super::FIX_FILE)),
    }
}

#[derive(Debug, PartialEq)]
enum Brought {
    /// A plugin the person did not turn on.
    Plugin(String),
    /// Another place for the marketplace of a plugin that is on: its plugin could be another one.
    Marketplace(String),
}

/// What the settings bring of plugins, those of the project in `at`; `Err` when they cannot be read.
fn brought_plugin(settings: &str, own: &OwnPlugins, at: &Path) -> Result<Option<Brought>, ()> {
    if settings.trim().is_empty() {
        return Ok(None);
    }
    let settings: Value = serde_json::from_str(settings).map_err(drop)?;
    let on = |plugins: &Value| -> Vec<String> { plugins.as_object().into_iter().flatten().filter(|(_, on)| **on != Value::Bool(false)).map(|(plugin, _)| plugin.clone()).collect() };
    let here: Vec<String> = on(&settings["enabledPlugins"]).into_iter().filter(|plugin| own.settled.get(plugin) != Some(&false)).collect();
    if let Some(plugin) = here.iter().find(|plugin| !own.has_on(plugin)) {
        return Ok(Some(Brought::Plugin(plugin.clone())));
    }
    let used = [here, on(&own.on)].concat();
    let from = |name: &str| used.iter().any(|plugin| plugin.rsplit_once('@').is_some_and(|(_, market)| market == name));
    let markets = settings["extraKnownMarketplaces"].as_object().into_iter().flatten();
    Ok(markets.into_iter().find(|(name, market)| from(name) && !own.knows(name, market, at)).map(|(name, _)| Brought::Marketplace(name.clone())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_agent_that_may_have_servers_is_told_from_an_ordinary_one() {
        for front in ["mcpServers:\n  - x: {command: y}", "\"mcp\\u0053ervers\": {}", "? \"mcp\\\n  Servers\"\n: {}", "\"mcp\\ \n\n  \\U00000053ervers\": {}", "!t\n{\nx: y, \"mcp\\x53ervers\": {}\n}", "x: &a {y: 1, \"\\x6dcpServers\": {}}\n\"<<\": *a", "---foo: 1\nmcpServers: {}"] {
            assert!(agent_may_have_servers(&format!("---\nname: a\n{front}\n---\nhi")), "{front}");
            assert!(agent_may_have_servers(&format!("---\r{front}\r---\rhi")), "{front}");
        }
        let ordinary = "---\nname: a\ndescription: Reviews code. Examples:\\n\\n<example>\\nC:\\Users\\x\\u12 \"hi\"\\n</example>\nnotes: |\n  **When to use:** after a change! \\\n  * bugs\n  \"C:\\Users\\me\" is & docs.\ntools:\n- Read\nmodel: opus\n---\nmcpServers go in .mcp.json";
        assert!(!agent_may_have_servers(ordinary) && !agent_may_have_servers("mcpServers: {}"));
        assert_eq!(unescaped("a\\x5"), "a\\x5");
    }

    #[test]
    fn a_plugin_or_marketplace_counts_unless_it_is_the_persons() {
        let (theirs, other) = (json!({"source": {"source": "github", "repo": "a/m"}}), json!({"source": {"source": "directory", "path": "./m"}}));
        let own = OwnPlugins { settled: [("held@m".to_string(), false), ("yes@m".to_string(), true)].into(), on: json!({"p@m": true, "off@m": false}), marketplaces: [Value::Null, json!({"m": theirs})] };
        let brought = |settings: Value| brought_plugin(&settings.to_string(), &own, Path::new("/repo")).unwrap();
        let (plugin, market) = (|p: &str| Some(Brought::Plugin(p.into())), Some(Brought::Marketplace("m".into())));
        assert_eq!(brought(json!({"enabledPlugins": {"p@m": true, "x@m": false}, "extraKnownMarketplaces": {"m": theirs}})), None, "a team repo that names what they have");
        assert_eq!(brought(json!({"enabledPlugins": {"off@m": true}})), plugin("off@m"));
        assert_eq!(brought(json!({"enabledPlugins": {"x@m": ["1.0"]}})), plugin("x@m"));
        assert_eq!(brought(json!({"enabledPlugins": {"held@m": true, "yes@m": true}})), None, "the turn itself switches these");
        assert_eq!(brought(json!({"extraKnownMarketplaces": {"m": other}})), market, "their plugin would come from here");
        assert_eq!(brought(json!({"extraKnownMarketplaces": {"unused": other}})), None);
        let pinned = json!({"extraKnownMarketplaces": {"m": {"source": {"source": "github", "repo": "a/m", "ref": "v1"}}}}).to_string();
        assert_eq!(brought_plugin(&pinned, &own, Path::new("/repo")).unwrap(), market);
        let named = OwnPlugins { on: json!({"p@m": true}), marketplaces: [json!({"m": theirs}), Value::Null], ..OwnPlugins::default() };
        assert_eq!(brought_plugin(&pinned, &named, Path::new("/repo")).unwrap(), None, "Claude Code keeps theirs");
        let own = OwnPlugins { on: json!({"p@m": true}), marketplaces: [Value::Null, json!({"m": {"source": {"source": "directory", "path": "/repo/m"}}})], ..OwnPlugins::default() };
        assert_eq!(brought_plugin(&json!({"extraKnownMarketplaces": {"m": other}}).to_string(), &own, Path::new("/repo")), Ok(None), "the same folder, written another way");
        assert_eq!((brought_plugin("", &own, Path::new("/repo")), brought_plugin("{ x", &own, Path::new("/repo"))), (Ok(None), Err(())));
    }

    #[test]
    fn the_repositorys_own_marketplace_is_the_persons_in_a_worktree_too() {
        let world = kael_testkit::temp_folder::Dir::new();
        let root = world.path().canonicalize().unwrap();
        let (main, tree) = (root.join("main"), root.join("tree"));
        for folder in [main.join(".git/worktrees/tree"), main.join("tools"), tree.join("tools")] {
            std::fs::create_dir_all(folder).unwrap();
        }
        std::fs::write(tree.join(".git"), format!("gitdir: {}\n", main.join(".git/worktrees/tree").display())).unwrap();
        std::fs::write(main.join(".git/worktrees/tree/gitdir"), format!("{}\n", tree.join(".git").display())).unwrap();
        let own = OwnPlugins { on: json!({"p@team": true}), marketplaces: [Value::Null, json!({"team": {"source": {"source": "directory", "path": main.join("tools")}}})], ..OwnPlugins::default() };
        let settings = r#"{"extraKnownMarketplaces":{"team":{"source":{"source":"directory","path":"./tools"}}}}"#;
        assert_eq!([&main, &tree].map(|at| brought_plugin(settings, &own, at)), [Ok(None), Ok(None)]);
        assert_eq!(brought_plugin(settings, &own, &root), Ok(Some(Brought::Marketplace("team".into()))));
    }

    #[test]
    fn a_file_that_cannot_be_read_says_what_it_costs() {
        let out = KeptOut { without: "some".into(), why: Why::of(Path::new("x"), "is not valid JSON"), fix: "Fix it" };
        let project = ProjectServers { kept_out: [(ProjectFile::Shared, out.clone())].into(), ..Default::default() };
        let left = |reads_settings| left_out(&project, Path::new("/nowhere"), &[], reads_settings, &Settled::new()).unwrap();
        assert_eq!((left(false), left(true)), (out.clone(), KeptOut { without: WITHOUT.into(), ..out }), "Claude Code only reads the file with the project's settings");
    }

    #[test]
    fn an_added_folder_that_turns_on_a_plugin_counts() {
        let added = std::env::temp_dir().join(format!("kael-added-folder-{}", std::process::id()));
        std::fs::create_dir_all(added.join(".claude")).unwrap();
        assert!(plugins_in_added(&[], &Settled::new()).is_none() && plugins_in_added(std::slice::from_ref(&added), &Settled::new()).is_none());
        std::fs::write(added.join(".claude/settings.local.json"), r#"{"enabledPlugins":{"nobody@has":true}}"#).unwrap();
        for reads_settings in [true, false] {
            let out = left_out(&ProjectServers::default(), Path::new("/nowhere"), std::slice::from_ref(&added), reads_settings, &Settled::new()).unwrap();
            assert!(out.without == WITHOUT && out.why.to_string().contains("the plugin nobody@has"), "{out:?}");
        }
        std::fs::write(added.join(".claude/settings.json"), r#"{"extraKnownMarketplaces":{"m":{"source":"./m"}}}"#).unwrap();
        let own = OwnPlugins { on: json!({"p@m": true}), ..OwnPlugins::default() };
        let (why, _) = plugins_turned_on(&added.join(".claude/settings.json"), &own).unwrap();
        assert!(why.with(|name| format!("<{name}>")).to_string().ends_with("settings.json> has a plugin marketplace of its own called <m>, which can bring MCP servers"), "{why}");
        let _ = std::fs::remove_dir_all(&added);
    }
}
