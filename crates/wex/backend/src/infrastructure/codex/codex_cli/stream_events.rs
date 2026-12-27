//! Codex `item.*` events and the turn's usage, one match arm per item kind.

use serde_json::{json, Value};

use super::CodexBackend;
use crate::infrastructure::claude::claude_cli::tool_summary::tool_summary;
use crate::{Event, SubAgentKind, SubAgentStep, Usage};

impl CodexBackend {
    /// Messages are remembered (the last one is the answer) and shown; file changes
    /// are shown. `error` items are warnings such as "model metadata not found" and
    /// do not stop the turn, so they are ignored.
    pub(super) fn completed_events(&self, item: &Value) -> Vec<Event> {
        match item["type"].as_str() {
            Some("agent_message") => {
                let text = item["text"].as_str().unwrap_or("").trim();
                if text.is_empty() {
                    return vec![];
                }
                self.state().answer = text.to_string();
                let mut events = vec![Event::Text(text.to_string())];
                if let Some(swap) = super::controller_swap::parse_model_swap(text) {
                    events.push(Event::ModelSwap(crate::ModelSwap { served: swap.served, requested: swap.requested }));
                }
                events
            }
            Some("file_change") => file_change_events(item),
            Some("reasoning") => item["thoughts"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|t| Event::Thinking(t.to_string())).collect(),
            Some("command_execution") => {
                let exit = item["exit_code"].as_i64().and_then(|c| i32::try_from(c).ok());
                let ok = exit.is_none_or(|c| c == 0) && item["status"] != "failed";
                let text = item["aggregated_output"].as_str().unwrap_or("").to_string();
                let hint = if ok { None } else { self.sandbox_hint(&text) }
                    .filter(|_| !std::mem::replace(&mut self.state().sandbox_hinted, true))
                    .map(|h| Event::Hint(h.into()));
                std::iter::once(Event::ToolResult { ok, text, exit }).chain(hint).collect()
            }
            Some("mcp_tool_call" | "tool_call" | "custom_tool_call") => {
                let ok = item["status"] != "failed" && item["error"].is_null();
                let said = item["result"].as_str().or(item["output"].as_str()).unwrap_or("");
                let error = item["error"]["message"].as_str().or(item["error"].as_str()).filter(|_| !ok);
                let text = match error {
                    Some(error) if said.is_empty() => error.to_string(),
                    Some(error) => format!("{error}\n{said}"),
                    None => said.to_string(),
                };
                vec![Event::ToolResult { ok, text, exit: None }]
            }
            Some("web_search") => {
                let ok = item["status"] != "failed";
                let text = web_search_text(item);
                vec![Event::ToolResult { ok, text, exit: None }]
            }
            Some("spawn_agent" | "subagent") => {
                let ok = item["status"] != "failed";
                let text = item["result"].as_str().or(item["output"].as_str()).unwrap_or("").to_string();
                vec![Event::ToolResult { ok, text, exit: None }]
            }
            Some("collab_agent_tool_call") => collab_agent_completed(item),
            Some("context_compaction") => vec![compaction_hint()],
            _ => vec![],
        }
    }
}

impl CodexBackend {
    /// The hint for a failed command whose output looks like a sandbox wall this backend
    /// keeps closed: the network, or the git folder.
    fn sandbox_hint(&self, output: &str) -> Option<&'static str> {
        if !self.network && blocked_by_sandbox(output) {
            Some(SANDBOX_HINT)
        } else if !self.git_write && git_folder_blocked(output) {
            Some(GIT_WRITE_HINT)
        } else {
            None
        }
    }
}

/// Said once per turn when a command seems to have hit the Codex sandbox's network wall.
const SANDBOX_HINT: &str = "codex's sandbox blocks the network and local ports, so this command may have failed because of it; set CODEX_NETWORK=on in ~/.kael.env to allow them, or use another model for this";

/// Said once per turn when a command seems to have hit Codex's read-only `.git`.
const GIT_WRITE_HINT: &str = "codex's sandbox keeps the git folder read-only, so git add and git commit fail; set CODEX_GIT_WRITE=on in ~/.kael.env to allow them (this also lets codex change git hooks, which run outside the sandbox), or use another model for this";

