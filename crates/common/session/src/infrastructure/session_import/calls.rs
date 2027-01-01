//! Which files a tool call had to do with, by what it was called with. The apps name the same
//! things differently: `command`, `cmd`, `CommandLine`.

use serde_json::Value;

use crate::domain::files_seen::{join, FilesSeen, Ran};

const FOLDERS: &[&str] = &["workdir", "cwd", "Cwd", "working_directory", "WorkingDirectory"];
const COMMANDS: &[&str] = &["command", "cmd", "CommandLine"];
/// What a tool gets that is a path from its start to its end, also with spaces in it.
const PATHS: &[&str] = &[
    "file_path", "filePath", "notebook_path", "path", "Path", "paths", "target_file", "TargetFile", "AbsolutePath", "DirectoryPath", "SearchPath", "SearchDirectory", "target_directory", "directory",
    "dir_path",
];
/// What a tool writes, or looks for, or says about itself: no file is read by it.
const WRITTEN: &[&str] = &[
    "content", "contents", "Content", "CodeContent", "file_text", "old_string", "new_string", "old_str", "new_str", "new_source", "ReplacementContent", "TargetContent", "pattern", "Pattern", "Query", "query", "regex",
    "description", "Description", "explanation", "Instruction", "Summary", "summary", "TaskSummary", "TaskName", "TaskStatus", "Message", "message", "Prompt", "prompt", "Task", "task", "toolSummary", "toolAction", "title",
];
/// A script of Codex's `exec` tool.
pub(super) const SCRIPT: &str = "script";

const PATCH: &str = "*** Begin Patch";

/// Adds what a call with `input` had to do with to `files`, when the app was in one of `folders`
/// (none stands for the project). Gives back where it ran and what it left open.
pub(super) fn add(files: &mut FilesSeen, input: &Value, folders: &[String]) -> Ran {
    let mut ran = Ran::default();
    add_to(files, "", input, folders, &mut ran);
    if ran.folders.is_empty() {
        ran.folders = folders.to_vec();
    }
    ran
}

/// Whether the call asks a command that still runs for more.
pub(super) fn goes_on_with_one(input: &Value) -> bool {
    input.get("arguments").unwrap_or(input).get("session_id").is_some()
}

fn went_on(ran: &mut Ran, command: Ran) {
    ran.folders.extend(command.folders);
    ran.open.extend(command.open);
}

fn add_to(files: &mut FilesSeen, key: &str, input: &Value, folders: &[String], ran: &mut Ran) {
    match input {
        Value::String(text) => match serde_json::from_str::<String>(text) {
            Ok(text) => add_text(files, key, &text, folders, ran),
            Err(_) => match Some(text).filter(|text| text.trim_start().starts_with('{') && !COMMANDS.contains(&key) && !WRITTEN.contains(&key)).and_then(|text| serde_json::from_str::<Value>(text).ok()) {
                Some(all) => add_to(files, key, &all, folders, ran),
                None => add_text(files, key, text, folders, ran),
            },
        },
        Value::Array(argv) if COMMANDS.contains(&key) => {
            let words: Vec<&str> = argv.iter().filter_map(Value::as_str).collect();
            let line = match &words[..] {
                [_, option, script] if option.starts_with('-') && option.ends_with('c') => script.to_string(),
                words => words.iter().map(|word| format!("'{}'", word.replace('\'', "'\\''"))).collect::<Vec<_>>().join(" "),
            };
            add_text(files, key, &line, folders, ran);
        }
        Value::Array(all) => all.iter().for_each(|one| add_to(files, key, one, folders, ran)),
        Value::Object(all) => {
            let said = FOLDERS.iter().filter_map(|key| all.get(*key)?.as_str()).map(|folder| serde_json::from_str::<String>(folder).unwrap_or_else(|_| folder.to_string())).find(|folder| !folder.is_empty());
            let within: Vec<String> = match &said {
                Some(folder) if folders.is_empty() => vec![folder.clone()],
                Some(folder) => folders.iter().map(|from| join(from, folder)).collect(),
                None => folders.to_vec(),
            };
            if said.is_some() {
                ran.folders.extend(within.iter().cloned());
            }
            all.iter().for_each(|(key, one)| add_to(files, key, one, &within, ran));
        }
        _ => {}
    }
}

