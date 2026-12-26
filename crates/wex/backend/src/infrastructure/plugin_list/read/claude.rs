//! Reading the plugins of Claude Code.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::Value;

use super::super::asked::{id_in_skills, is_plugin, Allowed, Claudes};
use super::super::market::{as_installed, Told};
use super::super::{ONLY_THE_PROJECTS, THE_PROJECTS, Files, Listed, State, Waits, Why};
use super::{if_on, market, named, Entry, Fate, For, Found, Of, Reading, Stands, MOST};
use crate::infrastructure::mcp_project_servers::TrustInClaude;
use crate::infrastructure::mcp_list::{Place, Provider};
use crate::infrastructure::mcp_project_servers::{folders_of_the_repository, real_dir};
use kael_shared::infrastructure::project_folders::in_main_repository;

const NEW_HERE: &str = "Claude Code uses it only in a folder that you trust there. Run claude here once and say so";

/// Why Claude Code leaves out a plugin among the project's skills.
fn untrusted(trust: &TrustInClaude) -> Option<String> {
    match trust {
        TrustInClaude::Yes => None,
        TrustInClaude::No => Some(NEW_HERE.into()),
        TrustInClaude::OnlyAround(asked) => {
            let asked = Value::from(asked.to_string_lossy());
            Some(format!("Claude Code uses it only where you trust {asked} itself, and doesn't ask that here, because you trusted a folder around it. Set \"hasTrustDialogAccepted\" to true for {asked} under \"projects\" in its .claude.json"))
        }
    }
}

const TAKEN: &str = "Claude Code has another plugin on with the same name, and takes that one";
const NO_MARKET: &str = "Claude Code doesn't know the marketplace that it came from, so it loads nothing of it";
const NO_LIST: &str = "Claude Code can't read the marketplace that it came from, so it loads nothing of it";
const OUTSIDE: &str = "its marketplace names a folder outside of itself, so Claude Code loads nothing of it";
const TWICE: &str = "it is installed twice, and Claude Code takes the other copy";
const ODD_ENTRY: &str = "Claude Code can't read what its marketplace says of it, so it loads nothing of it";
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
/// repository, or, in a worktree, for the main one, which is as near: a yes holds in all of these. They
/// stay in their order, since Claude Code takes the first.
/// FOUND with claude 2.1.358 (2026-12-25).
fn counting<'a>(installs: &'a Value, dir: &Path) -> Vec<&'a Value> {
    let folders: Vec<[Option<PathBuf>; 2]> = folders_of_the_repository(dir).into_iter().map(|folder| [in_main_repository(&folder), Some(folder)]).collect();
    let far = |install: &Value| {
        let project = real_dir(Path::new(install["projectPath"].as_str()?));
        folders.iter().position(|both| both.contains(&Some(project.clone())))
    };
    let (projects, everywhere): (Vec<_>, Vec<_>) = installs.as_array().into_iter().flatten().partition(|install| install["projectPath"].is_string());
    let nearest = projects.into_iter().filter_map(|install| Some((far(install)?, install))).min_by_key(|(far, _)| *far).map(|(_, install)| install);
    installs.as_array().into_iter().flatten().filter(|install| everywhere.contains(install) || nearest == Some(*install)).collect()
}

/// Whether Claude Code refuses this entry of a marketplace, for hooks below a second `hooks` or agents that
/// aren't named by their files. Of a plugin that is installed it then takes the copy, not the folder of the
/// marketplace.
/// FOUND with claude 2.1.358 (2026-12-25).
fn is_refused(entry: &Value) -> bool {
    let each = |value: &Value| value.as_array().cloned().unwrap_or_else(|| vec![value.clone()]);
    each(&entry["hooks"]).iter().any(|hooks| hooks["hooks"].is_object()) || each(&entry["agents"]).iter().filter_map(Value::as_str).any(|agent| !agent.ends_with(".md"))
}

/// How the plugin `id` stands because of those that it needs; `None` when they are all on. `has` are
/// the ids of those that are on and of those that are installed, and `names` their names.
fn by_its_needs(id: &str, needs: &[(String, bool)], has: &[BTreeSet<String>; 2], names: &[BTreeSet<String>; 2]) -> Option<State> {
    const MOST_NAMED: usize = 5;
    let market = market(id).unwrap_or_default();
    let is = |needed: &str, at: usize| has[at].contains(needed) || has[at].contains(&format!("{needed}@{market}")) || market == "skills-dir" && names[at].contains(needed);
    let missing: Vec<&str> = needs.iter().map(|(needed, _)| needed.as_str()).filter(|needed| !is(needed, 0) && !is(needed, 1)).collect();
    if !missing.is_empty() {
        let more = if missing.len() > MOST_NAMED { format!(" and {} more", missing.len() - MOST_NAMED) } else { String::new() };
        return Some(State::Broken(format!("Claude Code loads it only once you have on what it needs: {}{more}", missing[..missing.len().min(MOST_NAMED)].join(", "))));
    }
    (!needs.iter().all(|(needed, has_a_version)| !has_a_version && is(needed, 0))).then_some(State::Installed)
}

