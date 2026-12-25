//! Which plugins the person has on, and which only the files of the project turn on.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kael_approval::application::extension_hooks::trust::project_settings_trusted;
use kael_approval::application::extensions::Places;
use kael_approval::infrastructure::claude_settings_file::local_settings_trusted;
use kael_shared::infrastructure::project_folders::in_main_repository;
use kael_shared::infrastructure::system_host::SystemHost;
use serde_json::Value;

use super::parts::Manifest;
use super::yes::Yeses;
use crate::infrastructure::mcp_change::files::{own_file, same_file};
use crate::infrastructure::mcp_discovery::settings_files;
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::{claude_home, folders_of_the_repository, plugins_of_the_project, settings};

/// <https://code.claude.com/docs/en/settings.md>
const MANAGED: &str = if cfg!(target_os = "macos") {
    "/Library/Application Support/ClaudeCode/managed-settings.json"
} else if cfg!(windows) {
    r"C:\Program Files\ClaudeCode\managed-settings.json"
} else {
    "/etc/claude-code/managed-settings.json"
};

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
    /// Kael's.
    pub kael: Option<PathBuf>,
    /// Whether the person said yes to the project's shared Claude settings, and whether the local
    /// ones are theirs. Only looked at where one of them says something of plugins.
    pub shared_counts: bool,
    pub local_counts: bool,
    /// The plugins that they said yes to.
    pub yeses: Yeses,
}

/// What a settings file switches on and off.
pub(super) type Switches = BTreeMap<String, bool>;

