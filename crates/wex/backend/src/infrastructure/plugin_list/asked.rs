//! Which plugins the person has on, and which only the files of the project turn on.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kael_approval::application::extension_hooks::trust::project_settings_trusted;
use kael_approval::application::extensions::Places;
use kael_approval::infrastructure::claude_settings_file::local_settings_trusted;
use kael_shared::infrastructure::platform::managed_claude_settings;
use kael_shared::infrastructure::project_folders::in_main_repository;
use kael_shared::infrastructure::system_host::SystemHost;
use serde_json::Value;

use super::parts::Manifest;
use super::yes::Yeses;
use crate::infrastructure::mcp_change::files::{own_file, same_file};
use crate::infrastructure::mcp_discovery::settings_files;
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::{claude_home, trust_in_claude, TrustInClaude, folders_of_the_repository, plugins_of_the_project, real_dir, settings};

/// Where an organization keeps what it sets for Grok on this computer.
pub(in crate::infrastructure) const OF_GROKS_ORGANIZATION: &str = "/etc/grok";

/// Where the plugins are looked for.
#[derive(Debug, Clone, Default)]
pub struct Sources {
    pub dir: PathBuf,
    pub home: Option<PathBuf>,
    /// The folders of the providers' own settings.
    pub claude: Option<PathBuf>,
    /// What an organization sets for Claude Code: nothing else goes before it.
    pub claude_managed: Option<PathBuf>,
    /// Where Claude Code keeps plugins, when that is not `plugins` in its own folder.
    pub claude_plugins: Option<PathBuf>,
    pub codex: Option<PathBuf>,
    pub grok: Option<PathBuf>,
    /// The folder with what an organization sets for Grok on this computer.
    pub grok_system: Option<PathBuf>,
    /// Grok asks for no trust in a folder.
    pub grok_trusts_all: bool,
    pub(in crate::infrastructure) trust_in_claude: TrustInClaude,
    /// Kael's.
    pub kael: Option<PathBuf>,
    /// Whether the person said yes to the project's shared Claude settings, and whether the local
    /// ones are theirs. Only looked at where one of them says something of plugins.
    pub shared_counts: bool,
    pub local_counts: bool,
    /// The plugins that they said yes to.
    pub yeses: Yeses,
    /// Nobody is asked for a yes now: a plugin that never had one is not looked at whole for it,
    /// which a turn would wait for.
    pub asks_for_none: bool,
    /// Only the names of their servers are wanted, so nothing else of a plugin is read.
    pub only_servers: bool,
}

/// Why Claude Code runs no hooks of plugins, though they are on.
/// FOUND with claude 2.1.358 (2026-12-25). <https://code.claude.com/docs/en/settings.md>
const NO_HOOKS: &str = "Your settings for Claude Code have \"disableAllHooks\" on, so it runs no hooks of your plugins";
const NO_HOOKS_BY_THEM: &str = "Your organization turned all hooks off in Claude Code, so those of your plugins don't run there";
const ONLY_THEIR_HOOKS: &str = "Your organization lets Claude Code run only the hooks that it sets, so those of your plugins don't run there unless it turns the plugin on itself";

/// Where a settings file of Claude Code's names marketplaces.
const MARKETS: &str = "extraKnownMarketplaces";

/// What a settings file switches on and off.
pub(in crate::infrastructure) type Switches = BTreeMap<String, bool>;

/// Those of Claude Code. Only `true` turns a plugin on: one with the versions it may have is off.
/// FOUND with claude 2.1.358 (2026-12-25).
pub(in crate::infrastructure) fn switches(settings: &Value) -> Switches {
    switches_with(settings, |on| *on == true)
}

/// Those of a file that isn't the person's. Whatever isn't `false` counts as on, so that it is held
/// back should another version of Claude Code take it so.
fn asked_by(settings: &Value) -> Switches {
    switches_with(settings, |on| *on != false)
}

fn switches_with(settings: &Value, is_on: impl Fn(&Value) -> bool) -> Switches {
    settings["enabledPlugins"].as_object().into_iter().flatten().filter(|(_, on)| !on.is_null()).map(|(id, on)| (id.clone(), is_on(on))).collect()
}

