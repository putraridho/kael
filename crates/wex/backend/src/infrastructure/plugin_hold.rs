//! Which plugins a turn goes without, because they need the person's yes: one that only the
//! project turns on, and one that runs something else than when they said yes. Each provider
//! gets it for that turn alone, and none of its settings is changed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::codex::codex_hooks;
use super::mcp_list::Provider;
use super::plugin_list::{keep, read, Held, Listed, Sources, Waits, Why};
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
    /// The names that go into `disabled` for Grok.
    pub grok: Vec<String>,
}

/// The person's yes to `plugin` as it was shown to them, for each provider in which it waits.
/// The answer has the providers that got it, and what went wrong with the others. A copy that
/// changed since it was shown still waits afterwards.
pub fn say_yes(dir: &Path, plugin: &Listed) -> (Vec<Provider>, Vec<String>) {
    let Some(user) = Places::from_env(dir).user else { return (Vec::new(), vec!["no folder to keep your yes in".into()]) };
    let (command, name) = Provider::Codex.command();
    let codex = env_file::lookup(command).unwrap_or_else(|| name.into());
    let trust = |held: &Held, waits: &Waits| held.files.as_ref().map_or(Ok(()), |files| codex_hooks::trust(&codex, &held.id, &files.folder, &waits.hooks));
    let (mut given, mut failed) = (Vec::new(), Vec::new());
    for (held, waits) in plugin.held.iter().filter_map(|held| Some((held, held.waits.as_ref()?))) {
        let Some(yes) = &waits.yes else { continue };
        let done = if waits.hooks.is_empty() { Ok(()) } else { trust(held, waits) };
        match done.and_then(|()| keep(&user, std::slice::from_ref(yes))) {
            Ok(()) => given.push(held.provider),
            Err(why) => failed.push(why),
        }
    }
    (given, failed)
}

/// Something that a person is told of a plugin before they look for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum News {
    /// The project turns it on, and it stays off until they say yes.
    Project,
    /// It is off again, because it runs something else than when they said yes.
    Changed,
    /// Antigravity runs it in this project, whatever they say.
    Unheld,
    /// A folder that they added to the session turns it on, and it stays off.
    Added,
}

/// What there is to tell of the plugins of a turn in `dir` with the folders `added`, each with
/// the plugin's name. Cheap where no project turns one on and no yes was given.
pub fn news(dir: &Path, added: &[PathBuf]) -> Vec<(News, String)> {
    news_from(&sources(dir), added)
}

