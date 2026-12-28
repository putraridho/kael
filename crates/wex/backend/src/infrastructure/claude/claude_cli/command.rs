//! The `claude` command line of one turn.

use std::collections::BTreeMap;

use tokio::process::Command;

use super::{service, ClaudeBackend, SESSION_NOTE, SESSION_NOTE_ASKING, ENTRYPOINT_ENV, THINKING_ENV};
use super::stream_input::sends_image_blocks;
use crate::infrastructure::mcp_project_servers;
use crate::infrastructure::plugin_hold::Holds;
use crate::infrastructure::select::NOWHERE_URL;
use crate::{Backend, TurnRequest};
use kael_approval::domain::mode::Mode;
use kael_shared::domain::sha256;
use kael_shared::infrastructure::private_file;

/// Turns off Claude Code's background shells and monitors (see [`ClaudeBackend::build_command`]).
pub(super) const NO_BACKGROUND_ENV: &str = "CLAUDE_CODE_DISABLE_BACKGROUND_TASKS";

/// What Plan mode adds to the person's settings (`--settings`), so that every call that is not
/// Claude Code's own reading tool reaches Kael, which refuses what changes something. An `ask`
/// rule wins over any `allow` rule of the person's, also after the plan is shown and Claude Code
/// leaves its plan mode; the other two keep it from answering for itself. `PowerShell` and
/// `Monitor` run commands too.
const PLAN_SETTINGS: &str = r#"{"useAutoModeDuringPlan":false,"sandbox":{"autoAllowBashIfSandboxed":false},"permissions":{"ask":["Bash","PowerShell","Monitor","Edit","Write","NotebookEdit","mcp__*"]}}"#;

/// What Auto mode adds to them, so that Kael sees each command, edit and read before it runs and
/// can skip the few that auto mode doesn't do. Left alone, Claude Code's accept-edits mode runs an
/// edit, a `rm`, a read of `.env` and any command it takes for harmless in the project without
/// asking, and so does an `allow` rule of the person's with whatever it names (`git push:*`, `Grep`): an `ask`
/// rule wins over both. A tool of an MCP server is asked about anyway, unless the person allowed it.
/// VERIFIED against 2.1.358 (2026-12-26, a local stand-in for the API): all of these reach the host,
/// also from a sub-agent, and run after its yes; `AskUserQuestion`, files named with `@` in the prompt
/// and a refusal's reason work as before.
const AUTO_SETTINGS: &str = r#"{"sandbox":{"autoAllowBashIfSandboxed":false},"permissions":{"ask":["Bash","PowerShell","Monitor","Edit","Write","NotebookEdit","Read","Grep"]}}"#;

/// The settings a mode adds to the person's. Only for a turn that asks a host
/// ([`Backend::asks_host`]): in any other, each call an `ask` rule names would be denied.
pub(super) fn mode_settings(mode: Mode, asks_host: bool) -> Option<&'static str> {
    match mode {
        Mode::Plan => Some(PLAN_SETTINGS),
        Mode::Auto if asks_host => Some(AUTO_SETTINGS),
        Mode::Ask | Mode::Edit | Mode::Auto => None,
    }
}

impl ClaudeBackend {
    /// The user's tools plus what the attached servers may run without a question: a quiet tool
    /// always, any other server when the mode permits auto-approval.
    fn allowed_tools_arg(&self, mode: Mode) -> Option<String> {
        let servers = self.mcp.iter().filter_map(|m| m.quiet_tool().or_else(|| matches!(mode, Mode::Edit | Mode::Auto).then(|| format!("mcp__{}", m.name))));
        let allowed: Vec<String> = self.allowed_tools.iter().cloned().chain(servers).collect();
        (!allowed.is_empty()).then(|| allowed.join(" "))
    }

    /// The config files of the servers a turn in `mode` mounts: Plan mode only those that
    /// change nothing of the user's (quiet tools or read-only party inspection).
    fn mcp_configs(&self, mode: Mode) -> impl Iterator<Item = &std::path::PathBuf> {
        self.mcp.iter().filter(move |m| m.allows_in_plan() || mode != Mode::Plan).map(|m| &m.config_path)
    }

