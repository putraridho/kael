//! The fakes: Jev, the model CLI, pager, slow codex, and the per-scenario World.

use super::{Fail, R};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// What the fake model CLI answers a plain turn with.
pub(crate) const ANSWER: &str = "FAKE ANSWER hello";

/// The longest a scenario may run, in seconds.
pub(crate) const SCENARIO_TIMEOUT: u64 = 90;

const FAKE_CLAUDE: &str = include_str!("fakes/claude.sh");
const FAKE_PLANNER: &str = include_str!("fakes/planner.sh");
const FAKE_PAGER: &str = include_str!("fakes/pager.sh");
const FAKE_SLOW_CODEX: &str = include_str!("fakes/slow_codex.sh");
const FAKE_CODEX: &str = include_str!("fakes/codex.sh");
const PLUGIN_INSTALLER: &str = include_str!("../../../crates/common/testkit/src/plugin_installer.sh");

/// A 200+ column tool command, with the control characters a real tool call can carry (colour,
/// bell, a lone ESC): the status line must show it on ONE row and without them. The JSON
/// escapes are written out here and decoded by the program.
const LONG_COMMAND: &str = "ls -R | head -100 && echo --- && ls | wc -l && cat log --oneline --decorate --graph --all | head -50 && echo \\u001b[31mred\\u0007 \\u001b and then a good deal more text to push the line well past any narrow terminal";

/// The tools the hermetic PATH holds besides the fakes.
const TOOLS: &[&str] = &["git", "sh", "bash", "sleep", "cat", "tail", "head", "env", "printf", "echo", "mkdir", "rm", "uname", "id", "tr", "sed", "grep", "date", "perl", "basename", "dirname", "cp"];

/// A 61-line command (JSON escapes, decoded by the program): taller than the 30-row test
/// terminal, so its approval question goes through the pager.
fn multiline_command() -> String {
    let lines: Vec<String> = (1..=60).map(|i| format!("echo line-{i}")).collect();
    format!("{}\\nrm -rf ~", lines.join("\\n"))
}

/// The fake `claude` shell script, with its long and multi-line tool commands filled in.
pub(crate) fn fake_claude_script() -> String {
    FAKE_CLAUDE.replace("@LONGCMD@", LONG_COMMAND).replace("@MULTILINE@", &multiline_command())
}

/// The fake Jev HTTP server: answers every question (choices with `explain`, yes/no questions
/// with 0.1) on a local port until dropped, turns away a key that starts `ts_refused` and
/// answers a key that starts `ts_slow` only after 3 seconds.
pub(crate) struct FakeJev {
    port: u16,
    stop: Arc<AtomicBool>,
}

impl FakeJev {
    /// Where `JEV_TYPESAFE_URL` points.
    pub(crate) fn url(&self) -> String {
        format!("http://127.0.0.1:{}/v1/systemone", self.port)
    }
}

impl Drop for FakeJev {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
    }
}

/// The answers to a Jev request body: a choice for each `choice` question, `noul` for the rest.
/// What `/project check fix` asks, and a message with `riskywork` in it, is a debugging job in
/// several parts, the second a risky one; anything else is an explanation.
fn jev_answers(request: &serde_json::Value) -> String {
    let text = request.to_string();
    let risky = text.contains("riskywork");
    let team = risky || text.contains("Fix the cause in the code");
    let task = if team { "hard_debug" } else { "explain" };
    let mut answers = serde_json::Map::new();
    if let Some(questions) = request.get("questions").and_then(|q| q.as_object()) {
        for (key, question) in questions {
            let answer = if question.get("type").and_then(|t| t.as_str()) == Some("choice") {
                serde_json::json!({"choice": task, "confidence": 0.9, "probabilities": {task: 0.9}})
            } else {
                serde_json::json!({"noul": if (team && key == "multi_part") || (risky && key == "risky_change") { 0.9 } else { 0.1 }})
            };
            answers.insert(key.clone(), answer);
        }
    }
    serde_json::json!({ "answers": answers }).to_string()
}

