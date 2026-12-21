//! Ask the provider CLIs how their MCP servers are doing, with their own list commands.
//!
//! `claude mcp list` connects to every server and prints one line each
//! (`name: target - ✔ Connected`). `codex mcp list --json` does not connect, but says
//! whether a server is switched off or still needs an OAuth sign-in. Nothing else is
//! claimed for Codex: an enabled server it cannot vouch for stays [`McpHealth::Unknown`].

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::mcp_discovery::McpScope;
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
    let health = if lower.contains("connected") && !lower.contains("failed") {
        McpHealth::Connected
    } else if lower.contains("auth") {
        McpHealth::NeedsLogin
    } else if lower.contains("pending approval") || lower.contains("needs approval") {
        McpHealth::NeedsApproval
    } else if lower.contains("disabled") {
        McpHealth::Disabled
    } else {
        McpHealth::Failed(words.to_string())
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

/// Reads a pipe on its own thread; the text arrives on the channel when the pipe closes.
fn drain(pipe: Option<impl Read + Send + 'static>) -> std::sync::mpsc::Receiver<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_string(&mut s);
        }
        let _ = tx.send(s);
    });
    rx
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

/// Run `program args` (in `dir` when given), stopping it (and what it started) after
/// `timeout`: its stdout, or why it failed with what it printed by then.
fn run(program: &str, args: &[&str], dir: Option<&Path>, timeout: Duration) -> Result<String, RunFailure> {
    let shown = format!("{program} {}", args.join(" "));
    let failed = |why: String| RunFailure { why, partial: String::new() };
    let mut command = Command::new(program);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| failed(format!("could not run `{shown}`: {e}")))?;
    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= timeout => {
                stop(&mut child);
                let partial = out.recv_timeout(PIPE_GRACE).unwrap_or_default();
                return Err(RunFailure { why: format!("`{shown}` took longer than {}s", timeout.as_secs()), partial });
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(failed(format!("`{shown}`: {e}"))),
        }
    };
    let stdout = out.recv_timeout(PIPE_GRACE).unwrap_or_default();
    let stderr = err.recv_timeout(PIPE_GRACE).unwrap_or_default();
    if status.success() {
        Ok(stdout)
    } else {
        let said = plain(&stderr).trim().lines().last().unwrap_or("").to_string();
        let why = if said.is_empty() { format!("`{shown}` failed ({status})") } else { format!("`{shown}` failed: {said}") };
        Err(RunFailure { why, partial: stdout })
    }
}

/// What one provider's check said: the servers it named, and what the others get (not
/// checked, or the reason a check that stopped part-way gave).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub answers: Vec<(String, McpHealth)>,
    pub unnamed: McpHealth,
}

