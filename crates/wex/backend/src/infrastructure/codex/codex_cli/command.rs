//! The `codex app-server` command line of one turn, the settings its thread opens with
//! (effort, sandbox, MCP), and the approval policy and sandbox each jev mode runs Codex with.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::PoisonError;

use serde_json::{json, Map, Value};
use tokio::process::Command;

use super::CodexBackend;
use crate::infrastructure::codex::starts;
use crate::infrastructure::mcp_project_servers;
use crate::TurnRequest;
use kael_approval::domain::mode::Mode;
use kael_approval::infrastructure::claude_settings_file::folders_held_back;
use kael_shared::infrastructure::system_host::SystemHost;

/// The only sandboxes this backend will ever pass on. Anything else, in particular
/// `danger-full-access`, silently becomes [`DEFAULT_SANDBOX`]: a stray env value must
/// never turn into an unsandboxed agent.
const SAFE_SANDBOXES: [&str; 2] = ["read-only", "workspace-write"];
pub(super) const DEFAULT_SANDBOX: &str = "workspace-write";

/// Longest a single MCP tool call may run under Codex: one hour, enough for a worker turn.
const MCP_TOOL_TIMEOUT_SECS: u64 = 3600;

/// The reasoning effort that turns on Codex's persistent mode.
const PERSISTENT_EFFORT: &str = "persistent";

/// Codex features a jev turn cannot use, switched off with `--disable` so their tool
/// schemas are not sent with every request. `goals` adds `create_goal`, `get_goal` and
/// `update_goal` (about 900 tokens): long-running goals that outlive a turn, which jev's
/// one-turn-at-a-time model has no use for. MEASURED against codex 0.175.0 (2026-12-10):
/// the first request's tools go from about 2.5k to 1.6k tokens. VERIFIED `goals` is a known
/// feature in 0.150.0, 0.160.0, 0.167.0, 0.175.0 and 0.177.1: an unknown name fails the run.
const DISABLED_FEATURES: [&str; 1] = ["goals"];

/// The thread's `features`, where the server can have started without plugins: they are on if the
/// person uses them. VERIFIED against codex 0.180.0 (2026-12-26): they take the place of all that the
/// server got with `--disable`, so those of [`DISABLED_FEATURES`] are here again; what the person's
/// and the project's configs say of others stays, and an organization's requirements go before them.
fn features(uses_plugins: bool) -> Value {
    let off = DISABLED_FEATURES.iter().map(|feature| (*feature, false));
    off.chain([("plugins", uses_plugins)]).map(|(feature, on)| (feature.to_string(), Value::Bool(on))).collect::<Map<_, _>>().into()
}

impl CodexBackend {
    /// `--disable <feature>` for each of [`DISABLED_FEATURES`].
    pub(super) fn feature_overrides(&self) -> Vec<String> {
        DISABLED_FEATURES.iter().flat_map(|f| ["--disable".to_string(), (*f).to_string()]).collect()
    }

    /// The configured sandbox if it is one of [`SAFE_SANDBOXES`], else the default.
    pub fn sandbox_arg(&self) -> &str {
        SAFE_SANDBOXES.iter().find(|s| **s == self.sandbox).copied().unwrap_or(DEFAULT_SANDBOX)
    }

    /// The server for one turn in `dir`: `codex app-server` with [`DISABLED_FEATURES`] off, and so
    /// that plugins stay in their versions (see [`starts`]). Every
    /// other setting travels in the protocol (see `app_server`), so a new and a resumed
    /// turn get the same ones.
    pub(super) fn app_server_args(&self, cmd: &mut Command, dir: &Path) {
        cmd.args(starts::words(dir)).args(self.feature_overrides());
    }

