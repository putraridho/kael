//! Ask the provider CLIs how their MCP servers are doing, with their own list commands.
//!
//! `claude mcp list` connects to every server and prints one line each
//! (`name: target - ✔ Connected`). `codex mcp list --json` does not connect, but says
//! whether a server is switched off or still needs an OAuth sign-in. Nothing else is
//! claimed for Codex: an enabled server it cannot vouch for stays [`McpHealth::Unknown`].

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::codex::leaves_out;
use super::mcp_discovery::McpScope;
use super::mcp_list::{Answer as Told, Listed, Place, Provider};
use super::plugin_hold::Holds;
use super::process::process_group::Registered;
use super::mcp_new_server::{text_without_keys, without_keys};
use super::mcp_project_servers::{self, ProjectFile};
use super::mcp_server::{McpHealth, McpServer};
use kael_shared::infrastructure::env_file;

/// Claude's check connects to every server in turn, so it is slow; past this it is dropped.
const CHECK_TIMEOUT: Duration = Duration::from_secs(45);

/// The text with escape sequences and other control characters taken out.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for f in chars.by_ref() {
                    if ('\x40'..='\x7e').contains(&f) {
                        break;
                    }
                }
            } else {
                chars.next();
            }
        } else if c == '\n' || !c.is_control() {
            out.push(c);
        }
    }
    out
}

/// The status words after a symbol such as `✔`, `✗`, `⚠` or `⏸`.
fn status_words(status: &str) -> &str {
    status.trim().trim_start_matches(|c: char| !c.is_alphanumeric()).trim()
}

/// One server line of `claude mcp list`: the name ends at the first `": "` (names such as
/// `plugin:playwright:playwright` hold colons), the status follows the last `" - "`.
fn claude_line(line: &str) -> Option<(String, McpHealth)> {
    let (name, rest) = line.split_once(": ")?;
    let (_, status) = rest.rsplit_once(" - ")?;
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    let words = status_words(status);
    let lower = words.to_lowercase();
    let health = if lower.contains("failed") {
        McpHealth::Failed(text_without_keys(words))
    } else if lower.contains("connected") {
        McpHealth::Connected
    } else if lower.contains("auth") {
        McpHealth::NeedsLogin
    } else if lower.contains("pending approval") || lower.contains("needs approval") {
        McpHealth::NeedsApproval
    } else if lower.contains("disabled") {
        McpHealth::Disabled
    } else if lower.starts_with("not checked") {
        McpHealth::Unknown
    } else {
        McpHealth::Failed(text_without_keys(words))
    };
    Some((name.to_string(), health))
}

/// Each server `claude mcp list` printed, with its state.
pub fn parse_claude_list(stdout: &str) -> Vec<(String, McpHealth)> {
    plain(stdout).lines().filter_map(claude_line).collect()
}

/// One entry of `codex mcp list --json`; other fields are ignored.
#[derive(Deserialize)]
struct CodexEntry {
    name: String,
    enabled: bool,
    auth_status: Option<String>,
}

/// Each server `codex mcp list --json` names: switched off, waiting for a sign-in, or
/// (since Codex does not connect) not checked.
pub fn parse_codex_json(stdout: &str) -> Vec<(String, McpHealth)> {
    let Ok(entries) = serde_json::from_str::<Vec<CodexEntry>>(stdout) else { return Vec::new() };
    entries
        .into_iter()
        .map(|e| {
            let auth = e.auth_status.unwrap_or_default();
            let health = if !e.enabled {
                McpHealth::Disabled
            } else if auth.contains("not_logged") || auth.contains("logged_out") {
                McpHealth::NeedsLogin
            } else {
                McpHealth::Unknown
            };
            (e.name, health)
        })
        .collect()
}

/// Why a command gave no full answer, with what it had printed by then.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunFailure {
    pub why: String,
    /// Its stdout up to the failure (a timeout keeps what was already listed).
    pub partial: String,
}

/// More than any list of servers; what a command prints beyond it is read and forgotten.
const MOST_OUTPUT: usize = 1024 * 1024;

/// What came out of a process.
struct Drained {
    text: Arc<Mutex<String>>,
    closed: Receiver<()>,
}

