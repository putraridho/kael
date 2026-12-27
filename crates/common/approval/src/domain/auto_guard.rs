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

mod code;
mod command;
mod files;
mod lasting;
mod places;
mod programs;
mod script;
mod words;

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

/// Fields of a move that hold where the file is taken from.
const SOURCE_KEYS: &[&str] = &["source", "src", "from", "old_path", "path", "file_path"];

/// Fields that hold text: what a file will say, what somebody looks for, or a remark.
const TEXT_KEYS: &[&str] = &[
    "content", "contents", "new_string", "old_string", "new_str", "old_str", "replacement", "codecontent", "replacementcontent", "targetcontent", "new_source",
    "text", "body", "message", "prompt", "description", "pattern", "regex", "query", "title", "summary", "plan", "instruction", "glob", "subject", "activeform", "diff", "rawinput", "findings",
    "reason", "toolsummary", "toolaction",
];

/// Fields that hold a command, and the folder it runs in.
const COMMAND_KEYS: &[&str] = &["command", "commandline", "command_line", "cmd", "script"];
const FOLDER_KEYS: &[&str] = &["folder", "cwd", "workdir", "working_directory", "workingdirectory", "dir_path"];

/// Tools that only name what is there.
const LISTS: &[&str] = &["ls", "glob", "listdir", "listdirectory", "findbyname", "filesearch"];

/// Words in a tool's name that say it changes files.
const CHANGES: &[&str] = &["edit", "multiedit", "update", "append", "patch", "replace", "insert", "set"];
/// And those of one that writes all of a file anew.
const WRITES: &[&str] = &["write", "create", "save", "copy", "put"];
const MOVES: &[&str] = &["move", "rename"];
const DELETES: &[&str] = &["delete", "remove"];

/// Why auto mode skips this call; `None`: it runs. With several reasons it is the strongest, and
/// says all of them: a rule of the person's may only cover what can't be undone.
pub fn refuses(tool: &str, input: &ToolInput, blocked_path: Option<&str>, places: &Places) -> Option<Refusal> {
    let ground = Ground::new(places);
    let field = |keys: &[&str]| input.fields().filter(|(key, _)| keys.contains(&key.to_ascii_lowercase().as_str())).map(|(_, value)| value).collect::<Vec<_>>();
    let folder = field(FOLDER_KEYS).into_iter().filter_map(InputValue::as_str).find_map(|dir| ground.resolve(dir, &places.project)).unwrap_or_else(|| places.project.clone());
    let mut found = Vec::new();
    let mut is_command = false;
    for command in field(COMMAND_KEYS) {
        match command {
            InputValue::Text(command) if tool.eq_ignore_ascii_case("powershell") => found.extend(command::refusals_in_powershell(command, &folder, &ground)),
            InputValue::Text(command) => found.extend(command::refusals(command, &folder, &ground)),
            InputValue::List { items, .. } => {
                let words = items.iter().map(|item| json_text(item.raw())).collect();
                found.extend(command::refusals_of_words(words, &folder, &ground));
            }
            _ => continue,
        }
        is_command = true;
    }
    let on_a_server = input.str_field("owner").is_some() && input.str_field("repo").is_some();
    let only_a_command = is_command && !tool.starts_with("mcp__") && blocked_path.is_none() && field(PATH_KEYS).is_empty();
    if !only_a_command && !on_a_server {
        let what = match input.str_field("command") {
            Some("view") => Does::Read,
            _ => Does::of(tool),
        };
        for (key, value) in input.fields() {
            let key = key.to_ascii_lowercase();
            let of_the_command = COMMAND_KEYS.contains(&key.as_str()) || (is_command && FOLDER_KEYS.contains(&key.as_str()));
            if !of_the_command {
                let mut paths = Vec::new();
                collect(&key, value, &folder, &ground, &mut paths);
                let deleted = value.items().iter().filter(|item| item.str_field("kind") == Some("delete")).filter_map(|item| ground.resolve(item.str_field("path")?, &folder));
                found.extend(deleted.filter_map(|path| Does::Delete.refuses(&path, &ground)));
                let what = what.with(&key, value);
                found.extend(paths.iter().filter_map(|path| what.refuses(path, &ground)));
            }
        }
        found.extend(blocked_path.filter(|_| !is_command).and_then(|path| ground.resolve(path, &folder)).and_then(|path| what.refuses(&path, &ground)));
    }
    strongest(found)
}

/// One refusal for several: a secret counts before what runs later, and that before what can't be
/// undone. Its text gives the reasons one after the other.
fn strongest(found: Vec<Refusal>) -> Option<Refusal> {
    const MOST: usize = 4;
    let rank = |why: Why| match why {
        Why::Secret => 0,
        Why::RunsLater => 1,
        _ => 2,
    };
    let mut reasons: Vec<Refusal> = Vec::new();
    for refusal in found {
        if !reasons.iter().any(|known| known.what == refusal.what) {
            reasons.push(refusal);
        }
    }
    reasons.sort_by_key(|refusal| rank(refusal.why));
    let more = reasons.len().saturating_sub(MOST);
    reasons.truncate(MOST);
    let mut what = reasons.iter().map(|refusal| refusal.what.as_str()).collect::<Vec<_>>().join("; it ");
    if more > 0 {
        what.push_str(&format!("; and {more} more"));
    }
    let instead = if reasons.len() == 1 { reasons.first().and_then(|refusal| refusal.instead.clone()) } else { None };
    let why = reasons.first()?.why;
    Some(Refusal { why, what, instead })
}

