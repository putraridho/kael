//! `/mcp`: the MCP servers the providers are configured with. Interactive by default (the
//! list of [`crate::views::mcp_picker`]), the plain table with `/mcp list` or without
//! a terminal, `/mcp login <server>` to sign in with the provider's own CLI, and `/mcp add`
//! and `/mcp remove` to change what is configured.

use std::collections::BTreeSet;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use kael_backend::infrastructure::mcp_change::Stop;
use kael_backend::infrastructure::mcp_discovery::McpScope;
use kael_backend::infrastructure::mcp_list::{Held, Listed, Place, Provider, Read};
use kael_backend::infrastructure::mcp_project_servers::{self, CodexRules, Owner, ProjectFile, ProjectServer, ProjectServers};
use kael_backend::infrastructure::mcp_server::McpHealth;
use kael_backend::infrastructure::plugin_hold::{self, News};
use kael_backend::infrastructure::{mcp_health_check, mcp_provider_cli};
use kael_approval::domain::visible_text::visible;
use crate::views::mcp_picker::in_a_row;
use crate::views::mcp_picker::session::{self, Servers, Start};
use crate::views::mcp_picker::{AndThen, Change, Said};
use crate::views::project_servers;
use crate::command::{as_typed, McpAddLine, McpCmd};
use crate::render as uifmt;
use crate::render::look::Look;
use crate::repl::mcp_host::{installed, notes, McpHost};
use crate::repl::plugin_host;
use crate::repl::session::Repl;

/// The project's servers as the person knows them, each as [`ProjectServer::version`] has it.
#[derive(Debug, Clone, Default, PartialEq)]
pub(in crate::repl) struct ProjectServersSeen {
    /// Named in a notice as waiting, or the reason given why a file stays out.
    told: BTreeSet<String>,
    /// Shown with what they run, or with what the rules say.
    pub(super) shown: BTreeSet<String>,
}

impl ProjectServersSeen {
    /// Take in what changed on a `copy` that began with `before`: another copy can have changed the rest
    /// meanwhile.
    pub(super) fn take_in(&mut self, before: &Self, copy: Self) {
        for (its, was, now) in [(&mut self.told, &before.told, copy.told), (&mut self.shown, &before.shown, copy.shown)] {
            its.retain(|one| now.contains(one) || !was.contains(one));
            its.extend(now.into_iter().filter(|one| !was.contains(one)));
        }
    }
}

/// What a notice says of `project`, as something to compare: a server that waits, with what it
/// runs, a file of rules that waits, and a reason why something is left out; and the plugins.
fn worth_telling(project: &ProjectServers, plugins: &[(News, String)]) -> BTreeSet<String> {
    let plugins = plugins.iter().map(plugin_key);
    project.waiting().map(ProjectServer::version).chain(project.waiting_rules().map(CodexRules::version)).chain(project.kept_out.values().map(project_servers::left_out)).chain(plugins).collect()
}

fn plugin_key((news, name): &(News, String)) -> String {
    format!("{news:?}\t{name}")
}

/// Why `/mcp approve <name>` has nothing to say yes to.
fn why_none(project: &ProjectServers, name: &str) -> String {
    let shown = visible(name);
    match project.servers.iter().find(|s| s.name == name) {
        Some(ProjectServer { taken_by: Some(Owner::Kael), .. }) => format!("{shown} is never used: Kael has a server of its own with this name"),
        Some(ProjectServer { taken_by: Some(Owner::Person), .. }) => format!("{shown} is not used: you have a server of your own with this name"),
        Some(_) => format!("{shown} already has your yes"),
        None => {
            let names: Vec<String> = project.waiting().map(|s| visible(&s.name)).collect();
            let waiting = if names.is_empty() { String::new() } else { format!(" (waiting: {})", names.join(", ")) };
            format!("no server called {shown} was found in this project{waiting}")
        }
    }
}

/// `server` as the `list` names it: that of a plugin can be typed by its own name, where only one has that.
fn whole_name<'a>(list: &'a [Listed], server: &'a str) -> &'a str {
    let mut of_plugins = list.iter().filter(|listed| listed.brought.as_ref().is_some_and(|brought| brought.server == server)).map(|listed| listed.name.as_str());
    let one = of_plugins.next().filter(|one| of_plugins.all(|other| other == *one));
    one.filter(|_| !list.iter().any(|listed| listed.name == server)).unwrap_or(server)
}

