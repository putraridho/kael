//! Reading the plugins of Claude Code.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::super::asked::{id_in_skills, is_plugin, Claudes};
use super::super::{Files, Listed, State};
use super::{if_on, market, named, Entry, Found, Of, Reading, MOST};
use crate::infrastructure::mcp_list::{Place, Provider};
use crate::infrastructure::mcp_project_servers::{folders_of_the_repository, real_dir};
use kael_shared::infrastructure::project_folders::in_main_repository;

const TAKEN: &str = "Claude Code has another plugin on with the same name, and takes that one";
const NO_MANIFEST: &str = "Claude Code leaves out a plugin among your skills whose plugin.json has no name, or a version that is no text";
const NOT_FETCHED: &str = "it is on, but its files aren't here: Claude Code gets them when it starts, or install it again";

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
    /// those of the project win once they count. What is on in a marketplace that is a folder of
    /// this computer needs no install.
    pub(super) fn claudes(&mut self, claudes: &Claudes) {
        let from = self.from;
        let (Some(home), Some(plugins)) = (&from.claude, from.plugins_of_claude()) else { return };
        for (file, why) in &claudes.unread {
            self.note_file(file, why);
        }
        let stands = |id: &str, else_on: bool| match claudes.on.get(id) {
            None if claudes.own.is_none() => State::Installed,
            on => if_on(on.copied().unwrap_or(else_on)),
        };
        let of_project = |id: &str| claudes.asked.contains(id).then(|| if claudes.turned_off.contains(id) { Of::TurnedOff } else { Of::NotTheirs });
        let in_claude = |id: &str, on: State, files: Option<&Files>| match (on, of_project(id)) {
            (State::Off, None) => State::Off.into(),
            (_, Some(of)) => from.stands(Provider::Claude, id, Some(of), files, State::On),
            (on, None) => from.stands(Provider::Claude, id, None, files, on),
        };
        let readable = self.readable(&plugins.join("installed_plugins.json"), true);
        let (is_known, list) = (readable.is_some(), readable.unwrap_or_default());
        for (id, installs) in list["plugins"].as_object().into_iter().flatten() {
            let mut seen: Vec<(bool, &Value)> = Vec::new();
            for install in counting(installs, &from.dir) {
                let which = (install["projectPath"].is_string(), &install["installPath"]);
                if seen.contains(&which) {
                    continue;
                }
                seen.push(which);
                let found = self.with_its_entry(Found {
                    provider: Provider::Claude,
                    place: if install["projectPath"].is_string() { Place::Project } else { Place::Everywhere },
                    id: id.clone(),
                    folder: install["installPath"].as_str().map(PathBuf::from),
                    version: install["version"].as_str().unwrap_or_default().into(),
                    from: market(id),
                    manifest: None,
                    is_closed: false,
                    is_from_here: false,
                });
                self.add(found, false, |files| in_claude(id, stands(id, false), files));
            }
        }
        for id in claudes.on.iter().filter(|(id, on)| **on && !claudes.asked.contains(*id)).map(|(id, _)| id) {
            let has_a_market = market(id).is_some_and(|market| !["skills-dir", "inline", "synced"].contains(&market.as_str()));
            if !has_a_market || self.has_in_claude(id) {
                continue;
            }
            let found = self.with_its_entry(Found { provider: Provider::Claude, place: Place::Everywhere, id: id.clone(), folder: None, version: String::new(), from: market(id), manifest: None, is_closed: false, is_from_here: false });
            let is_here = found.folder.is_some();
            if !is_here && !is_known {
                continue;
            }
            self.add(found, false, |files| if is_here { from.stands(Provider::Claude, id, None, files, State::On) } else { State::Broken(NOT_FETCHED.into()).into() });
        }
        let taken = self.on_in_claude();
        for folder in self.folders(&home.join("skills")).unwrap_or_default().into_iter().filter(|folder| is_plugin(folder)) {
            let Some(manifest) = self.manifest(&folder, Provider::Claude) else { break };
            let name = manifest.name_in(&folder);
            let id = format!("{name}@skills-dir");
            let on = match stands(&id, !manifest.starts_off) {
                State::On if manifest.is_left_out_of_skills() => State::Broken(NO_MANIFEST.into()),
                State::On if !manifest.is_surely_claudes() => State::Installed,
                State::On if taken.contains(&name) => State::Unused(TAKEN.into()),
                on => on,
            };
            self.add(Found::at(Provider::Claude, Place::Everywhere, id.clone(), folder, manifest), false, |files| in_claude(&id, on, files));
        }
        let synced = plugins_of_claude_ai(home);
        if synced > 0 {
            self.read.left_out.push(format!("{synced} of your plugins from claude.ai {} not in this list. See {} in Claude Code: /plugin", if synced == 1 { "is" } else { "are" }, if synced == 1 { "it" } else { "them" }));
        }
    }

    fn has_in_claude(&self, id: &str) -> bool {
        self.read.plugins.iter().filter_map(|listed| listed.by(Provider::Claude)).any(|held| held.id == id)
    }

    /// The names of the plugins that Claude Code has on: an installed one goes before one among
    /// the skills, and the person's before the project's.
    /// <https://code.claude.com/docs/en/plugins/loading.md>
    fn on_in_claude(&self) -> Vec<String> {
        let is_on = |listed: &&Listed| listed.by(Provider::Claude).is_some_and(|held| held.state == State::On);
        self.read.plugins.iter().filter(is_on).map(|listed| listed.name.clone()).collect()
    }

    /// What the project turns on for Claude Code, or brings among its skills, and the person
    /// doesn't have.
    pub(super) fn claudes_of_the_project(&mut self, claudes: &Claudes) {
        let from = self.from;
        let taken = self.on_in_claude();
        for folder in from.skills_of_the_project().and_then(|skills| self.folders(&skills)).unwrap_or_default().into_iter().filter(|folder| is_plugin(folder)) {
            let Some(manifest) = self.manifest(&folder, Provider::Claude) else { break };
            let Some(id) = id_in_skills(&manifest, &folder) else {
                self.note_file(&folder, &format!("{} can't be read", folder.display()));
                continue;
            };
            let found = Found::at(Provider::Claude, Place::Project, id.clone(), folder, manifest);
            if taken.iter().any(|name| *name == named(&id).0) {
                self.add(found, false, |_| State::Unused(TAKEN.into()).into());
                continue;
            }
            if !claudes.asked.contains(&id) {
                continue;
            }
            let of = match claudes.own.as_ref().is_some_and(|own| own.contains_key(&id)) {
                _ if claudes.turned_off.contains(&id) => Of::TurnedOff,
                false if found.manifest.as_ref().is_some_and(|manifest| manifest.starts_off) => Of::StartsOff,
                _ => Of::NotTheirs,
            };
            self.add(found, false, |files| from.stands(Provider::Claude, &id, Some(of), files, State::On));
        }
        for id in claudes.asked.iter().filter(|id| !self.has_in_claude(id)).cloned().collect::<Vec<_>>() {
            let found = self.with_its_entry(Found { provider: Provider::Claude, place: Place::Project, id: id.clone(), folder: None, version: String::new(), from: market(&id), manifest: None, is_closed: false, is_from_here: false });
            let of = if claudes.turned_off.contains(&id) { Of::TurnedOff } else { Of::NotTheirs };
            if of == Of::TurnedOff && found.folder.is_none() {
                continue;
            }
            self.add(found, false, |files| from.stands(Provider::Claude, &id, Some(of), files, State::On));
        }
    }

    /// Claude Code loads a plugin only with the ones on that it needs.
    /// <https://code.claude.com/docs/en/plugins/dependencies.md>
    pub(super) fn leave_out_the_needy(&mut self) {
        for (id, needs) in std::mem::take(&mut self.needs) {
            let on: Vec<String> = self.read.plugins.iter().filter_map(|listed| listed.by(Provider::Claude)).filter(|held| held.state == State::On).map(|held| held.id.clone()).collect();
            let market = market(&id).unwrap_or_default();
            let missing: Vec<&str> = needs.iter().filter(|needed| !on.iter().any(|on| on == *needed || *on == format!("{needed}@{market}"))).map(String::as_str).collect();
            let its = self.read.plugins.iter_mut().flat_map(|listed| &mut listed.held).filter(|held| held.provider == Provider::Claude && held.id == id && held.state == State::On);
            if !missing.is_empty() {
                its.for_each(|held| held.state = State::Broken(format!("Claude Code loads it only once you have on what it needs: {}", missing.join(", "))));
            }
        }
    }

    /// `found` with what its marketplace says of it, in the folder that Claude Code loads it from.
    fn with_its_entry(&mut self, mut found: Found) -> Found {
        let entry = self.markets.entry(&found.id);
        found.is_from_here = found.from.as_deref().is_some_and(|market| self.markets.is_here(market));
        if let Some(Entry { in_place: Some(folder), .. }) = &entry {
            (found.folder, found.version) = (Some(folder.clone()), String::new());
        }
        if let Some(folder) = found.folder.as_deref().filter(|folder| folder.is_dir()) {
            found.manifest = self.manifest(folder, found.provider).map(|manifest| manifest.with(entry.as_ref().map(|entry| &entry.whole)));
        }
        found
    }
}

/// How many plugins Claude Code has from the person's account at claude.ai.
/// <https://code.claude.com/docs/en/plugins/loading.md>
fn plugins_of_claude_ai(home: &Path) -> usize {
    let folders = std::fs::read_dir(home.join("plugins/synced")).into_iter().flatten().flatten();
    folders.filter(|entry| entry.path().is_dir() && !entry.file_name().to_string_lossy().starts_with('.')).take(MOST).count()
}
