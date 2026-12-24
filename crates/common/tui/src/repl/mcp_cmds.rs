//! `/mcp`: the MCP servers the providers are configured with. Interactive by default (the
//! list of [`crate::views::mcp_picker`]), the plain table with `/mcp list` or without
//! a terminal, `/mcp login <server>` to sign in with the provider's own CLI, and `/mcp add`
//! and `/mcp remove` to change what is configured.

use std::collections::BTreeSet;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

use kael_backend::infrastructure::mcp_discovery::McpScope;
use kael_backend::infrastructure::mcp_list::{self, shown_file, Listed, Place, Provider, Read};
use kael_backend::infrastructure::mcp_new_server::{self, NewServer};
use kael_backend::infrastructure::mcp_project_servers::{self, CodexRules, Owner, ProjectFile, ProjectServer, ProjectServers};
use kael_backend::infrastructure::mcp_server::McpHealth;
use kael_backend::infrastructure::{mcp_health_check, mcp_provider_cli};
use kael_approval::domain::visible_text::visible;
use crate::views::mcp_add_form::McpAddForm;
use crate::views::mcp_picker::Around;
use crate::views::project_servers;
use crate::command::{as_typed, McpCmd};
use crate::render as uifmt;
use crate::render::look::Look;
use crate::repl::session::Repl;
use crate::tty::terminal_guard as terminal;

/// The project's servers as the person knows them, each as [`ProjectServer::version`] has it.
#[derive(Debug, Clone, Default, PartialEq)]
pub(in crate::repl) struct ProjectServersSeen {
    /// Named in a notice as waiting, or the reason given why a file stays out.
    told: BTreeSet<String>,
    /// Shown with what they run, or with what the rules say.
    pub(super) shown: BTreeSet<String>,
}

