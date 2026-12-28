//! The `ask_user` tool for agents that have no question tool of their own (Antigravity, the
//! DeepSeek harness): a tiny MCP server, mounted with the agent's session, whose one tool puts
//! the model's questions on the same question card Claude's `AskUserQuestion` reaches.
//!
//! The agent starts the server as a stdio child of its own, so the server cannot talk to the
//! turn that is running directly. The two meet in a folder made for the turn
//! ([`AskChannel`]): the server writes each call's questions to `q-<pid>-<n>.json` and waits;
//! the turn's reader finds the file ([`AskChannel::poll`]), asks the person, and writes the
//! reply the model reads to `q-<pid>-<n>.answer.json` ([`AskChannel::answer`]). The folder is
//! removed when the turn's backend is dropped, which also ends a server still waiting. Only
//! this user can enter it (0700, under a name nobody can guess, never one already there), and
//! every file in it is the owner's alone (0600), so another user on the machine can neither
//! read the questions nor plant an answer.
//!
//! The server is the program that runs the turn, started again with [`FLAG`]: a program that
//! can serve it calls [`serve_if_asked`] first thing in `main`, and only such a program mounts
//! the tool ([`available`]). Its output is JSON-RPC 2.0, one message per line, nothing else.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use kael_approval::domain::question::{self, Answer, Question, QuestionOption, QuestionRequest, Reply};
use kael_shared::infrastructure::private_file::{new_private_dir, new_private_file};
use serde_json::{json, Value};

use crate::McpAttachment;

/// The server's name: its tool reaches the model as `mcp__jevask__ask_user`. Not a name that
/// starts with the delegate server's `jev` followed by a separator, so the two never read as one.
pub const SERVER: &str = "jevask";
/// The one tool.
pub const TOOL: &str = "ask_user";
/// The tool as the approval rules name it.
pub const TOOL_NAME: &str = "mcp__jevask__ask_user";
/// The argument that starts this program as the server: `<program> --jev-ask-mcp <folder>`.
pub const FLAG: &str = "--jev-ask-mcp";
/// How often the server looks for the answer, and the turn's reader for questions.
pub const POLL: Duration = Duration::from_millis(250);

const ANSWER_SUFFIX: &str = ".answer.json";
/// What the model reads when the turn ended before anyone answered.
const GONE: &str = "the session ended before the user answered";

static SERVES: AtomicBool = AtomicBool::new(false);
static CHANNELS: AtomicU64 = AtomicU64::new(0);

/// Call first thing in `main`. Started with [`FLAG`], this program is the server: it serves
/// until the agent closes stdin, then exits. Otherwise it returns, and the program can mount
/// the tool from then on.
pub fn serve_if_asked() {
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() != Some(OsStr::new(FLAG)) {
        SERVES.store(true, Ordering::Relaxed);
        return;
    }
    let Some(dir) = args.next() else {
        eprintln!("usage: {FLAG} <folder>");
        std::process::exit(2);
    };
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    serve(Path::new(&dir), stdin.lock(), stdout.lock(), POLL);
    std::process::exit(0);
}

/// Whether this program can be started as the server (it called [`serve_if_asked`]).
pub fn available() -> bool {
    SERVES.load(Ordering::Relaxed)
}

/// A channel and the server to mount for one turn, when this program can serve it.
pub fn mount() -> Option<(AskChannel, McpAttachment)> {
    if !available() {
        return None;
    }
    let channel = AskChannel::new().ok()?;
    let mcp = channel.attachment()?;
    Some((channel, mcp))
}

/// The questions waiting in `channel`, as events for the turn's reader.
pub fn side_questions(channel: Option<&AskChannel>) -> Vec<crate::Event> {
    channel.map(|c| c.poll().into_iter().map(crate::Event::QuestionRequest).collect()).unwrap_or_default()
}

/// The folder one turn's questions pass through, from the turn's side.
pub struct AskChannel {
    dir: PathBuf,
    seen: Mutex<HashSet<String>>,
}

impl AskChannel {
    /// A new folder for one turn, under the system's temporary folder, with a name nobody
    /// can guess.
    pub fn new() -> std::io::Result<Self> {
        let n = CHANNELS.fetch_add(1, Ordering::Relaxed);
        Self::in_dir(std::env::temp_dir().join(format!("jev-ask-{}-{n}-{:016x}", std::process::id(), unguessable())))
    }