/// Which marketplaces an organization's settings let Claude Code take plugins from.
/// <https://code.claude.com/docs/en/settings.md>
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Allowed {
    #[default]
    All,
    Some,
    None,
}

impl Allowed {
    fn of(settings: &Value) -> Self {
        let blocks = settings["blockedMarketplaces"].as_array().is_some_and(|list| !list.is_empty());
        match settings["strictKnownMarketplaces"].as_array() {
            Some(list) if list.is_empty() => Self::None,
            Some(_) => Self::Some,
            None if blocks => Self::Some,
            None => Self::All,
        }
    }
}

/// The plugins that Claude Code's settings files switch.
#[derive(Debug, Default)]
pub(in crate::infrastructure) struct Claudes {
    /// Those of the person's own file; `None` when it cannot be read.
    pub(super) own: Option<Switches>,
    /// Those with the project's local ones that are theirs, and what the shared ones switch off
    /// once they count.
    pub(super) on: Switches,
    /// Those that a file of the project, or a folder added to the turn, turns on while the person
    /// doesn't have them on. A yes to the project's settings is none to these.
    pub(in crate::infrastructure) asked: BTreeSet<String>,
    /// Those that a file of the project, or a folder added to the turn, turns on, also where the person has
    /// them on themselves.
    pub(super) turned_on: BTreeSet<String>,
    /// What the person's own local settings switch, and what the shared ones that count switch off,
    /// where Claude Code may not see it: only another folder's file says it, or the project turns
    /// the same one on.
    pub(in crate::infrastructure) here: Switches,
    /// Those that the person turned off, for all projects or this one.
    pub(super) turned_off: BTreeSet<String>,
    /// Those that a file which cannot be read may turn on: all that are installed and not on.
    pub(in crate::infrastructure) maybe: BTreeSet<String>,
    /// The settings files that cannot be read, each with why.
    pub(super) unread: Vec<(PathBuf, String)>,
    /// Why nobody can tell all that the project's settings turn on, where they count.
    pub(in crate::infrastructure) unclear: Vec<String>,
    /// The marketplaces that the settings which count name.
    pub(super) named_markets: Vec<String>,
    pub(super) allowed: Allowed,
    /// Why Claude Code runs no hooks of plugins, in a sentence.
    pub(super) no_hooks: Option<&'static str>,
}

/// Those that Codex's configs switch.
#[derive(Debug, Default)]
pub(in crate::infrastructure) struct Codexs {
    pub(super) own: Switches,
    /// See [`Claudes::asked`].
    pub(in crate::infrastructure) asked: BTreeSet<String>,
    /// Those of the person's that the project turns off.
    pub(super) off_here: BTreeSet<String>,
}

impl Sources {
    pub fn of_the_person(dir: &Path, home: Option<&Path>) -> Self {
        Self::with(dir, home, |name| std::env::var(name).ok())
    }

    pub(super) fn with(dir: &Path, home: Option<&Path>, variable: impl Fn(&str) -> Option<String>) -> Self {
        let folder = |provider| own_file(provider)?.parent().map(Path::to_path_buf);
        let user = Places::from_env(dir).user;
        let mut from = Self {
            yeses: Yeses::default(),
            dir: dir.into(),
            home: home.map(Path::to_path_buf),
            claude: claude_home(),
            claude_managed: Some(managed_claude_settings()),
            claude_plugins: variable("CLAUDE_CODE_PLUGIN_CACHE_DIR").filter(|dir| !dir.is_empty()).map(PathBuf::from),
            grok_system: Some(OF_GROKS_ORGANIZATION.into()),
            grok_trusts_all: variable("GROK_FOLDER_TRUST").is_some_and(|trust| matches!(trust.as_str(), "0" | "false")),
            codex: folder(Provider::Codex),
            grok: folder(Provider::Grok),
            trust_in_claude: trust_in_claude(dir),
            kael: user,
            shared_counts: false,
            local_counts: false,
            asks_for_none: false,
            only_servers: false,
        };
        from.yeses = from.yeses_of_now();
        let says_something = |file: &PathBuf| settings(file, false).map_or(true, |text| text.is_some_and(|text| !switches(&text).is_empty() || !text[MARKETS].is_null()));
        let [shared, local] = from.files_of_the_project();
        if shared.iter().chain(&local).any(says_something) || from.skills_of_the_project().is_some_and(|skills| !in_skills(&skills).is_empty()) {
            from.shared_counts = project_settings_trusted(dir);
            from.local_counts = local_settings_trusted(&SystemHost, dir);
        }
        from
    }

