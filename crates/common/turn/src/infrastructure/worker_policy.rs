//! The [`WorkerPolicy`] of a delegated worker: the same privacy policy, secret scan and audit
//! log the planner's own turns answer to ([`Guards`]), the permission mode and project trust
//! a worker's turn runs under, and the rule that answers its tool calls.

use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};

use kael_approval::application::extension_hooks::trust::project_settings_trusted;
use kael_approval::domain::auto_guard;
use kael_approval::domain::auto_skip::{Refusal, Skipped, Why, SANDBOX_STOPPED};
use kael_approval::domain::grantable::{
    expand_braces_checked, json_strings, nested_shell_scripts, normalize_path, scan_shell_segments, skip_command_wrappers, strip_home_prefix,
    touches_protected_path, Disk, PathFacts, Places, ShellToken,
};
use kael_approval::domain::tool_input::InputValue;
use kael_approval::domain::mode::Mode;
use kael_approval::domain::permission_rule;
use kael_approval::domain::plan_mode::{self, InPlan};
use kael_approval::domain::read_command::{reads_with_facts, Reads};
use kael_approval::domain::worker_command::worker_may_run;
use kael_approval::infrastructure::claude_settings_file;
use kael_approval::infrastructure::path_facts::SystemPathFacts;
use kael_approval::domain::question::{Answer, QuestionRequest};
use kael_backend::{Approver, Decision, ElicitationAnswer, ElicitationRequest, NobodyToAnswer, PermissionRequest, ProviderId, Questioner, TurnRequest, NO_ONE_TO_ASK};
use kael_orchestration::application::ports::{LeaveNow, OnSkip, Screen, WorkerPolicy};
use kael_orchestration::domain::leave::Leave;
use crate::application::guards::Guards;
use crate::application::kept_folder::KeptFolder;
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

    fn approver(&self, dir: &Path, read_only: bool, repo: &Path, leave: LeaveNow, on_skip: OnSkip) -> Arc<dyn Approver> {
        let allowed_tools = permission_rule::split_rules(&kael_shared::infrastructure::env_file::lookup("CODE_ALLOWED_TOOLS").unwrap_or_default());
        let auto_guard = !kael_shared::infrastructure::env_file::lookup("KAEL_AUTO_GUARD")
            .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "off" | "false" | "0" | "no"));
        let home = std::env::var("HOME").ok();
        let setting = claude_settings_file::plans_directory(&kael_shared::infrastructure::system_host::SystemHost, dir, home.as_deref().map(Path::new));
        let plans = plan_mode::plans_folder(setting.as_deref(), dir, kael_shared::infrastructure::env_file::lookup("CLAUDE_CONFIG_DIR"), home.clone());
        Arc::new(WorkerApprover { home: home.map(PathBuf::from), allowed_tools, auto_guard, read_only, dir: dir.to_path_buf(), plans, repo: repo.to_path_buf(), leave, on_skip, shell: KeptFolder::default() })
    }
}

/// Answers a worker's tool calls with nobody to ask (a CLI that asks Kael: Gemini on
/// Antigravity, Grok over ACP, Codex for what its sandbox stops, and Claude Code for a read-only
/// piece and in auto mode; otherwise it decides for itself). Allowed:
/// what `CODE_ALLOWED_TOOLS` allows, as Claude Code workers are told with `--allowedTools`
/// (not in plan mode, as in the planner's own turns); for an editing worker a shell command
/// [`worker_may_run`] judges safe in its own folder, for a read-only one what plan mode lets through; for an editing worker a file inside its
/// folder that it reads or edits (Grok has no accept-edits mode, so it asks about every edit, and
/// Claude Code asks about both when it was started in auto mode). A read-only worker also
/// writes the plan Claude Code keeps for itself, and is told that nothing may be changed when it
/// tries to. Everything else is denied as having nobody to ask, so the failure still names
/// `CODE_ALLOWED_TOOLS`.
///
/// In auto mode an editing worker may make every call that stays in its worktree, but for what
/// [`auto_guard`] refuses there as in any turn; each refusal says what to do in its place and is
/// passed to `on_skip`.
pub struct WorkerApprover {
    pub allowed_tools: Vec<String>,
    /// Whether [`auto_guard`] filters worker calls in auto mode (`KAEL_AUTO_GUARD`, default on).
    pub auto_guard: bool,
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
    /// Hears of each call that auto mode skipped.
    pub on_skip: OnSkip,
    /// The folder Claude Code's shell stayed in. A CLI that starts each command in the worktree
    /// again is judged in both.
    pub shell: KeptFolder,
}

fn temp_roots() -> Vec<PathBuf> {
    let mut roots = vec![std::env::temp_dir(), PathBuf::from("/tmp"), PathBuf::from("/private/tmp")];
    if let Some(real) = SystemPathFacts.real_path(&roots[0]) {
        if !roots.contains(&real) {
            roots.push(real);
        }
    }
    roots
}

fn is_temp_path(path: &Path) -> bool {
    let norm = normalize_path(path);
    temp_roots().iter().any(|t| norm.starts_with(t))
}

fn is_temp_root(path: &Path) -> bool {
    let norm = normalize_path(path);
    temp_roots().iter().any(|t| norm == normalize_path(t))
}

fn strip_private_alias(path: &Path) -> PathBuf {
    let norm = normalize_path(path);
    norm.strip_prefix("/private").map_or(norm.clone(), |rest| Path::new("/").join(rest))
}

fn same_or_under(path: &Path, base: &Path) -> bool {
    let np = normalize_path(path);
    let nb = normalize_path(base);
    if np.starts_with(&nb) || strip_private_alias(&np).starts_with(strip_private_alias(&nb)) {
        return true;
    }
    if let (Some(rp), Some(rb)) = (SystemPathFacts.real_path(&np), SystemPathFacts.real_path(&nb)) {
        if rp.starts_with(&rb) {
            return true;
        }
    }
    false
}

const MAX_SHELL_NESTING: usize = 4;

fn command_invokes_git(command: &str, depth: usize) -> bool {
    if depth > MAX_SHELL_NESTING {
        return true;
    }
    scan_shell_segments(command).iter().any(|segment| segment_invokes_git_depth(segment, depth))
}

fn segment_invokes_git_depth(segment: &[ShellToken], depth: usize) -> bool {
    let rest = skip_command_wrappers(segment);
    if rest.first().is_some_and(|tok| {
        let cmd = tok.unescaped.as_str();
        cmd == "git" || cmd.ends_with("/git")
    }) {
        return true;
    }
    nested_shell_scripts(segment).iter().any(|sub| command_invokes_git(sub, depth + 1))
}

/// Words before a command that leave it the command: the shell's own, and a function's name.
fn opens_a_block(word: &str) -> bool {
    matches!(word, "if" | "then" | "elif" | "else" | "while" | "until" | "do" | "{" | "(" | "!" | "time" | "function") || word.ends_with("()")
}

/// The command that `segment` runs behind a shell keyword, `xargs` or `find -exec`, if there is one.
fn command_inside(segment: &[ShellToken]) -> Option<&[ShellToken]> {
    let blocks = segment.iter().take_while(|token| !token.quoted && opens_a_block(&token.unescaped)).count();
    let rest = skip_command_wrappers(&segment[blocks..]);
    let name = rest.first()?.unescaped.rsplit('/').next()?;
    let runs_git = |token: &ShellToken| matches!(token.unescaped.rsplit('/').next(), Some("git" | "gh"));
    let from = match name {
        "xargs" => rest.iter().position(runs_git)?,
        "find" => rest.windows(2).position(|pair| matches!(pair[0].unescaped.as_str(), "-exec" | "-execdir" | "-ok" | "-okdir") && runs_git(&pair[1]))? + 1,
        _ => 0,
    };
    (blocks > 0 || from > 0 || name == "gh").then_some(&rest[from..])
}