    /// A channel in `dir`, made now as a new private folder (refused when anything is there
    /// already) and removed when the channel is dropped.
    pub fn in_dir(dir: PathBuf) -> std::io::Result<Self> {
        new_private_dir(&dir)?;
        Ok(Self { dir, seen: Mutex::default() })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The server as the agent starts it: this program, with [`FLAG`] and the folder.
    pub fn attachment(&self) -> Option<McpAttachment> {
        let exe = std::env::current_exe().ok()?;
        Some(McpAttachment { name: SERVER.to_string(), command: exe, args: vec![FLAG.to_string(), self.dir.to_string_lossy().into_owned()], config_path: self.dir.join("mcp.json"), quiet: None })
    }

    /// Questions the server wrote since the last poll, oldest first. Each comes once. A call
    /// with no question the card can show is answered at once, so the model hears why.
    pub fn poll(&self) -> Vec<QuestionRequest> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else { return Vec::new() };
        let mut found: Vec<(std::time::SystemTime, String, Value)> = Vec::new();
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(id) = name.strip_suffix(".json").filter(|id| id.starts_with("q-") && !name.ends_with(ANSWER_SUFFIX)) else { continue };
            if seen.contains(id) {
                continue;
            }
            let Some(args) = std::fs::read_to_string(entry.path()).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { continue };
            seen.insert(id.to_string());
            let when = entry.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH);
            found.push((when, id.to_string(), args));
        }
        drop(seen);
        found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        found.into_iter().map(|(_, id, args)| match request(id.clone(), &args) {
            Some(req) => req,
            None => {
                let req = QuestionRequest { id, questions: Vec::new(), input: kael_approval::infrastructure::tool_input_wire::tool_input_from_json(&args) };
                self.answer(&req, &[]);
                req
            }
        }).filter(|req| !req.questions.is_empty()).collect()
    }

    /// Hand the server the reply to `req`: what the model reads, and whether it is a refusal.
    pub fn answer(&self, req: &QuestionRequest, answers: &[Answer]) {
        let (text, is_error) = match question::reply(req, answers) {
            Reply::Answered(items) => {
                let lines: Vec<String> = items
                    .iter()
                    .map(|item| {
                        let mut parts = item.values.clone();
                        if let Some(t) = &item.text {
                            parts.push(t.clone());
                        }
                        format!("\"{}\" = \"{}\"", item.id, parts.join(", "))
                    })
                    .collect();
                (format!("The user answered: {}. Go on with these answers in mind.", lines.join(", ")), false)
            }
            Reply::Declined(why) => (why.to_string(), true),
            Reply::Cancelled => (question::CANCELLED.to_string(), true),
            Reply::Unavailable | Reply::PickYourself => (question::NOBODY_THERE.to_string(), true),
        };
        write_atomic(&self.dir, &format!("{}{ANSWER_SUFFIX}", req.id), &json!({"text": text, "isError": is_error}).to_string());
    }
}

impl Drop for AskChannel {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The tool call's arguments as the card's questions; `None` when there is none to show.
fn request(id: String, args: &Value) -> Option<QuestionRequest> {
    let questions: Vec<Question> = args["questions"]
        .as_array()?
        .iter()
        .enumerate()
        .map(|(idx, q)| {
            let text = q["question"].as_str().unwrap_or("").trim().to_string();
            let id = q["id"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| if !text.is_empty() { text.clone() } else { format!("q{idx}") });
            Question {
                id,
                header: q["header"].as_str().unwrap_or("").to_string(),
                text,
                options: q["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|o| {
                        let label = o["label"].as_str().filter(|l| !l.trim().is_empty())?.to_string();
                        let value = o["value"].as_str().filter(|v| !v.trim().is_empty()).map(str::to_string).unwrap_or_else(|| label.clone());
                        Some(QuestionOption {
                            value,
                            label,
                            description: o["description"].as_str().unwrap_or("").to_string(),
                        })
                    })
                    .collect(),
                multi_select: q["multiSelect"].as_bool().unwrap_or(false),
                allow_other: q["allowOther"].as_bool().unwrap_or(true),
            }
        })
        .collect();
    if questions.is_empty() || questions.iter().any(|q| q.text.is_empty()) {
        return None;
    }
    let input = kael_approval::infrastructure::tool_input_wire::tool_input_from_json(args);
    Some(QuestionRequest { id, questions, input })
}

/// A number another user can't predict: a hash keyed from the system's randomness.
fn unguessable() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default());
    hasher.finish()
}

/// Write `name` in `dir` whole and private (0600): a reader never sees half of it. Nothing is
/// written when `dir` is gone: the folder is never made again here.
fn write_atomic(dir: &Path, name: &str, text: &str) -> bool {
    let tmp = dir.join(format!(".{name}.tmp"));
    let _ = std::fs::remove_file(&tmp);
    let written = new_private_file(&tmp).and_then(|mut f| f.write_all(text.as_bytes()));
    if written.is_ok() && std::fs::rename(&tmp, dir.join(name)).is_ok() {
        return true;
    }
    let _ = std::fs::remove_file(&tmp);
    false
}

