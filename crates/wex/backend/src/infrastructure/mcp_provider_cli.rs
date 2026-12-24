//! Changing an MCP server through the provider that holds it: the project's `.mcp.json` is
//! edited here, a Claude or Codex server with that provider's own `mcp remove` / `mcp login`
//! command. Shared by `/mcp` in the terminal and Flashboard's MCP settings, so both refuse
//! and explain the same way.

use std::path::Path;
use std::process::{Command, ExitStatus};

use super::mcp_discovery::McpScope;
use super::mcp_project_file::{self, McpSpec};
use super::mcp_project_servers::{self, Approval, ProjectFile, ProjectServer};
use kael_shared::infrastructure::env_file;

/// The provider CLI that manages `scope`'s servers (`$CLAUDE_BIN` / `$CODEX_BIN` or the
/// plain name); `None` for a scope without such a command.
pub fn provider_bin(scope: McpScope) -> Option<String> {
    let (var, default) = match scope {
        McpScope::Claude => ("CLAUDE_BIN", "claude"),
        McpScope::Codex => ("CODEX_BIN", "codex"),
        McpScope::Project | McpScope::Gemini | McpScope::Orchestrate => return None,
    };
    Some(env_file::lookup(var).unwrap_or_else(|| default.into()))
}

/// Why `scope` has no remove command, in words; `None` when it has one.
fn no_remove(scope: McpScope) -> Option<&'static str> {
    match scope {
        McpScope::Gemini => Some("edit ~/.gemini/config/mcp_config.json: gemini has no remove command"),
        McpScope::Orchestrate => Some("it is built in: /orchestrate off turns it off"),
        McpScope::Project | McpScope::Claude | McpScope::Codex => None,
    }
}

/// A server name a CLI would read as an option is refused.
fn plain_name(bin: &str, server: &str) -> Result<(), String> {
    if server.starts_with('-') {
        return Err(format!("`{bin}` cannot take a name starting with `-`"));
    }
    Ok(())
}

/// `<provider> mcp remove <server>`, run in the project folder (where its local servers are).
pub fn remove_command(scope: McpScope, project_dir: &Path, server: &str) -> Result<Command, String> {
    if let Some(why) = no_remove(scope) {
        return Err(why.to_string());
    }
    if scope == McpScope::Claude && server.starts_with("plugin:") {
        return Err("it comes from a Claude plugin: turn the plugin off in Claude Code".to_string());
    }
    if scope == McpScope::Claude && server.starts_with("claude.ai ") {
        return Err("it is a claude.ai connector: remove it in your claude.ai connector settings".to_string());
    }
    let bin = provider_bin(scope).ok_or_else(|| format!("{scope} servers are edited in their file"))?;
    plain_name(&bin, server)?;
    let mut cmd = Command::new(&bin);
    cmd.args(["mcp", "remove", server]).current_dir(project_dir);
    Ok(cmd)
}

/// `<provider> mcp login <server>`: only Claude and Codex can sign in to a server.
pub fn login_command(scope: McpScope, server: &str) -> Result<Command, String> {
    let bin = provider_bin(scope).ok_or_else(|| format!("{scope} has no MCP login command."))?;
    plain_name(&bin, server)?;
    let mut cmd = Command::new(&bin);
    cmd.args(["mcp", "login", server]);
    Ok(cmd)
}

/// What a provider command's exit means, in words.
pub fn command_result(cmd: &Command, verb: &str, status: std::io::Result<ExitStatus>) -> Result<(), String> {
    let bin = cmd.get_program().to_string_lossy().into_owned();
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("`{bin} mcp {verb}` exited with {:?}", s.code())),
        Err(e) => Err(format!("failed to run `{bin}`: {e}")),
    }
}

/// Where [`add`] saved a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Added {
    /// The project's `.mcp.json`, shared with whoever checks the project out.
    ProjectFile(std::path::PathBuf),
    /// Claude's own config for this folder only (`claude mcp add --scope local`), because the
    /// server carries environment values: keys never go into a file that is usually committed.
    ClaudeLocal,
}