impl Drained {
    /// All of it, or what there is once [`PIPE_GRACE`] is over: something that the process started can
    /// keep its pipe open.
    fn text(&self) -> String {
        let _ = self.closed.recv_timeout(PIPE_GRACE);
        self.text.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

/// Reads a pipe on its own thread, telling `each` every line as it comes.
fn drain(pipe: Option<impl Read + Send + 'static>, each: impl Fn(&str) + Send + 'static) -> Drained {
    let (tx, closed) = std::sync::mpsc::channel();
    let all = Arc::new(Mutex::new(String::new()));
    let text = all.clone();
    std::thread::spawn(move || {
        if let Some(pipe) = pipe {
            let mut lines = std::io::BufReader::new(pipe);
            let mut line = Vec::new();
            while std::io::BufRead::read_until(&mut lines, b'\n', &mut line).is_ok_and(|read| read > 0) {
                let shown = String::from_utf8_lossy(&line);
                each(&shown);
                let mut text = all.lock().unwrap_or_else(PoisonError::into_inner);
                if text.len() < MOST_OUTPUT {
                    text.push_str(&shown);
                }
                line.clear();
            }
        }
        let _ = tx.send(());
    });
    Drained { text, closed }
}

/// Stops `child` and everything it started (the servers `claude mcp list` connects to), so
/// none of them keeps its output pipe open.
fn stop(child: &mut std::process::Child) {
    kael_shared::infrastructure::platform::kill_tree(child.id());
    let _ = child.kill();
    let _ = child.wait();
}

/// How long a pipe is waited for once its process has ended or been stopped.
const PIPE_GRACE: Duration = Duration::from_secs(2);

/// Set once nobody waits for a check any more.
pub type Stop = Arc<AtomicBool>;

/// [`run_command`] for `program args`, in `dir` when given.
fn run_telling(program: &str, args: &[&str], dir: Option<&Path>, timeout: Duration, stopped: &Stop, each: impl Fn(&str) + Send + 'static) -> Result<String, RunFailure> {
    let mut command = Command::new(program);
    command.args(args);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    run_command(command, None, timeout, stopped, each)
}

/// Run `command` with `input` to read, telling `each` every line of its stdout as it comes, and
/// stop it (and what it started) after `timeout` or when it is `stopped`: its stdout, or why it
/// failed with what it printed by then. Git says why in a `fatal: ` line, and more after that, but
/// where it only says that ssh failed, ssh says why before it.
pub(super) fn run_command(mut command: Command, input: Option<String>, timeout: Duration, stopped: &Stop, each: impl Fn(&str) + Send + 'static) -> Result<String, RunFailure> {
    let program = command.get_program().to_string_lossy().into_owned();
    let words: Vec<String> = std::iter::once(program.clone()).chain(command.get_args().map(|arg| arg.to_string_lossy().into_owned())).collect();
    let shown = without_keys(&words.iter().map(String::as_str).collect::<Vec<_>>());
    let failed = |why: String| RunFailure { why, partial: String::new() };
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| failed(if e.kind() == std::io::ErrorKind::NotFound { format!("`{program}` was not found") } else { format!("could not run `{shown}`: {e}") }))?;
    let _registered = Registered::new(child.id());
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        std::thread::spawn(move || std::io::Write::write_all(&mut stdin, input.as_bytes()));
    }
    let out = drain(child.stdout.take(), each);
    let err = drain(child.stderr.take(), |_| {});
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= timeout || stopped.load(Ordering::Relaxed) => {
                stop(&mut child);
                let partial = out.text();
                let why = if stopped.load(Ordering::Relaxed) { format!("`{shown}` was stopped") } else { format!("`{shown}` took longer than {}s", timeout.as_secs()) };
                return Err(RunFailure { why, partial });
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(failed(format!("`{shown}`: {e}"))),
        }
    };
    let stdout = out.text();
    let stderr = err.text();
    if status.success() {
        Ok(stdout)
    } else {
        let stderr = plain(&stderr);
        let of_ssh = stderr.lines().take_while(|line| !line.starts_with("fatal: Could not read from remote")).filter(|line| !line.trim().is_empty()).last().filter(|_| stderr.contains("fatal: Could not read from remote"));
        let why = of_ssh.or_else(|| stderr.lines().rev().find(|line| line.starts_with("fatal: ")));
        let of_usage = || stderr.lines().find(|line| line.starts_with("error: ")).filter(|_| stderr.contains("For more information, try"));
        let said = text_without_keys(why.or_else(of_usage).or(stderr.trim().lines().last()).unwrap_or(""));
        let why = if said.is_empty() { format!("`{shown}` failed ({status})") } else { format!("`{shown}` failed: {said}") };
        Err(RunFailure { why, partial: stdout })
    }
}

/// What `claude mcp list` says where there is none.
/// FOUND with claude 2.1.358 (2026-12-26).
const HAS_NONE: &str = "No MCP servers";

/// Whether Claude prints `name` as it is, on one line: it puts a space for what can't be shown.
/// FOUND with claude 2.1.358 (2026-12-26).
fn is_plain(name: &str) -> bool {
    name.chars().all(|c| c.is_alphanumeric() || "-_.:/@".contains(c))
}

/// What one provider's check said: the servers it named, and what the others get (not
/// checked, or the reason a check that stopped part-way gave).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub answers: Vec<(String, McpHealth)>,
    pub unnamed: McpHealth,
    /// What stands at the start of each line before a `: `. An old Claude Code prints a line break in the words of a
    /// command as it is, so the name of a server can be on another line than its state.
    /// FOUND with claude 2.1.260 (2026-12-26).
    begun: Vec<String>,
    /// It is a list of all that the provider has, and not a word about something else.
    is_list: bool,
}

impl Said {
    fn complete(answers: Vec<(String, McpHealth)>) -> Self {
        Self { answers, unnamed: McpHealth::Unknown, begun: Vec::new(), is_list: true }
    }

    /// What `claude mcp list` printed.
    fn of_claude(stdout: &str) -> Self {
        let begun = plain(stdout).lines().filter_map(|line| Some(line.split_once(": ")?.0.trim().to_string())).collect();
        let answers = parse_claude_list(stdout);
        Self { begun, is_list: !answers.is_empty() || stdout.contains(HAS_NONE), ..Self::complete(answers) }
    }

