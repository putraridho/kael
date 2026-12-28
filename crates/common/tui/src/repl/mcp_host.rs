//! The person's MCP servers as `/mcp` shows and changes them, apart from the conversation: the
//! list asks for them while it has the terminal.

use std::path::{Path, PathBuf};

use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::mcp_change::{self, Failure, Stop, Takers};
use kael_backend::infrastructure::mcp_health_check::{self, Checks};
use kael_backend::infrastructure::mcp_list::{self, shown_file, Held, Listed, Place, Provider, Read};
use kael_backend::infrastructure::mcp_project_servers::{self, ProjectServers};

use crate::tty::terminal_guard as terminal;
use crate::views::mcp_picker::session::Servers;
use crate::views::mcp_picker::{in_a_row, AndThen, Around, Change, Said};
use crate::views::project_servers;

/// Where the servers are looked for.
pub(super) struct McpHost {
    pub dir: PathBuf,
    pub extra_dirs: Vec<PathBuf>,
    pub home: Option<PathBuf>,
    pub orchestrate: bool,
}

/// Whether the person has the provider's command.
pub(super) fn installed(provider: Provider) -> bool {
    let (variable, command) = provider.command();
    kael_providers::infrastructure::probe_host::installed_for_real(&kael_shared::infrastructure::env_file::lookup(variable).unwrap_or_else(|| command.into()))
}

/// What there is to say of the whole list.
pub(super) fn notes(read: &Read, project: &ProjectServers) -> Vec<String> {
    let waiting = project_servers::notices(project, "/mcp approve");
    waiting.into_iter().chain(read.unread.iter().map(|why| format!("{why}, so its servers are missing here"))).chain(read.untold.iter().map(|why| visible(why))).collect()
}

/// Take the servers of Claude's plugins from Grok, which loads those too: where the person doesn't have Grok,
/// `/plugins` doesn't show them there either.
fn leave_to_claude(servers: &mut [Listed]) {
    let of_claudes = servers.iter_mut().filter(|listed| listed.brought.is_some() && listed.by(Provider::Claude).is_some());
    of_claudes.for_each(|listed| listed.held.retain(|held| held.provider != Provider::Grok));
}

impl McpHost {
    pub fn project(&self) -> ProjectServers {
        mcp_project_servers::read(&self.dir, &self.extra_dirs)
    }

    /// Every server of every provider.
    pub fn read(&self, project: &ProjectServers) -> Read {
        let mut read = mcp_list::read(&self.dir, self.home.as_deref(), project, self.orchestrate);
        if !installed(Provider::Grok) {
            leave_to_claude(&mut read.servers);
        }
        read
    }

    pub fn takers(&self) -> Takers {
        Takers { dir: self.dir.clone(), installed: Provider::ALL.into_iter().filter(|provider| installed(*provider)).collect(), list: self.read(&self.project()).servers }
    }

    fn shown(&self, file: &Path) -> String {
        visible(&shown_file(file, &self.dir, self.home.as_deref()))
    }

    /// `codex (~/.codex/config.toml)`
    pub fn shown_in(&self, held: &Held) -> String {
        held.file.as_deref().map_or_else(|| held.provider.name().into(), |file| format!("{} ({})", held.provider.name(), self.shown(file)))
    }