/// What to say of a name that no server of the `list` has, or that those of several plugins have.
fn no_server(list: &[Listed], server: &str) -> String {
    let mut whole: Vec<String> = list.iter().filter(|listed| listed.brought.as_ref().is_some_and(|brought| brought.server == server)).map(|listed| format!("`{}`", visible(&as_typed(&listed.name)))).collect();
    whole.sort();
    whole.dedup();
    match whole.as_slice() {
        [_, _, ..] => format!("More than one plugin has a server called `{}`: say which, {}.", visible(server), whole.join(" or ")),
        _ => format!("Server `{}` is not configured in any provider.", visible(server)),
    }
}

impl Repl {
    /// `/mcp [list | login [<server>] | add … | edit <server> | remove <server> | approve [<server>] | reload]`,
    /// and the plugin that the person wants to see after it.
    pub(super) fn mcp(&mut self, cmd: McpCmd) -> Option<String> {
        match cmd {
            McpCmd::Browse if self.on_a_terminal() => return self.mcp_session(&Start::List),
            McpCmd::Add(None) => return self.mcp_add_form(),
            McpCmd::Edit { server, place } => return self.mcp_edit(&server, place),
            McpCmd::Remove { server, place } => return self.mcp_remove(&server, place.as_deref()),
            McpCmd::Reload => return self.mcp_reload(),
            McpCmd::Browse | McpCmd::List => {
                let project = self.project_servers_now();
                self.mcp_table(&self.mcp_host().read(&project), &project);
            }
            McpCmd::Login { server, provider } => self.mcp_login(&server, provider.as_deref()),
            McpCmd::Add(Some(line)) => self.mcp_add_typed(&line),
            McpCmd::Approve(server) => self.mcp_approve(server.as_deref()),
        }
        None
    }

    fn mcp_table(&mut self, read: &Read, project: &ProjectServers) {
        let table = uifmt::mcp_text(&read.servers, self.out_style(), self.console.width(), std::io::stdout().is_terminal());
        let notes = notes(read, project).into_iter().map(|note| uifmt::notice(uifmt::Notice::NeedsYou, &visible(&note), self.out_style()));
        self.page_out(&std::iter::once(table).chain(notes).collect::<Vec<_>>().join("\n"));
    }

    /// `/mcp reload`: each turn starts its provider afresh, so only the kept health answers
    /// can be stale. Drop them and show the servers as the configs now have them.
    fn mcp_reload(&mut self) -> Option<String> {
        mcp_health_check::forget_checks();
        let project = self.project_servers_now();
        let read = self.mcp_host().read(&project);
        let servers = crate::render::text::plural(read.servers.len(), "server", "servers");
        self.say_dim(&format!("Reloaded {servers}; the next turn connects with this configuration."));
        if self.on_a_terminal() {
            return self.mcp_session(&Start::List);
        }
        self.mcp_table(&read, &project);
        None
    }

    /// The project's servers and what a turn goes without, as the next turn would find them.
    fn project_servers_now(&self) -> ProjectServers {
        self.mcp_host().project()
    }

    /// The project's servers that wait for a yes, and what a provider goes without because of
    /// them, when that is news: at the start, and before a turn once a file changed. The same for
    /// plugins. `at` is where a command is to be typed, when that is not here.
    pub fn project_servers_news(&mut self, at: &str) -> Vec<String> {
        plugin_hold::a_turn_starts();
        let project = self.project_servers_now();
        let mut plugins = self.plugin_news();
        let servers = worth_telling(&project, &[]);
        let now = worth_telling(&project, &plugins);
        let told = std::mem::replace(&mut self.project_servers.told, now);
        plugins.retain(|news| !told.contains(&plugin_key(news)));
        let servers = if servers.is_subset(&told) { Vec::new() } else { project_servers::notices(&project, &format!("{at}/mcp approve")) };
        servers.into_iter().chain(plugin_host::notices(&plugins, at)).collect()
    }

    fn plugin_news(&self) -> Vec<(News, String)> {
        plugin_host::news(self.engine.dir(), &self.mcp_host().extra_dirs)
    }

    /// [`Repl::project_servers_news`] in the conversation.
    pub fn tell_project_servers(&mut self) {
        for notice in self.project_servers_news("") {
            self.console.out(&uifmt::notice(uifmt::Notice::NeedsYou, &notice, self.out_style()));
        }
    }