    /// Whether the provider said anything of `name`.
    fn names(&self, name: &str) -> bool {
        self.answers.iter().map(|(known, _)| known).chain(&self.begun).any(|known| known == name)
    }

    /// This check's view of `name`.
    pub fn of(&self, name: &str) -> McpHealth {
        self.answers.iter().find(|(n, _)| n == name).map_or_else(|| self.unnamed.clone(), |(_, h)| h.clone())
    }
}

/// What the provider's CLI says about each of its servers, asked in `dir` (the current
/// folder when `None`). Only Claude and Codex have a list command; other scopes answer with
/// nothing. Blocking: call it off the UI thread.
/// Claude prints one line per server as it connects, so a check that runs out of time keeps
/// the lines it already printed and only the rest are marked with the reason.
pub fn check(scope: McpScope, dir: Option<&Path>) -> Result<Said, String> {
    check_telling(scope, dir, &Stop::default(), |_, _| {})
}

fn folder_of(dir: Option<&Path>) -> Result<PathBuf, String> {
    dir.map_or_else(std::env::current_dir, |dir| Ok(dir.to_path_buf())).map_err(|e| format!("there is no folder to ask in: {e}"))
}

/// [`check`], telling `each` what Claude says of a server as soon as it says it.
fn check_telling(scope: McpScope, dir: Option<&Path>, stopped: &Stop, each: impl Fn(String, McpHealth) + Send + 'static) -> Result<Said, String> {
    match scope {
        McpScope::Claude => {
            let bin = env_file::lookup("CLAUDE_BIN").unwrap_or_else(|| "claude".into());
            let line = move |line: &str| parse_claude_list(line).into_iter().for_each(|(name, health)| each(name, health));
            let words = Holds::words_for_claude(&folder_of(dir)?);
            let words: Vec<&str> = words.iter().map(String::as_str).chain(["mcp", "list"]).collect();
            match run_telling(&bin, &words, dir, CHECK_TIMEOUT, stopped, line) {
                Ok(out) => Ok(Said::of_claude(&out)),
                Err(f) => {
                    let said = Said::of_claude(&f.partial);
                    if said.answers.is_empty() {
                        Err(f.why)
                    } else {
                        Ok(Said { unnamed: McpHealth::Failed(f.why), ..said })
                    }
                }
            }
        }
        McpScope::Codex => {
            let bin = env_file::lookup("CODEX_BIN").unwrap_or_else(|| "codex".into());
            let words = Holds::words_for_codex(&folder_of(dir)?);
            let words: Vec<&str> = words.iter().map(String::as_str).chain(["mcp", "list", "--json"]).collect();
            run_telling(&bin, &words, dir, CHECK_TIMEOUT, stopped, |_| {}).map(|out| Said::complete(parse_codex_json(&out))).map_err(|f| f.why)
        }
        McpScope::Orchestrate | McpScope::Project | McpScope::Gemini => Ok(Said::complete(Vec::new())),
    }
}

/// How long a successful check is reused: opening `/mcp` twice in a row asks once.
const REUSE_FOR: Duration = Duration::from_secs(60);

/// A provider's last successful check.
struct Kept {
    scope: McpScope,
    dir: Option<PathBuf>,
    at: Instant,
    said: Said,
    asked: Wanted,
}

/// What a check is asked for: the names, and [`what_decides`] whether the provider has them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Wanted {
    names: Vec<String>,
    decided_by: String,
}

/// What Kael sees of that by which Claude Code takes a server of a plugin or leaves it out: the `list` of
/// servers, and how its settings and its list of plugins stand on the disk.
fn what_decides(list: &[Listed], project_dir: &Path) -> String {
    let home = mcp_project_servers::claude_home();
    let own = home.iter().flat_map(|home| [home.join("settings.json"), home.join("plugins/installed_plugins.json")]);
    let files = own.chain(["settings.json", "settings.local.json"].map(|name| project_dir.join(".claude").join(name)));
    let stands = |file: PathBuf| file.metadata().ok().map(|about| (about.len(), about.modified().ok()));
    format!("{list:?} {:?}", files.map(stands).collect::<Vec<_>>())
}

/// The last successful check of each provider.
static RECENT: Mutex<Vec<Kept>> = Mutex::new(Vec::new());

/// How often the kept answers were dropped: an answer that was on its way then is not kept.
static FORGOTTEN: AtomicUsize = AtomicUsize::new(0);

/// [`check`], reusing an answer younger than [`REUSE_FOR`], unless it says nothing of one of the names `wanted`: that
/// can be there by now, but where the same was asked for then. `each` is told what the old one does say while the provider is asked again. Failures are not kept.
fn check_reusing(scope: McpScope, dir: Option<PathBuf>, wanted: &Wanted, stopped: &Stop, each: impl Fn(String, McpHealth) + Send + 'static) -> Result<Said, String> {
    let recent = || RECENT.lock().unwrap_or_else(PoisonError::into_inner);
    let forgotten = FORGOTTEN.load(Ordering::SeqCst);
    let old = recent().iter().find(|k| k.scope == scope && k.dir == dir && k.at.elapsed() < REUSE_FOR).map(|k| (k.said.clone(), k.asked == *wanted));
    if let Some((said, was_asked)) = old {
        if was_asked || wanted.names.iter().all(|name| said.names(name)) {
            return Ok(said);
        }
        said.answers.into_iter().for_each(|(name, health)| each(name, health));
    }
    let said = check_telling(scope, dir.as_deref(), stopped, each)?;
    let mut kept = recent();
    if forgotten == FORGOTTEN.load(Ordering::SeqCst) && !matches!(said.unnamed, McpHealth::Failed(_)) {
        kept.retain(|k| k.scope != scope);
        kept.push(Kept { scope, dir, at: Instant::now(), said: said.clone(), asked: wanted.clone() });
    }
    Ok(said)
}

