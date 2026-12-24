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
use kael_approval::domain::read_command::{reads, Reads};
use kael_approval::domain::worker_command::worker_may_run;
use kael_approval::infrastructure::claude_settings_file;
use kael_backend::{Approver, Decision, PermissionRequest, ProviderId, TurnRequest, NO_ONE_TO_ASK};
use kael_orchestration::application::ports::{LeaveNow, Screen, WorkerPolicy};
use kael_orchestration::domain::leave::Leave;
use crate::application::guards::Guards;
use crate::domain::privacy::outgoing;

/// Owns the worker guards: each worker answers to the same privacy policy and paid-fallback
/// setting as the planner's own turns.
pub struct GuardedWorkers {
    guards: Mutex<Guards>,
    /// The state folder and the project whose settings files the guards came from.
    files: Option<(PathBuf, PathBuf)>,
    kept_here: Option<KeptHere>,
}

type KeptHere = fn(&Path) -> Option<String>;

impl GuardedWorkers {
    /// Wraps the user's [`Guards`] with synchronized worker admission.
    pub fn new(guards: Guards) -> Self {
        Self { guards: Mutex::new(guards), files: None, kept_here: None }
    }

    /// Go by what the settings files of `state` and `project` say each time a piece is handed out:
    /// one of these serves a conversation for as long as it is open, and a limit set meanwhile holds
    /// for its next worker too.
    ///
    /// `kept_here` says why nothing may leave from a project, whatever its rules.
    pub fn following(mut self, state: &Path, project: &Path, kept_here: KeptHere) -> Self {
        self.kept_here = Some(kept_here);
        self.files = Some((state.to_path_buf(), project.to_path_buf()));
        self
    }

    fn guards(&self) -> MutexGuard<'_, Guards> {
        self.guards.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// The guards, by what the settings files say now.
    fn guards_now(&self) -> MutexGuard<'_, Guards> {
        let mut guards = self.guards();
        if let Some((state, project)) = &self.files {
            guards.refresh(&kael_shared::infrastructure::system_host::SystemHost, Some(state), project);
        }
        guards
    }
}

impl WorkerPolicy for GuardedWorkers {
    fn screen(&self, repo: &Path, outgoing_text: &str, brief: &str) -> Screen {
        if let Some(refusal) = self.files.as_ref().zip(self.kept_here).and_then(|((_, project), why)| why(project)) {
            return Screen { permitted: Vec::new(), refusal, judge_prompt: None };
        }
        let guards = self.guards_now();
        let verdict = guards.privacy.check(repo, outgoing_text, &[], guards.home.as_deref());
        let permitted = kael_shared::ALL_PROVIDERS.into_iter().filter(|p| verdict.permits(*p)).collect();
        let judge_prompt = guards.may_leave(repo, outgoing_text, &[]).then(|| outgoing::prepare(&guards.privacy, brief).prompt);
        Screen { permitted, refusal: verdict.refusal_line(), judge_prompt }
    }

    fn admits(&self, provider: ProviderId, model: &str, attempts: u32) -> bool {
        let guards = self.guards_now();
        !guards.is_paid(provider, model) || guards.may_pay(attempts)
    }

    fn outgoing(&self, prompt: &str, provider: ProviderId, model: &str, now_ms: u64) -> String {
        self.guards().outgoing(prompt, provider, model, now_ms).prompt
    }

    fn request(&self, dir: &Path, model: &str, prompt: String, read_only: bool, leave: Leave) -> TurnRequest {
        let mode = match leave {
            _ if read_only => Mode::Plan,
            Leave::All => Mode::Auto,
            Leave::Asks | Leave::Usual => Mode::default(),
        };
        TurnRequest { dir: dir.to_path_buf(), model: model.to_string(), prompt, images: vec![], session_id: None, mode, trust_project_settings: project_settings_trusted(dir), extra_dirs: vec![] }
    }

    fn approver(&self, dir: &Path, read_only: bool, repo: &Path, leave: LeaveNow) -> Arc<dyn Approver> {
        let allowed_tools = permission_rule::split_rules(&kael_shared::infrastructure::env_file::lookup("CODE_ALLOWED_TOOLS").unwrap_or_default());
        let home = std::env::var("HOME").ok();
        let setting = claude_settings_file::plans_directory(&kael_shared::infrastructure::system_host::SystemHost, dir, home.as_deref().map(Path::new));
        let plans = plan_mode::plans_folder(setting.as_deref(), dir, kael_shared::infrastructure::env_file::lookup("CLAUDE_CONFIG_DIR"), home.clone());
        Arc::new(WorkerApprover { home: home.map(PathBuf::from), allowed_tools, read_only, dir: dir.to_path_buf(), plans, repo: repo.to_path_buf(), leave })
    }
}