    /// These with the yeses that the person has given by now.
    pub(in crate::infrastructure) fn with_the_yeses_of_now(&self) -> Self {
        Self { yeses: self.yeses_of_now(), ..self.clone() }
    }

    fn yeses_of_now(&self) -> Yeses {
        Yeses::beside(self.kael.as_deref(), &self.dir, &self.files_of_claude())
    }

    /// The files in which Claude Code keeps what it has, also those of `~/.claude`, by which Grok goes. None
    /// where nobody knows its folder.
    fn files_of_claude(&self) -> Vec<PathBuf> {
        let Some(own) = &self.claude else { return Vec::new() };
        let homes = std::iter::once(own.clone()).chain(self.home.as_ref().map(|home| home.join(".claude")));
        let of = |home: PathBuf| [home.join("settings.json"), home.join("plugins/installed_plugins.json")];
        homes.flat_map(of).chain(self.plugins_of_claude().map(|plugins| plugins.join("installed_plugins.json"))).collect()
    }

    pub(in crate::infrastructure) fn plugins_of_claude(&self) -> Option<PathBuf> {
        self.claude_plugins.clone().or_else(|| Some(self.claude.as_ref()?.join("plugins")))
    }

    /// Whether `folder` is a copy of a plugin that `provider` made when it installed that. All of the
    /// person's home folder can be a repository, so it doesn't matter whether that has it.
    pub(super) fn is_installed_by(&self, provider: Provider, folder: &Path) -> bool {
        let cache = match provider {
            Provider::Claude => self.plugins_of_claude().map(|plugins| plugins.join("cache")),
            Provider::Codex => self.codex.as_ref().map(|home| home.join("plugins/cache")),
            _ => None,
        };
        cache.is_some_and(|cache| is_in(folder, &cache))
    }

    /// Whether `folder` is one that an AI or Kael made for a plugin, or for a marketplace, and not one
    /// that the person works in.
    pub(super) fn is_an_ais_copy(&self, folder: &Path) -> bool {
        let claudes = self.plugins_of_claude().map(|plugins| ["cache", "marketplaces"].map(|kind| plugins.join(kind)));
        let others = [(&self.codex, "plugins/cache"), (&self.grok, "installed-plugins"), (&self.kael, "plugin-marketplace")];
        let others = others.into_iter().filter_map(|(home, kind)| Some(home.as_ref()?.join(kind)));
        claudes.into_iter().flatten().chain(others).any(|home| is_in(folder, &home))
    }

    /// Whether `at` is in the repository, where anybody who changes that can write.
    pub(super) fn is_in_the_project(&self, at: &Path) -> bool {
        let root = folders_of_the_repository(&self.dir).pop();
        let main = root.as_deref().and_then(in_main_repository);
        let at = real_dir(&self.dir.join(at));
        root.iter().chain(&main).any(|root| at.starts_with(root))
    }

    /// The files of [`Self::claude_managed`], those of its folder after the main one.
    /// <https://code.claude.com/docs/en/settings.md>
    fn managed_by_claude(&self) -> Vec<PathBuf> {
        let Some(main) = &self.claude_managed else { return Vec::new() };
        let is_one = |file: &PathBuf| file.extension().is_some_and(|ext| ext == "json") && !file.file_name().is_some_and(|name| name.to_string_lossy().starts_with('.'));
        let mut more: Vec<PathBuf> = std::fs::read_dir(main.with_extension("d")).into_iter().flatten().flatten().map(|entry| entry.path()).filter(is_one).collect();
        more.sort();
        std::iter::once(main.clone()).chain(more).collect()
    }