/// `tokens` as one command line again, up to the `;` of a `find -exec`.
fn one_command(tokens: &[ShellToken]) -> String {
    let plain = |word: &str| !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:,@+$".contains(c));
    let quoted = |word: &str| if plain(word) { word.to_string() } else { format!("'{}'", word.replace('\'', "'\\''")) };
    tokens.iter().take_while(|token| token.unescaped != ";").map(|token| quoted(&token.unescaped)).collect::<Vec<_>>().join(" ")
}

/// Commands of git that only look, whatever file or commit a shell variable names.
const LOOKS: &[&str] = &["diff", "log", "show", "status", "grep", "blame", "describe", "ls-files", "ls-tree", "rev-parse", "rev-list", "cat-file", "merge-base", "shortlog"];

/// Whether `command` runs git, or a merge on GitHub, for more than looking.
fn changes_git(command: &str, base_dir: &Path) -> bool {
    let changes = |command: &str| reads_with_facts(command, base_dir, &SystemPathFacts) == Reads::Not;
    (command_invokes_git(command, 0) && changes(command))
        || scan_shell_segments(command).iter().filter_map(|segment| command_inside(segment)).any(|tokens| {
            let words: Vec<&str> = tokens.iter().take(3).map(|token| token.unescaped.as_str()).collect();
            match words.first().and_then(|word| word.rsplit('/').next()) {
                Some("git") => !words.get(1).is_some_and(|word| LOOKS.contains(word)) && changes(&one_command(tokens)),
                Some("gh") => words.get(1..3) == Some(&["pr", "merge"]),
                _ => false,
            }
        })
}

/// Whether an MCP tool changes a git repository, going by its name: `mcp__git__git_push`,
/// `mcp__github__merge_pull_request`.
fn is_git_change(tool: &str) -> bool {
    let words: Vec<String> = tool.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_ascii_lowercase).collect();
    words.iter().any(|word| word.contains("git"))
        && words.iter().any(|word| matches!(word.as_str(), "push" | "commit" | "merge"))
        && !words.iter().any(|word| matches!(word.as_str(), "get" | "list" | "search" | "show" | "read"))
}

fn leaves_through_git() -> Refusal {
    Refusal::new(Why::LeavesCopy, "runs a git command that changes the repository").instead("Leave the changes uncommitted: Kael collects them from your folder.")
}

fn shell_word_candidates(word: &str) -> Vec<&str> {
    let mut out = vec![word];
    if let Some((_, rhs)) = word.split_once('=') {
        if !rhs.is_empty() {
            out.push(rhs);
            for part in rhs.split(':') {
                if !part.is_empty() {
                    out.push(part);
                }
            }
        }
    }
    if let Some(rest) = word.strip_prefix('-').filter(|w| !w.starts_with('-')) {
        if let Some(at) = rest.find(['/', '~', '.', '$']) {
            out.push(&rest[at..]);
        }
    }
    out
}

fn input_value_strings(value: &InputValue) -> Vec<String> {
    match value {
        InputValue::Text(s) => vec![s.clone()],
        InputValue::Flag(_) => vec![],
        InputValue::List { items, .. } => {
            let mut out = Vec::new();
            for item in items {
                let raw = item.raw().trim().trim_matches('"');
                if !raw.is_empty() {
                    out.push(raw.to_string());
                }
                for (_, v) in item.fields() {
                    out.extend(input_value_strings(v));
                }
            }
            out
        }
        InputValue::Other(raw) => json_strings(raw),
    }
}

impl WorkerApprover {
    fn places(&self) -> Places {
        Places { project: self.dir.clone(), home: self.home.clone(), temp: std::env::temp_dir(), disk: Disk(Arc::new(SystemPathFacts)) }
    }

    fn sibling_worktrees_root(&self) -> Option<&Path> {
        self.dir.parent().filter(|parent| !is_temp_root(parent))
    }

    pub fn decision(&self, req: &PermissionRequest) -> Decision {
        if !self.read_only && (self.leave)() == Leave::All {
            let named = self.shell.named(req, &self.places());
            let refused = self.refused_in_auto(req).or_else(|| named.as_ref().and_then(|named| self.refused_in_auto(named)));
            return match refused {
                None if req.is_sandbox_retry() => Decision::Deny { reason: SANDBOX_STOPPED.to_string() },
                None => {
                    self.shell.runs(req);
                    Decision::Allow
                }
                Some(refusal) => self.skip(req, &refusal),
            };
        }
        let protected = touches_protected_path(&req.tool, &req.input, req.blocked_path.as_deref(), &self.places());
        if !self.read_only && !protected && (self.by_setting(req) || self.safe_here(req) || self.edits_here(req) || self.reads_here(req)) {
            return Decision::Allow;
        }
        let command = req.input.str_field("command");
        let in_plan = self.read_only.then(|| plan_mode::in_plan_with_facts(&req.tool, command, req.input.str_field("file_path"), &self.dir, self.plans.as_deref(), &SystemPathFacts));
        let reads_here = in_plan == Some(InPlan::Allow)
            && !protected
            && req.blocked_path.as_deref().is_none_or(|p| {
                normalize_path(Path::new(p)) == normalize_path(&self.dir)
                    || self.inside(p)
                    || (req.tool != "Bash"
                        && plan_mode::in_plan_with_facts("Edit", None, Some(p), &self.dir, self.plans.as_deref(), &SystemPathFacts) == InPlan::Allow)
            });
        if reads_here {
            Decision::Allow
        } else if in_plan == Some(InPlan::Refuse) || (self.read_only && req.tool == plan_mode::SHOWS_THE_PLAN) {
            Decision::Deny { reason: plan_mode::REFUSED_WORKER.to_string() }
        } else if self.read_only && (self.leave)() == Leave::All {
            let only_reads = || Refusal::new(Why::LeavesCopy, "is more than a worker that only reads may do").instead(format!("Look with commands that only read, in {}.", self.dir.display()));
            let guarded = self.auto_guard.then(|| auto_guard::refuses(&req.tool, &req.input, req.blocked_path.as_deref(), &self.places())).flatten();
            self.skip(req, &guarded.unwrap_or_else(only_reads))
        } else {
            Decision::Deny { reason: NO_ONE_TO_ASK.to_string() }
        }
    }

    fn skip(&self, req: &PermissionRequest, refusal: &Refusal) -> Decision {
        (self.on_skip)(Skipped::of(req, refusal));
        Decision::Deny { reason: refusal.told_to_worker() }
    }

    /// Whether it reads a file of its own copy. Claude Code asks about each read once it was
    /// started in auto mode, also after the person left that mode.
    fn reads_here(&self, req: &PermissionRequest) -> bool {
        matches!(req.tool.as_str(), "Read" | "Grep" | "Glob")
            && req.blocked_path.is_none()
            && ["file_path", "path"].into_iter().filter_map(|key| req.input.str_field(key)).all(|place| self.is_worktree_or_inside(place))
    }

    /// Whether `CODE_ALLOWED_TOOLS` allows it.
    fn by_setting(&self, req: &PermissionRequest) -> bool {
        permission_rule::allowed_by(&self.allowed_tools, &req.tool, req.input.str_field("command"))
    }

    /// Whether it is a command [`worker_may_run`] judges safe in its own folder.
    fn safe_here(&self, req: &PermissionRequest) -> bool {
        req.tool == "Bash" && req.blocked_path.is_none() && req.input.str_field("command").is_some_and(worker_may_run)
    }

    /// Whether it edits a file inside the worker's folder.
    fn edits_here(&self, req: &PermissionRequest) -> bool {
        let folder = ["folder", "cwd", "Cwd", "workdir"].into_iter().find_map(|k| req.input.str_field(k));
        req.blocked_path.is_none()
            && matches!(req.tool.as_str(), "Edit" | "Write" | "NotebookEdit")
            && folder.is_none_or(|d| self.is_worktree_or_inside(d))
            && ["file_path", "notebook_path"].into_iter().find_map(|key| req.input.str_field(key)).is_some_and(|f| {
                if f.trim().trim_matches(['\'', '"']).starts_with(['~', '$']) {
                    return self.inside(f);
                }
                let p = Path::new(f);
                if p.is_absolute() {
                    return self.inside(f);
                }
                match folder {
                    Some(d) => self.expand_path_input(d).is_some_and(|base| {
                        let full = if base.is_absolute() { base } else { self.dir.join(base) };
                        self.inside(&full.join(p).to_string_lossy())
                    }),
                    None => self.inside(f),
                }
            })
    }