fn serve_jev(mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_lowercase();
    if head.contains("authorization: bearer ts_refused") {
        let _ = stream.write_all(b"HTTP/1.0 401 Unauthorized\r\ncontent-length: 0\r\n\r\n");
        return;
    }
    if head.contains("authorization: bearer ts_slow") {
        std::thread::sleep(Duration::from_secs(3));
    }
    let size: usize = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    while buf.len() < head_end + size {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let body_end = (head_end + size).min(buf.len());
    let request: serde_json::Value = serde_json::from_slice(&buf[head_end..body_end]).unwrap_or(serde_json::json!({}));
    let body = jev_answers(&request);
    let response = format!("HTTP/1.0 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}", body.len());
    let _ = stream.write_all(response.as_bytes());
}

/// Start the fake Jev server on a free local port.
pub(crate) fn start_jev() -> R<FakeJev> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            if flag.load(Ordering::SeqCst) {
                break;
            }
            if let Ok(stream) = stream {
                std::thread::spawn(move || serve_jev(stream));
            }
        }
    });
    Ok(FakeJev { port, stop })
}

/// The first `name` found on the `PATH`.
fn which(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(name)).find(|p| p.is_file())
}

fn write_executable(path: &Path, text: &str) -> R<()> {
    std::fs::write(path, text)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    Ok(())
}

static WORLDS: AtomicUsize = AtomicUsize::new(0);

/// One hermetic machine: home, state dir, git repo, PATH and a fake claude. Removed when dropped.
pub(crate) struct World {
    pub tmp: String,
    pub home: String,
    pub state: String,
    pub repo: String,
    pub bin: String,
    pub pids: String,
    pub jev_url: String,
    pub claude: String,
    pub pager: String,
}

fn join(base: &str, rel: &str) -> String {
    Path::new(base).join(rel).to_string_lossy().into_owned()
}

impl World {
    pub(crate) fn new(jev_url: &str, name: &str) -> R<World> {
        let mut tmp;
        loop {
            let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
            tmp = std::env::temp_dir().join(format!("jevux-{name}-{}-{}-{nanos}", std::process::id(), WORLDS.fetch_add(1, Ordering::SeqCst)));
            if std::fs::create_dir(&tmp).is_ok() {
                break;
            }
        }
        let tmp = tmp.to_string_lossy().into_owned();
        let w = World {
            home: join(&tmp, "home"),
            state: join(&tmp, "state"),
            repo: join(&tmp, "repo"),
            bin: join(&tmp, "bin"),
            pids: join(&tmp, "pids"),
            claude: join(&join(&tmp, "bin"), "claude"),
            pager: join(&join(&tmp, "bin"), "fake-pager"),
            jev_url: jev_url.to_string(),
            tmp,
        };
        for d in [&w.home, &w.state, &w.repo, &w.bin, &w.pids] {
            std::fs::create_dir(d)?;
        }
        write_executable(Path::new(&w.claude), &fake_claude_script())?;
        write_executable(Path::new(&w.pager), FAKE_PAGER)?;
        for tool in TOOLS {
            let link = Path::new(&w.bin).join(tool);
            if let Some(found) = which(tool) {
                if !link.exists() {
                    std::os::unix::fs::symlink(found, link)?;
                }
            }
        }
        w.git(&["init", "-q"])?;
        std::fs::write(Path::new(&w.repo).join("a.txt"), "one\n")?;
        w.git(&["add", "."])?;
        w.git(&["commit", "-qm", "init"])?;
        w.mark_first_run_done()?;
        Ok(w)
    }

    /// Put a `codex` whose login probe takes 7 s on the PATH: past the 5 s startup cap, inside the retry cap.
    pub(crate) fn add_slow_codex(&self) -> R<()> {
        write_executable(&Path::new(&self.bin).join("codex"), FAKE_SLOW_CODEX)
    }

    /// Commands that are there and do nothing, for a provider that only has to be installed.
    pub(crate) fn add_silent(&self, commands: &[&str]) -> R<()> {
        commands.iter().try_for_each(|command| write_executable(&Path::new(&self.bin).join(command), "#!/bin/sh\nexit 0\n"))
    }

    /// Put a logged-in `codex` with an `app-server` on the PATH.
    pub(crate) fn add_codex(&self) -> R<()> {
        write_executable(&Path::new(&self.bin).join("codex"), FAKE_CODEX)
    }