    fn remove(&self, name: &str, from: &[(Place, Held)], and: AndThen, stop: &Stop) -> Vec<Said> {
        let (mut gone, mut said, shown) = (Vec::new(), Vec::new(), visible(name));
        let several = and == AndThen::TakeThatToo || from.iter().any(|(place, _)| *place != from[0].0);
        let mut now = from.to_vec();
        let mut done: Vec<Held> = Vec::new();
        while !now.is_empty() {
            for (place, held) in &now {
                let file = held.file.as_deref().map(|file| self.shown(file)).unwrap_or_default();
                let from = format!("{} ({file}{})", held.provider.name(), if several { format!(", for {}", in_place(*place)) } else { String::new() });
                match mcp_change::remove(&self.dir, name, held, *place, stop) {
                    Ok(()) => gone.push(from),
                    Err(failure) => said.push(self.not_done("removed from", &from, failure)),
                }
            }
            done.extend(now.into_iter().map(|(_, held)| held));
            now = self.another(name, from, &done);
            if and == AndThen::TakeThatToo {
                now.retain(|(place, held)| can_remove(*place, held, &self.dir));
            }
            if and == AndThen::Tell {
                for (place, held) in now.drain(..) {
                    let file = held.file.as_deref().map(|file| self.shown(file)).unwrap_or_default();
                    said.push(Said { done: false, half: false, text: format!("{} has another {shown}, in {file} for {}, which it takes now: {}", held.provider.name(), in_place(place), if can_remove(place, &held, &self.dir) { "delete that one too, or keep it" } else { "take it out there by hand, or keep it" }) });
                }
            }
        }
        if !gone.is_empty() {
            said.insert(0, Said { done: true, half: false, text: format!("removed {shown} from {}", in_a_row(&gone)) });
        }
        said
    }

    fn not_done(&self, what: &str, provider: &str, failure: Failure) -> Said {
        let text = if failure.changed { format!("{provider}: {}", failure.why) } else { format!("not {what} {provider}: {}", failure.why) };
        let short = |text: String, folder: &Path, short: &str| if folder.parent().is_some() { text.replace(&format!("{}/", folder.display()), short) } else { text };
        let text = short(text, &self.dir, "");
        Said { done: false, half: failure.changed, text: self.home.as_deref().map_or(text.clone(), |home| short(text, home, "~/")) }
    }

    /// What has come to light under this name where those that are `done` stood before it.
    fn another(&self, name: &str, from: &[(Place, Held)], done: &[Held]) -> Vec<(Place, Held)> {
        let list = self.read(&self.project()).servers;
        let was = |place: Place, held: &Held| from.iter().any(|(at, old)| *at == place && old.provider == held.provider) && !done.iter().any(|old| old.provider == held.provider && old.file == held.file);
        list.iter().filter(|listed| listed.name == name).flat_map(|listed| listed.held.iter().filter(|held| was(listed.place, held)).map(|held| (listed.place, held.clone()))).collect()
    }
}

/// Whether Kael can take `held` out of its file.
fn can_remove(place: Place, held: &Held, dir: &Path) -> bool {
    Listed { name: String::new(), place, held: Vec::new(), brought: None }.can_remove(held, dir)
}

fn in_place(place: Place) -> &'static str {
    if place == Place::Project { "this project" } else { "all your projects" }
}

impl Servers for McpHost {
    fn now(&self) -> (Vec<Listed>, Around) {
        let project = self.project();
        let read = self.read(&project);
        let notes = notes(&read, &project);
        let has_one = |provider: Provider| read.servers.iter().any(|listed| listed.by(provider).is_some());
        let installed: Vec<Provider> = Provider::ALL.into_iter().filter(|provider| installed(*provider)).collect();
        let around = Around {
            providers: Provider::ALL.into_iter().filter(|provider| installed.contains(provider) || has_one(*provider)).collect(),
            installed,
            notes,
            dir: self.dir.clone(),
            home: self.home.clone(),
            rows: terminal::rows(),
        };
        (read.servers, around)
    }

    fn check(&self, list: &[Listed]) -> Checks {
        mcp_health_check::check_listed(list, &self.dir)
    }

