//! The `claude` command line of one turn.

use tokio::process::Command;

use super::{ClaudeBackend, SESSION_NOTE, SESSION_NOTE_ASKING, THINKING_ENV};
use super::stream_input::sends_image_blocks;
use crate::{Backend, TurnRequest};
use kael_approval::domain::mode::Mode;

/// Turns off Claude Code's background shells and monitors (see [`ClaudeBackend::build_command`]).
pub(super) const NO_BACKGROUND_ENV: &str = "CLAUDE_CODE_DISABLE_BACKGROUND_TASKS";

/// What Plan mode adds to the person's settings (`--settings`), so that every call that is not
/// Claude Code's own reading tool reaches Kael, which refuses what changes something. An `ask`
/// rule wins over any `allow` rule of the person's, also after the plan is shown and Claude Code
/// leaves its plan mode; the other two keep it from answering for itself. `PowerShell` and
/// `Monitor` run commands too.
const PLAN_SETTINGS: &str = r#"{"useAutoModeDuringPlan":false,"sandbox":{"autoAllowBashIfSandboxed":false},"permissions":{"ask":["Bash","PowerShell","Monitor","Edit","Write","NotebookEdit","mcp__*"]}}"#;

impl ClaudeBackend {
    /// The user's tools plus what the attached servers may run without a question: a quiet tool
    /// always, any other server when the mode permits auto-approval.
    fn allowed_tools_arg(&self, mode: Mode) -> Option<String> {
        let servers = self.mcp.iter().filter_map(|m| m.quiet_tool().or_else(|| matches!(mode, Mode::Edit | Mode::Auto).then(|| format!("mcp__{}", m.name))));
        let allowed: Vec<String> = self.allowed_tools.iter().cloned().chain(servers).collect();
        (!allowed.is_empty()).then(|| allowed.join(" "))
    }

    /// The config files of the servers a turn in `mode` mounts: Plan mode only the quiet ones,
    /// which change nothing of the user's.
    fn mcp_configs(&self, mode: Mode) -> impl Iterator<Item = &std::path::PathBuf> {
        self.mcp.iter().filter(move |m| m.quiet.is_some() || mode != Mode::Plan).map(|m| &m.config_path)
    }

    /// The model id the CLI is given and the environment that points it at its API: the
    /// profile's own, or what its [`Route`](super::Route) makes of each turn's model.
    fn target(&self, req: &TurnRequest) -> (String, Vec<(String, String)>) {
        match self.route {
            Some(route) => route(&req.model),
            None => (req.model.clone(), self.env.clone()),
        }
    }

    pub(super) fn build_command(&self, req: &TurnRequest) -> Command {
        let mut cmd = Command::new(&self.bin);
        let (model, env) = self.target(req);
        cmd.args(["-p", "--model", &model, "--output-format", "stream-json", "--verbose"])
            .current_dir(&req.dir)
            .env(NO_BACKGROUND_ENV, "1")
            .envs(env.iter().map(|(k, v)| (k, v)));
        if self.provider == crate::ProviderId::Claude {
            cmd.env_remove(THINKING_ENV);
        }
        if self.streaming {
            cmd.arg("--include-partial-messages");
        }
        if let Some(id) = &req.session_id {
            cmd.args(["--resume", id]);
        }
        let sources = setting_sources(kael_approval::infrastructure::claude_settings_file::local_settings_trusted(&kael_shared::infrastructure::system_host::SystemHost, &req.dir), req.trust_project_settings);
        cmd.args(["--setting-sources", sources, "--permission-mode", req.mode.claude_flag()]);
        if let Some(tools) = self.builtin_tools.arg(req.mode, self.questions) {
            cmd.args(["--tools", &tools]);
        }
        if let Some(effort) = self.effort.filter(|_| self.provider == crate::ProviderId::Claude) {
            cmd.args(["--effort", effort.name()]);
        }
        let planning = req.mode == Mode::Plan;
        if planning {
            cmd.args(["--settings", PLAN_SETTINGS]);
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
        for (n, config) in self.mcp_configs(req.mode).enumerate() {
            if n == 0 {
                cmd.arg("--mcp-config");
            }
            cmd.arg(config);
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

/// Claude settings sources permitted for this project.
pub(super) fn setting_sources(local_trusted: bool, project_trusted: bool) -> &'static str {
    match (local_trusted, project_trusted) {
        (false, false) => "user",
        (true, false) => "user,local",
        (false, true) => "user,project",
        (true, true) => "user,project,local",
    }
}
