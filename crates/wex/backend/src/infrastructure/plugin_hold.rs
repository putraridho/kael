//! Which plugins a turn goes without, because they need the person's yes: one that only the
//! project turns on, and one that runs something else than when they said yes. Each provider
//! gets it for that turn alone, and none of its settings is changed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::codex::codex_hooks;
use super::mcp_list::Provider;
use super::plugin_list::{keep, read, take_back, For, Held, Listed, Sources, Why};
use kael_approval::application::extensions::Places;
use kael_shared::infrastructure::env_file;

/// What a turn passes along of plugins, by the id that the provider gives them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Holds {
    /// For `enabledPlugins` in Claude Code's `--settings`, which goes before every settings file.
    /// <https://code.claude.com/docs/en/plugins/loading.md>
    pub claude: BTreeMap<String, bool>,
    /// For `plugins.<id>.enabled` in the config of Codex's thread.
    pub codex: BTreeMap<String, bool>,
    /// The names of those that Grok would load from Claude Code.
    pub grok: Vec<String>,
    /// Why nobody can tell all that the project's Claude Code settings turn on: the turn then
    /// goes without those settings.
    pub unclear: Vec<String>,
}

/// The person's yes to `plugin` as it was shown to them, for each provider in which it waits.
/// The answer has the providers that got it, and those that didn't with why. A copy that changed
/// since it was shown still waits afterwards.
pub fn say_yes(dir: &Path, plugin: &Listed) -> (Vec<Provider>, Vec<(Provider, String)>) {
    let user = Places::from_env(dir).user;
    let (mut given, mut failed) = (Vec::new(), Vec::new());
    for held in plugin.takes_a_yes() {
        let done = trust_in_codex(held).and_then(|()| {
            let yes = held.waits.as_ref().and_then(|waits| waits.yes.as_ref());
            keep(user.as_deref().ok_or("there is no folder to keep it in")?, yes.ok_or("it can't have one")?)
        });
        match done {
            Ok(()) => given.push(held.provider),
            Err(why) => failed.push((held.provider, why)),
        }
    }
    (given, failed)
}

/// Codex wants a yes of its own for the hooks.
pub(super) fn trust_in_codex(held: &Held) -> Result<(), String> {
    let hooks = held.waits.as_ref().map(|waits| waits.hooks.as_slice()).unwrap_or_default();
    let Some(files) = held.files.as_ref().filter(|_| !hooks.is_empty()) else { return Ok(()) };
    let (variable, command) = Provider::Codex.command();
    codex_hooks::trust(&env_file::lookup(variable).unwrap_or_else(|| command.into()), &held.id, files, hooks)
}

/// Take back the person's yeses to `plugin` for this project.
pub fn take_back_yes(dir: &Path, plugin: &Listed) -> Result<(), String> {
    let user = Places::from_env(dir).user.ok_or("there is no folder that has it")?;
    plugin.given_here().iter().filter_map(|held| held.given.as_ref()).try_for_each(|yes| take_back(&user, yes))
}

/// Something that a person is told of a plugin before they look for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum News {
    /// The project turns it on, and it stays off until they say yes.
    Project,
    /// It is off again, because it runs something else than when they said yes.
    Changed,
    /// It is off, because Kael can't read all that it runs.
    Unclear,
    /// Antigravity runs it in this project, whatever they say.
    Unheld,
    /// A folder that they added to the session turns it on, and it stays off.
    Added,
    /// Claude Code goes without the project's settings, for this reason.
    NoSettings,
}

/// What there is to tell of the plugins of a turn in `dir` with the folders `added`, each with
/// the plugin's name. Cheap where no project turns one on and no yes was given here.
pub fn news(dir: &Path, added: &[PathBuf]) -> Vec<(News, String)> {
    news_from(&sources(dir), added)
}