    fn change(&self, change: &Change, stop: &Stop) -> Vec<Said> {
        mcp_health_check::forget_checks();
        let add = match change {
            Change::Remove { name, from, left, and } => {
                let mut said = self.remove(name, from, *and, stop);
                said.extend(left.iter().map(|held| Said { done: false, half: false, text: format!("still in {}, which Kael can't change: take it out there by hand", self.shown_in(held)) }));
                return said;
            },
            Change::Add(add) => add,
        };
        let (mut to, mut changed, mut not) = (Vec::new(), Vec::new(), Vec::new());
        let mut failed: Vec<(&str, Vec<String>, Failure)> = Vec::new();
        for (provider, result) in add.run(&self.dir, stop) {
            match result {
                Ok(file) => {
                    let there = format!("{} ({})", provider.name(), self.shown(&file));
                    if add.of(provider).is_some() { changed.push(there) } else { to.push(there) }
                    if let Some(repository) = mcp_change::repository_of(&file).filter(|_| add.server.private()) {
                        let whose = match self.shown(&repository) {
                            here if here.is_empty() => "this project's git repository".to_string(),
                            elsewhere => format!("the git repository {elsewhere}"),
                        };
                        not.push(Said { done: false, half: false, text: format!("{} is in {whose}: its key must not be committed", self.shown(&file)) });
                    }
                }
                Err(failure) => {
                    let what = if add.of(provider).is_some() { "changed in" } else { "added to" };
                    match failed.iter_mut().find(|(did, _, same)| *did == what && *same == failure) {
                        Some((_, providers, _)) => providers.push(provider.name().into()),
                        None => failed.push((what, vec![provider.name().into()], failure)),
                    }
                }
            }
        }
        not.extend(failed.into_iter().map(|(what, providers, failure)| self.not_done(what, &in_a_row(&providers), failure)));
        let shared = add.place == Place::Project && !add.server.private();
        let trust = if shared && add.providers.contains(&Provider::Grok) && to.iter().any(|to| to.starts_with("grok")) { ". Grok starts it only in a folder that you trust in Grok" } else { "" };
        let place = if shared { "this project, shared in git" } else { in_place(add.place) };
        let change = (!changed.is_empty()).then(|| {
            Said { done: true, half: false, text: format!("changed {} for {} · {} · in {}", visible(&add.name), in_place(add.place), add.server.spec.about(), in_a_row(&changed)) }
        });
        let done = (!to.is_empty()).then(|| Said { done: true, half: false, text: format!("added {} for {place} · {} · to {}{trust}", add.name, add.server.spec.about(), in_a_row(&to)) });
        change.into_iter().chain(done).chain(not).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_backend::infrastructure::mcp_server::McpHealth;

    #[test]
    fn what_kael_couldnt_read_is_said_with_the_list() {
        let read = Read { unread: vec![kael_backend::infrastructure::mcp_project_servers::Why::of(Path::new("x"), "is not valid JSON")], untold: vec!["Kael can't read all of the plugin a\u{1b}[31mb".into()], ..Read::default() };
        let said = notes(&read, &ProjectServers::default());
        assert_eq!(said[0], "x is not valid JSON, so its servers are missing here");
        assert!(said.len() == 2 && said[1].starts_with("Kael can't read all of the plugin a") && !said[1].contains('\u{1b}'), "{said:?}");
    }

    #[test]
    fn without_grok_only_claude_has_claudes_plugins() {
        let brought = |plugin: &str| Some(mcp_list::Brought { plugin: plugin.into(), server: "maps".into() });
        let held = |provider| Held { provider, file: None, target: "x".into(), remote: false, health: McpHealth::Unknown, values: Vec::new(), hidden: None };
        let listed = |brought, held: Vec<Held>| Listed { name: "maps".into(), place: Place::Plugin, held, brought };
        let mut servers = vec![
            listed(brought("kit"), vec![held(Provider::Claude), held(Provider::Codex), held(Provider::Grok)]),
            listed(brought("own"), vec![held(Provider::Grok)]),
            listed(None, vec![held(Provider::Claude), held(Provider::Grok)]),
        ];
        leave_to_claude(&mut servers);
        let left: Vec<Vec<Provider>> = servers.iter().map(|listed| listed.held.iter().map(|held| held.provider).collect()).collect();
        assert_eq!(left, [vec![Provider::Claude, Provider::Codex], vec![Provider::Grok], vec![Provider::Claude, Provider::Grok]], "what is written for Grok stays");
    }
}