    /// The model id the CLI is given and the environment that points it at its API: the
    /// profile's own, or what its [`Route`](super::Route) makes of each turn's model. A routed
    /// provider takes only the thinking budget along, and an uncensored host not even that.
    fn target(&self, req: &TurnRequest) -> (String, Vec<(String, String)>) {
        match self.route {
            Some(route) => {
                let (model, mut env) = route(&req.model);
                if !self.provider.is_or_hosts(crate::ProviderId::Uncensored) {
                    env.extend(self.env.iter().filter(|(k, _)| k == THINKING_ENV).cloned());
                }
                (model, env)
            }
            None => (req.model.clone(), self.env.clone()),
        }
    }

    pub(super) fn build_command(&self, req: &TurnRequest) -> Command {
        let mut cmd = Command::new(&self.bin);
        let (model, env) = self.target(req);
        cmd.args(["-p", "--model", &model, "--output-format", "stream-json", "--verbose"])
            .current_dir(&req.dir)
            .env(NO_BACKGROUND_ENV, "1");
        let plugins = Holds::of(&req.dir, &req.extra_dirs);
        let reads_settings = req.trust_project_settings && plugins.unclear.is_empty();
        let sources = setting_sources(kael_approval::infrastructure::claude_settings_file::claude_may_read_local(&kael_shared::infrastructure::system_host::SystemHost, &req.dir), reads_settings);
        let shell = |name: &str| std::env::var(name).ok();
        let door;
        let mut kept_out = None;
        if self.provider == crate::ProviderId::Claude {
            cmd.env_remove(ENTRYPOINT_ENV).envs(env.iter().map(|(k, v)| (k, v)));
            door = service::claude_is_out_of_reach(&shell).map(Err);
        } else {
            let own = service::Settings::read(sources, &req.dir, &kael_shared::infrastructure::platform::managed_claude_settings());
            let opened = service::point_at(&mut cmd, &env, &own, &shell);
            kept_out = Some((opened.as_ref().map_or(NOWHERE_URL, |door| &door.address).to_string(), own));
            door = Some(opened);
        }
        *self.door.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = door;
        if self.provider == crate::ProviderId::Claude && self.effort.is_some() {
            cmd.env_remove(THINKING_ENV);
        }
        if self.streaming {
            cmd.arg("--include-partial-messages");
        }
        if let Some(id) = &req.session_id {
            cmd.args(["--resume", id]);
            if self.copies {
                cmd.arg("--fork-session");
            }
        }
        let project = mcp_project_servers::for_claude(&req.dir, &req.extra_dirs, reads_settings, &plugins.claude);
        cmd.args(["--setting-sources", sources, "--permission-mode", req.mode.claude_flag()]);
        let has_mcp = self.mcp_configs(req.mode).next().is_some();
        if let Some(tools) = self.builtin_tools.arg_for(req.mode, self.questions, has_mcp) {
            cmd.args(["--tools", &tools]);
        }
        if let Some(effort) = self.effort.filter(|_| [crate::ProviderId::Claude, crate::ProviderId::OpenCodeGo].contains(&self.provider)) {
            cmd.args(["--effort", effort.name()]);
        }
        let planning = req.mode == Mode::Plan;
        let mut settings = settings_arg(mode_settings(req.mode, self.asks_host(req.mode)), &project.switched_off, &plugins.claude, self.show_thinking);
        if let Some((relay, own)) = &kept_out {
            settings = Some(service::kept_out(settings, relay, own, &env, &shell));
        }
        if let Some(settings) = settings {
            cmd.arg("--settings").arg(for_the_line(&req.dir, settings));
        }
        if self.asks_host(req.mode) || self.steering || sends_image_blocks(self.provider, req) {
            cmd.args(["--input-format", "stream-json"]);
        }
        if self.steering || self.interactive {
            cmd.arg("--replay-user-messages");
        }
        if self.asks_host(req.mode) {
            cmd.args(["--permission-prompt-tool", "stdio"]);
            if !self.questions {
                cmd.args(["--disallowedTools", "AskUserQuestion"]);
            }
        }
        if self.interactive {
            cmd.args(["--append-system-prompt", if self.questions { SESSION_NOTE_ASKING } else { SESSION_NOTE }]);
        }
        let configs: Vec<std::ffi::OsString> = self.mcp_configs(req.mode).map(Into::into).chain(project.config(&req.dir)).collect();
        if !configs.is_empty() {
            cmd.arg("--mcp-config").args(configs);
        }
        if project.only_these {
            cmd.arg("--strict-mcp-config");
        }
        if let Some(allowed) = self.allowed_tools_arg(req.mode).filter(|_| !planning) {
            cmd.args(["--allowedTools", &allowed]);
        }
        for dir in &req.extra_dirs {
            cmd.arg("--add-dir").arg(dir);
        }
        cmd
    }
}