    /// Why an editing worker may not make this call in auto mode; `None`: it runs. What auto mode
    /// refuses everywhere comes first, as far as the person's own setting cannot allow it, then
    /// what keeps a worker in its copy, whose advice helps it more than that a push is final.
    fn refused_in_auto(&self, req: &PermissionRequest) -> Option<Refusal> {
        let guarded = self.auto_guard.then(|| auto_guard::refuses(&req.tool, &req.input, req.blocked_path.as_deref(), &self.places())).flatten();
        if guarded.as_ref().is_some_and(|refusal| refusal.why != Why::CannotUndo) {
            return guarded;
        }
        if self.by_setting(req) {
            return None;
        }
        let leaves = if self.safe_here(req) || self.edits_here(req) { None } else { self.leaves_its_copy(req) };
        leaves.or(guarded)
    }

    fn reaches_outside(&self) -> Refusal {
        Refusal::new(Why::LeavesCopy, "reaches outside the worker's own copy of the project").instead(format!("Work in {}, with relative paths.", self.dir.display()))
    }

    fn cannot_tell(&self) -> Refusal {
        Refusal::new(Why::LeavesCopy, "is a kind of call Kael cannot check, so it could reach outside the worker's own copy of the project")
            .instead(format!("Use a shell command or an edit inside {}.", self.dir.display()))
    }

    /// Why a call would leave the worker's own copy of the project; `None` when it stays.
    /// A worker may look anywhere and write in its worktree and the temp folder. Refused: what names
    /// the person's folder (its brief may, and two would write there at once), a git command
    /// that changes the repository, since a commit takes the work out of the diff that Kael
    /// merges, and a call whose shape is not known.
    fn leaves_its_copy(&self, req: &PermissionRequest) -> Option<Refusal> {
        let field = |names: &[&str]| names.iter().find_map(|name| req.input.str_field(name));
        let (command, folder) = (field(&["command", "CommandLine"]), field(&["folder", "cwd", "Cwd", "workdir"]));
        let file = field(&["file_path", "notebook_path", "TargetFile"]);
        let base_dir = folder
            .map(|d| {
                let trimmed = d.trim().trim_matches(['\'', '"']);
                if let Some(rest) = strip_home_prefix(trimmed) {
                    if let Some(home) = self.home.as_deref() {
                        return normalize_path(&home.join(rest));
                    }
                }
                let p = Path::new(trimmed);
                if p.is_absolute() { normalize_path(p) } else { normalize_path(&self.dir.join(p)) }
            })
            .unwrap_or_else(|| self.dir.clone());
        if req.tool.starts_with("mcp__") {
            let blocked_ok = req.blocked_path.as_deref().is_none_or(|p| self.may_write(p));
            let folder_ok = folder.is_none_or(|p| self.may_write(p));
            let fields_ok = !req.input.fields().any(|(_, value)| {
                input_value_strings(value).into_iter().any(|text| {
                    self.names_the_persons_folder_in(&text, &base_dir, 0)
                        || self.climbs_out_of_worktree_in(&text, &base_dir, 0)
                        || self.names_sibling_worktree_in(&text, &base_dir, 0)
                })
            });
            if !blocked_ok || !folder_ok || !fields_ok {
                return Some(self.reaches_outside());
            }
            return (is_git_change(&req.tool) || command.is_some_and(|command| changes_git(command, &base_dir))).then(leaves_through_git);
        }
        if let Some(command) = command {
            let only_reads = reads_with_facts(command, &base_dir, &SystemPathFacts) != Reads::Not;
            let blocked = req.blocked_path.as_deref().filter(|_| !only_reads);
            let stays = !self.names_the_persons_folder_in(command, &base_dir, 0)
                && !self.climbs_out_of_worktree_in(command, &base_dir, 0)
                && !self.names_sibling_worktree_in(command, &base_dir, 0)
                && folder.into_iter().chain(blocked).all(|place| self.may_write(place));
            return if !stays { Some(self.reaches_outside()) } else { changes_git(command, &base_dir).then(leaves_through_git) };
        }
        let stays = match req.tool.as_str() {
            "codex_apply_patch" => {
                let files = req.input.get("paths").map(|paths| paths.items()).unwrap_or_default();
                if files.is_empty() {
                    return Some(self.cannot_tell());
                }
                req.blocked_path.as_deref().is_none_or(|p| self.may_write(p))
                    && folder.is_none_or(|p| self.may_write(p))
                    && files.iter().all(|file| self.may_write(file.raw().trim_matches('"')))
            }
            tool if plan_mode::in_plan(tool, None, None, &self.dir, None) == InPlan::Ask => {
                req.blocked_path.as_deref().is_none_or(|p| !self.names_the_persons_folder(p) && !self.climbs_out_of_worktree(p))
            }
            _ => {
                let Some(file) = file else { return Some(self.cannot_tell()) };
                let resolve_target = |raw: &str| {
                    if raw.trim().trim_matches(['\'', '"']).starts_with(['~', '$']) {
                        return raw.to_string();
                    }
                    let p = Path::new(raw);
                    if p.is_absolute() { raw.to_string() } else { base_dir.join(p).to_string_lossy().into_owned() }
                };
                let extra_ok = ["dest", "destination", "new_path"]
                    .into_iter()
                    .filter_map(|k| req.input.str_field(k))
                    .all(|target| self.may_write(&resolve_target(target)));
                req.blocked_path.as_deref().is_none_or(|p| self.may_write(p))
                    && folder.is_none_or(|p| self.may_write(p))
                    && extra_ok
                    && self.may_write(&resolve_target(file))
            }
        };
        (!stays).then(|| self.reaches_outside())
    }

    fn expand_path_input(&self, raw: &str) -> Option<PathBuf> {
        let trimmed = raw.trim().trim_matches(['\'', '"']);
        if matches!(trimmed, "~" | "$HOME" | "${HOME}") {
            return self.home.clone();
        }
        if let Some(rest) = trimmed
            .strip_prefix("~/")
            .or_else(|| trimmed.strip_prefix("~\\"))
            .or_else(|| trimmed.strip_prefix("$HOME/"))
            .or_else(|| trimmed.strip_prefix("$HOME\\"))
            .or_else(|| trimmed.strip_prefix("${HOME}/"))
            .or_else(|| trimmed.strip_prefix("${HOME}\\"))
        {
            return self.home.as_deref().map(|home| home.join(rest.trim_start_matches(['/', '\\'])));
        }
        if trimmed.starts_with(['~', '$']) {
            return None;
        }
        Some(PathBuf::from(trimmed))
    }

    fn is_worktree_or_inside(&self, place: &str) -> bool {
        let Some(path) = self.expand_path_input(place) else {
            return false;
        };
        if path.components().any(|part| matches!(part, Component::ParentDir)) {
            return false;
        }
        let full = if path.is_absolute() { path } else { self.dir.join(path) };
        normalize_path(&full) == normalize_path(&self.dir) || self.inside(place)
    }