    /// The project's shared settings files of Claude Code and its local ones, the nearest last.
    /// They count in every folder of the repository, and for a worktree in the repository that it
    /// belongs to: which of them Claude Code reads is up to it. But of that one's local ones it reads only
    /// those at the root, and [`local_settings_trusted`] looks at no others.
    fn files_of_the_project(&self) -> [Vec<PathBuf>; 2] {
        let persons = self.claude.as_ref().map(|home| home.join("settings.json"));
        let here: Vec<PathBuf> = folders_of_the_repository(&self.dir).into_iter().rev().collect();
        let main: Vec<PathBuf> = here.iter().filter_map(|folder| in_main_repository(folder)).collect();
        let not_read: Vec<PathBuf> = main.iter().skip(1).map(|folder| settings_files(folder)).map(|[_, local]| local).collect();
        let folders = main.into_iter().chain(here);
        let (shared, local): (Vec<PathBuf>, Vec<PathBuf>) = folders.map(|folder| settings_files(&folder)).map(|[shared, local]| (shared, local)).unzip();
        [shared, local].map(|files| files.into_iter().filter(|file| !not_read.contains(file)).filter(|file| !persons.as_ref().is_some_and(|own| same_file(file, own))).collect())
    }

    /// The plugins of Claude Code, with those of the folders `added` to a turn.
    pub(in crate::infrastructure) fn claudes(&self, added: &[PathBuf]) -> Claudes {
        let mut found = Claudes::default();
        let persons = self.claude.as_ref().map(|home| home.join("settings.json"));
        let mut read = |file: &Path, own: bool| match settings(file, own) {
            Ok(Some(text)) if persons.as_deref() == Some(file) && !matches!(text["permissions"], Value::Null | Value::Object(_)) => {
                found.unread.push((file.into(), format!("{} has \"permissions\" that are no object, and Claude Code then reads nothing of the file", file.display())));
                None
            }
            Ok(text) => Some(text.unwrap_or_default()),
            Err(why) => {
                found.unread.push((file.into(), why));
                None
            }
        };
        let own = self.claude.as_ref().map_or(Some(Value::Null), |home| read(&home.join("settings.json"), true));
        let managed_files = self.managed_by_claude();
        let managed_texts: Vec<Value> = managed_files.iter().filter_map(|file| read(file, true)).collect();
        let managed: Switches = managed_texts.iter().flat_map(switches).collect();
        let allowed = managed_texts.iter().map(Allowed::of).max().unwrap_or_default();
        let mut named_markets: Vec<String> = managed_texts.iter().chain(&own).flat_map(markets_of).collect();
        let runs_none = |text: &&Value| text["disableAllHooks"] == true;
        let (theirs_off, managed_off) = (own.iter().any(|own| runs_none(&own)), managed_texts.iter().any(|text| runs_none(&text)));
        let only_managed = managed_texts.iter().any(|text| text["allowManagedHooksOnly"] == true);
        let mut has_hooks_here = false;
        let own = own.as_ref().map(switches);
        let [shared_files, local_files] = self.files_of_the_project();
        let added_files: Vec<PathBuf> = added.iter().flat_map(|folder| settings_files(folder)).collect();
        let mut all = |files: &[PathBuf], count: bool, are_theirs: bool| files.iter().fold(Switches::new(), |mut all, file| {
            let text = read(file, false).unwrap_or_default();
            named_markets.extend(markets_of(&text).filter(|_| count));
            has_hooks_here |= text["disableAllHooks"] == false;
            all.extend(if are_theirs { switches(&text) } else { asked_by(&text) });
            all
        });
        let [shared, local, added] = [(&shared_files, self.shared_counts, false), (&local_files, self.local_counts, self.local_counts), (&added_files, false, false)].map(|(files, count, are_theirs)| all(files, count, are_theirs));
        let skills = self.claude.as_ref().map(|home| home.join("skills"));
        let own_skills = skills.as_deref().map(surely_in_skills).unwrap_or_default();
        let has_on = |id: &String| own.as_ref().is_some_and(|own| own.get(id).copied().unwrap_or(own_skills.contains(id)));
        let (theirs, local): (Switches, Switches) = local.into_iter().partition(|(id, on)| self.local_counts || !on && !has_on(id));
        let mut mine = own.clone().unwrap_or_default();
        mine.extend(theirs.clone());
        mine.extend(managed.clone());

        let is_theirs = |id: &String| mine.get(id) == Some(&true) || own_skills.contains(id) && mine.get(id) != Some(&false);
        let turned_on = || shared.iter().chain(&local).chain(&added).filter(|(id, on)| **on && !managed.contains_key(*id)).map(|(id, _)| id);
        found.turned_on = turned_on().cloned().collect();
        found.asked = turned_on().filter(|id| !is_theirs(id)).cloned().collect();
        let off: Switches = shared.iter().filter(|(id, on)| self.shared_counts && !**on && !theirs.contains_key(*id) && !managed.contains_key(*id)).map(|(id, on)| (id.clone(), *on)).collect();
        let nearest = settings_files(&self.dir).map(|file| switches(&settings(&file, false).ok().flatten().unwrap_or_default()));
        let is_near = |id: &String, on: &bool| nearest.iter().any(|file| file.get(id) == Some(on));
        let on_too: BTreeSet<&String> = turned_on().collect();
        found.here = theirs.iter().filter(|(id, _)| !managed.contains_key(*id)).chain(&off).filter(|(id, on)| **on && on_too.contains(id) || !is_near(id, on)).map(|(id, on)| (id.clone(), *on)).collect();
        found.turned_off = mine.iter().filter(|(_, on)| !**on).map(|(id, _)| id.clone()).collect();
        let (mut nameless, mut projects) = (Vec::new(), Vec::new());
        for (id, folder) in self.skills_of_the_project().iter().flat_map(|skills| in_skills(skills)) {
            match id {
                Some(id) => projects.push(id),
                None => nameless.push(format!("{} can't be read", folder.join(PLUGIN).display())),
            }
        }
        found.asked.extend(projects.into_iter().filter(|id| !own_skills.contains(id) && !managed.contains_key(id)));
        let of_the_persons = |file: &Path| self.claude.as_ref().is_some_and(|home| file.starts_with(home)) || managed_files.iter().any(|managed| managed == file);
        let replaced = |files: &[PathBuf]| self.replaced(files, &mine, &managed_texts);
        let foreign = [&shared_files[..], if self.local_counts { &[] } else { &local_files }].concat();
        let (by_the_project, mut by_added) = (replaced(&foreign), replaced(&added_files));
        nameless.extend(by_the_project.iter().chain(&by_added).map(Replaced::to_string));
        by_added.retain(|by| by.is_sure);
        for (id, _) in mine.iter().filter(|(id, on)| **on && !managed.contains_key(*id) && by_added.iter().any(|by| id.rsplit_once('@').is_some_and(|(_, of)| of == by.market))) {
            found.here.insert(id.clone(), false);
        }
        let odd: Vec<String> = found.unread.iter().filter(|(file, _)| !of_the_persons(file)).map(|(_, why)| why.clone()).chain(nameless).collect();
        if !odd.is_empty() {
            found.maybe = self.installed_in_claude().into_iter().filter(|id| !is_theirs(id) && !found.asked.contains(id)).collect();
        }
        found.unclear = odd;
        if self.shared_counts {
            mine.extend(shared.into_iter().filter(|(id, on)| !on && !theirs.contains_key(id) && !managed.contains_key(id)));
        }
        (found.own, found.on, found.named_markets, found.allowed) = (own, mine, named_markets, allowed);
        found.no_hooks = match () {
            () if managed_off => Some(NO_HOOKS_BY_THEM),
            () if only_managed => Some(ONLY_THEIR_HOOKS),
            () if theirs_off && !has_hooks_here => Some(NO_HOOKS),
            () => None,
        };
        found
    }

