//! What a run in auto mode does not do by itself: show a secret, change what runs commands later or
//! says what an AI may do, and do what cannot be undone. Everything else runs.
//!
//! It judges what a call *does*, not what it names: reading a settings folder, listing `~/.ssh`,
//! or a commit message that says `~/.bashrc` all pass. A command is read as the shell reads it
//! (quotes, braces, variables set in it, `cd`, nested shells), as far as that goes without running
//! it.
//!
//! This keeps an AI from doing harm by accident or because a text it read told it to. It is no
//! sandbox: a script the AI wrote, a program Kael does not know, or a command put together at run
//! time can do any of this unseen.

mod command;
mod lasting;
mod places;
mod script;

use std::path::{Path, PathBuf};

use crate::domain::auto_skip::{Refusal, Why};
use crate::domain::grantable::{json_strings, Places};
use crate::domain::plan_mode::looks;
use crate::domain::tool_input::{InputValue, ToolInput};

use places::{Kind, Ground};

/// Fields that hold a path, whatever it looks like.
const PATH_KEYS: &[&str] = &[
    "file_path", "notebook_path", "path", "paths", "file", "files", "filename", "dir", "directory", "root", "source", "src", "dest", "destination",
    "target", "old_path", "new_path", "from", "to", "targetfile", "absolutepath", "searchpath", "searchdirectory", "directorypath",
];

/// Fields that hold text: what a file will say, or what somebody looks for.
const TEXT_KEYS: &[&str] = &[
    "content", "contents", "new_string", "old_string", "new_str", "old_str", "replacement", "codecontent", "replacementcontent", "targetcontent", "new_source",
    "text", "body", "message", "prompt", "description", "pattern", "regex", "query", "title", "summary", "plan", "instruction", "glob",
];

/// Fields that hold the folder a command runs in.
const FOLDER_KEYS: [&str; 4] = ["folder", "cwd", "Cwd", "workdir"];

/// Tools that only name what is there.
const LISTS: &[&str] = &["ls", "glob", "listdir", "listdirectory", "findbyname", "filesearch"];

/// What a tool's name says of one that changes files.
const CHANGES: &[&str] = &["write", "edit", "create", "move", "rename", "delete", "remove", "update", "append", "patch", "replace", "save", "copy", "put"];

/// Why auto mode skips this call; `None`: it runs.
pub fn refuses(tool: &str, input: &ToolInput, blocked_path: Option<&str>, places: &Places) -> Option<Refusal> {
    let ground = Ground::new(places);
    let folder = FOLDER_KEYS.iter().find_map(|key| input.str_field(key)).and_then(|dir| ground.resolve(dir, &places.project)).unwrap_or_else(|| places.project.clone());
    let commands = ["command", "CommandLine"].iter().filter_map(|key| input.str_field(key));
    let mut is_command = false;
    for command in commands {
        is_command = true;
        if let Some(refusal) = command::refuses(command, &folder, &ground) {
            return Some(refusal);
        }
    }
    if is_command && !tool.starts_with("mcp__") {
        return None;
    }
    let what = Does::of(tool);
    let mut paths: Vec<PathBuf> = Vec::new();
    for (key, value) in input.fields() {
        if !matches!(key, "command" | "CommandLine") {
            collect(key, value, &folder, &ground, &mut paths);
        }
    }
    paths.extend(blocked_path.and_then(|path| ground.resolve(path, &folder)));
    paths.iter().find_map(|path| what.refuses(path, &ground))
}

/// What a tool other than a shell does with the files it is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Does {
    List,
    Read,
    Change,
    Delete,
    Unknown,
}

impl Does {
    fn of(tool: &str) -> Self {
        let own = tool.rsplit("__").next().unwrap_or(tool);
        let name: String = own.strip_prefix("acp_").unwrap_or(own).chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
        if LISTS.contains(&name.as_str()) || name.starts_with("list") {
            Does::List
        } else if looks(own) {
            Does::Read
        } else if name.contains("delete") || name.contains("remove") {
            Does::Delete
        } else if CHANGES.iter().any(|word| name.contains(word)) || tool.starts_with("codex_") {
            Does::Change
        } else {
            Does::Unknown
        }
    }

    fn refuses(self, path: &Path, ground: &Ground<'_>) -> Option<Refusal> {
        let kind = ground.kind(path);
        match (self, kind) {
            (Does::List, _) => None,
            (Does::Change | Does::Delete, Some(Kind::Secret | Kind::RunsLater)) => Some(ground.changes(path)),
            (Does::Read | Does::Unknown, Some(Kind::Secret)) => Some(ground.shows(path)),
            (Does::Delete, None) => ground.deletes(path, true),
            _ => None,
        }
    }
}

/// The paths in one field. A field that is not known to hold one counts when all of it looks like
/// one, so that no text is taken for a path.
fn collect(key: &str, value: &InputValue, folder: &Path, ground: &Ground<'_>, out: &mut Vec<PathBuf>) {
    let key = key.to_ascii_lowercase();
    if TEXT_KEYS.contains(&key.as_str()) {
        return;
    }
    let named = PATH_KEYS.contains(&key.as_str());
    let path = |text: &str| {
        let text = text.trim().trim_matches(['"', '\'']);
        let text = text.strip_prefix("file://").unwrap_or(text);
        let is_path = named || (!text.contains(char::is_whitespace) && text.starts_with(['/', '~', '.', '$']));
        ground.resolve(text, folder).filter(|_| is_path)
    };
    match value {
        InputValue::Text(text) => out.extend(path(text)),
        InputValue::Flag(_) => {}
        InputValue::Other(json) => out.extend(json_strings(json).iter().filter_map(|text| path(text))),
        InputValue::List { items, .. } => {
            for item in items {
                let mut fields = item.fields().peekable();
                if fields.peek().is_none() {
                    out.extend(path(item.raw()));
                }
                for (key, value) in fields {
                    collect(key, value, folder, ground, out);
                }
            }
        }
    }
}

/// A command whose parts could not be followed.
fn unreadable() -> Refusal {
    Refusal::new(Why::CannotUndo, "hides what it runs in too many shells inside each other").instead("Write the command out plainly.")
}
