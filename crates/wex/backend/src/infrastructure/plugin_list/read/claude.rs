//! Reading the plugins of Claude Code.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::super::asked::{id_in_skills, is_plugin, Allowed, Claudes};
use super::super::market::{as_installed, Told};
use super::super::{Files, Listed, State, Waits};
use super::{if_on, market, named, Entry, Fate, Found, Held, Of, Reading, Stands, MOST};
use crate::infrastructure::mcp_list::{Place, Provider};
use crate::infrastructure::mcp_project_servers::{folders_of_the_repository, real_dir};
use kael_shared::infrastructure::project_folders::in_main_repository;

const TAKEN: &str = "Claude Code has another plugin on with the same name, and takes that one";
const NO_MARKET: &str = "Claude Code doesn't know the marketplace that it came from, so it loads nothing of it";
const NO_LIST: &str = "Claude Code can't read the marketplace that it came from, so it loads nothing of it";
const OUTSIDE: &str = "its marketplace names a folder outside of itself, so Claude Code loads nothing of it";
const TWICE: &str = "it is installed twice, and Claude Code takes the other copy";
const NOT_LISTED: &str = "its marketplace no longer has it, so Claude Code loads nothing of it";
const NO_MARKETS: &str = "your organization allows no plugin marketplace in Claude Code";
const SOME_MARKETS: &str = "Your organization limits which plugin marketplaces Claude Code takes. Kael doesn't check that, so a plugin that is installed may be off there";
const NOT_FETCHED: &str = "it is on, but its files aren't here: Claude Code gets them when it starts, or install it again";

/// How one from a marketplace stands, given what Claude Code makes of it. Where it loads nothing of
/// it, it takes no yes: nobody can tell what else its marketplace says of it.
fn from_a_market(stands: Stands, allowed: Allowed, fate: Fate) -> Stands {
    let fate = if allowed == Allowed::None { Fate::LoadsNothing(NO_MARKETS) } else { fate };
    match (&stands.state, fate) {
        (State::On | State::NeedsYes(_) | State::Off, Fate::LoadsNothing(why)) => {
            let state = if stands.state == State::Off { State::Off } else { State::Broken(why.into()) };
            Stands { state, waits: stands.waits.map(|waits| Waits { yes: None, ..waits }), given: stands.given }
        }
        (State::On, _) if allowed == Allowed::Some || fate == Fate::Unsure => Stands { state: State::Installed, ..stands },
        _ => stands,
    }
}

/// Those of the `installs` of a plugin that count in `dir`: the ones for every project, and the
/// nearest of those for one. That is an install for the folder, for one above it in its
/// repository, or, in a worktree, for the main one: a yes holds in all of these. They stay in their
/// order, since Claude Code takes the first.
/// FOUND with claude 2.1.358 (2026-12-25).
fn counting<'a>(installs: &'a Value, dir: &Path) -> Vec<&'a Value> {
    let above = folders_of_the_repository(dir);
    let main: Vec<PathBuf> = above.iter().filter_map(|folder| in_main_repository(folder)).collect();
    let folders: Vec<PathBuf> = above.into_iter().chain(main).collect();
    let far = |install: &Value| {
        let project = real_dir(Path::new(install["projectPath"].as_str()?));
        folders.iter().position(|folder| *folder == project)
    };
    let (projects, everywhere): (Vec<_>, Vec<_>) = installs.as_array().into_iter().flatten().partition(|install| install["projectPath"].is_string());
    let nearest = projects.into_iter().filter_map(|install| Some((far(install)?, install))).min_by_key(|(far, _)| *far).map(|(_, install)| install);
    installs.as_array().into_iter().flatten().filter(|install| everywhere.contains(install) || nearest == Some(*install)).collect()
}