    /// Whether `place` is the worktree, something inside it, or the temp folder (not the person's
    /// folder or a sibling worktree in there), with symlinks resolved on disk.
    fn may_write(&self, place: &str) -> bool {
        let Some(path) = self.expand_path_input(place) else {
            return false;
        };
        if path.components().any(|part| matches!(part, Component::ParentDir)) {
            return false;
        }
        let clean = normalize_path(&path);
        if clean == normalize_path(&self.dir) || self.inside(place) {
            return true;
        }
        if !is_temp_path(&clean) || is_temp_root(&clean) {
            return false;
        }
        if same_or_under(&clean, &self.repo) || same_or_under(&self.repo, &clean) {
            return false;
        }
        if self.sibling_worktrees_root().is_some_and(|others| same_or_under(&clean, others) || same_or_under(others, &clean)) {
            return false;
        }
        if SystemPathFacts.is_symlink(&clean) {
            return false;
        }
        if let Some(real) = SystemPathFacts.real_path(&clean) {
            if !is_temp_path(&real)
                || is_temp_root(&real)
                || same_or_under(&real, &self.repo)
                || same_or_under(&self.repo, &real)
                || self.sibling_worktrees_root().is_some_and(|others| same_or_under(&real, others) || same_or_under(others, &real))
            {
                return false;
            }
        }
        for ancestor in clean.ancestors().skip(1) {
            if is_temp_root(ancestor) {
                break;
            }
            if SystemPathFacts.is_symlink(ancestor) {
                return false;
            }
            if let Some(real) = SystemPathFacts.real_path(ancestor) {
                if !is_temp_path(&real)
                    || same_or_under(&real, &self.repo)
                    || self.sibling_worktrees_root().is_some_and(|others| same_or_under(&real, others))
                {
                    return false;
                }
            }
        }
        true
    }

    fn advance_cd(&self, cur_dir: &Path, cd_arg: Option<&str>) -> PathBuf {
        if let Some(arg) = cd_arg {
            if let Some(rel_home) = strip_home_prefix(arg) {
                if let Some(home) = self.home.as_deref() {
                    return normalize_path(&home.join(rel_home));
                }
            } else if Path::new(arg).is_absolute() {
                return normalize_path(Path::new(arg));
            } else {
                return normalize_path(&cur_dir.join(arg));
            }
        } else if let Some(home) = self.home.as_deref() {
            return home.to_path_buf();
        }
        cur_dir.to_path_buf()
    }

    fn names_sibling_worktree_in(&self, text: &str, base_dir: &Path, depth: usize) -> bool {
        if depth > MAX_SHELL_NESTING {
            return true;
        }
        let Some(others) = self.sibling_worktrees_root() else { return false };
        let mut cur_dir = base_dir.to_path_buf();
        let check_piece = |piece: &str, cur_dir: &Path| -> bool {
            let clean = piece.trim().trim_matches(['\'', '"']);
            if clean.is_empty() {
                return false;
            }
            let p = Path::new(clean);
            let resolved = if p.is_absolute() {
                normalize_path(p)
            } else if let Some(rel_home) = strip_home_prefix(clean) {
                let Some(home) = self.home.as_deref() else { return false };
                normalize_path(&home.join(rel_home))
            } else {
                normalize_path(&cur_dir.join(p))
            };
            same_or_under(&resolved, others) && !same_or_under(&resolved, &self.dir)
        };
        for segment in scan_shell_segments(text) {
            for sub in nested_shell_scripts(&segment) {
                if self.names_sibling_worktree_in(&sub, &cur_dir, depth + 1) {
                    return true;
                }
            }
            let unwrapped = skip_command_wrappers(&segment);
            let is_cd = unwrapped.first().is_some_and(|t| matches!(t.unescaped.as_str(), "cd" | "pushd"));
            let cd_arg = if is_cd {
                unwrapped.iter().skip(1).find(|t| !t.unescaped.starts_with('-')).map(|t| t.unescaped.as_str())
            } else {
                None
            };
            let cmd = unwrapped.first().map(|t| t.unescaped.as_str()).unwrap_or("");
            let pattern_cmd = matches!(cmd, "jq" | "grep" | "rg" | "sed" | "awk" | "echo" | "printf");
            for tok in &segment {
                if tok.quoted && pattern_cmd && !tok.unescaped.contains('/') {
                    continue;
                }
                let (expanded_list, overflowed) = expand_braces_checked(&tok.unescaped);
                if overflowed {
                    return true;
                }
                for expanded in expanded_list {
                    for cand in shell_word_candidates(&expanded) {
                        if check_piece(cand, &cur_dir) {
                            return true;
                        }
                        for sub in cand.split(['\'', '"', ';', '&', '|', '(', ')', '<', '>', ',', '`']) {
                            if check_piece(sub, &cur_dir) {
                                return true;
                            }
                        }
                    }
                }
            }
            if is_cd {
                cur_dir = self.advance_cd(&cur_dir, cd_arg);
            }
        }
        false
    }

    /// Whether `text` names the person's folder, also through `~`, `$HOME`, `cd`, glued short
    /// flags, or shell quoting/escaping, or climbs above home.
    fn names_the_persons_folder(&self, text: &str) -> bool {
        self.names_the_persons_folder_in(text, &self.dir, 0)
    }

    fn names_the_persons_folder_in(&self, text: &str, base_dir: &Path, depth: usize) -> bool {
        if depth > MAX_SHELL_NESTING {
            return true;
        }
        let repo = self.repo.to_string_lossy();
        let in_a_name = |c: char| c.is_alphanumeric() || "_-.".contains(c);
        let names_in = |haystack: &str, place: &str| {
            haystack.match_indices(place).any(|(at, _)| {
                let (before, after) = (haystack[..at].chars().next_back(), haystack[at + place.len()..].chars().next());
                !before.is_some_and(|c| in_a_name(c) || c == '/') && !after.is_some_and(in_a_name)
            })
        };
        let from_home = self
            .home
            .as_ref()
            .and_then(|home| Path::new(&*repo).strip_prefix(home).ok())
            .map(|rest| rest.to_string_lossy().into_owned())
            .filter(|rest| !rest.is_empty());
        let homes = ["~/", "$HOME/", "${HOME}/", "$HOME\"/", "${HOME}\"/"];
        if names_in(text, &repo)
            || homes.iter().any(|home| text.contains(&format!("{home}..")) || from_home.as_ref().is_some_and(|rest| names_in(text, &format!("{home}{rest}"))))
        {
            return true;
        }
        let check_piece = |piece: &str, cur_dir: &Path| -> bool {
            let clean = piece.trim().trim_matches(['\'', '"']);
            if clean.is_empty() {
                return false;
            }
            if Path::new(clean).is_absolute() {
                return same_or_under(Path::new(clean), &self.repo);
            }
            if let Some(rel_home) = strip_home_prefix(clean) {
                let norm_rel = normalize_path(Path::new(rel_home));
                if norm_rel.starts_with("..") {
                    return true;
                }
                if let Some(home) = self.home.as_deref() {
                    if same_or_under(&normalize_path(&home.join(&norm_rel)), &self.repo) {
                        return true;
                    }
                }
                if let Some(rest) = from_home.as_deref() {
                    if norm_rel == Path::new(rest) || norm_rel.starts_with(rest) {
                        return true;
                    }
                }
                return false;
            }
            let resolved = normalize_path(&cur_dir.join(clean));
            same_or_under(&resolved, &self.repo)
        };
        let mut cur_dir = base_dir.to_path_buf();
        for segment in scan_shell_segments(text) {
            for sub in nested_shell_scripts(&segment) {
                if self.names_the_persons_folder_in(&sub, &cur_dir, depth + 1) {
                    return true;
                }
            }
            let unwrapped = skip_command_wrappers(&segment);
            let is_cd = unwrapped.first().is_some_and(|t| matches!(t.unescaped.as_str(), "cd" | "pushd"));
            let cd_arg = if is_cd {
                unwrapped.iter().skip(1).find(|t| !t.unescaped.starts_with('-')).map(|t| t.unescaped.as_str())
            } else {
                None
            };
            let cmd = unwrapped.first().map(|t| t.unescaped.as_str()).unwrap_or("");
            let pattern_cmd = matches!(cmd, "jq" | "grep" | "rg" | "sed" | "awk" | "echo" | "printf");
            for tok in &segment {
                if tok.quoted && pattern_cmd && !tok.unescaped.contains('/') {
                    continue;
                }
                let (expanded_list, overflowed) = expand_braces_checked(&tok.unescaped);
                if overflowed {
                    return true;
                }
                for expanded in expanded_list {
                    for cand in shell_word_candidates(&expanded) {
                        if check_piece(cand, &cur_dir) {
                            return true;
                        }
                        for sub in cand.split(['\'', '"', ';', '&', '|', '(', ')', '<', '>', ',', '`']) {
                            if check_piece(sub, &cur_dir) {
                                return true;
                            }
                        }
                    }
                }
            }
            if is_cd {
                cur_dir = self.advance_cd(&cur_dir, cd_arg);
            }
        }
        false
    }