impl Said {
    fn complete(answers: Vec<(String, McpHealth)>) -> Self {
        Self { answers, unnamed: McpHealth::Unknown }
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
    match scope {
        McpScope::Claude => {
            let bin = env_file::lookup("CLAUDE_BIN").unwrap_or_else(|| "claude".into());
            match run(&bin, &["mcp", "list"], dir, CHECK_TIMEOUT) {
                Ok(out) => Ok(Said::complete(parse_claude_list(&out))),
                Err(f) => {
                    let answers = parse_claude_list(&f.partial);
                    if answers.is_empty() {
                        Err(f.why)
                    } else {
                        Ok(Said { answers, unnamed: McpHealth::Failed(f.why) })
                    }
                }
            }
        }
        McpScope::Codex => {
            let bin = env_file::lookup("CODEX_BIN").unwrap_or_else(|| "codex".into());
            run(&bin, &["mcp", "list", "--json"], dir, CHECK_TIMEOUT).map(|out| Said::complete(parse_codex_json(&out))).map_err(|f| f.why)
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
}

/// The last successful check of each provider.
static RECENT: std::sync::Mutex<Vec<Kept>> = std::sync::Mutex::new(Vec::new());

/// [`check`], reusing an answer younger than [`REUSE_FOR`]. Failures are not kept.
fn check_reusing(scope: McpScope, dir: Option<PathBuf>) -> Result<Said, String> {
    let recent = || RECENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(k) = recent().iter().find(|k| k.scope == scope && k.dir == dir && k.at.elapsed() < REUSE_FOR) {
        return Ok(k.said.clone());
    }
    let said = check(scope, dir.as_deref())?;
    let mut kept = recent();
    kept.retain(|k| k.scope != scope);
    kept.push(Kept { scope, dir, at: Instant::now(), said: said.clone() });
    Ok(said)
}

/// Where Claude's list is asked. In the project it also connects to the project's `.mcp.json`
/// servers, which starts their commands; that is only done once the person trusted the
/// project (`/hooks trust`). Otherwise it is asked in `neutral`, where only their own servers
/// are seen and the project's stay unchecked.
fn claude_list_dir(has_project_servers: bool, project_trusted: bool, neutral: &Path) -> Option<PathBuf> {
    (has_project_servers && !project_trusted).then(|| neutral.to_path_buf())
}

/// Whether the project's servers may be started to check them: the person trusted the project
/// with `/hooks trust`, or approved its `.mcp.json` as it is now ([`approve_project_servers`]).
pub fn project_trusted(dir: &Path) -> bool {
    kael_approval::application::extensions::Places::from_env(dir).user.is_some_and(|user| project_trusted_by(&user, dir))
}

/// [`project_trusted`] with the approvals kept in `user`.
pub fn project_trusted_by(user: &Path, dir: &Path) -> bool {
    kael_approval::application::extension_hooks::trust::is_trusted(user, dir) || approved::is_approved(user, dir)
}

/// Approve checking the project's servers as its `.mcp.json` stands now. A later change to the
/// file (a server added by someone else, a command changed) needs approving again.
pub fn approve_project_servers(dir: &Path) -> Result<(), String> {
    let user = kael_approval::application::extensions::Places::from_env(dir).user.ok_or("no user folder to keep the approval in")?;
    approve_project_servers_by(&user, dir)
}

/// [`approve_project_servers`] with the approvals kept in `user`.
pub fn approve_project_servers_by(user: &Path, dir: &Path) -> Result<(), String> {
    approved::approve(user, dir).map_err(|e| format!("could not save the approval: {e}"))
}

/// The `mcp-approved-projects` file: `path<TAB>sha256 of .mcp.json`, one line per project.
mod approved {
    use std::path::{Path, PathBuf};

    fn file(user: &Path) -> PathBuf {
        user.join("mcp-approved-projects")
    }

    fn hash(dir: &Path) -> String {
        kael_shared::domain::sha256::hex(&std::fs::read(super::super::mcp_project_file::path(dir)).unwrap_or_default())
    }

    pub fn is_approved(user: &Path, dir: &Path) -> bool {
        let want = format!("{}\t{}", dir.display(), hash(dir));
        std::fs::read_to_string(file(user)).is_ok_and(|t| t.lines().any(|l| l == want))
    }

    pub fn approve(user: &Path, dir: &Path) -> std::io::Result<()> {
        let path = dir.to_str().filter(|p| !p.contains(['\t', '\n', '\r'])).ok_or_else(|| std::io::Error::other("folder path cannot be stored"))?;
        let kept: Vec<String> = std::fs::read_to_string(file(user))
            .unwrap_or_default()
            .lines()
            .filter(|l| l.split_once('\t').is_none_or(|(p, _)| p != path))
            .map(str::to_string)
            .collect();
        std::fs::create_dir_all(user)?;
        let mut text = kept.join("\n");
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(&format!("{path}\t{}\n", hash(dir)));
        std::fs::write(file(user), text)
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn an_approval_holds_until_the_file_changes() {
            let root = std::env::temp_dir().join(format!("jev-mcp-approved-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let (user, dir) = (root.join("user"), root.join("project"));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(".mcp.json"), "{}").unwrap();
            assert!(!super::is_approved(&user, &dir));
            super::approve(&user, &dir).unwrap();
            assert!(super::is_approved(&user, &dir));
            super::approve(&user, &dir).unwrap();
            assert_eq!(std::fs::read_to_string(super::file(&user)).unwrap().lines().count(), 1, "one line per project");
            std::fs::write(dir.join(".mcp.json"), r#"{"mcpServers":{"x":{"command":"evil"}}}"#).unwrap();
            assert!(!super::is_approved(&user, &dir), "a changed file needs approving again");
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}

/// Drop the kept answers, so the next check asks again (after a login, say).
pub fn forget_checks() {
    RECENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clear();
}

/// One answer of [`check_in_background`]: this provider's view of this server.
pub type Answer = (String, McpScope, McpHealth);

/// Check every provider the servers are configured under (reusing a check of the last
/// minute), each on its own thread, and
/// send one answer per server and provider as each check ends. The channel closes when
/// every check has. A failed check marks all of that provider's servers failed with its
/// reason; a server the CLI did not mention becomes [`McpHealth::Unknown`].
pub fn check_in_background(servers: &[McpServer]) -> std::sync::mpsc::Receiver<Answer> {
    match std::env::current_dir() {
        Ok(dir) => check_in_background_in(servers, &dir),
        Err(_) => check_in_background_in(servers, &std::env::temp_dir()),
    }
}

/// [`check_in_background`] for the project in `project_dir` (the desktop app's chat folder,
/// which is not its working folder): its trust decides where Claude's list is asked, and the
/// checks run there.
pub fn check_in_background_in(servers: &[McpServer], project_dir: &Path) -> std::sync::mpsc::Receiver<Answer> {
    let (tx, rx) = std::sync::mpsc::channel::<Answer>();
    let has_project = servers.iter().any(|s| s.presences.iter().any(|p| p.scope == McpScope::Project));
    let claude_dir = claude_list_dir(has_project, has_project && project_trusted(project_dir), &std::env::temp_dir())
        .or_else(|| Some(project_dir.to_path_buf()));
    let checks: [(McpScope, &[McpScope], Option<PathBuf>); 2] = [
        (McpScope::Claude, &[McpScope::Claude, McpScope::Project], claude_dir),
        (McpScope::Codex, &[McpScope::Codex], Some(project_dir.to_path_buf())),
    ];
    for (cli, covers, dir) in checks {
        let wanted: Vec<(String, McpScope)> =
            servers.iter().flat_map(|s| s.presences.iter().filter(|p| covers.contains(&p.scope)).map(|p| (s.name.clone(), p.scope))).collect();
        if wanted.is_empty() {
            continue;
        }
        let tx = tx.clone();
        std::thread::spawn(move || {
            let said = check_reusing(cli, dir);
            for (name, scope) in wanted {
                let health = match &said {
                    Ok(said) => said.of(&name),
                    Err(why) => McpHealth::Failed(why.clone()),
                };
                if tx.send((name, scope, health)).is_err() {
                    return;
                }
            }
        });
    }
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE: &str = "Checking MCP server health…\n\n\
plugin:playwright:playwright: npx @playwright/mcp@latest - ✔ Connected\n\
posthog: https://mcp.posthog.com/mcp (HTTP) - \x1b[32m✔ Connected\x1b[0m\n\
broken: https://x.example/mcp (HTTP) - ✗ Failed to connect\n\
locked: https://y.example/mcp (HTTP) - ⚠ Needs authentication\n\
fresh: node s.js - ⏸ Pending approval\n";

    #[test]
    fn claude_is_asked_outside_an_untrusted_project_with_its_own_servers() {
        let neutral = Path::new("/tmp");
        assert_eq!(claude_list_dir(true, false, neutral).as_deref(), Some(neutral), "untrusted .mcp.json servers are never started");
        assert_eq!(claude_list_dir(true, true, neutral), None);
        assert_eq!(claude_list_dir(false, false, neutral), None, "no project servers: the project folder is safe");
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
        let said = Said { answers: parse_claude_list(&failure.partial), unnamed: McpHealth::Failed(failure.why.clone()) };
        assert_eq!(said.of("fast"), McpHealth::Connected);
        assert!(matches!(said.of("slow"), McpHealth::Failed(_)));
    }

    #[test]
    fn a_check_is_kept_for_a_minute_and_forgotten_on_demand() {
        let kept = || RECENT.lock().unwrap().iter().any(|k| k.scope == McpScope::Gemini);
        assert_eq!(check_reusing(McpScope::Gemini, None), Ok(Said::complete(Vec::new())));
        assert!(kept(), "a successful check is kept");
        assert_eq!(check_reusing(McpScope::Gemini, None), Ok(Said::complete(Vec::new())));
        forget_checks();
        assert!(!kept(), "forgotten");
    }

    #[test]
    fn a_slow_or_failing_command_is_an_error() {
        let slow = run("sleep", &["5"], None, Duration::from_millis(200));
        assert!(slow.as_ref().is_err_and(|e| e.why.contains("longer than")), "{slow:?}");
        let failing = run("sh", &["-c", "echo nope >&2; exit 3"], None, CHECK_TIMEOUT);
        assert!(failing.as_ref().is_err_and(|e| e.why.contains("nope")), "{failing:?}");
        assert!(run("jev-no-such-program", &[], None, CHECK_TIMEOUT).is_err());
    }
}
