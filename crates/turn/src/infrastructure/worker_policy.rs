//! The [`WorkerPolicy`] of a delegated worker: the same privacy policy, secret scan and audit
//! log the planner's own turns answer to ([`Guards`]), the permission mode and project trust
//! a worker's turn runs under, and the rule that answers its tool calls.

use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};

use kael_approval::application::extension_hooks::trust::project_settings_trusted;
use kael_approval::domain::mode::Mode;
use kael_approval::domain::permission_rule;
use kael_approval::domain::plan_mode::{self, InPlan};
use kael_approval::domain::worker_command::worker_may_run;
use kael_approval::infrastructure::claude_settings_file;
use kael_backend::{Approver, Decision, PermissionRequest, ProviderId, TurnRequest, NO_ONE_TO_ASK};
use kael_orchestration::application::ports::{Screen, WorkerPolicy};
use crate::application::guards::Guards;
use crate::domain::privacy::outgoing;

/// Owns the worker guards: each worker answers to the same privacy policy and paid-fallback
/// setting as the planner's own turns.
pub struct GuardedWorkers {
    guards: Mutex<Guards>,
}

impl GuardedWorkers {
    /// Wraps the user's [`Guards`] with synchronized worker admission.
    pub fn new(guards: Guards) -> Self {
        Self { guards: Mutex::new(guards) }
    }

    fn guards(&self) -> MutexGuard<'_, Guards> {
        self.guards.lock().unwrap_or_else(|error| error.into_inner())
    }
}

impl WorkerPolicy for GuardedWorkers {
    fn screen(&self, repo: &Path, outgoing_text: &str, brief: &str) -> Screen {
        let guards = self.guards();
        let verdict = guards.privacy.check(repo, outgoing_text, &[], guards.home.as_deref());
        let permitted = kael_shared::ALL_PROVIDERS.into_iter().filter(|p| verdict.permits(*p)).collect();
        let judge_prompt = guards.may_leave(repo, outgoing_text, &[]).then(|| outgoing::prepare(&guards.privacy, brief).prompt);
        Screen { permitted, refusal: verdict.refusal_line(), judge_prompt }
    }

    fn admits(&self, provider: ProviderId, model: &str, attempts: u32) -> bool {
        let guards = self.guards();
        !guards.is_paid(provider, model) || guards.may_pay(attempts)
    }

    fn outgoing(&self, prompt: &str, provider: ProviderId, model: &str, now_ms: u64) -> String {
        self.guards().outgoing(prompt, provider, model, now_ms).prompt
    }

    fn request(&self, dir: &Path, model: &str, prompt: String, read_only: bool) -> TurnRequest {
        let mode = if read_only { Mode::Plan } else { Mode::default() };
        TurnRequest { dir: dir.to_path_buf(), model: model.to_string(), prompt, images: vec![], session_id: None, mode, trust_project_settings: project_settings_trusted(dir), extra_dirs: vec![] }
    }

    fn approver(&self, dir: &Path, read_only: bool) -> Arc<dyn Approver> {
        let allowed_tools = permission_rule::split_rules(&kael_shared::infrastructure::env_file::lookup("CODE_ALLOWED_TOOLS").unwrap_or_default());
        let home = std::env::var("HOME").ok();
        let setting = claude_settings_file::plans_directory(&kael_shared::infrastructure::system_host::SystemHost, dir, home.as_deref().map(Path::new));
        let plans = plan_mode::plans_folder(setting.as_deref(), dir, kael_shared::infrastructure::env_file::lookup("CLAUDE_CONFIG_DIR"), home);
        Arc::new(WorkerApprover { allowed_tools, read_only, dir: dir.to_path_buf(), plans })
    }
}

