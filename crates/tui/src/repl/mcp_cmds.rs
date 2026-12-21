//! `/mcp`: the MCP servers the providers are configured with. Interactive by default (the
//! list of [`crate::views::mcp_picker`]), the plain table with `/mcp list` or without
//! a terminal, `/mcp login <server>` to sign in with the provider's own CLI, and `/mcp add`
//! and `/mcp remove` to change what is configured.

use std::io::IsTerminal;
use std::path::Path;

use kael_backend::infrastructure::mcp_discovery::{self, McpRow, McpScope};
use kael_backend::infrastructure::mcp_project_file::McpSpec;
use kael_backend::infrastructure::{mcp_health_check, mcp_provider_cli, mcp_server};
use crate::views::mcp_add_form::McpAddForm;
use crate::command::McpCmd;
use crate::render as uifmt;
use crate::render::look::Look;
use crate::repl::session::Repl;
use crate::tty::terminal_guard as terminal;

impl Repl {
    /// `/mcp [list | login [<server>] | add … | remove <server> | reload]`.
    pub(super) fn mcp(&mut self, cmd: McpCmd) {
        let interactive = self.paging && std::io::stdin().is_terminal();
        match cmd {
            McpCmd::Browse if interactive => self.mcp_browse(),
            McpCmd::Browse | McpCmd::List => {
                let rows = self.mcp_rows();
                self.page_out(&uifmt::mcp_text(&rows, self.out_style(), self.console.width()));
            }
            McpCmd::Login(server) => self.mcp_login(&server),
            McpCmd::Add(Some((name, target))) => match McpSpec::parse(&target, Vec::new()) {
                Some(spec) => self.mcp_add(&name, &spec),
                None => self.say_dim("usage: /mcp add <name> <url | command…>"),
            },
            McpCmd::Add(None) => self.mcp_add_form(),
            McpCmd::Remove { server, place } => self.mcp_remove(&server, place.as_deref()),
            McpCmd::Reload => self.mcp_reload(),
        }
    }

    /// `/mcp reload`: each turn starts its provider afresh, so only the kept health answers
    /// can be stale. Drop them and show the servers as the configs now have them.
    fn mcp_reload(&mut self) {
        mcp_health_check::forget_checks();
        let count = mcp_server::group(&self.mcp_rows()).len();
        let servers = crate::render::text::plural(count, "server", "servers");
        self.say_dim(&format!("Reloaded {servers}; the next turn connects with this configuration."));
        self.mcp(McpCmd::Browse);
    }

    /// `/mcp remove <server> [place]`: from the one place it is configured, or the named one.
    /// A server in several places is only removed from all of them when `all` says so.
    fn mcp_remove(&mut self, server: &str, place: Option<&str>) {
        let lk = Look::new(self.out_style());
        let scopes: Vec<McpScope> = mcp_server::group(&self.mcp_rows())
            .into_iter()
            .find(|s| s.name == server)
            .map(|s| s.presences.iter().map(|p| p.scope).collect())
            .unwrap_or_default();
        let shown = crate::render::clean(server);
        let found: Vec<String> = scopes.iter().map(ToString::to_string).collect();
        let found = found.join(", ");
        let chosen: Vec<McpScope> = scopes.iter().copied().filter(|s| place.is_none_or(|p| p == "all" || p == s.to_string())).collect();
        let why = if scopes.is_empty() {
            Some(format!("Server `{shown}` is not configured in any provider."))
        } else if chosen.is_empty() {
            Some(format!("`{shown}` is not configured under {}, only under {found}.", place.unwrap_or_default()))
        } else if place.is_none() && chosen.len() > 1 {
            Some(format!("`{shown}` is configured under {found}: say which, as in `/mcp remove {shown} {}`, or `all`.", chosen[0]))
        } else {
            None
        };
        if let Some(why) = why {
            return self.console.out(&format!("{} {}", lk.alert("✗"), lk.secondary(&why)));
        }
        for scope in chosen {
            self.mcp_remove_from(server, scope);
        }
        mcp_health_check::forget_checks();
    }

    /// The project file is edited here; Claude and Codex remove from their own config.
    fn mcp_remove_from(&mut self, server: &str, scope: McpScope) {
        let lk = Look::new(self.out_style());
        let shown = crate::render::clean(server);
        let dir = self.engine.dir().to_path_buf();
        let console = &mut self.console;
        let result = mcp_provider_cli::remove(&dir, server, scope, |cmd| console.with_terminal(|| cmd.status()));
        match result {
            Ok(()) => self.console.out(&format!("{} {} {}", lk.added("✓"), lk.ink(&format!("removed {shown}")), lk.faint(&format!("· from {scope}")))),
            Err(e) => self.console.out(&format!("{} {}", lk.alert("✗"), lk.secondary(&format!("not removed from {scope}: {e}")))),
        }
    }