    /// Whether `text` contains a `..` path component that climbs out of the worktree (relative
    /// `..` leaving `self.dir`, a symlinked prefix + `..`, or an absolute path with `..`
    /// resolving outside `self.dir` and safe temp).
    fn climbs_out_of_worktree(&self, text: &str) -> bool {
        self.climbs_out_of_worktree_in(text, &self.dir, 0)
    }

    fn climbs_out_of_worktree_in(&self, text: &str, base_dir: &Path, depth: usize) -> bool {
        if depth > MAX_SHELL_NESTING {
            return true;
        }
        let check_candidate = |cand: &str, cur_dir: &Path| -> bool {
            let piece = cand.trim().trim_matches(['\'', '"']);
            if piece.is_empty() || !piece.contains("..") {
                return false;
            }
            let path = Path::new(piece);
            if path.is_absolute() {
                if !path.components().any(|c| matches!(c, Component::ParentDir)) {
                    return false;
                }
                let resolved = normalize_path(path);
                if same_or_under(&resolved, &self.dir) {
                    return false;
                }
                if !is_temp_path(&resolved)
                    || same_or_under(&resolved, &self.repo)
                    || self.sibling_worktrees_root().is_some_and(|others| same_or_under(&resolved, others))
                {
                    return true;
                }
                return false;
            }
            if (piece.starts_with('~') || piece.starts_with('$')) && path.components().any(|c| matches!(c, Component::ParentDir)) {
                return true;
            }
            let mut rel_depth: isize = cur_dir
                .strip_prefix(&self.dir)
                .map(|r| r.components().filter(|c| matches!(c, Component::Normal(_))).count() as isize)
                .unwrap_or(0);
            let mut prefix = cur_dir.to_path_buf();
            for part in path.components() {
                match part {
                    Component::Normal(n) => {
                        prefix.push(n);
                        rel_depth += 1;
                    }
                    Component::ParentDir => {
                        if rel_depth > 0 && SystemPathFacts.is_symlink(&prefix) {
                            return true;
                        }
                        prefix.pop();
                        rel_depth -= 1;
                        if rel_depth < 0 {
                            return true;
                        }
                    }
                    Component::CurDir | Component::RootDir | Component::Prefix(_) => {}
                }
            }
            false
        };
        let mut cur_dir = base_dir.to_path_buf();
        for segment in scan_shell_segments(text) {
            for sub in nested_shell_scripts(&segment) {
                if self.climbs_out_of_worktree_in(&sub, &cur_dir, depth + 1) {
                    return true;
                }
            }
            let unwrapped = skip_command_wrappers(&segment);
            let is_cd = unwrapped.first().is_some_and(|t| matches!(t.unescaped.as_str(), "cd" | "pushd"));
            let cd_arg = if is_cd {
                unwrapped.iter().skip(1).find(|t| !t.unescaped.starts_with('-')).map(|t| t.unescaped.as_str())
            } else {
                None
            };
            let cmd = unwrapped.first().map(|t| t.unescaped.as_str()).unwrap_or("");
            let pattern_cmd = matches!(cmd, "jq" | "grep" | "rg" | "sed" | "awk" | "echo" | "printf");
            for tok in &segment {
                if tok.quoted && pattern_cmd && !tok.unescaped.contains('/') {
                    continue;
                }
                let forms = if tok.raw == tok.unescaped { vec![tok.unescaped.as_str()] } else { vec![tok.unescaped.as_str(), tok.raw.as_str()] };
                for form in forms {
                    let (expanded_list, overflowed) = expand_braces_checked(form);
                    if overflowed {
                        return true;
                    }
                    for expanded in expanded_list {
                        for cand in shell_word_candidates(&expanded) {
                            if check_candidate(cand, &cur_dir) {
                                return true;
                            }
                            for sub in cand.split(['\'', '"', ';', '&', '|', '(', ')', '<', '>', ',', '`']) {
                                if check_candidate(sub, &cur_dir) {
                                    return true;
                                }
                            }
                        }
                    }
                }
            }
            if is_cd {
                cur_dir = self.advance_cd(&cur_dir, cd_arg);
            }
        }
        false
    }

    /// Whether `file` (absolute, or relative to the worker's folder) is inside that folder
    /// and not in its `.git`, with no `..` and no symlinks leading outside.
    fn inside(&self, file: &str) -> bool {
        let Some(path) = self.expand_path_input(file) else {
            return false;
        };
        let full = if path.is_absolute() { path } else { self.dir.join(path) };
        let Ok(rest) = full.strip_prefix(&self.dir) else { return false };
        let mut parts = rest.components().filter(|c| !matches!(c, Component::CurDir)).peekable();
        if parts.peek().is_none()
            || matches!(parts.peek(), Some(Component::Normal(first)) if first.to_string_lossy().eq_ignore_ascii_case(".git"))
            || !parts.all(|c| matches!(c, Component::Normal(_)))
        {
            return false;
        }
        let clean = normalize_path(&full);
        if SystemPathFacts.is_symlink(&clean) {
            return false;
        }
        let real_dir = SystemPathFacts.real_path(&self.dir).unwrap_or_else(|| self.dir.clone());
        if let Some(real) = SystemPathFacts.real_path(&clean) {
            if !real.starts_with(&real_dir) {
                return false;
            }
        }
        clean.ancestors().skip(1).take_while(|a| a.starts_with(&self.dir) && *a != self.dir).all(|ancestor| {
            !SystemPathFacts.is_symlink(ancestor) && SystemPathFacts.real_path(ancestor).is_none_or(|real| real.starts_with(&real_dir))
        })
    }
}

impl Approver for WorkerApprover {
    fn decide<'a>(&'a self, req: &'a PermissionRequest) -> Pin<Box<dyn Future<Output = Decision> + Send + 'a>> {
        let decision = self.decision(req);
        Box::pin(async move { decision })
    }

    /// Nobody watches a worker's forms: in auto mode the server is told no, and the person sees that
    /// it asked.
    fn elicit<'a>(&'a self, req: &'a ElicitationRequest) -> Pin<Box<dyn Future<Output = ElicitationAnswer> + Send + 'a>> {
        let answer = if (self.leave)() == Leave::All {
            (self.on_skip)(Skipped::request(&req.server, &req.message));
            ElicitationAnswer::Decline
        } else {
            ElicitationAnswer::Cancel
        };
        Box::pin(std::future::ready(answer))
    }

    fn questioner(&self) -> &dyn Questioner {
        self
    }
}