impl Reading<'_> {
    /// Claude Code keeps what it installed in one file and what is on in its settings, where
    /// those of the project win once they count. What is on in a marketplace that is a folder of
    /// this computer needs no install.
    pub(super) fn claudes(&mut self, claudes: &Claudes) {
        let (from, end) = (self.from, self.end_of_all);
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
            (State::Off, None) => from.off(Provider::Claude, id, files, end),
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
            let counting = counting(installs, &from.dir);
            let is_everywhere = counting.iter().any(|install| !install["projectPath"].is_string());
            for install in counting {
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
                let twice = match () {
                    () if install["projectPath"].is_string() || !seen[0].0 => TWICE,
                    () if claudes.own.is_some() && claudes.asked.contains(id) => ONLY_THE_PROJECTS,
                    () => THE_PROJECTS,
                };
                let is_another = is_everywhere && install["projectPath"].is_string() && !claudes.asked.contains(id);
                let was_given = |given_for| from.yeses.was_given(given_for, Provider::Claude, id);
                let is_the_projects = was_given(For::ThisProject) || was_given(For::Everywhere) && (claudes.turned_on.contains(id) || install["scope"] == "project");
                self.add(found, false, |files| match from_a_market(match (is_another, stands(id, false)) {
                    (true, State::On) if !is_second && is_the_projects => from.of_two(Provider::Claude, id, files, end),
                    (true, on) => on.into(),
                    (_, on) => in_claude(id, on, files),
                }, claudes.allowed, fate) {
                    Stands { state: State::On | State::NeedsYes(_), .. } if is_second => State::Unused(twice.into()).into(),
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
            let first = if self.markets.entry(id) == Told::NoMarket { "add its marketplace in Claude Code, and then " } else { "" };
            self.add(found, false, |files| match fate {
                _ if is_here => from_a_market(from.stands(Provider::Claude, id, None, files, State::On, end), claudes.allowed, fate),
                _ if from.yeses.was_given(For::Everywhere, Provider::Claude, id) => {
                    let state = if let Fate::LoadsNothing(why) = fate { State::Broken(why.into()) } else { State::NeedsYes(format!("its files aren't here, and Claude Code would run them as soon as it has them, so it stays off. To get them first, {first}run: claude plugin install {id}")) };
                    Stands { state, waits: Some(Waits { why: Why::Away, yes: None }), given: None }
                }
                Fate::LoadsNothing(why) => State::Broken(why.into()).into(),
                _ => State::Broken(NOT_FETCHED.into()).into(),
            });
        }
        let taken = self.on_in_claude();
        for folder in self.folders(&home.join("skills")).unwrap_or_default().into_iter().filter(|folder| is_plugin(folder)) {
            let Some(manifest) = self.manifest(&folder, Provider::Claude) else { break };
            let name = manifest.name_in(&folder);
            let id = format!("{name}@skills-dir");
            let on = match stands(&id, !manifest.starts_off) {
                State::On if !manifest.is_unsure && taken.contains(&name) => State::Unused(TAKEN.into()),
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
        let (from, end) = (self.from, self.end_of_all);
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

    /// Claude Code leaves out those among the project's skills where the person hasn't trusted the folder.
    pub(super) fn leave_out_where_new(&mut self) {
        let Some(why) = untrusted(&self.from.trust_in_claude) else { return };
        let of_the_project = self.read.plugins.iter_mut().filter(|listed| listed.place == Place::Project).flat_map(|listed| &mut listed.held);
        for held in of_the_project.filter(|held| held.provider == Provider::Claude && held.id.ends_with("@skills-dir") && held.state == State::On) {
            held.state = State::Unused(why.clone());
        }
    }

    /// Claude Code loads a plugin only with the ones on that it needs, and those need others in turn.
    /// One among the skills has no marketplace: a bare name is that of a plugin of any. Whether a
    /// version is the wanted one, Kael doesn't check.
    /// FOUND with claude 2.1.358 (2026-12-25).
    /// <https://code.claude.com/docs/en/plugins/dependencies.md>
    pub(super) fn leave_out_the_needy(&mut self) {
        let needs = std::mem::take(&mut self.needs);
        loop {
            let claudes = || self.read.plugins.iter().filter_map(|listed| listed.by(Provider::Claude));
            let ids = |wanted: State| claudes().filter(|held| held.state == wanted).map(|held| held.id.clone()).collect::<BTreeSet<String>>();
            let has = [ids(State::On), ids(State::Installed)];
            let names = has.each_ref().map(|ids| ids.iter().map(|id| named(id).0.to_string()).collect::<BTreeSet<String>>());
            let mut changed = false;
            for (id, needs) in needs.iter().filter(|(id, _)| has.iter().any(|ids| ids.contains(id))) {
                let is_late = Instant::now() >= self.end_of_all && !self.has_time();
                let state = if is_late { Some(State::Installed) } else { by_its_needs(id, needs, &has, &names) };
                let its = self.read.plugins.iter_mut().flat_map(|listed| &mut listed.held).filter(|held| held.provider == Provider::Claude && held.id == *id);
                let its = its.filter(|held| state.as_ref().is_some_and(|state| held.state != *state) && matches!(held.state, State::On | State::Installed));
                for (held, state) in its.zip(std::iter::repeat(state.clone().unwrap_or(State::Installed))) {
                    (held.state, changed) = (state, !is_late);
                }
            }
            if !changed {
                return;
            }
        }
    }

    /// `found`, installed as `install` says, with what its marketplace says of it, in the folder
    /// that Claude Code loads it from.
    fn with_its_entry(&mut self, mut found: Found, install: &Value) -> (Found, Fate) {
        let told = self.markets.entry(&found.id);
        found.is_from_here = found.from.as_deref().filter(|market| self.markets.is_here(market)).and_then(|market| self.markets.root(market)).is_some_and(|root| !self.from.is_in_the_project(&root));
        let is_named = found.from.as_ref().is_some_and(|market| self.named_markets.contains(market));
        let (entry, fate) = match told {
            Told::Entry(Entry { in_place: Some(_), whole }) if is_refused(&whole) => match install.is_null() {
                true => (None, Fate::LoadsNothing(ODD_ENTRY)),
                false => (Some(Entry { in_place: None, whole }), Fate::Unsure),
            },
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
            let names = self.markets.renamed(&found.id).unwrap_or_default();
            let now = names.last().map(|id| named(id).0);
            found.manifest = self.manifest(folder, found.provider).map(|manifest| match &entry {
                _ if matches!(fate, Fate::LoadsNothing(_)) => manifest,
                None if now.is_some() => manifest.without_its_entry(now),
                entry => manifest.with(entry.as_ref()),
            });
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

#[cfg(test)]
mod tests {
    use super::super::super::asked::Sources;
    use super::super::super::market::Markets;
    use super::super::{Held, Read, PATIENCE, PATIENCE_FOR_ALL};
    use super::*;

    #[test]
    fn a_plugin_with_needs_is_not_called_on_when_there_is_no_time_to_look_at_them() {
        let listed = |name: &str| {
            let held = Held { provider: Provider::Claude, state: State::On, id: format!("{name}@skills-dir"), version: String::new(), from: None, files: None, without: Vec::new(), through_claude: false, is_from_here: false, waits: None, given: None };
            Listed { name: name.into(), place: Place::Everywhere, description: String::new(), held: vec![held], pack: None }
        };
        let states = |end: Instant| {
            let from = Sources::default();
            let read = Read { plugins: vec![listed("base"), listed("top")], ..Read::default() };
            let mut reading = Reading { from: &from, read, end, end_of_all: end + PATIENCE_FOR_ALL, markets: Markets::default(), named_markets: Vec::new(), needs: vec![("top@skills-dir".into(), vec![("base".into(), false)])] };
            reading.leave_out_the_needy();
            (reading.read.plugins.iter().map(|listed| listed.held[0].state.clone()).collect::<Vec<_>>(), reading.read.unread.len())
        };
        assert_eq!(states(Instant::now() + PATIENCE), (vec![State::On, State::On], 0));
        assert_eq!(states(Instant::now() - PATIENCE_FOR_ALL), (vec![State::On, State::Installed], 1));
    }

    #[test]
    fn the_time_to_look_at_all_of_a_plugin_is_not_taken_from_the_next_ones() {
        let from = Sources::default();
        let now = Instant::now();
        let mut reading = Reading { from: &from, read: Read::default(), end: now + PATIENCE, end_of_all: now + PATIENCE_FOR_ALL, markets: Markets::default(), named_markets: Vec::new(), needs: Vec::new() };
        let found = Found { provider: Provider::Claude, place: Place::Everywhere, id: "big@m".into(), folder: None, version: String::new(), from: None, manifest: None, is_closed: false, is_from_here: false };
        reading.add(found, false, |_| {
            std::thread::sleep(PATIENCE + PATIENCE / 5);
            State::Off.into()
        });
        assert!(reading.has_time() && reading.end <= reading.end_of_all);
    }
}