    /// After a command that settled some: one that was told and still holds needs no second word,
    /// one that comes back later does, and so does what nobody said yet.
    pub(super) fn project_servers_settled(&mut self) {
        let now = worth_telling(&self.project_servers_now(), &self.plugin_news());
        self.project_servers.told.retain(|told| now.contains(told));
        mcp_health_check::forget_checks();
    }

    /// `/mcp approve`: what the project's waiting servers run; with a name, or `all`, the yes to
    /// what was shown. Nothing that was not on the screen as it is now gets one.
    fn mcp_approve(&mut self, wanted: Option<&str>) {
        let lk = Look::new(self.out_style());
        let dir = self.engine.dir().to_path_buf();
        let project = self.project_servers_now();
        let waiting: Vec<&ProjectServer> = project.waiting().collect();
        let left_out: Vec<String> = project.kept_out.values().map(|out| lk.secondary(&project_servers::left_out(out))).collect();
        if waiting.is_empty() && wanted.is_none_or(|w| w == "all") {
            let none = lk.faint("No server of this project waits for your yes.");
            return self.page_out(&[vec![none], left_out].concat().join("\n"));
        }
        let chosen: Vec<&ProjectServer> = waiting.iter().copied().filter(|s| wanted.is_none_or(|w| w == "all" || s.name == w)).collect();
        if chosen.is_empty() {
            let name = wanted.unwrap_or_default();
            let of_a_plugin = self.mcp_listed().into_iter().find(|listed| listed.name == name).and_then(|listed| listed.brought);
            let why = of_a_plugin.map_or_else(|| why_none(&project, name), |brought| format!("{} comes from the plugin {}: see whether that one waits for your yes with /plugins {}", visible(name), visible(&brought.plugin), visible(&as_typed(&brought.plugin))));
            let why = format!("{} {}", lk.alert("✗"), lk.secondary(&why));
            return self.console.out(&[vec![why], left_out].concat().join("\n"));
        }
        let shown = chosen.iter().all(|s| self.project_servers.shown.contains(&s.version()));
        if wanted.is_none() || !shown {
            let rows = chosen.iter().map(|s| format!("  {}", project_servers::described(s, &dir, &lk)));
            let end = match (wanted, chosen.as_slice()) {
                (Some(name), _) => format!("Not on yet: this is what you would say yes to. If you trust it, enter the same line again: /mcp approve {}", visible(name)),
                (None, [one]) => format!("If you trust it, say yes: /mcp approve {}", visible(&one.name)),
                (None, _) => "Say yes to one you trust: /mcp approve <server>, or all".to_string(),
            };
            let page: Vec<String> = rows.chain([lk.faint(&end)]).chain(left_out).collect();
            self.project_servers.shown.extend(chosen.iter().map(|s| s.version()));
            return self.page_out(&page.join("\n"));
        }
        if let Err(e) = mcp_project_servers::approve(&dir, chosen.iter().copied()) {
            return self.console.out(&format!("{} {}", lk.alert("✗"), lk.secondary(&format!("not approved: {e}"))));
        }
        for server in chosen {
            let who = if server.file == ProjectFile::Codex { "Codex" } else { "Claude" };
            self.console.out(&format!("{} {} {}", lk.added("✓"), lk.ink(&format!("approved {}", visible(&server.name))), lk.faint(&format!("· {who} can use it from your next message"))));
        }
        self.project_servers_settled();
    }

    /// `/mcp edit <server> [place]`: the form with what it has now.
    fn mcp_edit(&mut self, server: &str, place: Option<Place>) -> Option<String> {
        let list = self.mcp_listed();
        let server = whole_name(&list, server);
        let host = self.mcp_host();
        let of_it: Vec<&Listed> = list.iter().filter(|listed| listed.name == server && place.is_none_or(|place| listed.place == place)).collect();
        let can = |listed: &&&Listed| listed.held.iter().any(|held| listed.can_remove(held, &host.dir));
        let shown = visible(server);
        let typed = visible(&as_typed(server));
        let why = match of_it.iter().filter(can).collect::<Vec<_>>().as_slice() {
            [one] if self.on_a_terminal() => return self.mcp_session(&Start::Edit(server.to_string(), one.place)),
            [_] => format!("Changing `{shown}` needs a terminal to fill in a form"),
            [_, _, ..] => format!("`{shown}` is there for all your projects and for this one: say which, as in `/mcp edit {typed} project` or `/mcp edit {typed} all`"),
            [] if of_it.is_empty() => {
                let there = list.iter().find(|listed| listed.name == server);
                match (there.is_some(), place) {
                    (true, _) if there.is_some_and(|listed| listed.place == Place::Plugin) => format!("`{shown}` comes from a plugin: see where with /mcp"),
                    (true, Some(Place::Project)) => format!("`{shown}` is not there for this project, only for all your projects"),
                    (true, Some(_)) => format!("`{shown}` is not there for all your projects, only for this one"),
                    _ => no_server(&list, server).trim_end_matches('.').to_string(),
                }
            }
            [] => format!("Kael can't change `{shown}`: see where it comes from with /mcp"),
        };
        self.mcp_changed(&[Said { done: false, half: false, text: why }]);
        None
    }