/// What a tool other than a shell does with the files it is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Does {
    List,
    Read,
    /// Looks through all that is in a folder.
    Search,
    Change,
    Write,
    Move,
    /// Takes a file away from where it is.
    Take,
    Delete,
    Unknown,
}

impl Does {
    fn of(tool: &str) -> Self {
        let own = tool.rsplit("__").next().unwrap_or(tool);
        let own = own.strip_prefix("acp_").unwrap_or(own);
        let name: String = own.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
        let words = words_of(own);
        let any = |list: &[&str]| words.iter().any(|word| list.contains(&word.as_str())) || list.iter().any(|word| ["file", "files", "text", "directory", "dir", "folder"].iter().any(|of| name == format!("{word}{of}")));
        if LISTS.contains(&name.as_str()) || name.starts_with("list") {
            Does::List
        } else if words.iter().any(|word| matches!(word.as_str(), "grep" | "search")) && !any(CHANGES) && !any(WRITES) {
            Does::Search
        } else if looks(own) {
            Does::Read
        } else if any(DELETES) {
            Does::Delete
        } else if any(MOVES) {
            Does::Move
        } else if any(CHANGES) || tool.starts_with("codex_") {
            Does::Change
        } else if any(WRITES) {
            Does::Write
        } else {
            Does::Unknown
        }
    }

    /// The same for one field: a move takes its source away, and Codex may ask only to read.
    fn with(self, key: &str, value: &InputValue) -> Self {
        match (self, value) {
            (Does::Move, _) if SOURCE_KEYS.contains(&key) => Does::Take,
            (Does::Change, InputValue::Other(json)) if key == "permissions" && !json.contains("\"write\"") => Does::Read,
            _ => self,
        }
    }

    fn refuses(self, path: &Path, ground: &Ground<'_>) -> Option<Refusal> {
        let kind = ground.kind(path);
        match (self, kind) {
            (Does::List, _) => None,
            (Does::Change | Does::Write | Does::Move | Does::Take | Does::Delete, Some(Kind::Secret | Kind::RunsLater)) => Some(ground.changes(path)),
            (Does::Read | Does::Search | Does::Unknown, Some(Kind::Secret)) => Some(ground.shows(path)),
            (Does::Search, None) if ground.home().starts_with(path) && !ground.in_project(path) && !ground.in_project(ground.home()) => {
                Some(ground.shows(&ground.home().join(".ssh")).instead("Search in a folder of it."))
            }
            (Does::Write | Does::Move, None) => ground.replaces(path),
            (Does::Delete | Does::Take, None) => ground.deletes(path, true),
            _ => None,
        }
    }
}

/// `write_to_file`, `NotebookEdit`: the words of a tool's name, in lower case.
fn words_of(name: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut before = '_';
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() || (c.is_ascii_uppercase() && before.is_ascii_lowercase()) {
            words.push(String::new());
        }
        if let Some(word) = words.last_mut().filter(|_| c.is_ascii_alphanumeric()) {
            word.push(c.to_ascii_lowercase());
        }
        before = c;
    }
    words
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
        if text.len() > files::MAX_PATH {
            return None;
        }
        let text = if of_windows(text) { text.replace('\\', "/") } else { text.to_string() };
        let is_path = named || (!text.contains(char::is_whitespace) && text.starts_with(['/', '~', '.', '$']));
        ground.resolve(without_drive(&text), folder).filter(|_| is_path)
    };
    match value {
        InputValue::Text(text) => out.extend(path(text)),
        InputValue::Flag(_) => {}
        InputValue::Other(json) => out.extend(json_values(json).iter().filter(|(key, _)| !TEXT_KEYS.contains(&key.to_ascii_lowercase().as_str())).filter_map(|(_, text)| path(text))),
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

/// The text that `json`, a string in JSON, stands for; anything else as it is.
fn json_text(json: &str) -> String {
    let Some(inner) = json.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')) else { return json.to_string() };
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next() {
                Some('n') => '\n',
                Some('t') => '\t',
                Some('r') => '\r',
                Some('u') => u32::from_str_radix(&chars.by_ref().take(4).collect::<String>(), 16).ok().and_then(char::from_u32).unwrap_or('\u{fffd}'),
                Some(other) => other,
                None => break,
            },
            c => c,
        });
    }
    out
}

/// The texts in compact JSON, each with the name of the field it is in. Such a name counts too: Codex
/// lists its changes by the file.
fn json_values(json: &str) -> Vec<(String, String)> {
    let mut rest = json;
    let mut key = String::new();
    let mut out = Vec::new();
    for text in json_strings(json) {
        let is_key = rest.find(&format!("\"{text}\"")).is_some_and(|at| {
            rest = &rest[at + text.len() + 2..];
            rest.starts_with(':')
        });
        out.push((if is_key { String::new() } else { key.clone() }, text.clone()));
        if is_key {
            key = text;
        }
    }
    out
}

/// `C:\Users\u\x` or `.git\hooks\x`.
fn of_windows(path: &str) -> bool {
    path.contains('\\') && !path.contains('/')
}

/// `/Users/u/x` for `C:/Users/u/x` where the system itself has no drives, so that it isn't taken for
/// something in the project.
fn without_drive(path: &str) -> &str {
    let drive = path.len() > 2 && path.as_bytes()[0].is_ascii_alphabetic() && path[1..].starts_with(":/") && !Path::new(path).is_absolute();
    if drive { &path[2..] } else { path }
}

/// A command whose parts could not be followed: it may hide anything.
fn unreadable() -> Refusal {
    Refusal::new(Why::RunsLater, "hides what it runs in too many shells inside each other, or does too much at once").instead("Write the command out plainly, a part at a time.")
}
