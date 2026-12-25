//! Reading the plugins of Claude Code.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::super::asked::{id_in_skills, is_plugin, Claudes, Switches};
use super::super::{Files, State};
use super::{if_on, market, Found, Installed, Of, Read, Reading, NOT_HERE};
use crate::infrastructure::mcp_list::{Place, Provider};
use crate::infrastructure::mcp_project_servers::real_dir;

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
        let of_project = |id: &str| claudes.asked.contains(id).then(|| if own.get(id) == Some(&false) { Of::TurnedOff } else { Of::NotTheirs });
        let in_claude = |id: &str, on: State, files: Option<&Files>| match (on, of_project(id)) {
            (State::Off, None) => State::Off.into(),
            (_, Some(of)) => from.stands(Provider::Claude, id, Some(of), files, State::On),
            (on, None) => from.stands(Provider::Claude, id, None, files, on),
        };
        let mut installed = Vec::new();
        let list = self.settings(&home.join("plugins/installed_plugins.json"), true);
        for (id, installs) in list["plugins"].as_object().into_iter().flatten() {
            let of_the_dir = |install: &&Value| install["projectPath"].as_str().is_none_or(|path| real_dir(Path::new(path)) == real_dir(&from.dir));
            for install in installs.as_array().into_iter().flatten().filter(of_the_dir) {
                let found = Found {
                    provider: Provider::Claude,
                    place: if install["projectPath"].is_string() { Place::Project } else { Place::Everywhere },
                    id: id.clone(),
                    folder: install["installPath"].as_str().map(PathBuf::from),
                    version: install["version"].as_str().unwrap_or_default().into(),
                    from: market(id),
                    manifest: None,
                };
                self.add(found.clone(), false, |files| in_claude(id, stands(&claudes.on, id), files));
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
            let of = match claudes.own.as_ref().and_then(|own| own.get(&id)) {
                Some(false) => Of::TurnedOff,
                None if manifest.starts_off => Of::StartsOff,
                _ => Of::NotTheirs,
            };
            self.add(Found::at(Provider::Claude, Place::Project, id.clone(), folder, manifest), false, |files| from.stands(Provider::Claude, &id, Some(of), files, State::On));
        }
        for id in &claudes.asked {
            if !is_listed(&self.read, id) {
                self.add(Found { provider: Provider::Claude, place: Place::Project, id: id.clone(), folder: None, version: String::new(), from: market(id), manifest: None }, false, |_| State::Broken(NOT_HERE.into()).into());
            }
        }
    }
}
