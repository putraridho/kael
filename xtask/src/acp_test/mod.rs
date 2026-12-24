//! `cargo xtask acp-test`: drive the real `kael-acp` binary as an editor would, with the PTY suite's
//! fake claude and fake Jev (no network, no quota). Build the binary first: `cargo build --bin kael-acp`.

use crate::pty_ux::fakes;

use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

/// How long to wait for the next line from the server, or for it to exit.
const WAIT: Duration = Duration::from_secs(30);

/// One hermetic machine: the terminal UX suite's world (home, state dir, git repo, PATH, fake
/// claude), plus what this suite reads back from the fakes.
struct World(fakes::World);

impl World {
    fn new(jev_url: &str, name: &str) -> Result<World> {
        Ok(World(fakes::World::new(jev_url, name).map_err(|e| anyhow::anyhow!("{e}"))?))
    }

    fn tmp(&self) -> &Path {
        Path::new(&self.0.tmp)
    }

    fn repo(&self) -> PathBuf {
        PathBuf::from(&self.0.repo)
    }

    fn add_codex(&self) -> Result<()> {
        self.0.add_codex().map_err(|e| anyhow::anyhow!("{e}"))
    }

    fn env(&self) -> BTreeMap<String, String> {
        self.0.env(&[])
    }

    /// What the fake CLIs wrote to `name` in the pids folder, or nothing yet.
    fn pid_file(&self, name: &str) -> String {
        std::fs::read_to_string(Path::new(&self.0.pids).join(name)).unwrap_or_default()
    }

    /// The arguments the fake claude was last started with.
    fn cli_args(&self) -> Result<Vec<String>> {
        let text = std::fs::read_to_string(Path::new(&self.0.pids).join("args.txt")).context("the fake claude never wrote its arguments")?;
        Ok(text.split_whitespace().map(str::to_string).collect())
    }

    fn words(&self, name: &str) -> Vec<String> {
        self.pid_file(name).split_whitespace().map(str::to_string).collect()
    }
}
/// An editor talking JSON-RPC to `kael-acp` over its stdin and stdout.
struct Editor {
    proc: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<String>,
    log: PathBuf,
    next: u64,
}

/// A prompt's reply, the updates streamed before it and the permission questions asked meanwhile.
struct Turn {
    reply: Value,
    updates: Vec<Value>,
    questions: Vec<Value>,
}