impl Added {
    /// Where it went, in a few words: `saved to .mcp.json` or `saved to Claude's local config`.
    pub fn place(&self, project_dir: &Path) -> String {
        match self {
            Self::ProjectFile(path) => format!("saved to {}", path.strip_prefix(project_dir).unwrap_or(path).display()),
            Self::ClaudeLocal => "saved to Claude's local config for this folder (its keys stay out of .mcp.json)".to_string(),
        }
    }
}

/// `claude mcp add --scope local <server> -e KEY=value … -- <command> <args…>`, run in the
/// project folder: Claude keeps local servers per folder in its own config, never in the project.
pub fn add_local_command(project_dir: &Path, server: &str, spec: &McpSpec) -> Result<Command, String> {
    let McpSpec::Stdio { command, args, env } = spec else {
        return Err("only a command takes environment values".to_string());
    };
    let bin = provider_bin(McpScope::Claude).unwrap_or_else(|| "claude".into());
    plain_name(&bin, server)?;
    let mut cmd = Command::new(&bin);
    cmd.args(["mcp", "add", "--scope", "local", server]);
    for (key, value) in env {
        cmd.arg("-e").arg(format!("{key}={value}"));
    }
    cmd.arg("--").arg(command).args(args).current_dir(project_dir);
    Ok(cmd)
}

/// Adds `server`: to the project's `.mcp.json`, or, when it carries environment values (keys,
/// tokens), to Claude's local config through `run`, so no secret is written into the project.
/// The person's approvals are kept in their Kael folder. On failure nothing changes.
pub fn add(
    project_dir: &Path,
    server: &str,
    spec: &McpSpec,
    run: impl FnOnce(&mut Command) -> std::io::Result<ExitStatus>,
) -> Result<Added, String> {
    let user = kael_approval::application::extensions::Places::from_env(project_dir).user;
    add_in(project_dir, server, spec, user.as_deref(), run)
}

/// [`add`], keeping approvals in `user` (none: Kael's turns go without the new server until it
/// is approved). The person asked for this server here, which is their yes to it; the project's
/// others keep the approvals they had, one given to the whole file by an older Kael included.
pub fn add_in(
    project_dir: &Path,
    server: &str,
    spec: &McpSpec,
    user: Option<&Path>,
    run: impl FnOnce(&mut Command) -> std::io::Result<ExitStatus>,
) -> Result<Added, String> {
    if !mcp_project_file::valid_name(server) {
        return Err(format!("`{server}` is not a usable name (letters, digits, - and _)"));
    }
    match spec {
        McpSpec::Stdio { env, .. } if !env.is_empty() => {
            let mut cmd = add_local_command(project_dir, server, spec)?;
            let status = run(&mut cmd);
            command_result(&cmd, "add", status)
                .map_err(|e| format!("{e} (a server with keys is added through Claude so they stay out of .mcp.json)"))?;
            Ok(Added::ClaudeLocal)
        }
        _ => {
            let approved = |s: &ProjectServer| s.approval == Approval::Approved;
            let before = mcp_project_servers::read_by(user, project_dir);
            let path = mcp_project_file::add(project_dir, server, spec)?;
            super::mcp_claude_approval::approve(project_dir, server)?;
            if let Some(user) = user {
                let after = mcp_project_servers::read_by(Some(user), project_dir);
                let added = after.of(ProjectFile::Shared).filter(|s| s.name == server && s.is_in(project_dir));
                mcp_project_servers::approve_by(user, before.servers.iter().filter(|s| approved(s)).chain(added))?;
            }
            Ok(Added::ProjectFile(path))
        }
    }
}