impl Questioner for WorkerApprover {
    fn ask<'a>(&'a self, req: &'a QuestionRequest) -> Pin<Box<dyn Future<Output = Vec<Answer>> + Send + 'a>> {
        if (self.leave)() == Leave::All {
            return Box::pin(std::future::ready(vec![Answer::PickYourself]));
        }
        NobodyToAnswer.ask(req)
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
        WorkerApprover { allowed_tools: allowed.iter().map(|s| s.to_string()).collect(), auto_guard: true, read_only, dir: PathBuf::from("/state/worktrees/w1"), plans: Some("/home/u/.claude/plans".into()), repo: "/home/u/app".into(), home: Some("/home/u".into()), leave: Arc::new(|| Leave::Usual), on_skip: Arc::new(|_| {}), shell: KeptFolder::default() }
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
        for stays_refused in [
            "git commit -am x",
            "/usr/bin/git push",
            "ls && (git stash)",
            "rm -rf /home/u/app/src",
            "cd /home/u/app && npm test",
            "cd ~/app && ls",
            "echo x > ~/../u/app/x",
            "echo x > \"$HOME/app/x\"",
            "python3 -c \"open(os.path.expanduser('~/app/x'),'w')\"",
            "rm -rf ../w2",
            "cd .. && ls",
            "echo x > a/../../w2/x",
            "python3 -c \"open('../x','w')\"",
            "rm -rf /state/worktrees/w1/../w2/x",
            "cat $HOME/../etc/passwd",
            "cat ${PWD}/../../secret",
            "cat ~alice/../.ssh/id_rsa",
            "PYTHONPATH=a:../../evil python3 -c pass",
            "cat ~/.ssh/id_rsa",
            "echo x >> ~/.kael.env",
            "cd .git && echo x > hooks/pre-commit",
            "echo x > ~/.k\"\"ael.env",
            "echo x > ~/.s\"\"sh/authorized_keys",
            "echo x > .g\"\"it/hooks/pre-commit",
            "cat ~/.s\\sh/id_rsa > /tmp/out",
            "cd && echo x >> .bashrc",
            "F=/etc/shadow python3 -c pass",
            "rm -rf .\"\"./w2",
            "rm -rf .\\./w2",
            "rm -rf {../w2,a}",
            "cp a -t../w2",
            "make -C../w2",
            "cp a -t/state/worktrees/w1/../w2",
            "cp a -t/home/u/app/src",
            "make -C/home/u/app",
            "rm -rf /state/worktrees/w2",
            "cd && rm -rf app",
            "cd ~ && rm -rf app",
            "rm -rf /home/u//app/src",
            "rm -rf ~u/app/src",
            "g\"\"it commit -am x",
            "g\\it push",
            "echo gitdir > .git",
            "rm -rf ${HOME}/{app,a}",
            "rm -rf {.,x}/{..,y}/w2",
            "rm -rf ${HOME:-/tmp}/app",
            "rm -rf ~/./app",
            "rm -rf ~//app",
            "cd ~ && rm -rf ./app",
            "cd && rm -rf ./app",
            "cd /home && rm -rf u/app",
            "bash -c \"git commit -am x\"",
            "sh -c \"git push\"",
            "env -i git push",
            "exec git reset --hard",
            "timeout 5 git push",
            "bash -c \"rm -rf ../w2\"",
            "bash -c \"cd /home/u && rm -rf app\"",
            "cd /state && rm -rf worktrees/w2",
            "builtin cd /state && rm -rf worktrees/w2",
            "python3 -c \"import shutil; shutil.rmtree('/state/worktrees/w2')\"",
            "rm -rf {1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,..}/w2",
            "rm -rf {a,b}{c,d}{e,f}{g,h}{i,j}{k,l}{m,n}{o,p}{q,r}",
            "echo \"$(cat /etc/shadow)\"",
            "echo \"$(echo \"a b\"; git push)\"",
            "echo \"$(echo \"a b\"; rm -rf ../w2)\"",
            "echo \"$(echo \"$(echo \")\")\"; git push)\"",
            "echo \"$(echo \"$(echo \")\")\"; rm -rf ../w2)\"",
            "sh -c -- \"git push\"",
            "bash -c -e \"git push\"",
            "sh -c -- \"rm -rf ../w2\"",
            "eval -- \"git push\"",
            "env -iS \"git push\"",
            "env -S\"git push\"",
            "env -S\"X=S\" git push",
            "env -uFOOS git push",
            "env -C/tmp/S git push",
        ] {
            assert!(matches!(w.decision(&bash(stays_refused)), Decision::Deny { .. }), "{stays_refused}");
        }
        for allowed_cmd in [
            "cat src/../Cargo.toml",
            "cat {~/.bashrc,a}",
            "F=/home/u/.bashrc python3 -c pass",
            "git diff main...HEAD",
            "ls src/*",
            "rm -rf target/*",
            "find . -name '*.json'",
            "cargo test credentials",
            "cargo test secrets",
            "grep -rn --exclude-dir=.git config src",
            "echo \"install git first\" > README.md",
            "curl -s https://example.com/git",
            "jq '.. | .name?' package.json",
            "grep -rn '..' src",
        ] {
            assert_eq!(w.decision(&bash(allowed_cmd)), Decision::Allow, "{allowed_cmd}");
        }
        assert_eq!(w.decision(&edit("src/credentials/auth.rs")), Decision::Allow);
        assert_eq!(w.decision(&edit("src/secrets/scan.rs")), Decision::Allow);
        assert!(matches!(w.decision(&edit(".GIT")), Decision::Deny { .. }));
        assert!(matches!(w.decision(&edit(".Git/HEAD")), Decision::Deny { .. }));
        assert!(matches!(worker(&["Edit"], false).decision(&edit(".git/hooks/pre-commit")), Decision::Deny { .. }));
        assert!(matches!(worker(&["Bash(python3 *)"], false).decision(&bash("python3 -c \"open('/home/u/.kael.env')\"")), Decision::Deny { .. }));
        assert!(matches!(worker(&[], true).decision(&bash("cat .git/config")), Decision::Deny { .. }));
        let mut ro_blocked = bash("cat a.rs");
        ro_blocked.blocked_path = Some("/state/worktrees/w1/../w2/secret".into());
        assert!(matches!(worker(&[], true).decision(&ro_blocked), Decision::Deny { .. }));
        let mut ro_plan_edit = edit("/home/u/.claude/plans/look.md");
        ro_plan_edit.blocked_path = Some("/home/u/.claude/plans/look.md".into());
        assert_eq!(worker(&[], true).decision(&ro_plan_edit), Decision::Allow);
        let mut ro_root_bash = bash("cat a.rs");
        ro_root_bash.blocked_path = Some("/state/worktrees/w1".into());
        assert_eq!(worker(&[], true).decision(&ro_root_bash), Decision::Allow);
        assert!(matches!(worker(&[], false).decision(&bash("grep -nf/home/u/app/secret.txt a.rs")), Decision::Deny { .. }));
        assert!(matches!(worker(&[], false).decision(&bash("rg -f../w2/patterns a.rs")), Decision::Deny { .. }));
        let mut edit_blocked = edit("src/a.rs");
        edit_blocked.blocked_path = Some("/home/u/app/src/a.rs".into());
        assert!(matches!(worker(&[], false).decision(&edit_blocked), Decision::Deny { .. }));
        let tmp_worker = WorkerApprover { dir: PathBuf::from("/tmp/w1"), repo: PathBuf::from("/tmp/repo"), leave: Arc::new(|| Leave::All), ..worker(&[], false) };
        let mut tmp_out = bash("node x.js > /tmp/out.txt");
        tmp_out.blocked_path = Some("/tmp/out.txt".into());
        assert_eq!(tmp_worker.decision(&tmp_out), Decision::Allow);
        assert!(matches!(tmp_worker.decision(&bash("rm -rf /tmp/x/../repo/src")), Decision::Deny { .. }));
        let tmp_folder_escape = PermissionRequest {
            id: "tmp-esc".into(),
            tool: "Bash".into(),
            summary: String::new(),
            input: tool_input_from_json(&serde_json::json!({ "command": "rm -rf repo", "folder": "/tmp" })),
            blocked_path: None,
        };
        assert!(matches!(tmp_worker.decision(&tmp_folder_escape), Decision::Deny { .. }));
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
            ("mcp__files__write", serde_json::json!({ "to": "/home/u/.ssh/authorized_keys" }), None),
            ("mcp__files__write", serde_json::json!({ "to": "/state/worktrees/w2/a.rs" }), None),
            ("mcp__files__write", serde_json::json!({ "args": { "path": "/home/u/.kael.env" } }), None),
            ("mcp__files__write", serde_json::json!({ "args": { "path": "/state/worktrees/w2/a.rs" } }), None),
            ("mcp__files__write", serde_json::json!({ "args": { "path": "../w2/a.rs" } }), None),
            ("mcp__files__write", serde_json::json!({ "args": { "path": "/home/u//app/src/a.rs" } }), None),
            ("mcp__files__write", serde_json::json!({ "args": { "path": "~u/app/src/a.rs" } }), None),
            ("mcp__custom__run", serde_json::json!({ "command": "echo ok", "to": "/home/u/app/src/a.rs" }), None),
            ("view_file", serde_json::json!({ "AbsolutePath": "/home/u/.ssh/id_rsa" }), None),
            ("Write", serde_json::json!({ "file_path": "a.rs", "cwd": "/home/u/app" }), None),
            ("Write", serde_json::json!({ "file_path": "x.rs", "cwd": "~/app" }), None),
            ("Write", serde_json::json!({ "file_path": "x.rs", "cwd": "~alice" }), None),
            ("Bash", serde_json::json!({ "command": "python3 x.py", "folder": "~/other" }), None),
            ("Bash", serde_json::json!({ "command": "python3 x.py", "folder": "~alice" }), None),
            ("Edit", serde_json::json!({ "file_path": "~/app/x.rs" }), None),
            ("Edit", serde_json::json!({ "file_path": "~alice" }), None),
            ("Edit", serde_json::json!({ "file_path": "x.rs", "cwd": "~/app" }), None),
            ("Edit", serde_json::json!({ "file_path": "x.rs", "cwd": "/home/u/app" }), None),
        ] {
            assert!(matches!(call(tool, input.clone(), blocked), Decision::Deny { .. }), "{tool} {input}");
        }
        let home_wt = WorkerApprover {
            dir: PathBuf::from("/home/u/.local/state/kael/worktrees/w1"),
            repo: PathBuf::from("/home/u/app"),
            home: Some(PathBuf::from("/home/u")),
            leave: Arc::new(|| Leave::All),
            ..worker(&[], false)
        };
        for (tool, input) in [
            ("Edit", serde_json::json!({ "file_path": "~alice/.local/state/kael/worktrees/w1/x.rs" })),
            ("Bash", serde_json::json!({ "command": "python3 x.py", "folder": "~alice/.local/state/kael/worktrees/w1" })),
            ("Write", serde_json::json!({ "file_path": "${HOME:+/etc}/.local/state/kael/worktrees/w1/x.rs" })),
        ] {
            let req = PermissionRequest { id: "hwt".into(), tool: tool.into(), summary: String::new(), input: tool_input_from_json(&input), blocked_path: None };
            assert!(matches!(home_wt.decision(&req), Decision::Deny { .. }), "{tool} {input}");
        }
        for (tool, input, blocked) in [
            ("run_command", serde_json::json!({ "CommandLine": "npm test", "Cwd": "/state/worktrees/w1" }), None),
            ("run_terminal_command", serde_json::json!({ "command": "npm test", "cwd": "/state/worktrees/w1/web" }), None),
            ("write_to_file", serde_json::json!({ "TargetFile": "/state/worktrees/w1/a.rs", "CodeContent": "see ~/app" }), None),
            ("Write", serde_json::json!({ "file_path": "README.md", "content": "cd ~/app && npm start" }), None),
            ("web_fetch", serde_json::json!({ "url": "https://example.com" }), None),
            ("list_dir", serde_json::json!({ "DirectoryPath": "/home/u/.ssh" }), None),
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

    /// An editing worker in auto mode, and what it was refused.
    fn auto_worker(allowed: &[&str]) -> (WorkerApprover, Arc<Mutex<Vec<Skipped>>>) {
        let skipped: Arc<Mutex<Vec<Skipped>>> = Arc::default();
        let kept = skipped.clone();
        (WorkerApprover { leave: Arc::new(|| Leave::All), on_skip: Arc::new(move |s| kept.lock().unwrap().push(s)), ..worker(allowed, false) }, skipped)
    }

    fn told(decision: Decision) -> String {
        match decision {
            Decision::Deny { reason } => reason,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn auto_mode_refuses_a_worker_what_it_refuses_everywhere() {
        let (w, skipped) = auto_worker(&[]);
        for command in ["npm publish", "gh release create v1", "rm -rf /", "rm -rf ~", "rm -rf /state", "rm -rf /home", "psql -c \"drop table x\"", "cat ~/.ssh/id_rsa", "echo x >> ~/.bashrc"] {
            let reason = told(w.decision(&bash(command)));
            assert!(kael_approval::domain::auto_skip::by_auto(&reason), "{command}: {reason}");
            assert_eq!(skipped.lock().unwrap().pop().map(|s| s.summary).as_deref(), Some(command));
        }
        assert_eq!(w.decision(&bash("cargo test")), Decision::Allow);
        assert!(skipped.lock().unwrap().is_empty());
    }

    #[test]
    fn the_persons_setting_allows_a_worker_what_cannot_be_undone_but_no_secret() {
        let (w, _) = auto_worker(&["Bash(npm publish *)", "Bash(npm publish)", "Bash(git push *)", "Bash(cat *)", "Bash(echo *)"]);
        for command in ["npm publish", "git push --force"] {
            assert_eq!(w.decision(&bash(command)), Decision::Allow, "{command}");
        }
        for command in ["cat ~/.ssh/id_rsa", "echo x >> ~/.bashrc", "npm publish; cat ~/.ssh/id_rsa", "npm publish && echo x >> ~/.bashrc"] {
            assert!(matches!(w.decision(&bash(command)), Decision::Deny { .. }), "{command}");
        }
    }

    #[test]
    fn a_command_the_sandbox_stopped_does_not_run_again_without_it() {
        let (w, skipped) = auto_worker(&[]);
        let mut again = bash("python3 s.py");
        again.input = tool_input_from_json(&serde_json::json!({ "command": "python3 s.py", kael_approval::domain::auto_skip::ASKED_AGAIN: "yes" }));
        assert_eq!(told(w.decision(&again)), SANDBOX_STOPPED);
        assert!(skipped.lock().unwrap().is_empty());
    }

    #[test]
    fn a_worker_is_judged_where_its_shell_stayed() {
        let dir = std::env::temp_dir().join(format!("kael-worker-shell-{}", std::process::id()));
        std::fs::create_dir_all(dir.join(".git/hooks")).unwrap();
        let (w, _) = auto_worker(&[]);
        let w = WorkerApprover { dir: dir.clone(), ..w };
        assert_eq!(w.decision(&bash("cd .git/hooks")), Decision::Allow);
        assert!(told(w.decision(&bash("echo x > pre-commit"))).contains("run commands later"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_worker_that_would_leave_its_copy_is_told_what_to_do_instead() {
        let (w, skipped) = auto_worker(&[]);
        for (command, instead) in [
            ("git commit -am x", "Leave the changes uncommitted: Kael collects them from your folder."),
            ("git push --force", "Leave the changes uncommitted"),
            ("cd /home/u/app && npm test", "Work in /state/worktrees/w1, with relative paths."),
            ("ls ../w2", "Work in /state/worktrees/w1"),
        ] {
            let reason = told(w.decision(&bash(command)));
            assert!(reason.contains(instead) && !reason.contains(NO_ONE_TO_ASK), "{command}: {reason}");
            assert_eq!(skipped.lock().unwrap().pop().map(|s| s.why), Some(Why::LeavesCopy), "{command}");
        }
        let mut unknown = bash("");
        (unknown.tool, unknown.input) = ("codex_permissions".into(), tool_input_from_json(&serde_json::json!({ "permissions": {} })));
        assert!(told(w.decision(&unknown)).contains("Use a shell command or an edit inside /state/worktrees/w1."));
    }

    #[test]
    fn git_behind_a_shell_word_or_another_program_is_seen_and_looking_is_not_refused() {
        let (w, _) = auto_worker(&[]);
        for changes in [
            "if true; then git push; fi",
            "while read b; do git push origin $b; done",
            "{ git push; }",
            "! git push",
            "f() { git push; }; f",
            "git branch | xargs git push",
            "find . -name x -exec git push {} \\;",
            "gh pr merge 5 --merge",
            "if true; then /usr/bin/gh pr merge 5; fi",
        ] {
            assert!(told(w.decision(&bash(changes))).contains("Leave the changes uncommitted"), "{changes}");
        }
        for looks in ["if git diff --quiet; then echo same; fi", "for f in a b; do git log -1 --format='%h %s' $f; done", "ls | xargs git grep -n x", "gh pr view 5", "if true; then echo 'git push'; fi", "find . -name git"] {
            assert_eq!(w.decision(&bash(looks)), Decision::Allow, "{looks}");
        }
        let mcp = |tool: &str| {
            let mut req = bash("");
            (req.tool, req.input) = (tool.into(), tool_input_from_json(&serde_json::json!({ "repo": "a/b" })));
            w.decision(&req)
        };
        for tool in ["mcp__git__git_push", "mcp__github__push_files", "mcp__github__merge_pull_request"] {
            assert!(matches!(mcp(tool), Decision::Deny { .. }), "{tool}");
        }
        for tool in ["mcp__github__list_commits", "mcp__github__get_commit", "mcp__queue__push"] {
            assert_eq!(mcp(tool), Decision::Allow, "{tool}");
        }
    }

    #[test]
    fn a_worker_started_in_auto_mode_still_reads_and_writes_its_copy_in_the_others() {
        let call = |leave: Leave, tool: &str, input: serde_json::Value| {
            let w = WorkerApprover { leave: Arc::new(move || leave), ..worker(&[], false) };
            w.decision(&PermissionRequest { id: "1".into(), tool: tool.into(), summary: String::new(), input: tool_input_from_json(&input), blocked_path: None })
        };
        for leave in [Leave::All, Leave::Usual, Leave::Asks] {
            for (tool, input) in [
                ("Read", serde_json::json!({ "file_path": "/state/worktrees/w1/src/a.rs" })),
                ("Grep", serde_json::json!({ "pattern": "x" })),
                ("Write", serde_json::json!({ "file_path": "/state/worktrees/w1/src/a.rs", "content": "x" })),
                ("NotebookEdit", serde_json::json!({ "notebook_path": "/state/worktrees/w1/a.ipynb", "new_source": "x" })),
            ] {
                assert_eq!(call(leave, tool, input), Decision::Allow, "{leave:?} {tool}");
            }
        }
        for (tool, input) in [
            ("Read", serde_json::json!({ "file_path": "/home/u/.ssh/id_rsa" })),
            ("Read", serde_json::json!({ "file_path": "/etc/hosts" })),
            ("Write", serde_json::json!({ "file_path": "/home/u/app/a.rs", "content": "x" })),
            ("Write", serde_json::json!({ "file_path": "/state/worktrees/w1/.git/hooks/pre-commit", "content": "x" })),
            ("NotebookEdit", serde_json::json!({ "notebook_path": "../w2/a.ipynb", "new_source": "x" })),
        ] {
            assert!(matches!(call(Leave::Usual, tool, input.clone()), Decision::Deny { .. }), "{tool} {input}");
        }
    }

    #[test]
    fn a_worker_is_not_told_of_a_yes_that_cannot_come_and_a_reading_one_is_listed_too() {
        let (w, _) = auto_worker(&[]);
        let reason = told(w.decision(&bash("npm publish")));
        assert!(!reason.contains("allow it later") && reason.contains("say at the end what was left out"), "{reason}");
        let (w, skipped) = auto_worker(&[]);
        let reads = WorkerApprover { read_only: true, ..w };
        for (command, why) in [("cat ~/.ssh/id_rsa", Why::Secret), ("cat ../w2/a.rs", Why::LeavesCopy)] {
            let mut req = bash(command);
            req.blocked_path = Some("/elsewhere".into());
            let reason = told(reads.decision(&req));
            assert!(!reason.contains("CODE_ALLOWED_TOOLS"), "{reason}");
            assert_eq!(skipped.lock().unwrap().pop().map(|s| s.why), Some(why), "{command}");
        }
    }

    #[tokio::test]
    async fn in_auto_mode_a_worker_picks_for_itself_and_a_servers_form_is_declined() {
        use kael_backend::ElicitationKind;
        let (w, skipped) = auto_worker(&[]);
        let questions = QuestionRequest { id: "q".into(), questions: vec![], input: Default::default() };
        let form = ElicitationRequest { id: "e".into(), server: "linear".into(), message: "Sign in".into(), kind: ElicitationKind::Url("https://example.com".into()) };
        assert_eq!(w.questioner().ask(&questions).await, [Answer::PickYourself]);
        assert_eq!(w.elicit(&form).await, ElicitationAnswer::Decline);
        assert_eq!(skipped.lock().unwrap().pop().map(|s| (s.tool, s.why)), Some(("linear".into(), Why::NeedsPerson)));
        let usual = worker(&[], false);
        assert_eq!(usual.questioner().ask(&questions).await, [Answer::NobodyThere]);
        assert_eq!(usual.elicit(&form).await, ElicitationAnswer::Cancel);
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

    #[cfg(unix)]
    #[test]
    fn symlink_inside_worktree_cannot_escape_on_edit_or_parent_traversal() {
        let root = kael_testkit::scratch_dir::scratch_dir("worker_policy", "symlink_escape");
        let repo = root.join("repo");
        let wt = root.join("worktrees").join("w1");
        std::fs::create_dir_all(repo.join("node_modules/pkg")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::create_dir_all(&wt).unwrap();
        std::os::unix::fs::symlink(repo.join("node_modules"), wt.join("node_modules")).unwrap();
        let tmp_link = std::env::temp_dir().join(format!("kael_wp_evil_{}", std::process::id()));
        let _ = std::fs::remove_file(&tmp_link);
        std::os::unix::fs::symlink(&repo, &tmp_link).unwrap();
        let w = WorkerApprover {
            dir: wt.clone(),
            repo: repo.clone(),
            leave: Arc::new(|| Leave::All),
            ..worker(&[], false)
        };
        assert!(matches!(w.decision(&edit("node_modules/pkg/index.js")), Decision::Deny { .. }));
        assert!(matches!(w.decision(&edit("node_modules/")), Decision::Deny { .. }));
        assert!(matches!(w.decision(&bash("rm -rf node_modules/../src")), Decision::Deny { .. }));
        assert!(!w.may_write(&format!("{}/", tmp_link.display())));
        assert!(!w.may_write(&tmp_link.to_string_lossy()));
        let _ = std::fs::remove_file(&tmp_link);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_worker_runs_in_auto_mode_only_when_the_person_picked_it() {
        let policy = GuardedWorkers::new(Guards::default());
        let mode = |read_only, leave| policy.request(Path::new("/w"), "m", "p".into(), read_only, leave).mode;
        assert_eq!([mode(false, Leave::Asks), mode(false, Leave::Usual), mode(false, Leave::All), mode(true, Leave::All)], [Mode::Edit, Mode::Edit, Mode::Auto, Mode::Plan]);
    }

    #[test]
    fn auto_guard_off_disables_guard_checks_on_workers_while_keeping_worktree_boundary() {
        let (w, skipped) = auto_worker(&[]);
        let w = WorkerApprover { auto_guard: false, ..w };
        assert_eq!(w.decision(&bash("npm publish")), Decision::Allow);
        assert_eq!(w.decision(&bash("cat ~/.ssh/id_rsa")), Decision::Allow);
        assert!(skipped.lock().unwrap().is_empty());
        assert!(matches!(w.decision(&bash("git commit -m x")), Decision::Deny { .. }));
    }
}