/// Claude Code keeps approvals of its own, for when it is run without Kael: one it still waits
/// for says nothing about Kael's turns.
fn unless_claudes_own(health: McpHealth) -> McpHealth {
    if health == McpHealth::NeedsApproval { McpHealth::Unknown } else { health }
}

/// Where a CLI's list is asked. In the project it also connects to the project's servers, which
/// starts their commands. Until each has a yes it is asked elsewhere, where it sees only the
/// person's own; nowhere when there is no folder for that.
fn list_dir(project_dir: &Path, settled: bool) -> Result<PathBuf, String> {
    let elsewhere = || mcp_project_servers::outside(project_dir).ok_or("there is no folder outside this project to ask in".to_string());
    if settled { Ok(project_dir.to_path_buf()) } else { elsewhere() }
}

/// Whether the project's servers may be started to check them: the person said yes to each one
/// as it is now (see [`mcp_project_servers`]).
pub fn project_trusted(dir: &Path) -> bool {
    mcp_project_servers::read(dir, &[]).settled_for(ProjectFile::Shared)
}

/// [`project_trusted`] with the approvals kept in `user`.
pub fn project_trusted_by(user: &Path, dir: &Path) -> bool {
    mcp_project_servers::read_by(Some(user), dir).settled_for(ProjectFile::Shared)
}

/// Say yes to every server of `dir`'s own `.mcp.json` as it stands now, with the approvals
/// kept in `user`. One that is added or changed later needs its own yes.
pub fn approve_project_servers_by(user: &Path, dir: &Path) -> Result<(), String> {
    mcp_project_servers::approve_by(user, mcp_project_servers::read_by(Some(user), dir).of(ProjectFile::Shared).filter(|s| s.is_in(dir)))
}

/// Drop the kept answers, so the next check asks again (after a login, say).
pub fn forget_checks() {
    let mut kept = RECENT.lock().unwrap_or_else(PoisonError::into_inner);
    FORGOTTEN.fetch_add(1, Ordering::SeqCst);
    kept.clear();
    leaves_out::forget();
}

/// One answer of [`check_in_background_in`]: this provider's view of this server.
pub type Answer = (String, McpScope, McpHealth);

/// Check every provider the servers are configured under (reusing a check of the last minute),
/// each on its own thread, and send one answer per server and provider as each check ends. The
/// channel closes when every check has. A failed check marks all of that provider's servers
/// failed with its reason; a server the CLI did not mention becomes [`McpHealth::Unknown`].
/// `project_dir` is the desktop app's chat folder, which is not its working folder: its trust
/// decides where Claude's list is asked, and the checks run there.
pub fn check_in_background_in(servers: &[McpServer], project_dir: &Path) -> Receiver<Answer> {
    let (tx, rx) = std::sync::mpsc::channel::<Answer>();
    let project = mcp_project_servers::read(project_dir, &[]);
    let waiting: Vec<String> = project.waiting().filter(|s| s.file == ProjectFile::Shared).map(|s| s.name.clone()).collect();
    let checks: [(McpScope, &[McpScope], Result<PathBuf, String>); 2] = [
        (McpScope::Claude, &[McpScope::Claude, McpScope::Project], list_dir(project_dir, mcp_project_servers::claude_may_list(project_dir))),
        (McpScope::Codex, &[McpScope::Codex], list_dir(project_dir, project.settled_for(ProjectFile::Codex))),
    ];
    for (cli, covers, dir) in checks {
        let wanted: Vec<(String, McpScope)> =
            servers.iter().flat_map(|s| s.presences.iter().filter(|p| covers.contains(&p.scope)).map(|p| (s.name.clone(), p.scope))).collect();
        if wanted.is_empty() {
            continue;
        }
        let tx = tx.clone();
        let waiting = waiting.clone();
        std::thread::spawn(move || {
            let said = dir.and_then(|dir| check_reusing(cli, Some(dir), &Wanted::default(), &Stop::default(), |_, _| {}));
            for (name, scope) in wanted {
                let health = match &said {
                    _ if scope == McpScope::Project && waiting.contains(&name) => McpHealth::NeedsApproval,
                    Ok(said) => said.of(&name),
                    Err(why) => McpHealth::Failed(why.clone()),
                };
                let health = if scope == McpScope::Project && !waiting.contains(&name) { unless_claudes_own(health) } else { health };
                if tx.send((name, scope, health)).is_err() {
                    return;
                }
            }
        });
    }
    rx
}

/// Checks under way. Dropped, they end, with every server they started.
pub struct Checks {
    pub answers: Receiver<Told>,
    stopped: Stop,
}