/// Answers a worker's tool calls with nobody to ask (a CLI that asks Kael: Gemini on
/// Antigravity, Grok over ACP, Codex for what its sandbox stops, and Claude Code for a read-only
/// piece and in auto mode; otherwise it decides for itself). Allowed:
/// what `CODE_ALLOWED_TOOLS` allows, as Claude Code workers are told with `--allowedTools`
/// (not in plan mode, as in the planner's own turns); for an editing worker a shell command
/// [`worker_may_run`] judges safe in its own folder, for a read-only one what plan mode lets through; for an editing worker an `Edit` of a file inside its
/// folder (Grok has no accept-edits mode, so it asks about every edit); and in auto mode, for an
/// editing worker, everything that stays in its worktree. A read-only worker also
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
    /// The person's own folder, which the worktree was made from.
    pub repo: PathBuf,
    pub home: Option<PathBuf>,
    /// How far it may go now.
    pub leave: LeaveNow,
}

impl WorkerApprover {
    pub fn decision(&self, req: &PermissionRequest) -> Decision {
        let command = req.input.str_field("command");
        let by_setting = !self.read_only && permission_rule::allowed_by(&self.allowed_tools, &req.tool, command);
        let safe_here = !self.read_only && req.tool == "Bash" && req.blocked_path.is_none() && command.is_some_and(worker_may_run);
        let edit_here = !self.read_only && req.tool == "Edit" && req.input.str_field("file_path").is_some_and(|f| self.inside(f));
        let in_plan = self.read_only.then(|| plan_mode::in_plan(&req.tool, command, req.input.str_field("file_path"), &self.dir, self.plans.as_deref()));
        let reads_here = in_plan == Some(InPlan::Allow) && req.blocked_path.as_ref().is_none_or(|p| Path::new(p).starts_with(&self.dir));
        let in_auto = !self.read_only && (self.leave)() == Leave::All && self.stays_in_the_worktree(req);
        if by_setting || safe_here || edit_here || reads_here || in_auto {
            Decision::Allow
        } else if in_plan == Some(InPlan::Refuse) || (self.read_only && req.tool == plan_mode::SHOWS_THE_PLAN) {
            Decision::Deny { reason: plan_mode::REFUSED_WORKER.to_string() }
        } else {
            Decision::Deny { reason: NO_ONE_TO_ASK.to_string() }
        }
    }

    /// Whether a call can be allowed in auto mode, where a worker's commands are not asked about.
    /// It may look anywhere and write in its worktree and the temp folder. Refused: what names
    /// the person's folder (its brief may, and two would write there at once), a git command
    /// that changes the repository, since a commit takes the work out of the diff that Kael
    /// merges, and a call whose shape is not known.
    fn stays_in_the_worktree(&self, req: &PermissionRequest) -> bool {
        let field = |names: &[&str]| names.iter().find_map(|name| req.input.str_field(name));
        let (command, folder) = (field(&["command", "CommandLine"]), field(&["folder", "cwd", "Cwd", "workdir"]));
        let file = field(&["file_path", "notebook_path", "TargetFile"]);
        if let Some(command) = command {
            let git = command.split(|c: char| !(c.is_ascii_alphanumeric() || "-_./".contains(c))).any(|word| word == "git" || word.ends_with("/git"));
            let only_reads = reads(command, &self.dir) != Reads::Not;
            let blocked = req.blocked_path.as_deref().filter(|_| !only_reads);
            return !self.names_the_persons_folder(command) && folder.into_iter().chain(blocked).all(|place| self.may_write(place)) && (!git || only_reads);
        }
        match req.tool.as_str() {
            "codex_apply_patch" => {
                let files = req.input.get("paths").map(|paths| paths.items()).unwrap_or_default();
                !files.is_empty() && files.iter().all(|file| self.may_write(file.raw().trim_matches('"')))
            }
            tool if tool.starts_with("mcp__") => !req.input.fields().any(|(_, value)| self.names_the_persons_folder(&value.text())),
            tool if plan_mode::in_plan(tool, None, None, &self.dir, None) == InPlan::Ask => true,
            _ => file.is_some_and(|file| self.may_write(file)),
        }
    }