    /// `/mcp add` with nothing after it: the form on the full screen; elsewhere, how to add
    /// one in a line.
    fn mcp_add_form(&mut self) {
        if !self.console.full_screen() {
            return self.say_dim("usage: /mcp add <name> <url | command…>   (saved to this project's .mcp.json)");
        }
        let taken = mcp_server::group(&self.mcp_rows()).into_iter().map(|s| s.name).collect();
        match self.console.view(McpAddForm::new(taken)) {
            Some(Some(add)) => self.mcp_add(&add.name, &add.spec),
            _ => self.say_dim("No server added."),
        }
    }

    /// Save a server (to the project's `.mcp.json`, or Claude's local config when it carries
    /// keys) and say where.
    fn mcp_add(&mut self, name: &str, spec: &McpSpec) {
        let lk = Look::new(self.out_style());
        let dir = self.engine.dir().to_path_buf();
        let console = &mut self.console;
        match mcp_provider_cli::add(&dir, name, spec, |cmd| console.with_terminal(|| cmd.status())) {
            Ok(added) => {
                mcp_health_check::forget_checks();
                let place = added.place(&dir);
                let place = crate::render::clean(&place);
                self.console.out(&format!("{} {} {}", lk.added("✓"), lk.ink(&format!("added {}", crate::render::clean(name))), lk.faint(&format!("· {} · {place} · /mcp checks it", spec.about()))));
            }
            Err(e) => self.console.out(&format!("{} {}", lk.alert("✗"), lk.secondary(&format!("not added: {e}")))),
        }
    }

    fn mcp_rows(&self) -> Vec<McpRow> {
        mcp_discovery::discover(self.engine.dir(), self.home.as_deref().map(Path::new), self.engine.orchestrate())
    }

    /// The list, its status dots filled in by checks running while it is open; a login
    /// chosen on a server's card runs once the list is closed.
    fn mcp_browse(&mut self) {
        let style = self.out_style();
        let servers = mcp_server::group(&self.mcp_rows());
        if servers.is_empty() {
            return self.page_out(&uifmt::mcp_text(&[], style, self.console.width()));
        }
        let answers = mcp_health_check::check_in_background(&servers);
        let chosen = self.console.with_terminal(|| crate::views::mcp_picker::session::run(servers, answers, style, terminal::rows(), terminal::width()));
        if let Some((server, scope)) = chosen {
            self.mcp_login_with(&server, scope);
        }
    }

    /// `/mcp login <server>`: with the first provider that can sign in to it.
    fn mcp_login(&mut self, server: &str) {
        let lk = Look::new(self.out_style());
        let servers = mcp_server::group(&self.mcp_rows());
        let Some(found) = servers.iter().find(|s| s.name == server) else {
            let names: Vec<&str> = servers.iter().map(|s| s.name.as_str()).collect();
            let known = if names.is_empty() { String::new() } else { format!(" Configured: {}.", names.join(", ")) };
            self.console.out(&format!("{} {}", lk.alert("✗"), lk.secondary(&format!("Server `{server}` is not configured in any provider.{known}"))));
            return;
        };
        let Some(&scope) = found.login_scopes().first() else {
            let scopes: Vec<String> = found.presences.iter().map(|p| p.scope.to_string()).collect();
            let why = format!("`{server}` ({}, under {}) has no login: only HTTP servers configured for claude or codex do.", found.transport, scopes.join(", "));
            self.console.out(&format!("  {}", lk.faint(&why)));
            return;
        };
        self.mcp_login_with(server, scope);
    }

    /// Run `<provider> mcp login <server>` in the terminal.
    fn mcp_login_with(&mut self, server: &str, scope: McpScope) {
        let lk = Look::new(self.out_style());
        let mut cmd = match mcp_provider_cli::login_command(scope, server) {
            Ok(cmd) => cmd,
            Err(why) => return self.console.out(&format!("  {}", lk.faint(&why))),
        };
        let bin = cmd.get_program().to_string_lossy().into_owned();
        self.console.out(&format!("{} {}", lk.faint("→ log in"), lk.secondary(&format!("`{}` via `{bin} mcp login`…", crate::render::clean(server)))));
        let status = self.console.with_terminal(|| cmd.status());
        mcp_health_check::forget_checks();
        match mcp_provider_cli::command_result(&cmd, "login", status) {
            Ok(()) => self.console.out(&format!("{} {}", lk.added("✓"), lk.ink(&format!("Signed in to `{}`.", crate::render::clean(server))))),
            Err(e) => self.console.out(&format!("{} {}", lk.alert("✗"), lk.secondary(&format!("Login failed: {e}")))),
        }
    }
}