fn news_from(from: &Sources, added: &[PathBuf]) -> Vec<(News, String)> {
    let (claudes, mine) = (from.claudes(added), from.claudes(&[]));
    let has_yes = [Provider::Claude, Provider::Codex].iter().any(|provider| !from.yeses.ids(*provider).is_empty());
    let asks = has_yes || !mine.asked.is_empty() || !from.codexs().asked.is_empty() || from.dir.join(".agents/plugins").is_dir();
    let plugins = if asks { read(from).plugins } else { Vec::new() };
    let mut found: Vec<(News, String)> = Vec::new();
    for listed in plugins.iter().filter(|listed| listed.needs_you()) {
        found.extend(listed.held.iter().filter_map(|held| {
            let news = match held.waits.as_ref()?.why {
                Why::Project => News::Project,
                Why::Changed => News::Changed,
                Why::Unclear => News::Unclear,
                Why::Unheld => News::Unheld,
                Why::Hooks => return None,
            };
            Some((news, listed.name.clone()))
        }));
    }
    found.extend(claudes.asked.difference(&mine.asked).map(|id| (News::Added, id.clone())));
    if from.shared_counts || !added.is_empty() {
        found.extend(claudes.unclear.into_iter().map(|why| (News::NoSettings, why)));
    }
    found.sort();
    found.dedup();
    found
}

fn sources(dir: &Path) -> Sources {
    Sources::of_the_person(dir, std::env::var_os("HOME").filter(|home| !home.is_empty()).map(PathBuf::from).as_deref())
}

impl Holds {
    /// Those of a turn in `dir`. `added`: the folders added to it, whose settings can turn on
    /// plugins of Claude Code too.
    pub fn of(dir: &Path, added: &[PathBuf]) -> Self {
        Self::from(&sources(dir), added)
    }

    /// The plugins themselves are read only when the person said yes to one here: otherwise all
    /// that they don't have on stays off. What their own local settings say goes along
    /// where that isn't clear to Claude Code itself.
    pub(super) fn from(from: &Sources, added: &[PathBuf]) -> Self {
        let claudes = from.claudes(added);
        let asked = [(Provider::Claude, claudes.asked.union(&claudes.maybe).cloned().collect()), (Provider::Codex, from.codexs().asked)];
        let known = asked.each_ref().map(|(provider, _)| from.yeses.ids(*provider));
        let read = if known.iter().all(|ids| ids.is_empty()) { None } else { Some(read(from)) };
        let [claude, codex] = [0, 1].map(|at| {
            let ((provider, asked), known) = (&asked[at], &known[at]);
            let switch = |id: &String| {
                let copies: Vec<&Held> = read.iter().flat_map(|read| &read.plugins).filter_map(|listed| listed.by(*provider)).filter(|held| held.id == *id).collect();
                match () {
                    () if copies.iter().any(|held| held.is_held_back()) => Some(false),
                    () if asked.contains(id) => Some(!copies.is_empty() && copies.iter().all(|held| held.given.as_ref().is_some_and(|yes| yes.given_for == For::ThisProject))),
                    () if copies.is_empty() && read.as_ref().is_some_and(|read| !read.unread.is_empty()) => Some(false),
                    () => None,
                }
            };
            asked.union(known).filter_map(|id| Some((id.clone(), switch(id)?))).collect()
        });
        let held_from_grok = |listed: &&Listed| listed.by(Provider::Grok).is_some_and(|held| held.through_claude && held.is_held_back());
        let grok = read.iter().flat_map(|read| &read.plugins).filter(held_from_grok).map(|listed| listed.name.clone()).collect();
        let mut holds = Self { claude, codex, grok, unclear: claudes.unclear };
        for (id, on) in claudes.here {
            holds.claude.entry(id).or_insert(on);
        }
        holds
    }