    /// `/mcp remove <server> [place]`: from the place that was named. Without one it asks first,
    /// and where nobody can be asked it only takes a server out of the one file it is in.
    fn mcp_remove(&mut self, server: &str, place: Option<&str>) -> Option<String> {
        let all = self.mcp_listed();
        let server = whole_name(&all, server);
        let host = self.mcp_host();
        let list: Vec<&Listed> = all.iter().filter(|listed| listed.name == server).collect();
        let removable: Vec<(Place, Held)> = list.iter().flat_map(|listed| listed.held.iter().filter(|held| listed.can_remove(held, &host.dir)).map(|held| (listed.place, held.clone()))).collect();
        let is_in = |(at, held): &&(Place, Held), wanted: &str| match wanted {
            "all" => true,
            "project" => *at == Place::Project,
            provider => held.provider.name() == provider,
        };
        let from: Vec<(Place, Held)> = removable.iter().filter(|held| place.is_none_or(|place| is_in(held, place))).cloned().collect();
        let shown = visible(server);
        let left: Vec<Held> = list.iter().flat_map(|listed| listed.held.iter().filter(|held| held.file.is_some() && !listed.can_remove(held, &host.dir)).map(|held| (listed.place, held.clone()))).filter(|held| place.is_none_or(|place| is_in(&held, place))).map(|(_, held)| held).collect();
        let found: Vec<String> = removable.iter().map(|(_, held)| host.shown_in(held)).collect();
        let why = if list.is_empty() {
            let mut names: Vec<String> = all.iter().filter(|listed| listed.held.iter().any(|held| listed.can_remove(held, &host.dir))).map(|listed| visible(&as_typed(&listed.name))).collect();
            names.sort();
            names.dedup();
            let known = if names.is_empty() { String::new() } else { format!(" These can be removed: {}.", names.join(", ")) };
            format!("{}{known}", no_server(&all, server))
        } else if from.is_empty() && !left.is_empty() {
            format!("`{shown}` is in {}, which Kael can't change: take it out there by hand", in_a_row(&left.iter().map(|held| host.shown_in(held)).collect::<Vec<_>>()))
        } else if removable.is_empty() {
            match list[0].place {
                Place::Plugin => format!("`{shown}` comes from a plugin, which is where you turn it off or delete it: /plugins {}", visible(&as_typed(list[0].brought.as_ref().map_or(server, |brought| &brought.plugin)))),
                Place::ClaudeAi => format!("`{shown}` is a claude.ai connector: remove it in your connector settings on claude.ai"),
                _ => format!("`{shown}` is built in: /agents off turns it off"),
            }
        } else if from.is_empty() {
            let all: Vec<String> = list.iter().flat_map(|listed| &listed.held).map(|held| host.shown_in(held)).collect();
            format!("`{shown}` is not there, only in {}", in_a_row(&all))
        } else if place.is_none() && self.on_a_terminal() {
            return self.mcp_session(&Start::Delete(server.to_string()));
        } else if place.is_none() && from.len() > 1 {
            format!("`{shown}` is in {}: say which, as in `/mcp remove {} {}`, or `all`", in_a_row(&found), visible(&as_typed(server)), from[0].1.provider.name())
        } else {
            let and = if place == Some("all") { AndThen::TakeThatToo } else { AndThen::Tell };
            self.mcp_changed(&host.change(&Change::Remove { name: server.to_string(), from, left, and }, &Stop::default()));
            return None;
        };
        self.mcp_changed(&[Said { done: false, half: false, text: why }]);
        None
    }

