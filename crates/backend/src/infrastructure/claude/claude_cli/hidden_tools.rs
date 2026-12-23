//! Calls that get no tool row: a quiet tool's (see [`crate::McpAttachment::quiet`]), and the
//! built-in tools that only say what the plan is: `TodoWrite`, and `ExitPlanMode`, whose plan
//! comes with its permission request and is first written to a file of Claude Code's own.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use kael_shared::application::host::Host;
use kael_shared::infrastructure::system_host::SystemHost;
use serde_json::Value;

use crate::{Event, McpAttachment, Todo, TodoState};

/// The hidden calls that have not returned yet, by id, each with the quiet server it asked.
#[derive(Debug, Default)]
pub(super) struct HiddenCalls(Mutex<HashMap<String, Option<String>>>);

impl HiddenCalls {
    /// Takes the hidden calls and their results out of `line`, a stream-json message, and
    /// returns what they say.
    pub(super) fn take_out(&self, line: &mut Value, servers: &[McpAttachment]) -> Vec<Event> {
        if !matches!(line["type"].as_str(), Some("assistant" | "user")) {
            return Vec::new();
        }
        let Some(blocks) = line["message"]["content"].as_array_mut() else { return Vec::new() };
        let mut said = Vec::new();
        blocks.retain(|block| {
            let events = match block["type"].as_str() {
                Some("tool_use") => self.called(block, servers),
                Some("tool_result") => self.returned(block),
                _ => None,
            };
            let keep = events.is_none();
            said.extend(events.into_iter().flatten());
            keep
        });
        said
    }

    fn called(&self, block: &Value, servers: &[McpAttachment]) -> Option<Vec<Event>> {
        let (name, input) = (block["name"].as_str()?, &block["input"]);
        let quiet = servers.iter().find(|s| s.quiet_tool().as_deref() == Some(name));
        let events = match name {
            "ExitPlanMode" => Vec::new(),
            "Write" | "Edit" if input["file_path"].as_str().is_some_and(is_own_plan_file) => Vec::new(),
            "TodoWrite" => vec![Event::Todos(todos(&input["todos"]))],
            _ => {
                quiet?;
                Vec::new()
            }
        };
        self.calls().insert(block["id"].as_str().unwrap_or_default().to_string(), quiet.map(|s| s.name.clone()));
        Some(events)
    }

    fn returned(&self, block: &Value) -> Option<Vec<Event>> {
        let server = self.calls().remove(block["tool_use_id"].as_str()?)?;
        Some(server.map(|server| Event::Quiet { server }).into_iter().collect())
    }

    fn calls(&self) -> std::sync::MutexGuard<'_, HashMap<String, Option<String>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Whether `file` is one Claude Code writes its plan to: a Markdown file right in the `plans`
/// folder of its own configuration, not one of the project's.
fn is_own_plan_file(file: &str) -> bool {
    let config = SystemHost.env("CLAUDE_CONFIG_DIR").map(PathBuf::from).or_else(|| SystemHost.home().map(|home| Path::new(&home).join(".claude")));
    let file = Path::new(file);
    config.is_some_and(|config| file.parent() == Some(&config.join("plans"))) && file.extension().is_some_and(|e| e == "md")
}

fn todos(list: &Value) -> Vec<Todo> {
    let entry = |item: &Value| {
        let state = match item["status"].as_str() {
            Some("completed") => TodoState::Done,
            Some("in_progress") => TodoState::Doing,
            _ => TodoState::Open,
        };
        Some(Todo { text: item["content"].as_str()?.to_string(), state })
    };
    list.as_array().into_iter().flatten().filter_map(entry).collect()
}