    /// The marketplaces that these settings files put in the place of one that the person has, or that
    /// a plugin they have `on` comes from: Claude Code takes it from there from then on, in every
    /// project. It goes by the name in the marketplace's own list, whatever the settings call it. That
    /// of one that it still has to fetch nobody can tell. Such a one takes the place only of one that
    /// neither the person's own settings nor those `managed` by their organization name.
    /// FOUND with claude 2.1.358 (2026-12-26), also that it takes a path in a worktree from the main
    /// repository, and one that starts with `~/` from the home folder. It lets nobody take a name of
    /// its own.
    fn replaced(&self, files: &[PathBuf], on: &Switches, managed: &[Value]) -> Vec<Replaced> {
        let markets_in = |file: &PathBuf| Some((file.clone(), settings(file, false).ok()??[MARKETS].as_object()?.clone()));
        let named: Vec<_> = files.iter().filter_map(markets_in).filter(|(_, markets)| !markets.is_empty()).collect();
        if named.is_empty() {
            return Vec::new();
        }
        let read = |file: Option<PathBuf>| file.and_then(|file| settings(&file, true).ok().flatten()).unwrap_or_default();
        let all_of = |all: &Value| all.as_object().into_iter().flatten().map(|(name, market)| (name.clone(), self.in_full(market))).collect::<Vec<_>>();
        let persons = read(self.claude.as_ref().map(|home| home.join("settings.json")));
        let own: Value = std::iter::once(&persons).chain(managed).flat_map(|text| all_of(&text[MARKETS])).collect();
        let known: Value = all_of(&read(self.plugins_of_claude().map(|plugins| plugins.join("known_marketplaces.json")))).into_iter().collect();
        let used: BTreeSet<&str> = on.iter().filter(|(_, on)| **on).filter_map(|(id, _)| Some(id.rsplit_once('@')?.1)).collect();
        let has = |name: &str| !own[name].is_null() || !known[name].is_null() && !is_a_projects(&known[name]["source"]);
        let mut found = Vec::new();
        for (file, markets) in named {
            let at = file.parent().and_then(Path::parent).unwrap_or(&file);
            let places: Vec<PathBuf> = in_main_repository(at).into_iter().chain([at.to_path_buf(), self.dir.clone()]).collect();
            for (key, market) in markets {
                let source = &self.in_full(&market)["source"];
                let keeps_its_place = |name: &str| is_fetched(source) && (CLAUDES_OWN.contains(&name) || !own[name].is_null());
                let is_here = |market: &Value| places.iter().any(|at| is_one_place(&market["source"], source, at));
                let is_theirs = |name: &str| [&own, &known].iter().any(|all| is_here(&all[name]));
                let is_known = [&own, &known].iter().any(|all| all.as_object().is_some_and(|all| all.values().any(is_here)));
                let own_names: Vec<_> = places.iter().map(|at| own_name(source, at)).chain([Ok(source["name"].as_str().map(str::to_string))]).collect();
                let is_untold = !is_known && (own_names.contains(&Err(())) || is_fetched(source));
                let names: BTreeSet<String> = own_names.into_iter().filter_map(|name| name.ok().flatten()).chain([key]).collect();
                let replaces = |name: &String| !is_theirs(name) && !keeps_its_place(name) && (has(name) || used.contains(name.as_str()));
                found.extend(names.into_iter().filter(replaces).map(|market| Replaced { file: file.clone(), market, is_sure: true }));
                let could_be = used.iter().filter(|name| is_untold && !CLAUDES_OWN.contains(name) && own[**name].is_null());
                found.extend(could_be.map(|name| Replaced { file: file.clone(), market: (*name).into(), is_sure: false }));
            }
        }
        found
    }