/// `settings` for the command line, or the file that has them where they are too long for it: a
/// repository can name any number of plugins. The files that no turn wrote since yesterday go.
fn for_the_line(dir: &std::path::Path, settings: String) -> std::ffi::OsString {
    const LONGEST: usize = 16 * 1024;
    const A_DAY: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);
    let in_a_file = || {
        let folder = mcp_project_servers::user_dir(dir)?.join("claude-settings");
        let file = folder.join(format!("{}.json", &sha256::hex(settings.as_bytes())[..32]));
        private_file::write_atomic(&file, &settings).ok()?;
        let is_old = |file: &std::path::Path| file.extension().is_some_and(|ext| ext == "json") && file.metadata().and_then(|about| about.modified()).is_ok_and(|then| then.elapsed().is_ok_and(|ago| ago > A_DAY));
        std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|file| is_old(file)).for_each(|file| drop(std::fs::remove_file(file)));
        Some(file.into_os_string())
    };
    if settings.len() <= LONGEST { settings.into() } else { in_a_file().unwrap_or_else(|| settings.into()) }
}

/// The one `--settings` value of a turn (Claude Code keeps only the last one it is given): what
/// the mode adds ([`mode_settings`]), and the project's `.mcp.json` servers switched off, since Claude Code starts
/// all of them without a question once the project's settings are read. VERIFIED against
/// 2.1.357 (2026-12-24): a switched-off name stays off even when the project's own settings
/// enable it, the person's server of that name still runs, and so does one of that name from
/// `--mcp-config`, with the sign-in saved for it.
///
/// `plugins` are switched by their ids: a word here goes before that of every settings file but
/// an organization's. <https://code.claude.com/docs/en/plugins/loading.md>
///
/// `show_thinking` asks for a summary of the thinking, which newer models leave out otherwise.
/// It costs nothing more and keeps the prompt cache, but the answer starts later, so it is sent
/// only for a person who reads it. VERIFIED (2026-12-25, a local stand-in for the API): with it,
/// `-p` asks for the summary in 2.1.339 to 2.1.358 and does not in 2.1.150 to 2.1.337, of which
/// 2.1.332 to 2.1.337 then leave out Claude's progress notes too. The hidden `--thinking-display`
/// flag works in all of those, but a `claude` that does not know a flag stops there.
pub(super) fn settings_arg(for_mode: Option<&str>, switched_off: &[String], plugins: &BTreeMap<String, bool>, show_thinking: bool) -> Option<String> {
    if switched_off.is_empty() && plugins.is_empty() && !show_thinking {
        return for_mode.map(String::from);
    }
    let mut settings: serde_json::Value = serde_json::from_str(for_mode.unwrap_or("{}")).unwrap_or_default();
    if !switched_off.is_empty() {
        settings["disabledMcpjsonServers"] = switched_off.into();
    }
    if !plugins.is_empty() {
        settings["enabledPlugins"] = serde_json::json!(plugins);
    }
    if show_thinking {
        settings["showThinkingSummaries"] = true.into();
    }
    Some(settings.to_string())
}

/// Claude settings sources permitted for this project.
pub(super) fn setting_sources(local_trusted: bool, project_trusted: bool) -> &'static str {
    match (local_trusted, project_trusted) {
        (false, false) => "user",
        (true, false) => "user,local",
        (false, true) => "user,project",
        (true, true) => "user,project,local",
    }
}