impl Drop for Checks {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
    }
}

/// Ask Claude and Codex about those of `list` that wait for an answer, each on its own thread
/// and where [`check_in_background_in`] asks it. Claude's answers come one by one; the channel
/// closes when both are done, and by then every awaited server has one. Asked elsewhere, a
/// provider that names a server means another one than the project's, so of these nothing is said.
pub fn check_listed(list: &[Listed], project_dir: &Path) -> Checks {
    let settled = |provider| {
        let project = mcp_project_servers::read(project_dir, &[]);
        match provider {
            Provider::Claude => !mcp_project_servers::one_is_taken(&project, ProjectFile::Shared) && mcp_project_servers::claude_may_list(project_dir),
            _ => !mcp_project_servers::one_is_taken(&project, ProjectFile::Codex) && project.settled_for(ProjectFile::Codex),
        }
    };
    check_listed_with(list, project_dir, settled)
}

/// A server that a provider is asked about, under the name that it has there.
#[derive(Clone)]
struct Awaited {
    called: String,
    name: String,
    place: Place,
}

fn check_listed_with(list: &[Listed], project_dir: &Path, settled: impl Fn(Provider) -> bool) -> Checks {
    let (tx, answers) = std::sync::mpsc::channel();
    let stopped = Stop::default();
    for (provider, scope) in [(Provider::Claude, McpScope::Claude), (Provider::Codex, McpScope::Codex)] {
        let awaited = list.iter().filter(|listed| listed.by(provider).is_some_and(|held| held.health == McpHealth::Checking && held.hidden.is_none()));
        let awaited: Vec<Awaited> = awaited.map(|listed| Awaited { called: listed.name_in(provider).into(), name: listed.name.clone(), place: listed.place }).collect();
        if awaited.is_empty() {
            continue;
        }
        let settled = settled(provider);
        let dir = list_dir(project_dir, settled);
        let decided_by = what_decides(list, project_dir);
        let (tx, stopped) = (tx.clone(), stopped.clone());
        std::thread::spawn(move || {
            let (asked, not_asked): (Vec<_>, Vec<_>) = awaited.into_iter().partition(|one| settled || one.place != Place::Project);
            let answer = move |one: &Awaited, health| Told::Of { provider, name: one.name.clone(), place: one.place, health: unless_claudes_own(health) };
            for one in &not_asked {
                let _ = tx.send(answer(one, McpHealth::Unknown));
            }
            let (early, waiting) = (tx.clone(), asked.clone());
            let tell = move |name: String, health: McpHealth| {
                for one in waiting.iter().filter(|one| one.called == name) {
                    let _ = early.send(answer(one, health.clone()));
                }
            };
            let is_complete = |one: &&Awaited| one.place == Place::ClaudeAi || one.place == Place::Plugin && provider == Provider::Claude && settled && is_plain(&one.called);
            let wanted = Wanted { names: asked.iter().filter(is_complete).map(|one| one.called.clone()).collect(), decided_by };
            let said = dir.and_then(|dir| if asked.is_empty() { Ok(Said::complete(Vec::new())) } else { check_reusing(scope, Some(dir), &wanted, &stopped, tell) });
            let (answers, trouble) = match said {
                Ok(Said { unnamed: McpHealth::Failed(why), answers, .. }) => (Said::complete(answers), Some(why)),
                Ok(said) => (said, None),
                Err(why) => (Said::complete(Vec::new()), Some(why)),
            };
            for one in &asked {
                let gone = is_complete(&one) && trouble.is_none() && answers.is_list && !answers.names(&one.called);
                let _ = tx.send(if gone { Told::Gone { provider, name: one.name.clone(), place: one.place } } else { answer(one, answers.of(&one.called)) });
            }
            if let Some(why) = trouble {
                let _ = tx.send(Told::None { provider, why });
            }
        });
    }
    Checks { answers, stopped }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::mcp_list::{Brought, Held};

    fn run(program: &str, args: &[&str], dir: Option<&Path>, timeout: Duration) -> Result<String, RunFailure> {
        run_telling(program, args, dir, timeout, &Stop::default(), |_| {})
    }

    const CLAUDE: &str = "Checking MCP server health…\n\n\
plugin:playwright:playwright: npx @playwright/mcp@latest - ✔ Connected\n\
posthog: https://mcp.posthog.com/mcp (HTTP) - \x1b[32m✔ Connected\x1b[0m\n\
broken: https://x.example/mcp (HTTP) - ✗ Failed to connect\n\
locked: https://y.example/mcp (HTTP) - ⚠ Needs authentication\n\
fresh: node s.js - ⏸ Pending approval\n\
mine: node m.js - ○ Not checked (folder not trusted; run `claude` here)\n";

    #[test]
    fn a_list_is_asked_outside_a_project_whose_servers_wait() {
        let project = Path::new("/some/project");
        assert_eq!(list_dir(project, true).as_deref(), Ok(project));
        assert!(!list_dir(project, false).unwrap().starts_with(project), "servers without a yes are never started");
        let root = std::env::temp_dir().ancestors().last().unwrap().to_path_buf();
        assert!(list_dir(&root, false).is_err(), "nowhere is outside it");
    }

    #[test]
    fn claude_lines_become_states() {
        let got = parse_claude_list(CLAUDE);
        assert_eq!(
            got,
            vec![
                ("plugin:playwright:playwright".to_string(), McpHealth::Connected),
                ("posthog".to_string(), McpHealth::Connected),
                ("broken".to_string(), McpHealth::Failed("Failed to connect".into())),
                ("locked".to_string(), McpHealth::NeedsLogin),
                ("fresh".to_string(), McpHealth::NeedsApproval),
                ("mine".to_string(), McpHealth::Unknown),
            ]
        );
    }

    #[test]
    fn claude_headers_and_blank_lines_are_skipped() {
        assert!(parse_claude_list("Checking MCP server health…\n\nNo MCP servers configured.\n").is_empty());
    }

    const CODEX: &str = r#"[
 {"name":"lunagraph","enabled":true,"disabled_reason":null,"transport":{"type":"streamable_http","url":"http://127.0.0.1:23563/mcp"},"auth_status":"unsupported"},
 {"name":"lunagraph-remote","enabled":true,"transport":{"type":"streamable_http"},"auth_status":"o_auth"},
 {"name":"off","enabled":false,"auth_status":"not_logged_in"},
 {"name":"locked","enabled":true,"auth_status":"not_logged_in"}
]"#;

    #[test]
    fn codex_json_says_off_or_login_and_nothing_more() {
        assert_eq!(
            parse_codex_json(CODEX),
            vec![
                ("lunagraph".to_string(), McpHealth::Unknown),
                ("lunagraph-remote".to_string(), McpHealth::Unknown),
                ("off".to_string(), McpHealth::Disabled),
                ("locked".to_string(), McpHealth::NeedsLogin),
            ]
        );
        assert!(parse_codex_json("not json").is_empty());
    }

    #[test]
    fn providers_without_a_list_command_answer_nothing() {
        assert_eq!(check(McpScope::Gemini, None), Ok(Said::complete(Vec::new())));
        assert_eq!(check(McpScope::Project, None), Ok(Said::complete(Vec::new())));
    }

    #[test]
    fn a_check_that_runs_out_of_time_keeps_what_it_printed_and_stops_its_children() {
        let script = "echo 'fast: https://f - ✔ Connected'; sleep 30 & sleep 30; echo 'slow: x - ✔ Connected'";
        let started = Instant::now();
        let ran = run("sh", &["-c", script], None, Duration::from_millis(500));
        assert!(started.elapsed() < Duration::from_secs(5), "a background child holding the pipe does not hang it");
        let failure = ran.unwrap_err();
        assert!(failure.why.contains("longer than"), "{failure:?}");
        assert_eq!(parse_claude_list(&failure.partial), vec![("fast".to_string(), McpHealth::Connected)]);
        let said = Said { unnamed: McpHealth::Failed(failure.why.clone()), ..Said::of_claude(&failure.partial) };
        assert_eq!(said.of("fast"), McpHealth::Connected);
        assert!(matches!(said.of("slow"), McpHealth::Failed(_)));
    }

    #[test]
    fn a_check_is_kept_for_a_minute_and_forgotten_on_demand() {
        let kept = || RECENT.lock().unwrap().iter().any(|k| k.scope == McpScope::Gemini);
        assert_eq!(check_reusing(McpScope::Gemini, None, &Wanted::default(), &Stop::default(), |_, _| {}), Ok(Said::complete(Vec::new())));
        assert!(kept(), "a successful check is kept");
        assert_eq!(check_reusing(McpScope::Gemini, None, &Wanted::default(), &Stop::default(), |_, _| {}), Ok(Said::complete(Vec::new())));
        forget_checks();
        assert!(!kept(), "forgotten");
    }

    #[test]
    fn a_slow_or_failing_command_is_an_error() {
        let slow = run("sleep", &["5"], None, Duration::from_millis(200));
        assert!(slow.as_ref().is_err_and(|e| e.why.contains("longer than")), "{slow:?}");
        let failing = run("sh", &["-c", "echo nope >&2; exit 3"], None, CHECK_TIMEOUT);
        assert!(failing.as_ref().is_err_and(|e| e.why.contains("nope")), "{failing:?}");
        assert_eq!(run("jev-no-such-program", &[], None, CHECK_TIMEOUT).unwrap_err().why, "`jev-no-such-program` was not found");
    }

    #[test]
    fn a_failure_is_a_failure_and_shows_no_key() {
        let said = parse_claude_list("docs: https://x (HTTP) - ✗ Failed to connect: 401 auth at https://x.example/mcp?api_key=abc\n");
        assert_eq!(said, [("docs".to_string(), McpHealth::Failed("Failed to connect: 401 auth at https://x.example/mcp?api_key=••••".into()))]);
    }

    #[test]
    fn a_check_nobody_waits_for_ends() {
        let stopped = Stop::default();
        stopped.store(true, Ordering::Relaxed);
        let started = Instant::now();
        assert!(run_telling("sleep", &["20"], None, CHECK_TIMEOUT, &stopped, |_| {}).is_err());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    /// Runs its own copy, so that no other test sees the fake command.
    #[cfg(unix)]
    #[test]
    fn servers_without_a_yes_are_neither_started_nor_vouched_for() {
        let test = "infrastructure::mcp_health_check::tests::asks_a_fake_claude";
        let folder = std::env::temp_dir().join(format!("kael-mcp-check-{}", std::process::id()));
        let (project, bin) = (folder.join("project"), folder.join("claude"));
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(&bin, "#!/bin/sh\npwd >> \"$0.asked\"\necho 'db: x - ✔ Connected'\necho 'fresh: x - ⏸ Pending approval'\nsleep 3\n").unwrap();
        let codex = folder.join("codex");
        std::fs::write(&codex, r#"#!/bin/sh
echo '[{"name":"maps","enabled":true,"auth_status":"not_logged_in"}]'
"#).unwrap();
        assert!(Command::new("chmod").arg("+x").args([&bin, &codex]).status().unwrap().success());
        let ran = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--ignored", "--nocapture"])
            .env("CLAUDE_BIN", &bin)
            .env("CODEX_BIN", &codex)
            .env("KAEL_CONFIG_DIR", folder.join("kael"))
            .env("KAEL_TEST_PROJECT", &project)
            .output()
            .unwrap();
        let asked = std::fs::read_to_string(folder.join("claude.asked")).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&folder);
        assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stdout));
        let asked: Vec<bool> = asked.lines().map(|dir| dir.ends_with("/project")).collect();
        assert_eq!(asked, [false, true, true, false], "outside the project until its servers have a yes, and once more for one that the kept answer lacks");
    }

    #[test]
    #[ignore = "run by servers_without_a_yes_are_neither_started_nor_vouched_for"]
    fn asks_a_fake_claude() {
        let project = PathBuf::from(std::env::var("KAEL_TEST_PROJECT").unwrap());
        let held = || Held { provider: Provider::Claude, file: None, values: Vec::new(), target: String::new(), remote: false, health: McpHealth::Checking, hidden: None };
        let server = |name: &str, place| Listed { name: name.into(), place, held: vec![held()], brought: None };
        let list = [server("db", Place::Everywhere), server("db", Place::Project), server("fresh", Place::Everywhere), server("slow", Place::Everywhere)];
        let ask = |settled: bool| {
            let mut now = list.to_vec();
            let checks = check_listed_with(&list, &project, |_| settled);
            let first = checks.answers.recv().unwrap();
            let early = checks.answers.recv_timeout(Duration::from_secs(2)).expect("told before the command ends");
            [first, early].into_iter().chain(checks.answers.iter()).for_each(|answer| super::super::mcp_list::take_in(&mut now, &answer));
            now.into_iter().map(|listed| listed.health().clone()).collect::<Vec<_>>()
        };
        use McpHealth::{Connected, Unknown};
        assert_eq!(ask(false), [Connected, Unknown, Unknown, Unknown], "the project's own db was not checked");
        assert_eq!(ask(true), [Connected, Connected, Unknown, Unknown]);

        let mut plugins = [Listed { name: "plugin:kit:maps".into(), place: Place::Plugin, held: vec![Held { provider: Provider::Codex, ..held() }], brought: Some(Brought { plugin: "kit".into(), server: "maps".into() }) }];
        check_listed_with(&plugins.clone(), &project, |_| true).answers.iter().for_each(|answer| super::super::mcp_list::take_in(&mut plugins, &answer));
        assert_eq!(plugins[0].health(), &McpHealth::NeedsLogin, "Codex calls it only maps");

        plugins[0].brought = Some(Brought { plugin: "kit".into(), server: "unnamed".into() });
        check_listed_with(&plugins.clone(), &project, |_| true).answers.iter().for_each(|answer| super::super::mcp_list::take_in(&mut plugins, &answer));
        assert_eq!(plugins[0].held[0].hidden, None, "only of Claude's does Kael know that it leaves some out");

        let of_claudes = |place| Listed { name: "plugin:kit:same".into(), place, held: vec![held()], brought: Some(Brought { plugin: "kit".into(), server: "same".into() }) };
        let times = || std::fs::read_to_string(format!("{}.asked", std::env::var("CLAUDE_BIN").unwrap())).unwrap().lines().count();
        for (settled, is_left_out) in [(true, true), (false, false)] {
            let mut left_out = [of_claudes(Place::Plugin)];
            check_listed_with(&left_out.clone(), &project, |_| settled).answers.iter().for_each(|answer| super::super::mcp_list::take_in(&mut left_out, &answer));
            assert_eq!(left_out[0].held[0].hidden.is_some_and(|why| why.contains("leaves it out")), is_left_out, "asked elsewhere, it can't know all: {left_out:?}");
            let before = times();
            check_listed_with(&[of_claudes(Place::Plugin)], &project, |_| settled).answers.iter().for_each(drop);
            assert_eq!(times() - before, 0, "the kept answer was asked for this one");
        }
        let mut unused = of_claudes(Place::Plugin);
        unused.held[0].hidden = Some("its plugin is off");
        assert_eq!(check_listed_with(&[unused], &project, |_| true).answers.iter().count(), 0, "nobody is asked about one that isn't used");
    }

    /// [`asks_twice`] in a copy of its own, with a fake `claude` that prints `list` and ends with `code`.
    #[cfg(unix)]
    fn in_a_copy(how: &str) {
        let folder = std::env::temp_dir().join(format!("kael-list-{how}-{}", std::process::id()));
        let (project, bin) = (folder.join("project"), folder.join("claude"));
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(&bin, "#!/bin/sh\ncat \"$0.list\"\nexit $(cat \"$0.code\")\n").unwrap();
        assert!(Command::new("chmod").arg("+x").arg(&bin).status().unwrap().success());
        let ran = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "infrastructure::mcp_health_check::tests::asks_twice", "--ignored", "--nocapture"])
            .env("CLAUDE_BIN", &bin)
            .env("KAEL_CONFIG_DIR", folder.join("kael"))
            .env("HOME", &folder)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env("LIST_HOW", how)
            .env("LIST_IN", &folder)
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&folder);
        assert!(ran.status.success(), "{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
    }

    #[cfg(unix)]
    #[test]
    fn a_check_that_stopped_part_way_calls_none_unused() {
        in_a_copy("partial");
    }

    #[cfg(unix)]
    #[test]
    fn an_answer_from_before_the_plugin_came_calls_it_not_unused() {
        in_a_copy("old");
    }

    /// Claude Code 2.1.260 prints a line break in the arguments as it is.
    #[cfg(unix)]
    #[test]
    fn a_server_whose_arguments_have_a_line_break_is_not_unused() {
        in_a_copy("break");
    }

    #[cfg(unix)]
    #[test]
    fn a_server_whose_name_claude_prints_otherwise_is_not_unused() {
        in_a_copy("names");
    }

    #[cfg(unix)]
    #[test]
    fn only_a_list_says_which_servers_claude_leaves_out() {
        in_a_copy("words");
    }

    #[test]
    fn what_a_process_said_counts_also_where_something_keeps_its_output_open() {
        let ran = run("sh", &["-c", "echo said; sleep 5 & exit 0"], None, Duration::from_secs(10));
        assert_eq!(ran.unwrap(), "said\n");
    }

    #[test]
    fn what_a_process_says_without_end_is_kept_only_in_part() {
        let ran = run("sh", &["-c", "yes 'one line of many' | head -c 3000000"], None, Duration::from_secs(30)).unwrap();
        assert!((MOST_OUTPUT..MOST_OUTPUT + 100).contains(&ran.len()), "{}", ran.len());
    }

    #[test]
    #[ignore = "run by the five before it"]
    fn asks_twice() {
        let folder = PathBuf::from(std::env::var("LIST_IN").unwrap());
        let says = |list: &str, code: &str| {
            std::fs::write(folder.join("claude.list"), list).unwrap();
            std::fs::write(folder.join("claude.code"), code).unwrap();
        };
        let ask = |server: &str| {
            let held = Held { provider: Provider::Claude, file: None, values: Vec::new(), target: String::new(), remote: false, health: McpHealth::Checking, hidden: None };
            let mut now = [Listed { name: format!("plugin:kit:{server}"), place: Place::Plugin, held: vec![held], brought: Some(Brought { plugin: "kit".into(), server: server.into() }) }];
            check_listed_with(&now.clone(), &folder.join("project"), |_| true).answers.iter().for_each(|answer| super::super::mcp_list::take_in(&mut now, &answer));
            now[0].held[0].hidden
        };
        match std::env::var("LIST_HOW").unwrap().as_str() {
            "partial" => {
                says("mine: x - ✔ Connected\n", "1");
                assert_eq!(ask("maps"), None, "Claude never came to it");
            }
            "old" => {
                says("mine: x - ✔ Connected\n", "0");
                assert!(ask("gone").is_some());
                says("mine: x - ✔ Connected\nplugin:kit:maps: x - ✔ Connected\n", "0");
                assert_eq!(ask("maps"), None, "Claude has it by now, and it wasn't there to be asked for");
                assert!(ask("gone").is_some());
                says("plugin:kit:gone: x - ✔ Connected\n", "0");
                assert!(ask("gone").is_some(), "nothing changed since Claude left it out");
                std::fs::create_dir_all(folder.join(".claude")).unwrap();
                std::fs::write(folder.join(".claude/settings.json"), "{}").unwrap();
                assert_eq!(ask("gone"), None, "nor is one that Claude left out before the settings changed");
            }
            "names" => {
                says("plugin:kit:evil [31mred: x - ✔ Connected\nplugin:kit:rtl abc: x - ✔ Connected\nplugin:kit:new line: x - ✔ Connected\nplugin:kit:two: words: x - ✔ Connected\n", "0");
                for name in ["evil\u{1b}[31mred", "rtl\u{202e}abc", "new\nline", "two: words"] {
                    assert_eq!(ask(name), None, "{name:?} is connected");
                }
                assert!(ask("gone").is_some());
            }
            "words" => {
                says("Your version of Claude Code is too old.\n", "0");
                assert_eq!(ask("maps"), None, "that is no list");
                says("", "0");
                assert_eq!(ask("other"), None);
                says("No MCP servers configured. Use `claude mcp add` to add a server.\n", "0");
                assert!(ask("third").is_some());
            }
            _ => {
                says("mine: x - ✔ Connected\nplugin:kit:maps: python3 -c import x\nx.run() - ✔ Connected\n", "0");
                assert_eq!(ask("maps"), None, "it is connected");
            }
        }
    }
}