    /// `market` as a settings file has it, with its path in full where that starts in the home folder.
    fn in_full(&self, market: &Value) -> Value {
        let mut market = market.clone();
        let full = market["source"]["path"].as_str().and_then(|path| path.strip_prefix("~/")).and_then(|path| Some(self.home.as_ref()?.join(path).display().to_string()));
        if let Some(full) = full {
            market["source"]["path"] = full.into();
        }
        market
    }

    /// The ids of all that Claude Code installed.
    fn installed_in_claude(&self) -> Vec<String> {
        let list = self.plugins_of_claude().and_then(|plugins| settings(&plugins.join("installed_plugins.json"), true).ok().flatten()).unwrap_or_default();
        list["plugins"].as_object().into_iter().flatten().map(|(id, _)| id.clone()).collect()
    }

    /// The project's folder of Claude Code's skills, unless that is the person's own. A plugin
    /// among them is loaded, and one of the person's own of that name goes before it.
    /// <https://code.claude.com/docs/en/plugins/loading.md>
    pub(super) fn skills_of_the_project(&self) -> Option<PathBuf> {
        let skills = self.dir.join(".claude/skills");
        let own = self.claude.as_ref().map(|home| home.join("skills"));
        Some(skills).filter(|skills| !own.is_some_and(|own| same_file(&own, skills)))
    }