/// Whether a failed command's output looks like Codex refusing a write to the git folder
/// (seen as `fatal: Unable to create '.../.git/index.lock': Read-only file system`).
fn git_folder_blocked(output: &str) -> bool {
    let lower = output.to_lowercase();
    lower.contains("read-only file system") && (lower.contains(".git/") || lower.contains("index.lock"))
}

/// Whether a failed command's output looks like the sandbox refusing the network or a local
/// port (seen as `listen EPERM: operation not permitted 127.0.0.1` from vitest on
/// 2026-11-23). A guess from the wording, so the hint says "may".
fn blocked_by_sandbox(output: &str) -> bool {
    let lower = output.to_lowercase();
    let denied = lower.contains("eperm") || lower.contains("operation not permitted");
    let network = ["listen", "bind", "connect", "127.0.0.1", "localhost", "socket"].iter().any(|w| lower.contains(w));
    (denied && network) || lower.contains("could not resolve host") || lower.contains("network is unreachable")
}

/// `/usr/bin/bash -lc 'cat a.txt'` is noise; the user wants `cat a.txt`. Codex quotes the script as
/// a shell would, and changes the kind of quotes in the middle of one that has several. A line that
/// can't be taken apart stays whole, so that what is judged is still the shell and its script.
pub(super) fn shell_script(command: &str) -> String {
    let Some((_, script)) = command.split_once(" -lc ").filter(|(shell, _)| is_a_shell(shell)) else { return command.to_string() };
    match shlex::split(script) {
        Some(words) if words.len() == 1 => words.concat(),
        Some(_) if !script.contains(['\'', '"', '\\']) => script.to_string(),
        _ => command.to_string(),
    }
}

fn is_a_shell(word: &str) -> bool {
    matches!(word.rsplit('/').next(), Some("sh" | "bash" | "zsh" | "dash" | "ksh"))
}

pub(super) fn count(v: &Value, key: &str) -> u64 {
    v[key].as_u64().unwrap_or(0)
}

/// Codex's `input_tokens` already includes the cached share, which is the scale
/// [`Usage`] wants. It sums every request of the turn; only `last_request`
/// (the final request alone, from the rollout) measures context occupancy.
pub(super) fn usage_of(u: &Value, last_request: Option<u64>, window: Option<u32>) -> Usage {
    Usage {
        input_tokens: count(u, "input_tokens"),
        cached_input_tokens: count(u, "cached_input_tokens"),
        output_tokens: count(u, "output_tokens"),
        context_tokens: last_request,
        measurement: crate::infrastructure::usage_measurement::measurement_of(u),
        window_tokens: window,
        ..Usage::default()
    }
}

/// Hint emitted when Codex compacts the thread context.
pub(super) fn compaction_hint() -> Event {
    Event::Hint("Codex compacted this conversation; later turns send its summary instead".into())
}

fn web_search_text(item: &Value) -> String {
    fn non_empty(v: &Value) -> Option<&str> {
        v.as_str().filter(|s| !s.is_empty())
    }
    if let Some(result) = non_empty(&item["result"]) {
        return result.to_string();
    } else if !item["result"].is_null() && !item["result"].is_string() {
        return item["result"].to_string();
    }
    let action = &item["action"];
    if let Some(s) = non_empty(action) {
        return s.to_string();
    }
    if action.is_null() || action.is_string() {
        return String::new();
    }
    if let Some(queries) = action["queries"].as_array() {
        let joined: Vec<&str> = queries.iter().filter_map(non_empty).collect();
        if !joined.is_empty() {
            return joined.join(", ");
        }
    }
    if let (Some(url), Some(pattern)) = (non_empty(&action["url"]), non_empty(&action["pattern"])) {
        return format!("{pattern} in {url}");
    }
    if let Some(text) = non_empty(&action["url"]).or_else(|| non_empty(&action["query"])).or_else(|| non_empty(&action["type"])) {
        return text.to_string();
    }
    action.to_string()
}

fn parse_unified_diff(diff: &str) -> Option<(Vec<String>, Vec<String>)> {
    let mut removed = Vec::new();
    let mut added = Vec::new();
    let mut in_hunk = false;
    for line in diff.lines() {
        if line.starts_with("@@") {
            in_hunk = true;
            continue;
        }
        if !in_hunk && (line.starts_with("--- ") || line.starts_with("+++ ") || line.starts_with("diff ") || line.starts_with("index ")) {
            continue;
        }
        if let Some(rest) = line.strip_prefix('-') {
            removed.push(rest.to_string());
        } else if let Some(rest) = line.strip_prefix('+') {
            added.push(rest.to_string());
        }
    }
    (!removed.is_empty() || !added.is_empty()).then_some((removed, added))
}