/// What a notice says of `project`, as something to compare: a server that waits, with what it
/// runs, a file of rules that waits, and a reason why something is left out.
fn worth_telling(project: &ProjectServers) -> BTreeSet<String> {
    project.waiting().map(ProjectServer::version).chain(project.waiting_rules().map(CodexRules::version)).chain(project.kept_out.values().map(project_servers::left_out)).collect()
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

/// What there is to say of the whole list.
fn notes(read: &Read, project: &ProjectServers) -> Vec<String> {
    let waiting = project_servers::notices(project, "/mcp approve");
    waiting.into_iter().chain(read.unread.iter().map(|why| format!("{why}, so its servers are missing here"))).collect()
}

/// Whether the person has the provider's command.
fn installed(provider: Provider) -> bool {
    let (variable, command) = provider.command();
    kael_providers::infrastructure::probe_host::installed_for_real(&kael_shared::infrastructure::env_file::lookup(variable).unwrap_or_else(|| command.into()))
}

impl Repl {
    /// `/mcp [list | login [<server>] | add … | remove <server> | approve [<server>] | reload]`.
    pub(super) fn mcp(&mut self, cmd: McpCmd) {
        let interactive = self.paging && std::io::stdin().is_terminal();
        match cmd {
            McpCmd::Browse if interactive => self.mcp_browse(),
            McpCmd::Browse | McpCmd::List => {
                let project = self.project_servers_now();
                let read = self.mcp_read(&project);
                let table = uifmt::mcp_text(&read.servers, self.out_style(), self.console.width(), std::io::stdout().is_terminal());
                let notes = notes(&read, &project).into_iter().map(|note| uifmt::notice(uifmt::Notice::NeedsYou, &visible(&note), self.out_style()));
                self.page_out(&std::iter::once(table).chain(notes).collect::<Vec<_>>().join("\n"));
            }
            McpCmd::Login { server, provider } => self.mcp_login(&server, provider.as_deref()),
            McpCmd::Add(Some(text)) => self.mcp_add_typed(&text),
            McpCmd::Add(None) => self.mcp_add_form(),
            McpCmd::Remove { server, place } => self.mcp_remove(&server, place.as_deref()),
            McpCmd::Approve(server) => self.mcp_approve(server.as_deref()),
            McpCmd::Reload => self.mcp_reload(),
        }
    }

    /// `/mcp reload`: each turn starts its provider afresh, so only the kept health answers
    /// can be stale. Drop them and show the servers as the configs now have them.
    fn mcp_reload(&mut self) {
        mcp_health_check::forget_checks();
        let count = self.mcp_listed().len();
        let servers = crate::render::text::plural(count, "server", "servers");
        self.say_dim(&format!("Reloaded {servers}; the next turn connects with this configuration."));
        self.mcp(McpCmd::Browse);
    }

    /// The project's servers and what a turn goes without, as the next turn would find them.
    fn project_servers_now(&self) -> ProjectServers {
        mcp_project_servers::read(self.engine.dir(), &self.engine.extra_dirs())
    }

    /// The project's servers that wait for a yes, and what a provider goes without because of
    /// them, when that is news: at the start, and before a turn once a file changed. `yes` is how
    /// to give one from there.
    pub fn project_servers_news(&mut self, yes: &str) -> Vec<String> {
        let project = self.project_servers_now();
        let now = worth_telling(&project);
        let news = !now.is_subset(&self.project_servers.told);
        self.project_servers.told = now;
        if news { project_servers::notices(&project, yes) } else { Vec::new() }
    }

    /// [`Repl::project_servers_news`] in the conversation.
    pub fn tell_project_servers(&mut self) {
        for notice in self.project_servers_news("/mcp approve") {
            self.console.out(&uifmt::notice(uifmt::Notice::NeedsYou, &notice, self.out_style()));
        }
    }

    /// After a command that settled some: one that was told and still holds needs no second word,
    /// one that comes back later does, and so does what nobody said yet.
    pub(super) fn project_servers_settled(&mut self) {
        let now = worth_telling(&self.project_servers_now());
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
            let why = format!("{} {}", lk.alert("✗"), lk.secondary(&why_none(&project, wanted.unwrap_or_default())));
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

    /// `/mcp remove <server> [place]`: from the one place it is configured, or the named one.
    /// A server in several places is only removed from all of them when `all` says so.
    fn mcp_remove(&mut self, server: &str, place: Option<&str>) {
        let lk = Look::new(self.out_style());
        let dir = self.engine.dir().to_path_buf();
        let list: Vec<Listed> = self.mcp_listed().into_iter().filter(|listed| listed.name == server).collect();
        let mut scopes: Vec<McpScope> = Vec::new();
        for scope in list.iter().flat_map(|listed| listed.removable(&dir)) {
            if !scopes.contains(&scope) {
                scopes.push(scope);
            }
        }
        let shown = visible(server);
        let found: Vec<String> = scopes.iter().map(ToString::to_string).collect();
        let found = found.join(", ");
        let chosen: Vec<McpScope> = scopes.iter().copied().filter(|s| place.is_none_or(|p| p == "all" || p == s.to_string())).collect();
        let by_hand: Vec<String> = list.iter().flat_map(|listed| &listed.held).filter_map(|held| held.file.as_deref()).map(|file| visible(&shown_file(file, &dir, self.home.as_deref().map(Path::new)))).collect();
        let why = if scopes.is_empty() && !by_hand.is_empty() {
            Some(format!("`{shown}` is only in {}, which Kael doesn't change yet: take it out there.", by_hand.join(" and ")))
        } else if scopes.is_empty() {
            Some(format!("Server `{shown}` is not configured in any provider."))
        } else if chosen.is_empty() {
            Some(format!("`{shown}` is not configured under {}, only under {found}.", place.unwrap_or_default()))
        } else if place.is_none() && chosen.len() > 1 {
            Some(format!("`{shown}` is configured under {found}: say which, as in `/mcp remove {} {}`, or `all`.", visible(&as_typed(server)), chosen[0]))
        } else {
            None
        };
        if let Some(why) = why {
            return self.console.out(&format!("{} {}", lk.alert("✗"), lk.secondary(&why)));
        }
        for scope in chosen {
            self.mcp_remove_from(server, scope, place == Some("all"));
        }
        self.project_servers_settled();
    }

    /// The project file is edited here; Claude and Codex remove from their own config.
    fn mcp_remove_from(&mut self, server: &str, scope: McpScope, every: bool) {
        let lk = Look::new(self.out_style());
        let shown = visible(server);
        let dir = self.engine.dir().to_path_buf();
        let console = &mut self.console;
        let result = mcp_provider_cli::remove_saying(&dir, server, scope, every, |cmd| console.with_terminal(|| cmd.status()));
        match result {
            Ok(from) => self.console.out(&format!("{} {} {}", lk.added("✓"), lk.ink(&format!("removed {shown}")), lk.faint(&format!("· from {from}")))),
            Err(e) => self.console.out(&format!("{} {}", lk.alert("✗"), lk.secondary(&format!("not removed from {scope}: {e}")))),
        }
    }

    /// `/mcp add` with nothing after it: the form on the full screen; elsewhere, how to add
    /// one in a line.
    fn mcp_add_form(&mut self) {
        if !self.console.full_screen() {
            return self.say_dim("usage: /mcp add <name> <url | command…>, or a README's JSON or `mcp add` line   (saved to this project's .mcp.json, with keys to Claude's own config)");
        }
        match self.console.view(McpAddForm::new(self.claude_servers())) {
            Some(Some(add)) => self.mcp_add(&add.name, &add.server),
            _ => self.say_dim("No server added."),
        }
    }

    /// The servers whose names a new one cannot take: it goes to the project's file or to Claude,
    /// so one that only another provider has is no obstacle.
    fn claude_servers(&self) -> Vec<String> {
        self.mcp_listed().into_iter().filter(|listed| listed.place == Place::Kael || listed.by(Provider::Claude).is_some()).map(|listed| listed.name).collect()
    }

    /// `/mcp add <text>`: each server it holds; none of them when one cannot be added as it is.
    fn mcp_add_typed(&mut self, text: &str) {
        let lk = Look::new(self.out_style());
        let taken = self.claude_servers();
        let wrong = |(name, server): &(String, NewServer)| match server.example() {
            Some(example) => Some(format!("{example} is only an example, or needs a shell: put the value itself in")),
            None => taken.contains(name).then(|| format!("{name} is already configured")),
        };
        match mcp_new_server::named_in(text).and_then(|found| found.iter().find_map(wrong).map_or(Ok(found), Err)) {
            Ok(found) => {
                for (name, server) in found {
                    self.mcp_add(&name, &server);
                }
            }
            Err(why) => self.console.out(&format!("{} {}", lk.alert("✗"), lk.secondary(&format!("not added: {}", crate::render::clean(&why))))),
        }
    }

    /// Save a server (to the project's `.mcp.json`, or Claude's local config when it carries
    /// keys) and say where.
    fn mcp_add(&mut self, name: &str, server: &NewServer) {
        let lk = Look::new(self.out_style());
        let dir = self.engine.dir().to_path_buf();
        let console = &mut self.console;
        match mcp_provider_cli::add_new(&dir, name, server, |cmd| console.with_terminal(|| cmd.status())) {
            Ok(added) => {
                mcp_health_check::forget_checks();
                let place = crate::render::clean(&added);
                self.console.out(&format!("{} {} {}", lk.added("✓"), lk.ink(&format!("added {}", crate::render::clean(name))), lk.faint(&format!("· {} · {place} · /mcp checks it", server.spec.about()))));
            }
            Err(e) => self.console.out(&format!("{} {}", lk.alert("✗"), lk.secondary(&format!("not added: {e}")))),
        }
    }

    /// Every server of every provider.
    fn mcp_read(&self, project: &ProjectServers) -> Read {
        mcp_list::read(self.engine.dir(), self.home.as_deref().map(Path::new), project, self.engine.orchestrate())
    }

    fn mcp_listed(&self) -> Vec<Listed> {
        self.mcp_read(&self.project_servers_now()).servers
    }

    /// The list, its marks filled in by checks running while it is open; a sign-in chosen on a
    /// server's card runs once the list is closed.
    fn mcp_browse(&mut self) {
        let style = self.out_style();
        let project = self.project_servers_now();
        let read = self.mcp_read(&project);
        let notes = notes(&read, &project);
        let list = read.servers;
        if list.iter().all(|listed| listed.place == Place::Kael) {
            return self.mcp(McpCmd::List);
        }
        let dir = self.engine.dir().to_path_buf();
        let checks = mcp_health_check::check_listed(&list, &dir);
        let has_one = |provider: Provider| list.iter().any(|listed| listed.by(provider).is_some());
        let around = Around {
            providers: Provider::ALL.into_iter().filter(|provider| installed(*provider) || has_one(*provider)).collect(),
            notes,
            dir,
            home: self.home.as_deref().map(Path::new).map(Path::to_path_buf),
            rows: terminal::rows(),
        };
        let chosen = self.console.with_terminal(|| crate::views::mcp_picker::session::run(list, around, checks, style, terminal::width()));
        if let Some((server, place, provider)) = chosen {
            self.mcp_login_with(&server, place, provider);
        }
    }

    /// `/mcp login <server> [provider]`: with the one named, or the first that can.
    fn mcp_login(&mut self, server: &str, wanted: Option<&str>) {
        let lk = Look::new(self.out_style());
        let list = self.mcp_listed();
        let shown = visible(server);
        let found: Vec<&Listed> = list.iter().filter(|listed| listed.name == server).collect();
        if found.is_empty() {
            let mut names: Vec<String> = list.iter().filter(|listed| !listed.logins().is_empty()).map(|listed| visible(&as_typed(&listed.name))).collect();
            names.dedup();
            let known = if names.is_empty() { String::new() } else { format!(" These can be signed in to: {}.", names.join(", ")) };
            return self.console.out(&format!("{} {}", lk.alert("✗"), lk.secondary(&format!("Server `{shown}` is not configured in any provider.{known}"))));
        }
        let able = found.iter().flat_map(|listed| listed.logins().into_iter().map(|provider| (listed.place, provider)));
        let able: Vec<(Place, Provider)> = able.filter(|(_, provider)| wanted.is_none_or(|wanted| wanted == provider.name())).collect();
        if let Some(&(place, provider)) = able.iter().find(|(_, provider)| installed(*provider)).or(able.first()) {
            return self.mcp_login_with(server, place, provider);
        }
        let waits = found.iter().flat_map(|listed| &listed.held).any(|held| held.health == McpHealth::NeedsApproval && held.hidden.is_none());
        let why = match wanted {
            _ if waits => format!("`{shown}` came with this project and is off until you say yes: /mcp approve {shown}"),
            _ if found.iter().all(|listed| listed.place == Place::ClaudeAi) => format!("`{shown}` is a claude.ai connector: sign in to it in your connector settings on claude.ai"),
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

    /// Run `<provider> mcp login <server>` in the terminal.
    fn mcp_login_with(&mut self, server: &str, place: Place, provider: Provider) {
        let scope = if provider == Provider::Codex { McpScope::Codex } else { McpScope::Claude };
        let lk = Look::new(self.out_style());
        let mut cmd = match mcp_provider_cli::login_command(scope, server) {
            Ok(cmd) => cmd,
            Err(why) => return self.console.out(&format!("  {}", lk.faint(&why))),
        };
        let Some(dir) = self.login_dir(server, place) else {
            return self.console.out(&format!("  {}", lk.faint("This project has a server of the same name, and there is no folder outside it to sign in from")));
        };
        cmd.current_dir(dir);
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
