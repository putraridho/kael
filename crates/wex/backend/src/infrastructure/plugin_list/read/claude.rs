//! Reading the plugins of Claude Code.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::super::asked::{id_in_skills, is_plugin, Claudes, Switches};
use super::super::{Files, State};
use super::{if_on, market, Entry, Found, Installed, Of, Read, Reading};
use crate::infrastructure::mcp_list::{Place, Provider};
use crate::infrastructure::mcp_project_servers::{folders_of_the_repository, real_dir};
use kael_shared::infrastructure::project_folders::in_main_repository;

/// Those of the `installs` of a plugin that count in `dir`: the ones for every project, and the
/// nearest of those for one. That is an install for the folder, for one above it in its
/// repository, or, in a worktree, for the main one: a yes holds in all of these.
fn counting<'a>(installs: &'a Value, dir: &Path) -> Vec<&'a Value> {
    let above = folders_of_the_repository(dir);
    let main: Vec<PathBuf> = above.iter().filter_map(|folder| in_main_repository(folder)).collect();
    let folders: Vec<PathBuf> = above.into_iter().chain(main).collect();
    let far = |install: &Value| {
        let project = real_dir(Path::new(install["projectPath"].as_str()?));
        folders.iter().position(|folder| *folder == project)
    };
    let (projects, everywhere): (Vec<_>, Vec<_>) = installs.as_array().into_iter().flatten().partition(|install| install["projectPath"].is_string());
    let nearest = projects.into_iter().filter_map(|install| Some((far(install)?, install))).min_by_key(|(far, _)| *far);
    everywhere.into_iter().chain(nearest.map(|(_, install)| install)).collect()
}

impl Reading<'_> {
    /// Claude Code keeps what it installed in one file and what is on in its settings, where
    /// those of the project win once they count.
    pub(super) fn claudes(&mut self, claudes: &Claudes) -> Vec<Installed> {
        let from = self.from;
        let Some(home) = &from.claude else { return Vec::new() };
        for (file, why) in &claudes.unread {
            self.note_file(file, why);
        }
        let none = Switches::new();
        let own = claudes.own.as_ref().unwrap_or(&none);
        let stands = |switches: &Switches, id: &str| if claudes.own.is_none() && !switches.contains_key(id) { State::Installed } else { if_on(switches.get(id) == Some(&true)) };
        let of_project = |id: &str| claudes.asked.contains(id).then(|| if claudes.turned_off.contains(id) { Of::TurnedOff } else { Of::NotTheirs });
        let in_claude = |id: &str, on: State, files: Option<&Files>| match (on, of_project(id)) {
            (State::Off, None) => State::Off.into(),
            (_, Some(of)) => from.stands(Provider::Claude, id, Some(of), files, State::On),
            (on, None) => from.stands(Provider::Claude, id, None, files, on),
        };
        let mut installed = Vec::new();
        let list = self.settings(&home.join("plugins/installed_plugins.json"), true);
        for (id, installs) in list["plugins"].as_object().into_iter().flatten() {
            for install in counting(installs, &from.dir) {
                let found = Found {
                    provider: Provider::Claude,
                    place: if install["projectPath"].is_string() { Place::Project } else { Place::Everywhere },
                    id: id.clone(),
                    folder: install["installPath"].as_str().map(PathBuf::from),
                    version: install["version"].as_str().unwrap_or_default().into(),
                    from: market(id),
                    manifest: None,
                };
                let loaded = self.with_its_entry(found.clone());
                self.add(loaded, false, |files| in_claude(id, stands(&claudes.on, id), files));
                installed.push(Installed { found, on: stands(own, id) });
            }
        }
        for folder in self.folders(&home.join("skills")).into_iter().filter(|folder| is_plugin(folder)) {
            let Some(manifest) = self.manifest(&folder, Provider::Claude) else { break };
            let id = format!("{}@skills-dir", manifest.name_in(&folder));
            let on = if claudes.own.is_none() && !claudes.on.contains_key(&id) { State::Installed } else { if_on(claudes.on.get(&id).copied().unwrap_or(!manifest.starts_off)) };
            self.add(Found::at(Provider::Claude, Place::Everywhere, id.clone(), folder, manifest), false, |files| in_claude(&id, on, files));
        }
        installed
    }

    /// What the project turns on for Claude Code, or brings among its skills, and the person
    /// doesn't have.
    pub(super) fn claudes_of_the_project(&mut self, claudes: &Claudes) {
        let from = self.from;
        let is_listed = |read: &Read, id: &str| read.plugins.iter().filter_map(|listed| listed.by(Provider::Claude)).any(|held| held.id == id);
        for folder in from.skills_of_the_project().map(|skills| self.folders(&skills)).unwrap_or_default().into_iter().filter(|folder| is_plugin(folder)) {
            let Some(manifest) = self.manifest(&folder, Provider::Claude) else { break };
            let Some(id) = id_in_skills(&manifest, &folder) else {
                self.note_file(&folder, &format!("{} can't be read", folder.display()));
                continue;
            };
            if !claudes.asked.contains(&id) {
                continue;
            }
            let of = match claudes.own.as_ref().is_some_and(|own| own.contains_key(&id)) {
                _ if claudes.turned_off.contains(&id) => Of::TurnedOff,
                false if manifest.starts_off => Of::StartsOff,
                _ => Of::NotTheirs,
            };
            self.add(Found::at(Provider::Claude, Place::Project, id.clone(), folder, manifest), false, |files| from.stands(Provider::Claude, &id, Some(of), files, State::On));
        }
        for id in claudes.asked.iter().filter(|id| !is_listed(&self.read, id)).cloned().collect::<Vec<_>>() {
            let found = self.with_its_entry(Found { provider: Provider::Claude, place: Place::Project, id: id.clone(), folder: None, version: String::new(), from: market(&id), manifest: None });
            let of = if claudes.turned_off.contains(&id) { Of::TurnedOff } else { Of::NotTheirs };
            if of == Of::TurnedOff && found.folder.is_none() {
                continue;
            }
            self.add(found, false, |files| from.stands(Provider::Claude, &id, Some(of), files, State::On));
        }
    }

    /// `found` with what its marketplace says of it.
    fn with_its_entry(&mut self, mut found: Found) -> Found {
        let (entry, in_place) = self.markets.entry(&found.id).map_or((None, None), |Entry { whole, in_place }| (Some(whole), in_place));
        found.folder = in_place.or(found.folder);
        if let Some(folder) = found.folder.as_deref().filter(|folder| folder.is_dir()) {
            found.manifest = self.manifest(folder, found.provider).map(|manifest| manifest.with(entry.as_ref(), folder));
        }
        found
    }
}