/// Protocol versions the server speaks, newest first.
const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// The tool as `tools/list` describes it. Shaped like Claude Code's `AskUserQuestion`, so the
/// same card shows it.
pub fn tool() -> Value {
    json!({
        "name": TOOL,
        "description": "Ask the user one to four multiple-choice questions and wait for the answers. Use it when you need a decision only the user can make, such as a choice between approaches, before going on. The user can also type their own answer instead of picking an option.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "questions": {
                    "type": "array",
                    "minItems": 1,
                    "maxItems": 4,
                    "items": {
                        "type": "object",
                        "properties": {
                            "question": {"type": "string", "description": "The full question, ending with a question mark."},
                            "header": {"type": "string", "description": "A short label for the question, 12 characters at most."},
                            "options": {
                                "type": "array",
                                "minItems": 2,
                                "maxItems": 4,
                                "items": {
                                    "type": "object",
                                    "properties": {
                                        "label": {"type": "string", "description": "The option, in one to five words."},
                                        "description": {"type": "string", "description": "What choosing it means."}
                                    },
                                    "required": ["label"]
                                }
                            },
                            "multiSelect": {"type": "boolean", "description": "Whether the user may pick more than one option."}
                        },
                        "required": ["question", "options"]
                    }
                }
            },
            "required": ["questions"]
        }
    })
}

/// Serve the agent on `input` / `output` until `input` ends. Each `ask_user` call waits for
/// its answer in `dir`, looking every `poll`.
pub fn serve(dir: &Path, input: impl BufRead, mut output: impl Write, poll: Duration) {
    let mut calls = 0u64;
    for line in input.lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let Some(reply) = handle(dir, &line, &mut calls, poll) else { continue };
        if writeln!(output, "{reply}").and_then(|()| output.flush()).is_err() {
            break;
        }
    }
}

/// One message in, at most one line out. A notification (no `id`) gets none.
fn handle(dir: &Path, line: &str, calls: &mut u64, poll: Duration) -> Option<String> {
    let Ok(msg) = serde_json::from_str::<Value>(line) else {
        return Some(rpc_error(&Value::Null, -32700, "parse error: not valid JSON"));
    };
    let id = msg.get("id").filter(|i| !i.is_null())?.clone();
    let method = msg["method"].as_str()?;
    let params = &msg["params"];
    Some(match method {
        "initialize" => {
            let requested = params["protocolVersion"].as_str();
            let version = PROTOCOL_VERSIONS.iter().find(|v| Some(**v) == requested).unwrap_or(&PROTOCOL_VERSIONS[0]);
            rpc_result(&id, json!({"protocolVersion": version, "capabilities": {"tools": {}}, "serverInfo": {"name": SERVER, "version": env!("CARGO_PKG_VERSION")}}))
        }
        "ping" => rpc_result(&id, json!({})),
        "tools/list" => rpc_result(&id, json!({"tools": [tool()]})),
        "tools/call" if params["name"] == TOOL => {
            *calls += 1;
            let name = format!("q-{}-{calls}", std::process::id());
            let args = if params["arguments"].is_object() { params["arguments"].clone() } else { json!({}) };
            let (text, is_error) = if write_atomic(dir, &format!("{name}.json"), &args.to_string()) { wait(dir, &name, poll) } else { (GONE.to_string(), true) };
            rpc_result(&id, json!({"content": [{"type": "text", "text": text}], "isError": is_error}))
        }
        "tools/call" => rpc_error(&id, -32602, &format!("unknown tool: {}", params["name"])),
        other => rpc_error(&id, -32601, &format!("method not found: {other}")),
    })
}

/// The reply to the call written as `name`, once it is there. The folder going away means the
/// turn is over: nobody will answer.
fn wait(dir: &Path, name: &str, poll: Duration) -> (String, bool) {
    let answer = dir.join(format!("{name}{ANSWER_SUFFIX}"));
    loop {
        if let Some(reply) = std::fs::read_to_string(&answer).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
            let _ = std::fs::remove_file(&answer);
            let _ = std::fs::remove_file(dir.join(format!("{name}.json")));
            return (reply["text"].as_str().unwrap_or(question::DECLINED).to_string(), reply["isError"].as_bool().unwrap_or(false));
        }
        if !dir.is_dir() {
            return (GONE.to_string(), true);
        }
        std::thread::sleep(poll);
    }
}

fn rpc_result(id: &Value, result: Value) -> String {
    json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string()
}

fn rpc_error(id: &Value, code: i64, message: &str) -> String {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}).to_string()
}

#[cfg(test)]
mod tests;