/// Removes `server` from `scope`: from the project's `.mcp.json` here, else with the
/// provider's command, which `run` starts (the terminal hands it the screen; the desktop
/// runs it without one). On failure nothing changes.
pub fn remove(
    project_dir: &Path,
    server: &str,
    scope: McpScope,
    run: impl FnOnce(&mut Command) -> std::io::Result<ExitStatus>,
) -> Result<(), String> {
    if scope == McpScope::Project {
        mcp_project_file::remove(project_dir, server)?;
        return mcp_project_servers::forget(project_dir, server);
    }
    let mut cmd = remove_command(scope, project_dir, server)?;
    let status = run(&mut cmd);
    command_result(&cmd, "remove", status)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_claude_and_codex_have_commands_and_options_are_refused() {
        assert!(login_command(McpScope::Gemini, "x").unwrap_err().contains("no MCP login"));
        assert!(login_command(McpScope::Claude, "-rf").unwrap_err().contains("starting with `-`"));
        let login = login_command(McpScope::Codex, "luna").unwrap();
        let args: Vec<_> = login.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert_eq!(args, ["mcp", "login", "luna"]);
        assert!(remove_command(McpScope::Orchestrate, Path::new("/"), "kael").unwrap_err().contains("built in"));
        assert!(remove_command(McpScope::Gemini, Path::new("/"), "g").unwrap_err().contains("gemini"));
        let rm = remove_command(McpScope::Claude, Path::new("/tmp"), "luna").unwrap();
        assert_eq!(rm.get_current_dir(), Some(Path::new("/tmp")));
    }

    #[test]
    fn a_server_with_keys_goes_to_claude_local_config_never_the_project_file() {
        let dir = std::env::temp_dir().join(format!("jev-mcp-add-local-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let keyed = McpSpec::parse("npx -y @linear/mcp-server", vec![("LINEAR_KEY".into(), "secret".into())]).unwrap();
        let mut seen = Vec::new();
        let user = dir.join("user");
        let added = add_in(&dir, "linear", &keyed, Some(&user), |cmd| {
            seen = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
            Ok(std::process::ExitStatus::default())
        });
        assert_eq!(added, Ok(Added::ClaudeLocal));
        assert_eq!(seen, ["mcp", "add", "--scope", "local", "linear", "-e", "LINEAR_KEY=secret", "--", "npx", "-y", "@linear/mcp-server"]);
        assert!(!mcp_project_file::path(&dir).exists(), "no key is written into the project");
        let plain = McpSpec::parse("npx -y @x/y", vec![]).unwrap();
        assert!(matches!(add_in(&dir, "plain", &plain, Some(&user), |_| panic!("no command")), Ok(Added::ProjectFile(_))));
        assert!(super::super::mcp_health_check::project_trusted_by(&user, &dir), "the first server makes the folder checkable");
        let settings = std::fs::read_to_string(super::super::mcp_claude_approval::path(&dir)).unwrap();
        assert!(settings.contains("\"plain\""), "Claude may start the server the person added: {settings}");
        std::fs::write(mcp_project_file::path(&dir), r#"{"mcpServers":{"theirs":{"command":"x"}}}"#).unwrap();
        let other = dir.join("other-user");
        add_in(&dir, "mine", &plain, Some(&other), |_| panic!()).unwrap();
        assert!(!super::super::mcp_health_check::project_trusted_by(&other, &dir), "adding one does not approve starting someone else's");
        let failed = add_in(&dir, "linear2", &keyed, Some(&user), |_| Err(std::io::Error::other("no claude")));
        assert!(failed.unwrap_err().contains("stay out of .mcp.json"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_project_server_is_removed_from_the_file_without_a_command() {
        let dir = std::env::temp_dir().join(format!("jev-mcp-cli-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let spec = mcp_project_file::McpSpec::parse("npx x", vec![]).unwrap();
        mcp_project_file::add(&dir, "x", &spec).unwrap();
        remove(&dir, "x", McpScope::Project, |_| panic!("no command for the project file")).unwrap();
        assert!(remove(&dir, "x", McpScope::Project, |_| panic!()).is_err());
        let failed = remove(&dir, "x", McpScope::Claude, |_| Err(std::io::Error::other("nope")));
        assert!(failed.unwrap_err().contains("failed to run"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