/// One `edit <path>` per changed file, each with its diff (if non-empty) and result, which the
/// screens give to the call. A failed patch changed nothing, so it is not reported as an edit.
pub(super) fn file_change_events(item: &Value) -> Vec<Event> {
    if item["status"] == "failed" {
        return vec![];
    }
    let changes = item["changes"].as_array().into_iter().flatten();
    changes
        .filter_map(|c| {
            let path = c["path"].as_str()?;
            let mut events = vec![Event::Tool(tool_summary("edit", &json!({"path": path})))];
            if let Some((removed, added)) = c["diff"].as_str().and_then(parse_unified_diff) {
                events.push(Event::Edit { path: path.to_string(), removed, added });
            }
            events.push(Event::ToolResult { ok: true, text: String::new(), exit: None });
            Some(events)
        })
        .flatten()
        .collect()
}

/// Commands are announced when they start, so the user sees what is running.
pub(super) fn started_events(item: &Value) -> Vec<Event> {
    match item["type"].as_str() {
        Some("command_execution") => {
            let script = shell_script(item["command"].as_str().unwrap_or(""));
            vec![Event::Tool(tool_summary("shell", &json!({"command": script})))]
        }
        Some("mcp_tool_call" | "tool_call" | "custom_tool_call") => {
            let name = item["tool"].as_str().or(item["name"].as_str()).unwrap_or("tool");
            let input = if item.get("arguments").is_some() { &item["arguments"] } else { &item["input"] };
            vec![Event::Tool(tool_summary(name, input))]
        }
        Some("web_search") => {
            let q = item["query"].as_str().unwrap_or("");
            vec![Event::Tool(format!("web_search {q}"))]
        }
        Some("spawn_agent" | "subagent") => {
            let desc = item["description"].as_str().or(item["prompt"].as_str()).unwrap_or("");
            vec![Event::Tool(format!("spawn_agent {desc}"))]
        }
        Some("collab_agent_tool_call") => collab_agent_started(item),
        _ => vec![],
    }
}

/// Everything about one known agent this item's `agentsStates` entry says, built the same way
/// whichever call (`spawnAgent`, `wait`, `closeAgent`, ...) reported it: one row per agent,
/// not per call, is for the UI to decide (it tells calls on the same agent apart by
/// `agent_id`, carried on every one of them).
fn collab_agent_step(item: &Value, agent: &Value, id: &str) -> SubAgentStep {
    let kind = match agent["agent_status"].as_str() {
        Some("completed") => SubAgentKind::Done { message: agent["agent_message"].as_str().unwrap_or("").to_string() },
        Some("interrupted" | "errored" | "shutdown" | "notFound") => {
            SubAgentKind::Stopped { message: agent["agent_message"].as_str().map(String::from) }
        }
        Some("pendingInit") => SubAgentKind::Spawned,
        _ if item["status"] == "failed" => SubAgentKind::Stopped { message: agent["agent_message"].as_str().map(String::from) },
        _ => SubAgentKind::Running,
    };
    SubAgentStep {
        agent_id: id.to_string(),
        nickname: agent["nickname"].as_str().map(String::from),
        model: item["model"].as_str().filter(|m| !m.is_empty()).map(String::from),
        prompt: item["prompt"].as_str().map(String::from),
        kind,
    }
}

fn collab_agent_steps(item: &Value, started: bool) -> Vec<Event> {
    item["agents"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|agent| {
            let id = agent["agent_id"].as_str()?;
            let mut step = collab_agent_step(item, agent, id);
            if started {
                step.kind = SubAgentKind::Running;
            }
            Some(Event::SubAgent(step))
        })
        .collect()
}

/// A call's `item/started`: only `wait` and `closeAgent` already know their agents, shown as
/// still running until the matching `item/completed` says otherwise.
fn collab_agent_started(item: &Value) -> Vec<Event> {
    collab_agent_steps(item, true)
}

/// A call's `item/completed`: `spawnAgent`'s is the first point its agent id, model and
/// prompt are known at all (its own `item/started` names no agent yet); every call's
/// completion carries each agent's latest known state.
fn collab_agent_completed(item: &Value) -> Vec<Event> {
    collab_agent_steps(item, false)
}