    /// `model_reasoning_effort`: `persistent` in persistent mode, which Codex takes in place
    /// of a level, else the level the person set, if any. VERIFIED against openai/codex main
    /// (2026-12-12): `ReasoningEffort` parses `persistent`; the Responses API refuses a fixed
    /// effort and persistent reasoning in one request.
    fn reasoning_effort(&self) -> Option<&'static str> {
        if self.persistent {
            Some(PERSISTENT_EFFORT)
        } else {
            self.effort.map(|e| e.name())
        }
    }

    /// The `config` object of `thread/start` and `thread/resume`: the settings that have no
    /// field of their own in the protocol (reasoning effort, sandbox network and writable
    /// roots, jev's delegate MCP server, the project's servers, plugins and trust, see
    /// [`mcp_project_servers::for_codex`]), as nested TOML keys in JSON. `None` when there is
    /// nothing to set. Codex 0.175.0 deprecated `-c`, which carried these before, and fails
    /// a run on a `-c` key it does not know. VERIFIED against codex 0.175.0 (2026-12-11):
    /// effort, network access, writable roots and an MCP server set here all apply, on a
    /// new thread and on a resumed one. Again against 0.177.1 (2026-12-12) on a new thread,
    /// whose `thread/start` answer reports the effort, network and roots it applied;
    /// `thread/resume`'s parameters did not change between the two.
    pub(in crate::infrastructure) fn thread_config(&self, req: &TurnRequest) -> Option<Value> {
        let mut config = Map::new();
        if let Some(effort) = self.reasoning_effort() {
            config.insert("model_reasoning_effort".into(), json!(effort));
        }
        let sandbox = self.workspace_write_config(req);
        if !sandbox.is_empty() {
            config.insert("sandbox_workspace_write".into(), Value::Object(sandbox));
        }
        let project = mcp_project_servers::for_codex(&req.dir, self.sandbox_for(req) == "workspace-write");
        if !project.trust.is_empty() {
            let trust: Map<String, Value> = project.trust.into_iter().map(|(folder, level)| (folder, json!({ "trust_level": level }))).collect();
            config.insert("projects".into(), Value::Object(trust));
        }
        if starts::keeps_versions(&req.dir) {
            config.insert("features".into(), features(!project.no_plugins));
        }
        let goes_without_all = !project.off.is_empty() && !self.leaves_out_one.load(Ordering::Relaxed);
        let because_of = if goes_without_all && !project.no_plugins { project.off } else { Vec::new() };
        *self.misses_plugins.lock().unwrap_or_else(PoisonError::into_inner) = because_of;
        if goes_without_all {
            config.insert("features".into(), features(false));
        }
        if !project.plugins.is_empty() {
            let plugins: Map<String, Value> = project.plugins.into_iter().map(|(id, on)| (id, json!({ "enabled": on }))).collect();
            config.insert("plugins".into(), Value::Object(plugins));
        }
        let mut servers = project.servers;
        servers.extend(self.mcp_config(req.mode));
        if !servers.is_empty() {
            config.insert("mcp_servers".into(), Value::Object(servers));
        }
        (!config.is_empty()).then_some(Value::Object(config))
    }

    /// `sandbox_workspace_write`'s `network_access` and `writable_roots` for this turn; empty
    /// outside `workspace-write`, which a read-only turn never loosens.
    ///
    /// `network_access` when `CODEX_NETWORK` is on. The sandbox stays: writes are still
    /// confined to the workspace, only network and local ports open. Without it `vitest`, a
    /// dev server or `gh` fail with "listen EPERM" or "access is blocked". VERIFIED with
    /// `codex sandbox` (codex 0.167.0, 2026-11-23): a listen on 127.0.0.1 and a connect to
    /// api.github.com fail by default and work with this setting.
    ///
    /// `writable_roots` names the repository's git folders when `CODEX_GIT_WRITE` is on.
    /// Codex keeps `.git` read-only inside the workspace, so `git add` and `git commit` fail
    /// with "index.lock: Read-only file system". A worktree needs both its own git folder and
    /// the shared one. VERIFIED with `codex sandbox` (codex 0.173.0, 2026-12-03): a commit
    /// fails by default and works with these roots, in a repository and in a worktree. This
    /// also opens `.git/hooks` and `.git/config`, which run outside the sandbox at the next
    /// `git commit`, hence opt-in. The folders added with `/add-dir`
    /// ([`TurnRequest::extra_dirs`]) are writable roots too, on every turn, in the same list. It
    /// takes the place of every other one, so the person's own go along, and it is there, though
    /// empty, when the project's config names any.
    pub(super) fn workspace_write_config(&self, req: &TurnRequest) -> Map<String, Value> {
        let mut sandbox = Map::new();
        if self.sandbox_for(req) != "workspace-write" {
            return sandbox;
        }
        if self.network {
            sandbox.insert("network_access".into(), json!(true));
        }
        let mut dirs = if self.git_write { git_dirs(&req.dir) } else { vec![] };
        for dir in &req.extra_dirs {
            if !dirs.contains(dir) {
                dirs.push(dir.clone());
            }
        }
        let configs = mcp_project_servers::writable_roots(&req.dir);
        if !dirs.is_empty() || configs.named {
            for dir in configs.allowed {
                if !dirs.contains(&dir) {
                    dirs.push(dir);
                }
            }
            let roots: Vec<String> = dirs.iter().map(|d| d.to_string_lossy().into_owned()).collect();
            sandbox.insert("writable_roots".into(), json!(roots));
        }
        sandbox
    }

    /// Whether the `sandbox` a resumed thread answered with may write to a folder that waits for a
    /// yes or whose yes was taken back. FOUND with codex 0.180.0 (2026-12-24): a thread keeps the
    /// roots it once had, whatever `thread/resume` and `turn/start` say.
    pub(super) fn has_held_back_roots(&self, req: &TurnRequest, sandbox: &Value) -> bool {
        let Some(roots) = sandbox["writableRoots"].as_array().filter(|roots| !roots.is_empty()) else { return false };
        let real = |path: &Path| mcp_project_servers::real_dir(path);
        let configs = mcp_project_servers::writable_roots(&req.dir);
        let waiting = configs.waiting.into_iter().filter_map(|w| w.folder);
        let held: Vec<PathBuf> = waiting.chain(folders_held_back(&SystemHost, &req.dir)).collect();
        let sent = self.workspace_write_config(req);
        let given: Vec<PathBuf> = sent.get("writable_roots").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).chain(configs.allowed).map(|root| real(&root)).collect();
        roots.iter().filter_map(Value::as_str).map(|root| real(Path::new(root))).any(|root| held.contains(&root) && !given.contains(&root))
    }

    /// The folders that commands of this turn may write to without a question, as far as Kael
    /// knows: `sandbox` is what the server answered for the thread. The temporary folders are
    /// always among them (VERIFIED against codex 0.180.0, 2026-12-25).
    pub(super) fn writable_folders(&self, req: &TurnRequest, sandbox: &Value) -> Vec<PathBuf> {
        if self.sandbox_for(req) == "read-only" {
            return vec![];
        }
        let roots = sandbox["writableRoots"].as_array().into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from);
        let temporary = [std::env::temp_dir()].into_iter().chain(cfg!(unix).then(|| "/tmp".into()));
        let mut folders: Vec<PathBuf> = Vec::new();
        for folder in std::iter::once(req.dir.clone()).chain(req.extra_dirs.iter().cloned()).chain(roots).chain(temporary) {
            if !folders.contains(&folder) {
                folders.push(folder);
            }
        }
        folders
    }

    /// The sandbox of this turn: read-only in plan mode (so `/review` and `/compact` cannot
    /// edit), else the configured one. In ask mode it is the policy that has Codex ask first;
    /// a read-only sandbox there stopped the very command the person had said yes to.
    pub(super) fn sandbox_for(&self, req: &TurnRequest) -> &str {
        if req.mode == Mode::Plan {
            "read-only"
        } else {
            self.sandbox_arg()
        }
    }

    /// `mcp_servers.<name>`: each attached server's command, args and a one-hour tool timeout.
    /// In edit and auto mode `default_tools_approval_mode="approve"` lets jev's own delegate
    /// tool run without a question each call (VERIFIED against codex 0.169.0 on 2026-11-17:
    /// the tool then runs); in ask mode it is asked about like any other MCP tool. It applies
    /// to this one server, and in every mode for a quiet one, which has nothing to ask about.
    /// Codex starts a server with a few variables only, so [`GO_ALONG`] go along.
    pub(super) fn mcp_config(&self, mode: Mode) -> Map<String, Value> {
        let servers = self.mcp.iter().map(|m| {
            let mut server = json!({
                "command": m.command.to_string_lossy(),
                "args": m.args,
                "tool_timeout_sec": MCP_TOOL_TIMEOUT_SECS,
            });
            let along: Map<String, Value> = GO_ALONG.iter().filter_map(|&name| Some((name.to_string(), json!(std::env::var(name).ok()?)))).collect();
            if !along.is_empty() {
                server["env"] = Value::Object(along);
            }
            if m.allows_in_plan() || matches!(mode, Mode::Edit | Mode::Auto) {
                server["default_tools_approval_mode"] = json!("approve");
            }
            (m.name.clone(), server)
        });
        servers.collect()
    }
}