impl Reading<'_> {
    /// Claude Code keeps what it installed in one file and what is on in its settings, where
    /// those of the project win once they count. What is on in a marketplace that is a folder of
    /// this computer needs no install.
    pub(super) fn claudes(&mut self, claudes: &Claudes) {
        let (from, end) = (self.from, self.end_of_all());
        let (Some(home), Some(plugins)) = (&from.claude, from.plugins_of_claude()) else { return };
        for (file, why) in &claudes.unread {
            self.note_file(file, why);
        }
        let stands = |id: &str, else_on: bool| match claudes.on.get(id) {
            None if claudes.own.is_none() => State::Installed,
            on => if_on(on.copied().unwrap_or(else_on)),
        };
        let of_project = |id: &str| claudes.asked.contains(id).then(|| if claudes.turned_off.contains(id) { Of::TurnedOff } else { Of::NotTheirs });
        let in_claude = |id: &str, on: State, files: Option<&mut Files>| match (on, of_project(id)) {
            (State::Off, None) => State::Off.into(),
            (_, Some(of)) => from.stands(Provider::Claude, id, Some(of), files, State::On, end),
            (on, None) => from.stands(Provider::Claude, id, None, files, on, end),
        };
        if claudes.allowed == Allowed::Some {
            self.read.left_out.push(SOME_MARKETS.into());
        }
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
                let (mut found, fate) = self.with_its_entry(Found {
                    provider: Provider::Claude,
                    place: if install["projectPath"].is_string() { Place::Project } else { Place::Everywhere },
                    id: id.clone(),
                    folder: install["installPath"].as_str().map(PathBuf::from),
                    version: install["version"].as_str().unwrap_or_default().into(),
                    from: market(id),
                    manifest: None,
                    is_closed: false,
                    is_from_here: false,
                }, install);
                found.is_from_here &= !claudes.asked.contains(id);
                let is_second = seen.len() > 1;
                self.add(found, false, |files| match from_a_market(in_claude(id, stands(id, false), files), claudes.allowed, fate) {
                    Stands { state: State::On, .. } if is_second => State::Unused(TWICE.into()).into(),
                    stands => stands,
                });
            }
        }
        for id in claudes.on.iter().filter(|(id, on)| **on && !claudes.asked.contains(*id)).map(|(id, _)| id) {
            let has_a_market = market(id).is_some_and(|market| !["skills-dir", "inline", "synced"].contains(&market.as_str()));
            if !has_a_market || self.has_in_claude(id) {
                continue;
            }
            let (found, fate) = self.with_its_entry(Found { provider: Provider::Claude, place: Place::Everywhere, id: id.clone(), folder: None, version: String::new(), from: market(id), manifest: None, is_closed: false, is_from_here: false }, &Value::Null);
            let is_here = found.folder.is_some();
            if !is_here && !is_known {
                continue;
            }
            self.add(found, false, |files| if is_here { from_a_market(from.stands(Provider::Claude, id, None, files, State::On, end), claudes.allowed, fate) } else { State::Broken(if let Fate::LoadsNothing(why) = fate { why } else { NOT_FETCHED }.into()).into() });
        }
        let taken = self.on_in_claude();
        for folder in self.folders(&home.join("skills")).unwrap_or_default().into_iter().filter(|folder| is_plugin(folder)) {
            let Some(manifest) = self.manifest(&folder, Provider::Claude) else { break };
            let name = manifest.name_in(&folder);
            let id = format!("{name}@skills-dir");
            let on = match stands(&id, !manifest.starts_off) {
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
        let (from, end) = (self.from, self.end_of_all());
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
            self.add(found, false, |files| from.stands(Provider::Claude, &id, Some(of), files, State::On, end));
        }
        for id in claudes.asked.iter().filter(|id| !self.has_in_claude(id)).cloned().collect::<Vec<_>>() {
            let (mut found, fate) = self.with_its_entry(Found { provider: Provider::Claude, place: Place::Project, id: id.clone(), folder: None, version: String::new(), from: market(&id), manifest: None, is_closed: false, is_from_here: false }, &Value::Null);
            found.is_from_here = false;
            let of = if claudes.turned_off.contains(&id) { Of::TurnedOff } else { Of::NotTheirs };
            if of == Of::TurnedOff && found.folder.is_none() {
                continue;
            }
            self.add(found, false, |files| from_a_market(from.stands(Provider::Claude, &id, Some(of), files, State::On, end), claudes.allowed, fate));
        }
    }

    /// Claude Code loads a plugin only with the ones on that it needs, and those need others in turn.
    /// One among the skills has no marketplace: a bare name is that of a plugin of any. Whether a
    /// version is the wanted one, Kael doesn't check.
    /// FOUND with claude 2.1.358 (2026-12-25).
    /// <https://code.claude.com/docs/en/plugins/dependencies.md>
    pub(super) fn leave_out_the_needy(&mut self) {
        let needs = std::mem::take(&mut self.needs);
        while needs.iter().any(|(id, needs)| self.stands_by_its_needs(id, needs)) {}
    }

    /// Whether the plugin `id` stands in another way now, since it `needs` those.
    fn stands_by_its_needs(&mut self, id: &str, needs: &[(String, bool)]) -> bool {
        let market = market(id).unwrap_or_default();
        let claudes = || self.read.plugins.iter().filter_map(|listed| listed.by(Provider::Claude));
        let is = |needed: &str, wanted: State| claudes().any(|held| held.state == wanted && (held.id == needed || held.id == format!("{needed}@{market}") || market == "skills-dir" && named(&held.id).0 == needed));
        let missing: Vec<&str> = needs.iter().map(|(needed, _)| needed.as_str()).filter(|needed| !is(needed, State::On) && !is(needed, State::Installed)).collect();
        let is_sure = needs.iter().all(|(needed, has_a_version)| !has_a_version && is(needed, State::On));
        let state = match missing.as_slice() {
            [] if is_sure => return false,
            [] => State::Installed,
            missing => State::Broken(format!("Claude Code loads it only once you have on what it needs: {}", missing.join(", "))),
        };
        let its = self.read.plugins.iter_mut().flat_map(|listed| &mut listed.held).filter(|held| held.provider == Provider::Claude && held.id == id);
        let its: Vec<&mut Held> = its.filter(|held| held.state != state && matches!(held.state, State::On | State::Installed)).collect();
        let changed = !its.is_empty();
        its.into_iter().for_each(|held| held.state = state.clone());
        changed
    }

    /// `found`, installed as `install` says, with what its marketplace says of it, in the folder
    /// that Claude Code loads it from.
    fn with_its_entry(&mut self, mut found: Found, install: &Value) -> (Found, Fate) {
        let told = self.markets.entry(&found.id);
        found.is_from_here = found.from.as_deref().filter(|market| self.markets.is_here(market)).and_then(|market| self.markets.root(market)).is_some_and(|root| !self.from.is_in_the_project(&root));
        let is_named = found.from.as_ref().is_some_and(|market| self.named_markets.contains(market));
        let (entry, fate) = match told {
            Told::Entry(entry) => (Some(entry), Fate::Loads),
            Told::NoMarket if !is_named => (None, Fate::LoadsNothing(NO_MARKET)),
            Told::NoList => (None, Fate::LoadsNothing(NO_LIST)),
            Told::Outside => (None, Fate::LoadsNothing(OUTSIDE)),
            Told::NotListed => (None, Fate::LoadsNothing(NOT_LISTED)),
            Told::NoMarket | Told::Unknown => (None, Fate::Unsure),
        };
        let entry = entry.map(|Entry { whole, in_place }| match in_place {
            Some(folder) => {
                (found.folder, found.version) = (Some(folder), String::new());
                whole
            }
            None => as_installed(whole, install, found.folder.as_deref()),
        });
        if let Some(folder) = found.folder.as_deref().filter(|folder| folder.is_dir()) {
            found.manifest = self.manifest(folder, found.provider).map(|manifest| if matches!(fate, Fate::LoadsNothing(_)) { manifest } else { manifest.with(entry.as_ref()) });
        }
        (found, fate)
    }
}

/// How many plugins Claude Code has from the person's account at claude.ai.
/// <https://code.claude.com/docs/en/plugins/loading.md>
fn plugins_of_claude_ai(home: &Path) -> usize {
    let folders = std::fs::read_dir(home.join("plugins/synced")).into_iter().flatten().flatten();
    folders.filter(|entry| entry.path().is_dir() && !entry.file_name().to_string_lossy().starts_with('.')).take(MOST).count()
}