    /// Have the fake `claude` and `codex` add and delete plugins, and give the environment for it:
    /// its Claude marketplace is the repository in `shop`.
    pub(crate) fn add_plugin_commands(&self, shop: &str) -> R<BTreeMap<String, String>> {
        self.add_codex()?;
        let folder = Path::new(&self.tmp).join("plugin-commands");
        std::fs::create_dir_all(&folder)?;
        for (name, real) in [("claude", self.claude.clone()), ("codex", join(&self.bin, "codex"))] {
            write_executable(&folder.join(name), PLUGIN_INSTALLER)?;
            let either = format!("#!/bin/sh\n[ \"$1\" = plugin ] && exec '{}' \"$@\"\nexec '{real}' \"$@\"\n", folder.join(name).display());
            write_executable(&folder.join(format!("{name}-or-plugins")), &either)?;
        }
        std::fs::write(Path::new(&self.home).join(".gitconfig"), format!("[protocol \"file\"]\n\tallow = always\n[url \"file://{shop}\"]\n\tinsteadOf = https://github.com/anthropics/claude-plugins-official.git\n"))?;
        let at = |name: &str| folder.join(name).display().to_string();
        Ok(self.env(&[("CLAUDE_BIN", Some(&at("claude-or-plugins"))), ("CODEX_BIN", Some(&at("codex-or-plugins"))), ("FAKE_MARKET", Some(shop))]))
    }

    /// Grok and Antigravity beside those of [`Self::add_plugin_commands`], in the same `env`.
    pub(crate) fn add_plugin_takers(&self, env: &mut BTreeMap<String, String>, shop: &str) -> R<()> {
        for (name, variable) in [("grok", "GROK_BIN"), ("agy", "AGY_BIN")] {
            let at = Path::new(&self.tmp).join("plugin-commands").join(name);
            write_executable(&at, include_str!("../../../crates/common/testkit/src/plugin_taker.sh"))?;
            env.insert(variable.into(), at.display().to_string());
        }
        env.insert("FAKE_REPO".into(), format!("{shop}/plugins/tidy"));
        Ok(())
    }

    /// Make the fake claude a planner that hands two pieces to workers, in a project whose
    /// tests pass, so a finished piece merges when it is collected.
    pub(crate) fn add_planner(&self) -> R<()> {
        write_executable(&Path::new(&self.bin).join("fake-planner"), FAKE_PLANNER)?;
        write_executable(&Path::new(&self.bin).join("npm"), "#!/bin/sh\nexit 0\n")?;
        std::fs::write(Path::new(&self.repo).join("package.json"), "{\"scripts\": {\"test\": \"true\"}}\n")?;
        self.git(&["add", "."])?;
        self.git(&["commit", "-qm", "tests"])
    }

    /// Let the worker of `piece` finish.
    pub(crate) fn let_worker_finish(&self, piece: &str) -> R<()> {
        Ok(std::fs::write(join(&self.pids, &format!("go-{piece}")), "")?)
    }

    /// What the workers that grill a piece say, one after the other; later ones accept.
    pub(crate) fn grills_say(&self, verdicts: &[&str]) -> R<()> {
        Ok(std::fs::write(join(&self.pids, "verdicts"), verdicts.iter().map(|v| format!("{}\n", v.replace('\n', "\\n"))).collect::<String>())?)
    }