    /// Whether `place` is the worktree, something inside it, or the temp folder (not the person's
    /// folder in there).
    fn may_write(&self, place: &str) -> bool {
        let path = Path::new(place);
        let plain = path.components().all(|part| !matches!(part, Component::ParentDir));
        let temp = [std::env::temp_dir(), "/tmp".into(), "/private/tmp".into()].iter().any(|temp| path.starts_with(temp));
        path == self.dir || self.inside(place) || (plain && temp && !path.starts_with(&self.repo) && !self.dir.parent().is_some_and(|others| path.starts_with(others)))
    }

    /// Whether `text` names the person's folder, also through `~` or `$HOME`, or climbs above it.
    fn names_the_persons_folder(&self, text: &str) -> bool {
        let repo = self.repo.to_string_lossy();
        let in_a_name = |c: char| c.is_alphanumeric() || "_-.".contains(c);
        let names = |place: &str| {
            text.match_indices(place).any(|(at, _)| {
                let (before, after) = (text[..at].chars().next_back(), text[at + place.len()..].chars().next());
                !before.is_some_and(|c| in_a_name(c) || c == '/') && !after.is_some_and(in_a_name)
            })
        };
        let from_home = self.home.as_ref().and_then(|home| Path::new(&*repo).strip_prefix(home).ok()).map(|rest| rest.to_string_lossy().into_owned()).filter(|rest| !rest.is_empty());
        let homes = ["~/", "$HOME/", "${HOME}/", "$HOME\"/", "${HOME}\"/"];
        names(&repo) || homes.iter().any(|home| text.contains(&format!("{home}..")) || from_home.as_ref().is_some_and(|rest| names(&format!("{home}{rest}"))))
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
    fn a_limit_set_while_the_conversation_is_open_holds_for_the_next_worker() {
        let base = std::env::temp_dir().join(format!("kael-worker-limits-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let host = kael_shared::infrastructure::system_host::SystemHost;
        let guards = Guards::load(&host, Arc::new(crate::infrastructure::privacy_audit::FilePrivacyAudit), Some(&base), &base);
        let policy = GuardedWorkers::new(guards).following(&base, &base, |_| None);
        assert!(policy.admits(ProviderId::DeepSeek, "deepseek-flash", 1) && !policy.screen(&base, "a", "a").permitted.is_empty());
        std::fs::write(base.join("failover"), "paid-fallback off").unwrap();
        std::fs::write(base.join("privacy.rules"), "local-only on").unwrap();
        assert!(!policy.admits(ProviderId::DeepSeek, "deepseek-flash", 1));
        assert!(policy.screen(&base, "a", "a").permitted.is_empty());
        let _ = std::fs::remove_dir_all(&base);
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
        WorkerApprover { allowed_tools: allowed.iter().map(|s| s.to_string()).collect(), read_only, dir: PathBuf::from("/state/worktrees/w1"), plans: Some("/home/u/.claude/plans".into()), repo: "/home/u/app".into(), home: Some("/home/u".into()), leave: Arc::new(|| Leave::Usual) }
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

    #[test]
    fn in_auto_mode_an_editing_worker_runs_any_command_that_stays_in_its_worktree() {
        let auto = |read_only| WorkerApprover { leave: Arc::new(|| Leave::All), ..worker(&[], read_only) };
        let w = auto(false);
        for runs in ["python3 x.py", "rm -rf target", "curl -s https://example.com", "npm install && npm test", "git diff | head", "python3 /state/worktrees/w1/x.py", "cat digit.txt"] {
            assert_eq!(w.decision(&bash(runs)), Decision::Allow, "{runs}");
            assert!(matches!(auto(true).decision(&bash(runs)), Decision::Deny { .. }) || runs.starts_with("git") || runs.starts_with("cat"), "a read-only piece stays read-only: {runs}");
        }
        for stays_refused in ["git commit -am x", "/usr/bin/git push", "ls && (git stash)", "rm -rf /home/u/app/src", "cd /home/u/app && npm test", "cd ~/app && ls", "echo x > ~/../u/app/x", "echo x > \"$HOME/app/x\"", "python3 -c \"open(os.path.expanduser('~/app/x'),'w')\""] {
            assert!(matches!(w.decision(&bash(stays_refused)), Decision::Deny { .. }), "{stays_refused}");
        }
        assert_eq!(w.decision(&edit("src/a.rs")), Decision::Allow);
        assert!(matches!(w.decision(&edit("/home/u/app/src/a.rs")), Decision::Deny { .. }));
        let call = |tool: &str, input: serde_json::Value, blocked: Option<&str>| {
            w.decision(&PermissionRequest { id: "3".into(), tool: tool.into(), summary: String::new(), input: tool_input_from_json(&input), blocked_path: blocked.map(String::from) })
        };
        assert_eq!(call("codex_apply_patch", serde_json::json!({ "paths": ["src/a.rs", "/state/worktrees/w1/b.rs"] }), None), Decision::Allow);
        assert_eq!(call("Bash", serde_json::json!({ "command": "ls", "folder": "/state/worktrees/w1/src" }), None), Decision::Allow);
        for (tool, input, blocked) in [
            ("codex_apply_patch", serde_json::json!({ "paths": ["src/a.rs", "/elsewhere/b.rs"] }), None),
            ("codex_apply_patch", serde_json::json!({ "paths": [] }), None),
            ("codex_permissions", serde_json::json!({ "permissions": { "fileSystem": { "write": ["/elsewhere"] } } }), None),
            ("Bash", serde_json::json!({ "command": "python3 x.py", "folder": "/home/u/other" }), None),
            ("Bash", serde_json::json!({ "command": "python3 x.py" }), Some("/home/u/other")),
            ("run_command", serde_json::json!({ "CommandLine": "rm -rf src", "Cwd": "/elsewhere" }), None),
            ("mcp__files__write", serde_json::json!({ "to": "/home/u/app/x" }), None),
        ] {
            assert!(matches!(call(tool, input.clone(), blocked), Decision::Deny { .. }), "{tool} {input}");
        }
        for (tool, input, blocked) in [
            ("run_command", serde_json::json!({ "CommandLine": "npm test", "Cwd": "/state/worktrees/w1" }), None),
            ("run_terminal_command", serde_json::json!({ "command": "npm test", "cwd": "/state/worktrees/w1/web" }), None),
            ("write_to_file", serde_json::json!({ "TargetFile": "/state/worktrees/w1/a.rs", "CodeContent": "see ~/app" }), None),
            ("Write", serde_json::json!({ "file_path": "README.md", "content": "cd ~/app && npm start" }), None),
            ("web_fetch", serde_json::json!({ "url": "https://example.com" }), None),
            ("Bash", serde_json::json!({ "command": "node x.js > /tmp/out.txt 2>&1" }), Some("/tmp/out.txt")),
            ("Bash", serde_json::json!({ "command": "cat node_modules/foo/package.json" }), Some("/home/u/app/node_modules/foo/package.json")),
            ("Bash", serde_json::json!({ "command": "node src/home/u/app/x.js && python3 /home/u/app-docs/x.py" }), None),
            ("Grep", serde_json::json!({ "pattern": "x", "path": "/usr/include" }), Some("/usr/include")),
        ] {
            assert_eq!(call(tool, input.clone(), blocked), Decision::Allow, "{tool} {input}");
        }
        assert!(matches!(call("Bash", serde_json::json!({ "command": "echo x >> node_modules/foo/i.js" }), Some("/home/u/app/node_modules/foo/i.js")), Decision::Deny { .. }), "a linked dependency is the person's");
        for tool in ["WebFetch", "mcp__db__query"] {
            let mut other = bash("");
            other.tool = tool.into();
            other.input = tool_input_from_json(&serde_json::json!({ "url": "https://example.com" }));
            assert_eq!(w.decision(&other), Decision::Allow, "{tool}");
        }
    }

    #[test]
    fn a_worker_follows_a_mode_that_changes_while_it_runs() {
        let now = Arc::new(Mutex::new(Leave::All));
        let read = now.clone();
        let w = WorkerApprover { leave: Arc::new(move || *read.lock().unwrap()), ..worker(&[], false) };
        assert_eq!(w.decision(&bash("python3 x.py")), Decision::Allow);
        *now.lock().unwrap() = Leave::Asks;
        assert!(matches!(w.decision(&bash("python3 x.py")), Decision::Deny { .. }));
    }

    #[test]
    fn a_worker_runs_in_auto_mode_only_when_the_person_picked_it() {
        let policy = GuardedWorkers::new(Guards::default());
        let mode = |read_only, leave| policy.request(Path::new("/w"), "m", "p".into(), read_only, leave).mode;
        assert_eq!([mode(false, Leave::Asks), mode(false, Leave::Usual), mode(false, Leave::All), mode(true, Leave::All)], [Mode::Edit, Mode::Edit, Mode::Auto, Mode::Plan]);
    }
}