/// Answers a worker's tool calls with nobody to ask (a CLI that asks Kael: Gemini on
/// Antigravity, Grok over ACP, and Claude Code for a read-only piece; Codex, and Claude Code for
/// an editing one, decide inside their own CLI). Allowed:
/// what `CODE_ALLOWED_TOOLS` allows, as Claude Code workers are told with `--allowedTools`
/// (not in plan mode, as in the planner's own turns); for an editing worker a shell command
/// [`worker_may_run`] judges safe in its own folder, for a read-only one what plan mode lets through; and for an editing worker an `Edit` of a file inside its
/// folder (Grok has no accept-edits mode, so it asks about every edit). A read-only worker also
/// writes the plan Claude Code keeps for itself, and is told that nothing may be changed when it
/// tries to. Everything else is denied as having nobody to ask, so the failure still names
/// `CODE_ALLOWED_TOOLS`.
pub struct WorkerApprover {
    pub allowed_tools: Vec<String>,
    pub read_only: bool,
    /// The worker's own folder: its git worktree.
    pub dir: PathBuf,
    /// Where Claude Code writes its plans.
    pub plans: Option<PathBuf>,
}

impl WorkerApprover {
    pub fn decision(&self, req: &PermissionRequest) -> Decision {
        let command = req.input.str_field("command");
        let by_setting = !self.read_only && permission_rule::allowed_by(&self.allowed_tools, &req.tool, command);
        let safe_here = !self.read_only && req.tool == "Bash" && req.blocked_path.is_none() && command.is_some_and(worker_may_run);
        let edit_here = !self.read_only && req.tool == "Edit" && req.input.str_field("file_path").is_some_and(|f| self.inside(f));
        let in_plan = self.read_only.then(|| plan_mode::in_plan(&req.tool, command, req.input.str_field("file_path"), &self.dir, self.plans.as_deref()));
        let reads_here = in_plan == Some(InPlan::Allow) && req.blocked_path.as_ref().is_none_or(|p| Path::new(p).starts_with(&self.dir));
        if by_setting || safe_here || edit_here || reads_here {
            Decision::Allow
        } else if in_plan == Some(InPlan::Refuse) || (self.read_only && req.tool == plan_mode::SHOWS_THE_PLAN) {
            Decision::Deny { reason: plan_mode::REFUSED_WORKER.to_string() }
        } else {
            Decision::Deny { reason: NO_ONE_TO_ASK.to_string() }
        }
    }

    /// Whether `file` (absolute, or relative to the worker's folder) is inside that folder
    /// and not in its `.git`, judged on the words of the path (no `..`; a `.` is dropped).
    fn inside(&self, file: &str) -> bool {
        let path = Path::new(file);
        let full = if path.is_absolute() { path.to_path_buf() } else { self.dir.join(path) };
        let Ok(rest) = full.strip_prefix(&self.dir) else { return false };
        let mut parts = rest.components().peekable();
        parts.peek().is_some()
            && rest.components().all(|c| matches!(c, Component::Normal(_)))
            && !matches!(parts.next(), Some(Component::Normal(first)) if first == ".git")
    }
}