/// What Kael's own servers need of the environment: where Kael keeps its files and its settings, as
/// they read the person's mode there, and whether local-only mode is on or off here, whatever the
/// files say.
pub(super) const GO_ALONG: [&str; 5] = ["XDG_STATE_HOME", "XDG_CONFIG_HOME", "KAEL_CONFIG_DIR", "JEV_PROFILE", "JEV_LOCAL_ONLY"];

/// Codex's approval policy for a turn in `mode`. Codex asks jev (and jev its approver) whenever
/// the policy calls for a person: an edit or command the sandbox would block, the network, an
/// MCP tool that needs approval. `on-request` lets the model ask for that. In ask mode `untrusted`
/// asks before every edit and every command, also those the sandbox would let through (VERIFIED
/// against codex 0.180.0, 2026-12-23: `echo hi > a`, `python3 x.py`, `ls` and a patch all ask), and
/// Kael answers for the ones that only read. In auto mode it is `untrusted` too, where Kael says
/// yes to all but what auto mode skips: the sandbox leaves the network open, so on `on-request`
/// `git push --force`, `npm publish` or a read of `~/.ssh/id_rsa` ran and Kael never saw it.
/// VERIFIED against codex 0.180.0 (2026-12-26): a command allowed there runs in the same sandbox as
/// before; when that stops it, Codex asks once more, and after that yes it runs without one, where on
/// `on-request` the model had to ask for it. Servers with `approve` still run without a question,
/// and a resumed thread takes the policy it is resumed with. Plan mode changes nothing, so nothing is asked and
/// whatever needs approval is refused. VERIFIED against codex 0.175.0 (2026-12-10): `codex
/// exec` rejects every such request (`approval is not supported in exec mode`) and cancels an
/// MCP tool approval, which is why jev speaks `app-server` instead.
pub(super) fn approval_policy(mode: Mode) -> &'static str {
    match mode {
        Mode::Plan => "never",
        Mode::Ask | Mode::Auto => "untrusted",
        Mode::Edit => "on-request",
    }
}

/// The absolute git folder of `dir` and, for a worktree, the shared one it belongs to.
/// Empty outside a repository or when git cannot be run.
pub(super) fn git_dirs(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output();
    let Some(out) = out.ok().filter(|o| o.status.success()) else { return vec![] };
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    for line in String::from_utf8_lossy(&out.stdout).lines().map(str::trim).filter(|l| !l.is_empty()) {
        let path = std::path::PathBuf::from(line);
        if !dirs.contains(&path) {
            dirs.push(path);
        }
    }
    dirs
}