/// Those of Claude Code: a plugin with the versions it may have is on too.
fn switches(settings: &Value) -> Switches {
    settings["enabledPlugins"].as_object().into_iter().flatten().filter(|(_, on)| !on.is_null()).map(|(id, on)| (id.clone(), *on != false)).collect()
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
            yeses: Yeses::of(user.as_deref(), dir),
            dir: dir.into(),
            home: home.map(Path::to_path_buf),
            claude: claude_home(),
            claude_managed: Some(MANAGED.into()),
            claude_plugins: variable("CLAUDE_CODE_PLUGIN_CACHE_DIR").filter(|dir| !dir.is_empty()).map(PathBuf::from),
            grok_system: Some("/etc/grok".into()),
            grok_trusts_all: variable("GROK_FOLDER_TRUST").is_some_and(|trust| matches!(trust.as_str(), "0" | "false")),
            codex: folder(Provider::Codex),
            grok: folder(Provider::Grok),
            kael: user,
            shared_counts: false,
            local_counts: false,
        };
        let says_something = |file: &PathBuf| settings(file, false).map_or(true, |text| !switches(&text.unwrap_or_default()).is_empty());
        let [shared, local] = from.files_of_the_project();
        if shared.iter().chain(&local).any(says_something) || from.skills_of_the_project().is_some_and(|skills| !in_skills(&skills).is_empty()) {
            from.shared_counts = project_settings_trusted(dir);
            from.local_counts = local_settings_trusted(&SystemHost, dir);
        }
        from
    }

    /// These with the yeses that the person has given by now.
    pub(in crate::infrastructure) fn with_the_yeses_of_now(&self) -> Self {
        Self { yeses: Yeses::of(self.kael.as_deref(), &self.dir), ..self.clone() }
    }

    pub(super) fn plugins_of_claude(&self) -> Option<PathBuf> {
        self.claude_plugins.clone().or_else(|| Some(self.claude.as_ref()?.join("plugins")))
    }

    /// The project's shared settings files of Claude Code and its local ones, the nearest last.
    /// They count in every folder of the repository, and for a worktree in the repository that it
    /// belongs to: which of them Claude Code reads is up to it.
    fn files_of_the_project(&self) -> [Vec<PathBuf>; 2] {
        let persons = self.claude.as_ref().map(|home| home.join("settings.json"));
        let here: Vec<PathBuf> = folders_of_the_repository(&self.dir).into_iter().rev().collect();
        let main: Vec<PathBuf> = here.iter().filter_map(|folder| in_main_repository(folder)).collect();
        let folders = main.into_iter().chain(here);
        let (shared, local): (Vec<PathBuf>, Vec<PathBuf>) = folders.map(|folder| settings_files(&folder)).map(|[shared, local]| (shared, local)).unzip();
        [shared, local].map(|files| files.into_iter().filter(|file| !persons.as_ref().is_some_and(|own| same_file(file, own))).collect())
    }

    /// The plugins of Claude Code, with those of the folders `added` to a turn.
    pub(in crate::infrastructure) fn claudes(&self, added: &[PathBuf]) -> Claudes {
        let mut found = Claudes::default();
        let mut read = |file: &Path, own: bool| match settings(file, own) {
            Ok(text) => Some(switches(&text.unwrap_or_default())),
            Err(why) => {
                found.unread.push((file.into(), why));
                None
            }
        };
        let own = self.claude.as_ref().map_or(Some(Switches::new()), |home| read(&home.join("settings.json"), true));
        let managed = self.claude_managed.as_ref().and_then(|file| read(file, true)).unwrap_or_default();
        let mut all = |files: Vec<PathBuf>| files.iter().fold(Switches::new(), |mut all, file| {
            all.extend(read(file, false).unwrap_or_default());
            all
        });
        let [shared, local] = self.files_of_the_project().map(&mut all);
        let added = all(added.iter().flat_map(|folder| settings_files(folder)).collect());
        let skills = self.claude.as_ref().map(|home| home.join("skills"));
        let own_skills: BTreeSet<String> = skills.iter().flat_map(|skills| in_skills(skills)).filter_map(|(id, _)| id).collect();
        let has_on = |id: &String| own.as_ref().is_some_and(|own| own.get(id).copied().unwrap_or(own_skills.contains(id)));
        let (theirs, local): (Switches, Switches) = local.into_iter().partition(|(id, on)| self.local_counts || !on && !has_on(id));
        let mut mine = own.clone().unwrap_or_default();
        mine.extend(theirs.clone());
        mine.extend(managed.clone());

        let is_theirs = |id: &String| mine.get(id) == Some(&true) || own_skills.contains(id) && mine.get(id) != Some(&false);
        let turned_on = || shared.iter().chain(&local).chain(&added).filter(|(id, on)| **on && !managed.contains_key(*id)).map(|(id, _)| id);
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
        let of_the_persons = |file: &Path| self.claude.as_ref().is_some_and(|home| file.starts_with(home)) || self.claude_managed.as_deref() == Some(file);
        let odd: Vec<String> = found.unread.iter().filter(|(file, _)| !of_the_persons(file)).map(|(_, why)| why.clone()).chain(nameless).collect();
        if !odd.is_empty() {
            found.maybe = self.installed_in_claude().into_iter().filter(|id| !is_theirs(id) && !found.asked.contains(id)).collect();
        }
        found.unclear = odd;
        if self.shared_counts {
            mine.extend(shared.into_iter().filter(|(id, on)| !on && !theirs.contains_key(id) && !managed.contains_key(id)));
        }
        (found.own, found.on) = (own, mine);
        found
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

/// What makes a folder of Claude Code's skills a plugin.
const PLUGIN: &str = ".claude-plugin/plugin.json";

pub(super) fn is_plugin(folder: &Path) -> bool {
    folder.join(PLUGIN).exists()
}

/// The id of a plugin among Claude Code's skills; `None` when Claude Code could read another name
/// than Kael does.
pub(super) fn id_in_skills(manifest: &Manifest, folder: &Path) -> Option<String> {
    let plain = |name: &String| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    manifest.exact_name(folder).filter(plain).map(|name| format!("{name}@skills-dir"))
}

/// The plugins in a folder of Claude Code's skills, with their ids.
pub(in crate::infrastructure) fn in_skills(skills: &Path) -> Vec<(Option<String>, PathBuf)> {
    let folders = std::fs::read_dir(skills).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|folder| is_plugin(folder));
    folders.map(|folder| (id_in_skills(&Manifest::of(&folder, Provider::Claude), &folder), folder)).collect()
}