impl Approver for WorkerApprover {
    fn decide<'a>(&'a self, req: &'a PermissionRequest) -> Pin<Box<dyn Future<Output = Decision> + Send + 'a>> {
        let decision = self.decision(req);
        Box::pin(async move { decision })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_approval::infrastructure::tool_input_wire::tool_input_from_json;
    use crate::domain::failover_policy::FailoverPolicy;

    #[test]
    fn paid_fallback_off_allows_first_attempt_but_not_retries() {
        let policy = GuardedWorkers::new(Guards {
            failover: FailoverPolicy { paid_fallback: false, ..FailoverPolicy::default() },
            ..Guards::default()
        });
        for (provider, model) in [(ProviderId::DeepSeek, "deepseek-flash"), (ProviderId::Claude, "claude-fable-5-2")] {
            assert!(policy.admits(provider, model, 0));
            assert!(!policy.admits(provider, model, 1));
            assert!(!policy.admits(provider, model, 2));
        }
        assert!(policy.admits(ProviderId::Claude, "claude-sonnet-5-5", 1));
    }

    #[test]
    fn a_worker_on_a_custom_codex_backend_needs_the_paid_fallback() {
        use kael_providers::domain::funding::{Funding, Fundings};
        let mut guards = Guards { failover: FailoverPolicy { paid_fallback: false, ..FailoverPolicy::default() }, ..Guards::default() };
        let native = GuardedWorkers::new(Guards { failover: guards.failover, ..Guards::default() });
        assert!(native.admits(ProviderId::Codex, "gpt-6.1-terra", 1));
        guards.set_fundings(Fundings::default().with(ProviderId::Codex, Funding::Custom));
        let policy = GuardedWorkers::new(guards);
        assert!(policy.admits(ProviderId::Codex, "gpt-6.1-terra", 0));
        assert!(!policy.admits(ProviderId::Codex, "gpt-6.1-terra", 1));
    }

    fn bash(command: &str) -> PermissionRequest {
        let input = tool_input_from_json(&serde_json::json!({ "command": command }));
        PermissionRequest { id: "1".into(), tool: "Bash".into(), summary: command.into(), input, blocked_path: None }
    }

    fn worker(allowed: &[&str], read_only: bool) -> WorkerApprover {
        WorkerApprover { allowed_tools: allowed.iter().map(|s| s.to_string()).collect(), read_only, dir: PathBuf::from("/state/worktrees/w1"), plans: Some("/home/u/.claude/plans".into()) }
    }

    fn edit(file: &str) -> PermissionRequest {
        let input = tool_input_from_json(&serde_json::json!({ "file_path": file }));
        PermissionRequest { id: "2".into(), tool: "Edit".into(), summary: file.into(), input, blocked_path: None }
    }

    #[test]
    fn an_editing_worker_edits_inside_its_worktree_only() {
        let w = worker(&[], false);
        for inside in ["/state/worktrees/w1/src/a.rs", "src/a.rs", "README.md", "./src/a.rs"] {
            assert_eq!(w.decision(&edit(inside)), Decision::Allow, "{inside}");
        }
        for outside in [
            "/state/worktrees/w1",
            "/state/worktrees/w1/../w2/a.rs",
            "../x.rs",
            "src/../../x.rs",
            "/home/u/.bashrc",
            "/state/worktrees/w10/a.rs",
            "/state/worktrees/w1/.git/config",
            ".git/hooks/pre-commit",
        ] {
            assert!(matches!(w.decision(&edit(outside)), Decision::Deny { .. }), "{outside}");
        }
    }

    #[test]
    fn a_read_only_worker_never_edits() {
        assert!(matches!(worker(&[], true).decision(&edit("src/a.rs")), Decision::Deny { .. }));
    }

    #[test]
    fn safe_commands_run_and_the_rest_are_denied_as_nobody_to_ask() {
        let w = worker(&[], true);
        assert_eq!(w.decision(&bash("git diff")), Decision::Allow);
        assert_eq!(w.decision(&bash("grep -rn foo src")), Decision::Allow);
        for changes in ["rm -rf src", "git commit -m x", "python3 x.py"] {
            assert_eq!(w.decision(&bash(changes)), Decision::Deny { reason: plan_mode::REFUSED_WORKER.into() }, "{changes}");
            assert_eq!(worker(&[], false).decision(&bash(changes)), Decision::Deny { reason: NO_ONE_TO_ASK.into() }, "{changes}");
        }
        assert_eq!(w.decision(&bash("cat ~/.ssh/id_rsa")), Decision::Deny { reason: NO_ONE_TO_ASK.into() });
        assert_eq!(w.decision(&bash("cat /state/worktrees/w1/a.rs")), Decision::Allow, "its own folder in full");
        assert_eq!(w.decision(&edit("/home/u/.claude/plans/look.md")), Decision::Allow, "the plan the CLI keeps for itself");
    }

    #[test]
    fn code_allowed_tools_apply_to_editing_workers_only() {
        assert_eq!(worker(&["Bash(python3 *)"], false).decision(&bash("python3 x.py")), Decision::Allow);
        assert!(matches!(worker(&["Bash(python3 *)"], true).decision(&bash("python3 x.py")), Decision::Deny { .. }));
    }

    #[test]
    fn a_command_blocked_by_its_path_or_another_tool_is_not_auto_allowed() {
        let w = worker(&[], false);
        let mut outside = bash("cat notes.txt");
        outside.blocked_path = Some("/etc".into());
        assert!(matches!(w.decision(&outside), Decision::Deny { .. }));
        let mut other = bash("git diff");
        other.tool = "acp_WebFetch".into();
        assert!(matches!(w.decision(&other), Decision::Deny { .. }));
    }
}