    /// `/mcp add` with nothing after it: the form; where nobody can fill it in, how to add one in
    /// a line.
    fn mcp_add_form(&mut self) -> Option<String> {
        if self.on_a_terminal() {
            return self.mcp_session(&Start::Add);
        }
        self.say_dim(&format!("{} (for all your projects, or with --here for this one)", crate::command::mcp_add::USAGE));
        None
    }

    /// `/mcp add <text>`: each server it holds; none of them when one cannot be added as it is.
    fn mcp_add_typed(&mut self, typed: &McpAddLine) {
        let host = self.mcp_host();
        match typed.read(&host.takers()) {
            Ok(adding) => {
                let said: Vec<Said> = adding.into_iter().flat_map(|(add, left_out)| {
                    let left_out = left_out.into_iter().map(|text| Said { done: false, half: false, text });
                    host.change(&Change::Add(add), &Stop::default()).into_iter().chain(left_out).collect::<Vec<_>>()
                }).collect();
                self.mcp_changed(&said);
            }
            Err(why) => self.mcp_changed(&[Said { done: false, half: false, text: format!("not added: {why}") }]),
        }
    }

    /// Say what came of the changes. The next turn has them.
    fn mcp_changed(&mut self, said: &[Said]) {
        let lk = Look::new(self.out_style());
        for said in said {
            let text = crate::render::clean(&said.text);
            self.console.out(&if said.done { format!("{} {}", lk.added("✓"), lk.ink(&text)) } else { format!("{} {}", lk.alert("✗"), lk.secondary(&text)) });
        }
        if said.iter().any(|said| said.done) {
            self.project_servers_settled();
        }
    }

    fn on_a_terminal(&self) -> bool {
        self.paging && std::io::stdin().is_terminal()
    }

    fn mcp_host(&self) -> McpHost {
        McpHost { dir: self.engine.dir().to_path_buf(), extra_dirs: self.engine.extra_dirs(), home: self.home.as_deref().map(Path::new).map(Path::to_path_buf), orchestrate: self.engine.orchestrate() }
    }

    pub(super) fn mcp_listed(&self) -> Vec<Listed> {
        let host = self.mcp_host();
        host.read(&host.project()).servers
    }

    /// The list, or one of its questions, with the terminal to itself. A sign-in chosen on a
    /// server's card runs once it is closed. The answer is the plugin that the person wants to see then.
    fn mcp_session(&mut self, start: &Start) -> Option<String> {
        let (host, style) = (self.mcp_host(), self.out_style());
        let Some(left) = self.console.with_terminal(|| session::run(&host, start, style)) else {
            return self.mcp(McpCmd::List);
        };
        if left.said.is_empty() && *start != Start::List {
            self.say_dim(match start {
                Start::Add => "No server added.",
                Start::Edit(..) => "Nothing changed.",
                _ => "Nothing removed.",
            });
        }
        self.mcp_changed(&left.said);
        if let Some((server, place, provider)) = left.login {
            self.mcp_login_with(&self.called_in(provider, &server, place), &server, place, provider);
        }
        left.plugin
    }

    /// What `provider` calls the server that it can sign in to there.
    fn called_in(&self, provider: Provider, server: &str, place: Place) -> String {
        let list = self.mcp_listed();
        let is_it = |listed: &&Listed| listed.name == server && listed.place == place && listed.logins().contains(&provider);
        list.iter().find(is_it).map_or(server, |listed| listed.name_in(provider)).to_string()
    }