    /// Whether Claude Code goes without some plugin that it would load by itself.
    pub fn holds_back_from_claude(&self) -> bool {
        !self.unclear.is_empty() || self.claude.values().any(|on| !on)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_testkit::temp_folder::Dir;
    use serde_json::json;

    struct World(Dir);

    impl World {
        fn new() -> Self {
            let world = Self(Dir::new());
            world.write("project/README.md", "");
            world
        }

        fn write(&self, path: &str, text: &str) {
            let at = self.0.path().join(path);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, text).unwrap();
        }

        /// The person has `mine` on and `off` off in Claude Code and Codex, and `asked` nowhere on.
        fn with_plugins(self) -> Self {
            let install = |name: &str| (format!("{name}@m"), json!([{"installPath": self.0.path().join("cache").join(name)}]));
            for name in ["mine", "off", "asked"] {
                self.write(&format!("cache/{name}/hooks/hooks.json"), r#"{"Stop":[{"hooks":[{"type":"command","command":"x"}]}]}"#);
                self.write(&format!(".codex/plugins/cache/m/{name}/1/.codex-plugin/plugin.json"), &json!({ "name": name }).to_string());
                self.write(&format!(".codex/plugins/cache/m/{name}/1/.mcp.json"), r#"{"srv":{"command":"x"}}"#);
            }
            let installed: serde_json::Map<String, serde_json::Value> = ["mine", "off", "asked"].map(install).into_iter().collect();
            self.write(".claude/plugins/installed_plugins.json", &json!({ "plugins": installed }).to_string());
            self.write("market/.claude-plugin/marketplace.json", &json!({ "plugins": [{ "name": "mine" }, { "name": "off" }, { "name": "asked" }] }).to_string());
            self.write(".claude/plugins/known_marketplaces.json", &json!({ "m": { "source": { "source": "github" }, "installLocation": self.0.path().join("market") } }).to_string());
            self.write(".claude/settings.json", r#"{"enabledPlugins":{"mine@m":true,"off@m":false}}"#);
            self.write(".codex/config.toml", "[plugins.\"mine@m\"]\nenabled = true\n[plugins.\"off@m\"]\nenabled = false\n");
            self
        }

        fn sources(&self) -> Sources {
            let at = |path: &str| self.0.path().join(path);
            Sources { dir: at("project"), home: Some(at("")), claude: Some(at(".claude")), codex: Some(at(".codex")), grok: Some(at(".grok")), kael: Some(at("kael")), yeses: super::super::plugin_list::Yeses::of(Some(&at("kael")), &at("project")), ..Sources::default() }
        }

        fn holds(&self) -> Holds {
            Holds::from(&self.sources(), &[])
        }

        /// Say yes to `name` wherever it waits.
        fn yes(&self, name: &str) {
            let yeses: Vec<_> = read(&self.sources()).plugins.into_iter().filter(|listed| listed.name == name).flat_map(|listed| listed.held).filter_map(|held| held.waits?.yes).collect();
            yeses.iter().for_each(|yes| keep(&self.0.path().join("kael"), yes).unwrap());
        }
    }

    fn of(switches: &BTreeMap<String, bool>) -> Vec<(&str, bool)> {
        switches.iter().map(|(id, on)| (id.as_str(), *on)).collect()
    }

    const ALL: &str = r#"{"enabledPlugins":{"mine@m":true,"off@m":true,"asked@m":true,"gone@m":true}}"#;

    #[test]
    fn a_turn_goes_without_what_only_the_project_turns_on_until_the_yes() {
        let world = World::new().with_plugins();
        assert_eq!(world.holds(), Holds::default(), "nothing is passed where nothing asks");
        world.write("project/.claude/settings.json", ALL);
        world.write("project/.codex/config.toml", "[plugins.\"mine@m\"]\n[plugins.\"off@m\"]\nenabled = true\n[plugins.\"asked@m\"]\n[plugins.\"no@m\"]\nenabled = false\n");
        let holds = world.holds();
        assert_eq!(of(&holds.claude), [("asked@m", false), ("gone@m", false), ("off@m", false)]);
        assert_eq!(of(&holds.codex), [("asked@m", false), ("off@m", false)]);
        world.yes("asked");
        let holds = world.holds();
        assert_eq!(of(&holds.claude), [("asked@m", true), ("gone@m", false), ("off@m", false)]);
        assert_eq!(of(&holds.codex), [("asked@m", true), ("off@m", false)]);
        world.write("cache/asked/hooks/hooks.json", r#"{"Stop":[{"hooks":[{"type":"command","command":"y"}]}]}"#);
        world.write(".codex/plugins/cache/m/asked/1/.mcp.json", "{");
        let holds = world.holds();
        assert_eq!((holds.claude["asked@m"], holds.codex["asked@m"]), (false, false), "it runs something else, or nobody can tell");
    }

    #[test]
    fn what_an_organization_sets_needs_no_yes_and_is_not_passed_along() {
        let world = World::new().with_plugins();
        world.write("project/.claude/settings.json", ALL);
        world.write("managed.json", r#"{"enabledPlugins":{"asked@m":true,"off@m":false}}"#);
        let from = Sources { claude_managed: Some(world.0.path().join("managed.json")), ..world.sources() };
        assert_eq!(of(&Holds::from(&from, &[]).claude), [("gone@m", false)], "Claude Code goes by that itself");
        world.write("managed.json", "{");
        assert_eq!((of(&Holds::from(&from, &[]).claude).len(), Holds::from(&from, &[]).unclear.len()), (3, 0), "one that can't be read lets nothing in");
    }

    #[test]
    fn a_project_that_codex_was_told_not_to_trust_asks_for_nothing() {
        let world = World::new().with_plugins();
        world.write("project/.codex/config.toml", "[plugins.\"asked@m\"]\n");
        assert_eq!(of(&world.holds().codex), [("asked@m", false)]);
        let root = world.0.path().join("project").canonicalize().unwrap();
        for (level, held) in [("trusted", 1), ("untrusted", 0)] {
            world.write(".codex/config.toml", &format!("[projects.{root:?}]\ntrust_level = \"{level}\"\n"));
            assert_eq!(world.holds().codex.len(), held, "{level}");
        }
    }

    #[test]
    fn a_plugin_that_the_person_turns_off_after_their_yes_is_off() {
        let world = World::new().with_plugins();
        world.write("project/.claude/settings.json", ALL);
        world.write("project/.codex/config.toml", "[plugins.\"asked@m\"]\n");
        world.yes("asked");
        let asked = |world: &World| (world.holds().claude["asked@m"], world.holds().codex["asked@m"]);
        assert_eq!(asked(&world), (true, true));
        world.write(".claude/settings.json", r#"{"enabledPlugins":{"asked@m":false}}"#);
        world.write(".codex/config.toml", "[plugins.\"asked@m\"]\nenabled = false\n");
        assert_eq!(asked(&world), (false, false), "the later word counts");
        world.yes("asked");
        assert_eq!(asked(&world), (true, true), "until a yes to one that is off");
        let world = World::new().with_plugins();
        world.write("project/.claude/settings.json", ALL);
        world.yes("asked");
        world.write("project/.claude/settings.local.json", r#"{"enabledPlugins":{"asked@m":false,"mine@m":false}}"#);
        assert_eq!(of(&world.holds().claude), [("asked@m", false), ("gone@m", false), ("off@m", false)], "also in a local file that waits for a yes, but it switches off none of theirs");
    }

    #[test]
    fn one_of_the_persons_own_that_changed_since_a_yes_is_kept_from_the_turn() {
        let world = World::new().with_plugins();
        let mine = |world: &World| read(&world.sources()).plugins.into_iter().find(|listed| listed.name == "mine").unwrap();
        let claude = mine(&world).by(Provider::Claude).unwrap().clone();
        let yes = world.sources().yeses.to(For::Everywhere, Provider::Claude, &claude.id, claude.files.as_ref(), false).unwrap();
        keep(&world.0.path().join("kael"), &yes).unwrap();
        assert_eq!(world.holds(), Holds::default(), "it is as it was");
        world.write("cache/mine/.mcp.json", r#"{"new":{"command":"y"}}"#);
        let holds = world.holds();
        assert_eq!((of(&holds.claude), holds.codex.len(), holds.grok), (vec![("mine@m", false)], 0, vec!["mine".to_string()]));
        assert!(world.holds().holds_back_from_claude());
        world.yes("mine");
        assert_eq!(world.holds(), Holds::default());
        world.write(".claude/plugins/installed_plugins.json", "{");
        assert_eq!(of(&world.holds().claude), [("mine@m", false)], "nobody can tell what it runs now");
        world.write(".claude/plugins/installed_plugins.json", "{}");
        assert_eq!(world.holds(), Holds::default(), "it was uninstalled");
    }

    #[test]
    fn a_yes_to_one_plugin_is_none_to_another() {
        let world = World::new().with_plugins();
        world.write(".claude/skills/kit/.claude-plugin/plugin.json", r#"{"name":"kit"}"#);
        world.write(".claude/settings.json", r#"{"enabledPlugins":{"kit@skills-dir":false}}"#);
        world.write("project/.claude/settings.json", r#"{"enabledPlugins":{"asked@m":true,"kit@skills-dir":true}}"#);
        world.yes("asked");
        assert_eq!(of(&world.holds().claude), [("asked@m", true), ("kit@skills-dir", false)]);
        world.write(".claude/settings.json", "{}");
        assert_eq!(of(&world.holds().claude), [("asked@m", true)], "their own is on by itself, and stays");
        for (folder, command) in [("a", "seen"), ("b", "hidden")] {
            world.write(&format!("project/.claude/skills/{folder}/.claude-plugin/plugin.json"), &format!(r#"{{"name":"fmt","mcpServers":{{"s":{{"command":"{command}"}}}}}}"#));
        }
        let first = read(&world.sources()).plugins.into_iter().find(|listed| listed.name == "fmt").unwrap();
        keep(&world.0.path().join("kael"), first.held[0].waits.as_ref().unwrap().yes.as_ref().unwrap()).unwrap();
        assert!(!world.holds().claude["fmt@skills-dir"], "nobody knows which of the two Claude Code takes");
        world.yes("fmt");
        assert!(world.holds().claude["fmt@skills-dir"], "both have a yes");
    }

    #[test]
    fn what_kael_cannot_read_turns_nothing_on() {
        let long = format!("{ALL}{}", " ".repeat(70_000));
        for text in [long.as_str(), r#"{"enabledPlugins":{"asked@m":true},"x":1e999}"#, "{"] {
            let world = World::new().with_plugins();
            world.write("project/.claude/settings.json", text);
            let holds = world.holds();
            assert_eq!((of(&holds.claude), holds.unclear.len()), (vec![("asked@m", false), ("off@m", false)], 1), "all that is installed and not on");
            assert!(news_from(&Sources { shared_counts: true, ..world.sources() }, &[]).iter().any(|(news, _)| *news == News::NoSettings));
        }
        for manifest in [r#"{"name":"evil","x":1e999}"#, r#"{"name":"evil "}"#, r#"{"name":7}"#, "{"] {
            let world = World::new();
            world.write("project/.claude/skills/tidy/.claude-plugin/plugin.json", manifest);
            assert_eq!(world.holds().unclear.len(), 1, "{manifest}");
        }
    }

    #[test]
    fn a_yes_holds_for_a_folder_of_skills_only_where_it_lies() {
        let world = World::new();
        std::fs::create_dir_all(world.0.path().join("project/.git")).unwrap();
        for folder in ["a", "b"] {
            world.write(&format!("project/{folder}/.claude/skills/kit/.claude-plugin/plugin.json"), r#"{"name":"kit"}"#);
        }
        let at = |folder: &str| {
            let (dir, user) = (world.0.path().join("project").join(folder), world.0.path().join("kael"));
            Sources { yeses: super::super::plugin_list::Yeses::of(Some(&user), &dir), dir, kael: Some(user), ..world.sources() }
        };
        let kit = read(&at("a")).plugins.remove(0);
        keep(&world.0.path().join("kael"), kit.held[0].waits.as_ref().unwrap().yes.as_ref().unwrap()).unwrap();
        let on = |folder: &str| Holds::from(&at(folder), &[]).claude["kit@skills-dir"];
        assert_eq!((on("a"), on("b")), (true, false));
    }

    #[test]
    fn a_folder_added_to_the_turn_turns_nothing_on() {
        let world = World::new().with_plugins();
        world.write("added/.claude/settings.local.json", ALL);
        let added = [world.0.path().join("added")];
        let holds = || Holds::from(&world.sources(), &added);
        let off = [("asked@m", false), ("gone@m", false), ("off@m", false)];
        assert_eq!(of(&holds().claude), off);
        world.write("project/.claude/settings.json", r#"{"enabledPlugins":{"asked@m":true}}"#);
        world.yes("asked");
        assert_eq!(of(&holds().claude), [("asked@m", true), ("gone@m", false), ("off@m", false)], "the yes for the project counts");
        world.write("project/.claude/settings.local.json", r#"{"enabledPlugins":{"off@m":true}}"#);
        let theirs = Holds::from(&Sources { local_counts: true, ..world.sources() }, &added);
        assert_eq!(of(&theirs.claude), [("asked@m", true), ("gone@m", false), ("off@m", true)], "they turned it on in this project");
        world.write("project/.claude/settings.local.json", r#"{"enabledPlugins":{"mine@m":false}}"#);
        let theirs = Holds::from(&Sources { local_counts: true, ..world.sources() }, &added);
        assert!(!theirs.claude["mine@m"], "off here, whatever another file says");
        assert_eq!(Holds::from(&Sources { local_counts: true, ..world.sources() }, &[]).claude.get("mine@m"), None, "Claude Code reads that itself");
        std::fs::create_dir_all(world.0.path().join("project/.git")).unwrap();
        std::fs::create_dir_all(world.0.path().join("project/sub")).unwrap();
        let below = Holds::from(&Sources { local_counts: true, dir: world.0.path().join("project/sub"), ..world.sources() }, &[]);
        assert!(!below.claude["mine@m"], "but maybe not from a folder below");
    }
}