impl Editor {
    fn start(binary: &Path, world: &World) -> Result<Editor> {
        let log = world.tmp().join("stderr.log");
        let mut proc = Command::new(binary)
            .current_dir(world.tmp())
            .env_clear()
            .envs(world.env())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(std::fs::File::create(&log)?)
            .spawn()
            .with_context(|| format!("starting {}", binary.display()))?;
        let stdin = proc.stdin.take();
        let stdout = proc.stdout.take().context("no stdout")?;
        let (tx, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).split(b'\n').map_while(Result::ok) {
                let _ = tx.send(String::from_utf8_lossy(&line).into_owned());
            }
        });
        Ok(Editor { proc, stdin, lines, log, next: 100 })
    }

    fn write(&mut self, bytes: &[u8]) -> Result<()> {
        let stdin = self.stdin.as_mut().context("stdin is closed")?;
        stdin.write_all(bytes)?;
        stdin.flush()?;
        Ok(())
    }

    fn send(&mut self, message: Value) -> Result<()> {
        let mut message = message;
        message["jsonrpc"] = json!("2.0");
        self.write(format!("{message}\n").as_bytes())
    }

    fn call(&mut self, method: &str, params: Value) -> Result<u64> {
        self.next += 1;
        let id = self.next;
        self.send(json!({"id": id, "method": method, "params": params}))?;
        Ok(id)
    }

    fn line(&self) -> Result<Value> {
        let line = self.lines.recv_timeout(WAIT).context("no line from kael-acp within the wait")?;
        serde_json::from_str(&line).with_context(|| format!("stdout line is not JSON: {line}"))
    }

    /// Read until the reply to `wanted`; answer permission questions with `choose`. Every stdout
    /// line must be JSON-RPC.
    fn until(&mut self, wanted: u64, choose: Option<&str>) -> Result<Turn> {
        let (mut updates, mut questions) = (Vec::new(), Vec::new());
        loop {
            let message = self.line()?;
            ensure!(message["jsonrpc"] == "2.0", "{message}");
            match message["method"].as_str() {
                Some("session/update") => updates.push(message["params"]["update"].clone()),
                Some("session/request_permission") => {
                    questions.push(message["params"].clone());
                    let outcome = match choose {
                        None => json!({"outcome": "cancelled"}),
                        Some(option) => json!({"outcome": "selected", "optionId": option}),
                    };
                    self.send(json!({"id": message["id"], "result": {"outcome": outcome}}))?;
                }
                _ if message["id"] == wanted => return Ok(Turn { reply: message, updates, questions }),
                _ => {}
            }
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.call(method, params)?;
        Ok(self.until(id, None)?.reply)
    }

    fn prompt(&mut self, session: &str, text: &str, choose: Option<&str>) -> Result<Turn> {
        let id = self.call("session/prompt", json!({"sessionId": session, "prompt": [{"type": "text", "text": text}]}))?;
        self.until(id, choose)
    }

    /// Close its stdin and return its exit code.
    fn close(&mut self) -> Result<Option<i32>> {
        self.stdin = None;
        let started = Instant::now();
        loop {
            if let Some(status) = self.proc.try_wait()? {
                return Ok(status.code());
            }
            ensure!(started.elapsed() < WAIT, "kael-acp did not exit after its stdin closed");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Kill it if it still runs, and show what it wrote to stderr.
    fn finish(&mut self) {
        if matches!(self.proc.try_wait(), Ok(None)) {
            let _ = self.proc.kill();
            let _ = self.proc.wait();
        }
        eprint!("{}", std::fs::read_to_string(&self.log).unwrap_or_default());
    }
}

fn text_of(updates: &[Value], kind: &str) -> String {
    updates.iter().filter(|u| u["sessionUpdate"] == kind).filter_map(|u| u["content"]["text"].as_str()).collect()
}

/// What the agent said in these updates.
fn said(updates: &[Value]) -> String {
    text_of(updates, "agent_message_chunk")
}

/// What the agent showed as its thoughts in these updates.
fn thoughts(updates: &[Value]) -> String {
    text_of(updates, "agent_thought_chunk")
}

fn new_session(editor: &mut Editor, cwd: &Path) -> Result<String> {
    let reply = editor.request("session/new", json!({"cwd": cwd, "mcpServers": []}))?;
    Ok(reply["result"]["sessionId"].as_str().with_context(|| format!("no session: {reply}"))?.to_string())
}

/// Handoff and rollback, permission honesty, side-effect failover, visible routing, quota
/// visibility; with a fake codex next to the fake claude.
fn acceptance(binary: &Path, url: &str) -> Result<()> {
    let world = World::new(url, "acp-accept")?;
    world.add_codex()?;
    let mut editor = Editor::start(binary, &world)?;
    let result = acceptance_steps(&mut editor, &world);
    editor.finish();
    result
}

fn acceptance_steps(editor: &mut Editor, world: &World) -> Result<()> {
    editor.request("initialize", json!({"protocolVersion": 1, "clientCapabilities": {}}))?;
    let session = new_session(editor, &world.repo())?;

    let made = world.repo().join("new.txt");
    let turn = editor.prompt(&session, "use claude. please edit", Some("allow"))?;
    ensure!(said(&turn.updates).contains("[kael] claude ") && made.exists(), "{}", said(&turn.updates));
    let turn = editor.prompt(&session, "use codex. explain this file", None)?;
    let text = said(&turn.updates);
    ensure!(text.contains("[kael] codex "), "the provider is named: {text}");
    ensure!(!text.contains("approval questions"), "codex asks the editor over app-server, so nothing is said about it: {text}");
    let turn = editor.prompt(&session, "use claude. explain this file", None)?;
    let text = said(&turn.updates);
    ensure!(text.contains("[kael] claude "), "{text}");
    ensure!(!text.contains("no approval questions"), "claude asks the editor itself");
    ensure!(world.cli_args()?.iter().any(|a| a == "--resume"), "claude keeps its session across a codex turn");
    ensure!(world.pid_file("prompt.txt").contains("FAKE CODEX ANSWER"), "claude is told what codex did");
    editor.prompt(&session, "use codex. explain this file", None)?;
    ensure!(world.words("codex-args.txt").contains(&"resume".to_string()), "codex keeps its session too");
    std::fs::remove_file(&made)?;
    let turn = editor.prompt(&session, "use codex. explain this file", None)?;
    let text = said(&turn.updates);
    ensure!(text.contains("rolled back since the last turn: new.txt"), "{text}");
    ensure!(!world.words("codex-args.txt").contains(&"resume".to_string()), "codex starts fresh after the rollback");
    ensure!(world.pid_file("codex-prompt.txt").contains("rolled back outside"), "and is told about it");
    let turn = editor.prompt(&session, "use claude. explain this file", None)?;
    ensure!(!world.cli_args()?.iter().any(|a| a == "--resume"), "the returning claude does not resume its stale session");
    ensure!(world.pid_file("prompt.txt").contains("rolled back outside"), "and is told about it");
    let shown = thoughts(&turn.updates);
    ensure!(shown.contains("3 out"), "the turn's usage is shown: {shown}");

    let turn = editor.prompt(&session, "use claude. editfail", None)?;
    let text = said(&turn.updates);
    ensure!(text.contains("partial.txt") && text.contains("not asked to start over"), "{text}");
    ensure!(text.contains("[kael] claude ") && text.contains("[kael] codex "), "both attempts are named: {text}");
    let handed = world.pid_file("codex-prompt.txt");
    ensure!(handed.contains("FAILED") && handed.contains("partial.txt"), "codex is told what already ran");

    let turn = editor.prompt(&session, "use claude. please approve", Some("allow"))?;
    ensure!(!turn.questions.is_empty() && said(&turn.updates).contains("too fast for a person"), "{}", said(&turn.updates));
    editor.request("session/set_mode", json!({"sessionId": session, "modeId": "auto"}))?;
    let turn = editor.prompt(&session, "use claude. please approve", None)?;
    let text = said(&turn.updates);
    ensure!(turn.questions.is_empty() && text.contains("auto mode: tool requests run without asking"), "{text}");
    ensure!(text.contains("FAKE ALLOWED"), "{text}");
    ensure!(editor.close()? == Some(0), "kael-acp did not exit 0");
    Ok(())
}

fn basics(binary: &Path, url: &str) -> Result<()> {
    let world = World::new(url, "acp")?;
    let mut editor = Editor::start(binary, &world)?;
    let result = basics_steps(&mut editor, &world);
    editor.finish();
    result
}

fn basics_steps(editor: &mut Editor, world: &World) -> Result<()> {
    let reply = editor.request("initialize", json!({"protocolVersion": 1, "clientCapabilities": {}}))?;
    ensure!(reply["result"]["protocolVersion"] == 1, "{reply}");

    let reply = editor.request("session/new", json!({"cwd": "relative", "mcpServers": []}))?;
    ensure!(reply["error"]["code"] == -32602, "{reply}");
    let reply = editor.request("session/new", json!({"cwd": world.repo(), "mcpServers": []}))?;
    let session = reply["result"]["sessionId"].as_str().context("no session")?.to_string();
    ensure!(reply["result"]["modes"]["currentModeId"] == "ask", "{reply}");

    let turn = editor.prompt(&session, "explain this file", None)?;
    let text = said(&turn.updates);
    ensure!(turn.reply["result"]["stopReason"] == "end_turn", "{} {:?}", turn.reply, turn.updates);
    ensure!(text.contains("[kael] claude "), "the route is visible: {text}");
    ensure!(text.matches(fakes::ANSWER).count() == 1, "the answer is shown once: {text}");
    ensure!(turn.updates.iter().any(|u| u["sessionUpdate"] == "tool_call"), "{:?}", turn.updates);

    let turn = editor.prompt(&session, "please approve", Some("allow"))?;
    ensure!(turn.questions.len() == 1 && turn.questions[0]["sessionId"] == session.as_str(), "{:?}", turn.questions);
    ensure!(turn.questions[0]["toolCall"]["title"].as_str().is_some_and(|t| t.contains("cargo test")), "{:?}", turn.questions);
    ensure!(said(&turn.updates).contains("FAKE ALLOWED"), "{}", said(&turn.updates));

    let turn = editor.prompt(&session, "please approve", Some("reject"))?;
    ensure!(!turn.questions.is_empty() && said(&turn.updates).contains("FAKE DENIED"), "{:?} {}", turn.questions, said(&turn.updates));

    let turn = editor.prompt(&session, "please approve", None)?;
    ensure!(!turn.questions.is_empty() && turn.reply["result"]["stopReason"] == "cancelled", "{}", turn.reply);

    let call = editor.call("session/prompt", json!({"sessionId": session, "prompt": [{"type": "text", "text": "be slow"}]}))?;
    let first = editor.line()?;
    ensure!(first["method"] == "session/update", "{first}");
    editor.send(json!({"method": "session/cancel", "params": {"sessionId": session}}))?;
    let turn = editor.until(call, None)?;
    ensure!(turn.reply["result"]["stopReason"] == "cancelled", "{}", turn.reply);

    let made = world.repo().join("new.txt");
    editor.prompt(&session, "please edit", Some("allow"))?;
    ensure!(made.exists(), "the fake turn creates a file");
    let turn = editor.prompt(&session, "explain this file", None)?;
    ensure!(!said(&turn.updates).contains("rolled back"), "{}", said(&turn.updates));
    ensure!(world.cli_args()?.iter().any(|a| a == "--resume"), "{:?}", world.cli_args()?);
    std::fs::remove_file(&made)?;
    let turn = editor.prompt(&session, "explain this file", None)?;
    ensure!(said(&turn.updates).contains("rolled back since the last turn: new.txt"), "{}", said(&turn.updates));
    ensure!(!world.cli_args()?.iter().any(|a| a == "--resume"), "a stale provider session is not resumed");
    let turn = editor.prompt(&session, "explain this file", None)?;
    ensure!(!said(&turn.updates).contains("rolled back"), "said once");

    let reply = editor.request("session/set_mode", json!({"sessionId": session, "modeId": "plan"}))?;
    ensure!(reply["result"] == json!({}), "{reply}");

    editor.write(b"\xff not utf-8\n")?;
    let reply = editor.request("initialize", json!({"protocolVersion": 1}))?;
    ensure!(reply["result"]["protocolVersion"] == 1, "a bad line does not end the server");

    ensure!(editor.close()? == Some(0), "kael-acp did not exit 0");
    Ok(())
}

/// An editor with the settings files of a world where `config.env` says `config`.
fn with_config(binary: &Path, url: &str, name: &str, config: &[u8], steps: impl FnOnce(&mut Editor, &World) -> Result<()>) -> Result<()> {
    let world = World::new(url, name)?;
    let folder = PathBuf::from(world.env().get("HOME").context("no HOME")?).join(".config/kael");
    std::fs::create_dir_all(folder.join("profiles"))?;
    std::fs::write(folder.join("config.env"), config)?;
    std::fs::write(folder.join("profiles/private.env"), "KAEL_LOCAL_ONLY=1\n")?;
    let mut editor = Editor::start(binary, &world)?;
    let result = editor.request("initialize", json!({"protocolVersion": 1, "clientCapabilities": {}})).and_then(|_| steps(&mut editor, &world));
    editor.finish();
    result
}

/// What the person set in `config.env` counts in an editor too: with local-only mode on, neither
/// Jev nor a CLI gets a prompt. A part of the file that doesn't count is said once.
fn local_only_steps(editor: &mut Editor, world: &World) -> Result<()> {
    let session = new_session(editor, &world.repo())?;
    for first in [true, false] {
        let turn = editor.prompt(&session, "explain this file", None)?;
        let text = said(&turn.updates);
        ensure!(text.contains("local-only mode is on"), "{text}");
        ensure!(text.contains("doesn't count: config.env: line 2 is not KEY=VALUE") == first, "said once: {text}");
        ensure!(thoughts(&turn.updates).contains("[jev] not asked"), "{}", thoughts(&turn.updates));
        ensure!(world.pid_file("prompt.txt").is_empty(), "a CLI got the prompt: {}", world.pid_file("prompt.txt"));
    }
    ensure!(editor.close()? == Some(0), "kael-acp did not exit 0");
    Ok(())
}

/// A `config.env` that can't be read may say local-only: the first message stays here, and only
/// the person sending it again lets it go.
fn unread_steps(editor: &mut Editor, world: &World) -> Result<()> {
    let session = new_session(editor, &world.repo())?;
    let turn = editor.prompt(&session, "explain this file", None)?;
    let text = said(&turn.updates);
    ensure!(text.contains("could not read") && text.contains("nothing was sent"), "{text}");
    ensure!(turn.reply["result"]["stopReason"] == "end_turn", "{}", turn.reply);
    ensure!(world.pid_file("prompt.txt").is_empty(), "a CLI got the prompt: {}", world.pid_file("prompt.txt"));
    let turn = editor.prompt(&session, "explain this file", None)?;
    ensure!(said(&turn.updates).contains(fakes::ANSWER), "{}", said(&turn.updates));
    Ok(())
}

pub fn main(_args: &[String]) -> Result<i32> {
    let binary = crate::util::root().join("target").join("debug").join("kael-acp");
    if !binary.exists() {
        bail!("{} is missing: run `cargo build --bin kael-acp` first", binary.display());
    }
    let jev = fakes::start_jev().map_err(|e| anyhow::anyhow!("{e}"))?;
    basics(&binary, &jev.url())?;
    acceptance(&binary, &jev.url())?;
    with_config(&binary, &jev.url(), "acp-files", b"KAEL_PROFILE=private\nnot a setting\n", local_only_steps)?;
    with_config(&binary, &jev.url(), "acp-unread", b"\xff\xfeK\0", unread_steps)?;
    println!("acp-test ok");
    Ok(0)
}