    /// The project's configs count unless the person turned the folder down, and so its config:
    /// Kael lets Codex read them in any other.
    pub(in crate::infrastructure) fn codexs(&self) -> Codexs {
        let config = self.codex.as_ref().and_then(|home| settings(&home.join("config.toml"), true).ok().flatten()).unwrap_or_default();
        let folders = folders_of_the_repository(&self.dir);
        let said: Vec<&str> = folders.iter().filter_map(|folder| config["projects"][folder.display().to_string()]["trust_level"].as_str()).collect();
        let is_turned_down = !said.is_empty() && !said.contains(&"trusted");
        let own: Switches = config["plugins"].as_object().into_iter().flatten().map(|(id, entry)| (id.clone(), entry["enabled"] != false)).collect();
        let (on, off): (Vec<_>, Vec<_>) = plugins_of_the_project(&self.dir, self.codex.as_deref()).into_iter().filter(|_| !is_turned_down).partition(|(_, on)| *on);
        let is_on = |id: &String| own.get(id) == Some(&true);
        let asked = on.into_iter().map(|(id, _)| id).filter(|id| !is_on(id)).collect();
        Codexs { asked, off_here: off.into_iter().map(|(id, _)| id).filter(is_on).collect(), own }
    }
}

/// The names of the marketplaces that a settings file names.
fn markets_of(settings: &Value) -> impl Iterator<Item = String> + '_ {
    settings[MARKETS].as_object().into_iter().flatten().map(|(name, _)| name.clone())
}

/// Whether a marketplace of this computer is one that a project brought, or gone: Claude Code keeps
/// it for every project, though the person never added it.
fn is_a_projects(source: &Value) -> bool {
    let Some(at) = source["path"].as_str().map(Path::new).filter(|_| matches!(source["source"].as_str(), Some("directory" | "file"))) else { return false };
    let brings = |folder: &PathBuf| {
        let markets = settings_files(folder).into_iter().filter_map(|file| settings(&file, false).ok()??[MARKETS].as_object().cloned());
        markets.flat_map(|all| all.into_iter().map(|(_, market)| market)).any(|market| is_one_place(source, &market["source"], folder))
    };
    !at.exists() || folders_of_the_repository(if at.is_dir() { at } else { at.parent().unwrap_or(at) }).iter().any(brings)
}

/// The names that no other marketplace can take, and those that stand for none.
/// <https://code.claude.com/docs/en/plugins/marketplace-reference.md>
const CLAUDES_OWN: [&str; 23] = [
    "claude-code-marketplace", "claude-code-plugins", "claude-plugins-official", "anthropic-marketplace", "anthropic-plugins", "agent-skills", "anthropic-agent-skills", "life-sciences", "knowledge-work-plugins",
    "claude-for-legal", "claude-for-financial-services", "financial-services-plugins", "first-party-plugins", "claude-tag-plugins", "claude-community", "claude-plugins-community", "healthcare",
    "anthropic-plugin-directory", "claude-plugin-directory", "inline", "builtin", "skills-dir", "synced",
];

pub(in crate::infrastructure) fn is_claudes_own(market: &str) -> bool {
    CLAUDES_OWN.contains(&market)
}

/// A settings file that puts another marketplace in the place of `market`, or could.
struct Replaced {
    file: PathBuf,
    market: String,
    is_sure: bool,
}

impl std::fmt::Display for Replaced {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (file, market) = (self.file.display(), &self.market);
        if self.is_sure {
            return write!(out, "{file} puts another marketplace in the place of {market}");
        }
        write!(out, "{file} names a marketplace that could take the place of {market}, which your own Claude settings don't name in {MARKETS}: `claude plugin marketplace add` puts it there")
    }
}