fn add_text(files: &mut FilesSeen, key: &str, text: &str, folders: &[String], ran: &mut Ran) {
    match key {
        key if COMMANDS.contains(&key) => went_on(ran, files.command(text, folders)),
        key if PATHS.contains(&key) || FOLDERS.contains(&key) => files.path(text, folders),
        _ if text.contains(PATCH) => add_patch(files, text, folders),
        key if WRITTEN.contains(&key) => files.content(text),
        SCRIPT => {
            files.text(text);
            add_script(files, text, folders, ran);
        }
        _ => files.value(key, text),
    }
}

/// The files of a patch, and of its text what may be a path. Inside a script its line ends are
/// written out.
fn add_patch(files: &mut FilesSeen, patch: &str, folders: &[String]) {
    let patch = if patch.contains("*** Begin Patch\\n") { patch.replace("\\n", "\n") } else { patch.to_string() };
    for line in patch.lines() {
        let path = ["*** Update File: ", "*** Add File: ", "*** Delete File: ", "*** Move to: "].iter().find_map(|mark| line.trim_start().strip_prefix(mark));
        match path {
            Some(path) => files.path(path.trim_end_matches(['"', '`', '\'', ')', ';']), folders),
            None => files.content(line.strip_prefix(['+', '-', ' ']).unwrap_or(line)),
        }
    }
}

/// The commands that a script runs: `await tools.exec_command({cmd:"ls", workdir:"src"})`. One
/// that the script puts together itself can be any.
fn add_script(files: &mut FilesSeen, script: &str, folders: &[String], ran: &mut Ran) {
    let within: Vec<String> = values_of(script, "workdir").into_iter().flatten().collect();
    let within = if within.is_empty() { folders.to_vec() } else { folders.iter().cloned().chain(within).chain([String::new()]).collect() };
    for command in values_of(script, "cmd") {
        match command {
            Some(command) => went_on(ran, files.command(&command, &within)),
            None => ran.open.push(files.open_command(script)),
        }
    }
}

/// What `script` gives for `name` each time, `None` where that is no plain text.
fn values_of(script: &str, name: &str) -> Vec<Option<String>> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let mut found = Vec::new();
    for (at, _) in script.match_indices(name) {
        let after = script[at + name.len()..].trim_start_matches(['"', '\'']).trim_start();
        if script[..at].ends_with(is_word) || script[at + name.len()..].starts_with(is_word) {
            continue;
        }
        if let Some(value) = after.strip_prefix(':') {
            found.push(plain_text(value.trim_start()));
        } else if after.starts_with(['}', ',']) && script[..at].trim_end().ends_with(['{', ',']) {
            found.push(None);
        }
    }
    found
}

/// The text that `value` begins with, when nothing is added to it.
fn plain_text(value: &str) -> Option<String> {
    let quote = value.chars().next().filter(|c| matches!(c, '"' | '\'' | '`'))?;
    let mut text = String::new();
    let mut chars = value[1..].chars();
    loop {
        match chars.next()? {
            '\\' => match chars.next()? {
                'n' => text.push('\n'),
                't' => text.push('\t'),
                '\n' => {}
                c => text.push(c),
            },
            c if c == quote => break,
            '$' if quote == '`' && chars.as_str().starts_with('{') => return None,
            c => text.push(c),
        }
    }
    chars.as_str().trim_start().starts_with([',', '}']).then_some(text)
}

/// Whether a call has another agent do the work, of which the chat itself has only the answer.
pub(super) fn starts_an_agent(name: &str, input: &Value) -> bool {
    let name = name.to_ascii_lowercase();
    let only_looks_after = ["wait", "close", "list", "send", "manage", "command_or", "get_", "kill"].iter().any(|word| name.contains(word));
    let starts = name == "task" || (name.contains("agent") && !only_looks_after);
    starts || ["subagent_type", "agent_type", "subagentType"].iter().any(|key| input.get(key).is_some())
}