    /// `/mcp login <server> [provider]`: with the one named, or the first that can.
    fn mcp_login(&mut self, server: &str, wanted: Option<&str>) {
        let list = self.mcp_listed();
        let server = whole_name(&list, server);
        let lk = Look::new(self.out_style());
        let shown = visible(server);
        let found: Vec<&Listed> = list.iter().filter(|listed| listed.name == server).collect();
        if found.is_empty() {
            let mut names: Vec<String> = list.iter().filter(|listed| !listed.logins().is_empty()).map(|listed| visible(&as_typed(&listed.name))).collect();
            names.sort();
            names.dedup();
            let known = if names.is_empty() { String::new() } else { format!(" These can be signed in to: {}.", names.join(", ")) };
            return self.console.out(&format!("{} {}", lk.alert("✗"), lk.secondary(&format!("{}{known}", no_server(&list, server)))));
        }
        let able = found.iter().flat_map(|listed| listed.logins().into_iter().map(|provider| (*listed, provider)));
        let able: Vec<(&Listed, Provider)> = able.filter(|(_, provider)| wanted.is_none_or(|wanted| wanted == provider.name())).collect();
        if let Some(&(listed, provider)) = able.iter().find(|(_, provider)| installed(*provider)).or(able.first()) {
            return self.mcp_login_with(listed.name_in(provider), server, listed.place, provider);
        }
        let waits = found.iter().flat_map(|listed| &listed.held).any(|held| held.health == McpHealth::NeedsApproval && held.hidden.is_none());
        let is_off = found.iter().flat_map(|listed| &listed.held).any(Held::is_of_a_plugin_that_is_off);
        let why = match wanted {
            _ if is_off => format!("the plugin of `{shown}` is off for now: /plugins says why"),
            _ if waits => format!("`{shown}` came with this project and is off until you say yes: /mcp approve {shown}"),
            _ if found.iter().all(|listed| listed.place == Place::ClaudeAi) => format!("`{shown}` is a claude.ai connector: sign in to it in your connector settings on claude.ai"),
            _ if found.iter().flat_map(|listed| &listed.held).any(|held| held.remote && held.hidden.is_some()) => format!("`{shown}` isn't used now, so there is nothing to sign in to: /mcp says why"),
            Some(wanted) => format!("{wanted} can't sign in to `{shown}`"),
            None => format!("`{shown}` has no login here: only a server with an address, in Claude or Codex, has one"),
        };
        self.console.out(&format!("  {}", lk.faint(&why)));
    }

    /// Where a sign-in runs: in the project, but outside it for a server of the person's that the
    /// project has one of the same name as, or may have, which the provider might take there.
    fn login_dir(&self, server: &str, place: Place) -> Option<PathBuf> {
        let dir = self.engine.dir();
        let project = self.project_servers_now();
        let same = !project.kept_out.is_empty() || project.servers.iter().any(|s| s.name == server);
        if same && place != Place::Project { mcp_project_servers::outside(dir) } else { Some(dir.to_path_buf()) }
    }

    /// Run `<provider> mcp login <called>` in the terminal, for `server` of the list.
    fn mcp_login_with(&mut self, called: &str, server: &str, place: Place, provider: Provider) {
        let scope = if provider == Provider::Codex { McpScope::Codex } else { McpScope::Claude };
        let lk = Look::new(self.out_style());
        let Some(dir) = self.login_dir(server, place) else {
            return self.console.out(&format!("  {}", lk.faint("This project has a server of the same name, and there is no folder outside it to sign in from")));
        };
        let mut cmd = match mcp_provider_cli::login_command(scope, called, &dir) {
            Ok(cmd) => cmd,
            Err(why) => return self.console.out(&format!("  {}", lk.faint(&why))),
        };
        if provider == Provider::Codex && server.starts_with("plugin:") && cmd.get_args().any(|word| word == "--disable") {
            mcp_health_check::forget_checks();
            return self.console.out(&format!("  {}", lk.faint("A plugin waits for your yes (/plugins), and Codex didn't say its version, so Kael can't tell whether it can leave out only that one. Until it can, Codex has no plugins here to sign in to. The next login asks it again")));
        }
        let bin = cmd.get_program().to_string_lossy().into_owned();
        self.console.out(&format!("{} {}", lk.faint("→ log in"), lk.secondary(&format!("`{}` via `{bin} mcp login`…", visible(server)))));
        let status = self.console.with_terminal(|| cmd.status());
        mcp_health_check::forget_checks();
        match mcp_provider_cli::command_result(&cmd, "login", status) {
            Ok(()) => self.console.out(&format!("{} {}", lk.added("✓"), lk.ink(&format!("Signed in to `{}`.", visible(server))))),
            Err(e) => self.console.out(&format!("{} {}", lk.alert("✗"), lk.secondary(&format!("Login failed: {e}")))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_that_ends_late_takes_nothing_away_that_another_showed() {
        let seen = |shown: &[&str]| ProjectServersSeen { shown: shown.iter().map(ToString::to_string).collect(), ..Default::default() };
        let before = seen(&["old", "stays"]);
        let mut now = seen(&["old", "stays", "of another"]);
        now.take_in(&before, seen(&["stays", "its own"]));
        assert_eq!(now, seen(&["stays", "of another", "its own"]));
    }
}