    /// The delegate daemons this world started, from their address files.
    pub(crate) fn daemons(&self) -> Vec<u32> {
        let Ok(files) = std::fs::read_dir(self.jev_state()) else { return Vec::new() };
        let named = files.flatten().filter(|f| f.file_name().to_string_lossy().starts_with("delegate-daemon-"));
        named
            .filter_map(|f| serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(f.path()).ok()?).ok()?["pid"].as_u64())
            .filter_map(|pid| u32::try_from(pid).ok())
            .collect()
    }

    /// Have `tool`, one of [`TOOLS`], start only after `seconds`. Its link goes first: writing to
    /// it would change the program it points to.
    pub fn slow_tool(&self, tool: &str, seconds: f32) -> R<()> {
        let link = Path::new(&self.bin).join(tool);
        let program = std::fs::read_link(&link)?;
        std::fs::remove_file(&link)?;
        write_executable(&link, &format!("#!/bin/sh\nsleep {seconds}\nexec '{}' \"$@\"\n", program.display()))
    }

    pub(crate) fn git(&self, args: &[&str]) -> R<()> {
        let status = Command::new("git")
            .args(["-c", "user.email=t@t", "-c", "user.name=t"])
            .args(args)
            .current_dir(&self.repo)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        if !status.success() {
            return Err(Fail(format!("git {args:?} failed: {status}")));
        }
        Ok(())
    }

    /// The program's own state folder under the state home.
    pub(crate) fn jev_state(&self) -> String {
        join(&self.state, "kael")
    }

    /// A saved session of the repository for `-c` to resume, left where the session store
    /// takes in older session files on its first open, and the conversation key it resumes
    /// under (the file's stem): worker records stamped with it belong to that conversation.
    pub(crate) fn seed_conversation(&self) -> R<String> {
        let key = "1700000000000-1";
        let dir = Path::new(&self.jev_state()).join("sessions").join("seed");
        std::fs::create_dir_all(&dir)?;
        let project = std::fs::canonicalize(&self.repo)?.to_string_lossy().into_owned();
        let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| Fail(e.to_string()))?.as_millis() as u64;
        let saved = serde_json::json!({"project": project, "saved_ms": now_ms});
        std::fs::write(dir.join(format!("{key}.json")), saved.to_string())?;
        Ok(key.to_string())
    }

    /// The first-run hint is its own scenario; everywhere else it is already "shown".
    pub(crate) fn mark_first_run_done(&self) -> R<()> {
        std::fs::create_dir_all(self.jev_state())?;
        std::fs::write(join(&self.jev_state(), "first-run-done"), "shown\n")?;
        Ok(())
    }

    /// The program's environment; `extra` adds a variable (`Some`) or removes one (`None`).
    pub(crate) fn env(&self, extra: &[(&str, Option<&str>)]) -> BTreeMap<String, String> {
        let mut env: BTreeMap<String, String> = [
            ("PATH", self.bin.as_str()),
            ("HOME", &self.home),
            ("XDG_STATE_HOME", &self.state),
            ("TERM", "xterm-256color"),
            ("COLUMNS", "100"),
            ("LANG", "C.UTF-8"),
            ("JEV_API_KEY", "test"),
            ("JEV_TYPESAFE_URL", &self.jev_url),
            ("CLAUDE_BIN", &self.claude),
            ("FAKE_PIDS", &self.pids),
            ("JEV_TIMEOUT_MS", "3000"),
            ("JEV_SKILLS_REGISTRY", "off"),
            ("KAEL_UNCENSORED_CATALOG", "off"),
            ("JEV_INLINE", "1"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
        env.insert("XDG_DATA_HOME".into(), join(&self.tmp, "data"));
        for (k, v) in extra {
            if let Some(v) = v {
                env.insert(k.to_string(), v.to_string());
            }
        }
        for (k, v) in extra {
            if v.is_none() {
                env.remove(*k);
            }
        }
        env
    }

    /// The number a fake CLI wrote into `name` under the pids folder, waiting up to 10 s for it.
    pub(crate) fn pid_file(&self, name: &str) -> R<u32> {
        let path = join(&self.pids, name);
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Ok(text) = std::fs::read_to_string(&path) {
                if let Ok(n) = text.trim().parse() {
                    return Ok(n);
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err(Fail(format!("the fake CLI never wrote {name}")))
    }
}

impl Drop for World {
    fn drop(&mut self) {
        for pid in self.daemons() {
            kill(pid);
        }
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

/// Running and not a zombie. Linux has /proc; elsewhere (macOS) ask ps.
pub(crate) fn alive(pid: u32) -> bool {
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        let state = stat.rsplit_once(')').map(|(_, rest)| rest.split_whitespace().next().unwrap_or("")).unwrap_or("");
        return state != "Z";
    }
    if Path::new("/proc/self").is_dir() {
        return false;
    }
    let out = Command::new("ps").args(["-o", "stat=", "-p", &pid.to_string()]).stderr(Stdio::null()).output();
    match out {
        Ok(o) => {
            let state = String::from_utf8_lossy(&o.stdout).trim().to_string();
            !state.is_empty() && !state.starts_with('Z')
        }
        Err(_) => false,
    }
}

/// End the process `pid` at once.
pub(crate) fn kill(pid: u32) {
    if let Some(pid) = i32::try_from(pid).ok().filter(|&p| p > 0) {
        // SAFETY: a plain signal to one process id.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
}

/// Wait up to `timeout` seconds for `pid` to be gone.
pub(crate) fn wait_dead(pid: u32, what: &str, timeout: f64) -> R<()> {
    let deadline = Instant::now() + Duration::from_secs_f64(timeout);
    while Instant::now() < deadline {
        if !alive(pid) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(Fail(format!("{what} (pid {pid}) is still running after the turn was stopped")))
}