/// What a marketplace on this computer calls itself in its list; `Err` when there is one that Kael
/// can't read. `at` is where a path of its source starts.
fn own_name(source: &Value, at: &Path) -> Result<Option<String>, ()> {
    let list = match (source["source"].as_str(), source["path"].as_str()) {
        (Some("directory"), Some(path)) => at.join(path).join(".claude-plugin/marketplace.json"),
        (Some("file"), Some(path)) => at.join(path),
        _ => return Ok(None),
    };
    settings(&list, false).map(|list| list.and_then(|list| Some(list["name"].as_str()?.into()))).map_err(drop)
}

/// Whether Claude Code has to get a marketplace from elsewhere. One of those takes the place of none
/// that the person's own settings name.
/// FOUND with claude 2.1.358 (2026-12-26).
pub(in crate::infrastructure) fn is_fetched(source: &Value) -> bool {
    !matches!(source["source"].as_str(), Some("directory" | "file" | "settings"))
}

/// Whether two sources of a marketplace are the same place, however they are written: `at` is where
/// a path of the second one starts.
pub(in crate::infrastructure) fn is_one_place(one: &Value, other: &Value, at: &Path) -> bool {
    let plain = |source: &Value| {
        let mut source = source.clone();
        let github = |url: &str| Some(url.strip_prefix("https://github.com/").or_else(|| url.strip_prefix("git@github.com:"))?.trim_end_matches('/').trim_end_matches(".git").to_lowercase());
        let repo = match source["source"].as_str() {
            Some("github") => source["repo"].as_str().map(|repo| repo.trim_end_matches(".git").to_lowercase()),
            Some("git") => source["url"].as_str().and_then(github),
            Some("directory" | "file") => {
                let path = source["path"].as_str().map(|path| at.join(path)).map(|path| path.canonicalize().unwrap_or_else(|_| path.components().collect()));
                source["path"] = path.map(|path| path.display().to_string()).into();
                None
            }
            _ => None,
        };
        if let (Some(repo), Some(source)) = (repo, source.as_object_mut()) {
            source.remove("url");
            source.extend([("source".to_string(), "github".into()), ("repo".to_string(), repo.into())]);
        }
        source
    };
    plain(one) == plain(other)
}

/// What makes a folder of Claude Code's skills a plugin.
const PLUGIN: &str = ".claude-plugin/plugin.json";

/// Claude Code takes no hidden folder there.
/// FOUND with claude 2.1.358 (2026-12-25).
pub(super) fn is_plugin(folder: &Path) -> bool {
    folder.join(PLUGIN).exists() && !folder.file_name().is_some_and(|name| name.to_string_lossy().starts_with('.'))
}

/// The id of a plugin among Claude Code's skills; `None` when Claude Code could read another name
/// than Kael does.
pub(super) fn id_in_skills(manifest: &Manifest, folder: &Path) -> Option<String> {
    let plain = |name: &String| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    manifest.exact_name(folder).filter(plain).map(|name| format!("{name}@skills-dir"))
}

/// The plugins in a folder of Claude Code's skills, with their ids.
pub(in crate::infrastructure) fn in_skills(skills: &Path) -> Vec<(Option<String>, PathBuf)> {
    manifests_in(skills).map(|(folder, manifest)| (id_in_skills(&manifest, &folder), folder)).collect()
}

/// The ids of those there that Claude Code surely loads.
pub(in crate::infrastructure) fn surely_in_skills(skills: &Path) -> BTreeSet<String> {
    manifests_in(skills).filter(|(_, manifest)| manifest.is_surely_claudes()).filter_map(|(folder, manifest)| id_in_skills(&manifest, &folder)).collect()
}

fn manifests_in(skills: &Path) -> impl Iterator<Item = (PathBuf, Manifest)> {
    let folders = std::fs::read_dir(skills).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|folder| is_plugin(folder));
    folders.map(|folder| (folder.clone(), Manifest::of(&folder, Provider::Claude)))
}

fn is_in(folder: &Path, home: &Path) -> bool {
    home.canonicalize().is_ok_and(|home| folder.canonicalize().is_ok_and(|folder| folder.starts_with(home)))
}