fn news_from(from: &Sources, added: &[PathBuf]) -> Vec<(News, String)> {
    let asks = !from.yeses.is_empty() || !from.claudes_of_the_project().is_empty() || !from.codexs_of_the_project().is_empty() || from.dir.join(".agents/plugins").is_dir();
    let plugins = if asks { read(from).plugins } else { Vec::new() };
    let mut found: Vec<(News, String)> = Vec::new();
    for listed in plugins.iter().filter(|listed| listed.needs_you()) {
        found.extend(listed.held.iter().filter_map(|held| {
            let news = match held.waits.as_ref()?.why {
                Why::Project => News::Project,
                Why::Changed => News::Changed,
                Why::Unheld => News::Unheld,
                Why::Hooks => return None,
            };
            Some((news, listed.name.clone()))
        }));
    }
    let ids = from.claudes_of(added).into_iter().filter(|id| !Holds::from(from, added).claude.get(id).copied().unwrap_or(true));
    found.extend(ids.map(|id| (News::Added, id)));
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

    /// The plugins themselves are read only when the person said yes to one: otherwise all that
    /// they don't have on stays off.
    pub(super) fn from(from: &Sources, added: &[PathBuf]) -> Self {
        let off = |ids: Vec<String>| ids.into_iter().map(|id| (id, false)).collect::<BTreeMap<_, _>>();
        let [claudes, codexs] = [from.claudes_of_the_project(), from.codexs_of_the_project()].map(off);
        let mut holds = Self { claude: off(from.claudes_of(added)), codex: codexs.clone(), grok: Vec::new() };
        let added = holds.claude.clone();
        holds.claude.extend(claudes.clone());
        let known = [Provider::Claude, Provider::Codex].map(|provider| off(from.yeses.ids(provider).collect()));
        if known.iter().all(BTreeMap::is_empty) {
            return holds;
        }
        let [claude, codex] = known;
        holds.claude.extend(claude);
        holds.codex.extend(codex);
        for held in read(from).plugins.iter().flat_map(|listed| &listed.held) {
            let (switches, of_project) = match held.provider {
                Provider::Claude => (&mut holds.claude, &claudes),
                Provider::Codex => (&mut holds.codex, &codexs),
                Provider::Grok if held.through_claude && held.is_held_back() => {
                    holds.grok.push(held.id.rsplit_once('@').map_or(held.id.as_str(), |(name, _)| name).to_string());
                    continue;
                }
                Provider::Grok | Provider::Antigravity => continue,
            };
            if held.is_held_back() || held.files.is_none() {
                continue;
            }
            if of_project.contains_key(&held.id) {
                switches.insert(held.id.clone(), true);
            } else if !(held.provider == Provider::Claude && added.contains_key(&held.id)) {
                switches.remove(&held.id);
            }
        }
        holds
    }

    /// Whether Claude Code goes without some plugin that it would load by itself.
    pub fn holds_back_from_claude(&self) -> bool {
        self.claude.values().any(|on| !on)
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
                self.write(&format!(".codex/plugins/cache/m/{name}/1/.mcp.json"), r#"{"srv":{"command":"x"}}"#);
            }
            let installed: serde_json::Map<String, serde_json::Value> = ["mine", "off", "asked"].map(install).into_iter().collect();
            self.write(".claude/plugins/installed_plugins.json", &json!({ "plugins": installed }).to_string());
            self.write(".claude/settings.json", r#"{"enabledPlugins":{"mine@m":true,"off@m":false}}"#);
            self.write(".codex/config.toml", "[plugins.\"mine@m\"]\nenabled = true\n[plugins.\"off@m\"]\nenabled = false\n");
            self
        }

        fn sources(&self) -> Sources {
            let at = |path: &str| self.0.path().join(path);
            Sources { dir: at("project"), claude: Some(at(".claude")), codex: Some(at(".codex")), grok: Some(at(".grok")), kael: Some(at("kael")), yeses: super::super::plugin_list::Yeses::of(Some(&at("kael")), &at("project")), ..Sources::default() }
        }

        fn holds(&self) -> Holds {
            Holds::from(&self.sources(), &[])
        }

        /// Say yes to `name` wherever it waits.
        fn yes(&self, name: &str) {
            let yeses: Vec<_> = read(&self.sources()).plugins.into_iter().filter(|listed| listed.name == name).flat_map(|listed| listed.held).filter_map(|held| held.waits?.yes).collect();
            keep(&self.0.path().join("kael"), &yeses).unwrap();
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
        assert!(holds.grok.is_empty());
        world.write("cache/asked/hooks/hooks.json", r#"{"Stop":[{"hooks":[{"type":"command","command":"y"}]}]}"#);
        world.write(".codex/plugins/cache/m/asked/1/.mcp.json", "{");
        let holds = world.holds();
        assert_eq!((holds.claude["asked@m"], holds.codex["asked@m"]), (false, false), "it runs something else, or nobody can tell");
    }

    #[test]
    fn one_of_the_persons_own_that_changed_since_a_yes_is_kept_from_claude_and_grok() {
        let world = World::new().with_plugins();
        let everywhere = read(&world.sources()).plugins.into_iter().find(|listed| listed.name == "mine").unwrap();
        let claude = everywhere.by(Provider::Claude).unwrap();
        let yes = world.sources().yeses.to(super::super::plugin_list::For::Everywhere, Provider::Claude, &claude.id, claude.files.as_ref()).unwrap();
        keep(&world.0.path().join("kael"), &[yes]).unwrap();
        assert_eq!(world.holds(), Holds::default(), "it is as it was");
        world.write("cache/mine/.mcp.json", r#"{"new":{"command":"y"}}"#);
        let holds = world.holds();
        assert_eq!((of(&holds.claude), holds.grok.as_slice(), holds.codex.len()), (vec![("mine@m", false)], ["mine".to_string()].as_slice(), 0));
        assert!(holds.holds_back_from_claude());
        world.yes("mine");
        assert_eq!(world.holds(), Holds::default());
        world.write(".claude/plugins/installed_plugins.json", "{");
        assert_eq!(of(&world.holds().claude), [("mine@m", false)], "nobody can tell what it runs now");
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
    }
}
