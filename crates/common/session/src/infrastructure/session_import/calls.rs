//! What a tool call had to do with, by the tool's name: Kael knows those that name their file and
//! those that read none. Of any other one, a shell above all, it can't see which files it read.

use serde_json::Value;

use crate::domain::files_seen::{join, FilesSeen};

/// What these show is the file that they name, as each app calls them.
const OF_A_NAMED_FILE: &[&str] = &[
    "Read", "Edit", "MultiEdit", "Write", "NotebookEdit", "NotebookRead",
    "apply_patch", "view_image",
    "read_file", "search_replace", "edit", "write",
    "view_file", "view_code_item", "write_to_file", "replace_file_content", "multi_replace_file_content",
];
/// These show no text of a file in the project: a list of names, a page, a plan, a question.
const OF_NO_FILE: &[&str] = &[
    "Glob", "LS", "TodoWrite", "TaskCreate", "TaskUpdate", "TaskList", "TaskGet", "EnterPlanMode", "ExitPlanMode", "AskUserQuestion", "WebSearch", "WebFetch", "ToolSearch",
    "update_plan", "request_user_input", "web_search",
    "list_dir", "todo_write", "web_fetch", "search_tool",
    "find_by_name", "search_web", "read_url_content", "task_boundary", "notify_user",
];
/// What they call the path.
const PATHS: &[&str] = &["file_path", "filePath", "notebook_path", "path", "target_file", "TargetFile", "AbsolutePath", "File"];
/// What a call says of a part that the app left out.
const CUT: &str = "<truncated ";

/// Adds what a call of the tool `name` had to do with to `files`, when the app was in `folder`.
/// `false` when the tool names its file and this call does not have it.
pub(super) fn add(files: &mut FilesSeen, name: &str, input: &Value, folder: Option<&str>) -> bool {
    if OF_NO_FILE.contains(&name) {
        return true;
    }
    if !OF_A_NAMED_FILE.contains(&name) {
        files.cannot_see(if name.trim().is_empty() { "(a tool without a name)" } else { name });
        return true;
    }
    let paths = paths_in(input);
    paths.iter().for_each(|path| files.name(&join(folder.unwrap_or_default(), path)));
    !paths.is_empty()
}

/// The paths that the arguments of a call have. One that is cut short is none.
fn paths_in(input: &Value) -> Vec<String> {
    let text_of = |value: &Value| value.as_str().map(|text| without_address(&serde_json::from_str::<String>(text).unwrap_or_else(|_| text.to_string()))).filter(|text| !text.trim().is_empty() && !text.contains(CUT));
    let named = PATHS.iter().filter_map(|key| text_of(input.get(*key)?));
    let patches = ["input", "patch", "script"].iter().filter_map(|key| input.get(*key)?.as_str()).chain(input.as_str());
    named.chain(patches.flat_map(patched)).collect()
}

/// The files that a patch is of.
fn patched(patch: &str) -> Vec<String> {
    let marks = ["*** Update File: ", "*** Add File: ", "*** Delete File: ", "*** Move to: "];
    patch.lines().filter_map(|line| marks.iter().find_map(|mark| line.trim_start().strip_prefix(mark))).map(|path| path.trim().to_string()).collect()
}

/// `file:///p/a%20b` as the path it stands for.
pub(super) fn without_address(path: &str) -> String {
    let in_address = path.strip_prefix("file://").map(|path| path.strip_prefix("localhost").unwrap_or(path));
    in_address.map_or_else(|| path.to_string(), |path| percent_decoded(path).unwrap_or_else(|| path.to_string()))
}

pub(super) fn percent_decoded(name: &str) -> Option<String> {
    let mut out = Vec::with_capacity(name.len());
    let mut bytes = name.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let hex = [bytes.next()?, bytes.next()?];
        out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
    }
    String::from_utf8(out).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn seen(name: &str, input: Value) -> (Vec<String>, Option<String>, bool) {
        let mut files = FilesSeen::default();
        let is_known = add(&mut files, name, &input, None);
        (files.named().map(String::from).collect(), files.unseen_by().map(String::from), is_known)
    }

    #[test]
    fn a_tool_names_its_file_or_reads_none_or_can_have_read_any() {
        let patch = "*** Begin Patch\n*** Update File: secrets/a b.yml\n+x\n*** Add File: c.rs\n*** End Patch";
        for (name, input) in [("Read", json!({ "file_path": "secrets/a b.yml" })), ("view_file", json!({ "AbsolutePath": "\"secrets/a b.yml\"" })), ("view_file", json!({ "AbsolutePath": "file:///secrets/a%20b.yml" })), ("apply_patch", json!({ "input": patch })), ("apply_patch", json!(patch))] {
            let (named, unseen, is_known) = seen(name, input.clone());
            assert!(named.iter().any(|path| path.ends_with("secrets/a b.yml")) && unseen.is_none() && is_known, "{name} {input}: {named:?}");
        }
        assert_eq!(seen("TodoWrite", json!({ "todos": ["read secrets/a.yml"] })), (vec![], None, true));
        for name in ["Bash", "Grep", "Task", "mcp__fs__Read", "a_new_tool", "read"] {
            assert_eq!(seen(name, json!({ "file_path": "a.rs" })), (vec![], Some(name.to_string()), true));
        }
        assert!(seen("", json!({ "path": "a.rs" })).1.is_some());
        for input in [json!({}), json!({ "file_path": "" }), json!({ "file_path": 3 }), json!({ "file_path": "sec<truncated 12 bytes>" }), Value::Null] {
            assert!(!seen("Read", input.clone()).2, "{input}");
        }
    }

    #[test]
    fn an_address_is_the_path_it_was_made_of() {
        assert_eq!(percent_decoded("%2Fhome%2Fme%2Fmy%20app").as_deref(), Some("/home/me/my app"));
        assert_eq!(percent_decoded("caf%C3%A9").as_deref(), Some("café"));
        assert_eq!(percent_decoded("50%"), None);
        assert_eq!(without_address("file://localhost/a%20b"), "/a b");
        assert_eq!(without_address("a%20b"), "a%20b");
    }
}
