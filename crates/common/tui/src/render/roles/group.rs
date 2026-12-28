//! A run of tool calls counted as one sentence.

use std::path::Path;

use super::shell::spread_to;
use super::tool::{display_tool, plural, step_line, verb_cell};
use crate::render::look::Look;
use crate::render::style::Style;

/// What a tool does, for counting a run of calls in words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    Edit,
    File,
    Search,
    Directory,
    Fetch,
    Command,
    Other,
}

pub fn tool_kind(tool: &str) -> ToolKind {
    match display_tool(tool).to_ascii_lowercase().as_str() {
        "edit" | "multiedit" | "write" | "notebookedit" | "apply_patch" | "replace" | "write_file" | "write_to_file" | "edit_file" | "replace_file_content" | "multi_replace_file_content" => ToolKind::Edit,
        "read" | "read_file" | "read_many_files" | "view" | "view_file" => ToolKind::File,
        "grep" | "glob" | "search" | "search_file_content" | "grep_search" | "find" | "find_by_name" | "websearch" | "web_search" | "google_web_search" | "search_web" => ToolKind::Search,
        "ls" | "list_directory" | "list_dir" | "list" => ToolKind::Directory,
        "webfetch" | "web_fetch" | "fetch" => ToolKind::Fetch,
        "bash" | "shell" | "exec" | "run_shell_command" | "run_command" | "exec_command" => ToolKind::Command,
        _ => ToolKind::Other,
    }
}

/// A run of tool calls between two things the model said, counted for one summary row.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolGroup {
    /// Files an edit changed or created, by name, in the order first seen; `true` = created.
    files: Vec<(String, bool)>,
    added: usize,
    removed: usize,
    edit_calls: usize,
    reads: usize,
    searches: usize,
    directories: usize,
    fetches: usize,
    commands: usize,
    others: usize,
    failed: usize,
}

impl ToolGroup {
    /// One call, by its tool's name (`Read`, `Bash`, `mcp__srv__tool`).
    pub fn call(&mut self, tool: &str) {
        self.count(tool_kind(tool));
    }

    /// One call, by what it does (a shell command that only reads counts as a file read).
    pub fn count(&mut self, kind: ToolKind) {
        match kind {
            ToolKind::Edit => self.edit_calls += 1,
            ToolKind::File => self.reads += 1,
            ToolKind::Search => self.searches += 1,
            ToolKind::Directory => self.directories += 1,
            ToolKind::Fetch => self.fetches += 1,
            ToolKind::Command => self.commands += 1,
            ToolKind::Other => self.others += 1,
        }
    }

    /// What an edit did to a file: lines taken out and put in. No lines taken out is a new file.
    pub fn edit(&mut self, path: &str, removed: usize, added: usize) {
        let name = Path::new(path).file_name().map_or_else(|| path.to_string(), |n| n.to_string_lossy().into_owned());
        if !self.files.iter().any(|(f, _)| *f == name) {
            self.files.push((name, removed == 0));
        }
        self.added += added;
        self.removed += removed;
    }

    pub fn failed(&mut self) {
        self.failed += 1;
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Whether a command was among the calls (the row then says how they exited).
    fn ran_commands(&self) -> bool {
        self.commands > 0
    }

    /// The run as phrases, each a verb and what it acted on: `read 9 files`, `searched 1`,
    /// `ran 1 command`. The first is said in the present (`read`, `edit`, `search`) because it
    /// heads the row in the verb column; the rest follow in the past.
    fn phrases(&self) -> Vec<(&'static str, &'static str, String)> {
        let mut out = Vec::new();
        if !self.files.is_empty() || self.edit_calls > 0 {
            let created = !self.files.is_empty() && self.files.iter().all(|(_, created)| *created);
            let what = match self.files.len() {
                0 => plural(self.edit_calls, "file", "files"),
                1 | 2 => self.files.iter().map(|(f, _)| f.as_str()).collect::<Vec<_>>().join(", "),
                n => plural(n, "file", "files"),
            };
            out.push(if created { ("create", "created", what) } else { ("edit", "edited", what) });
        }
        if self.reads > 0 {
            out.push(("read", "read", plural(self.reads, "file", "files")));
        }
        if self.directories > 0 {
            out.push(("list", "listed", plural(self.directories, "folder", "folders")));
        }
        if self.searches > 0 {
            out.push(("search", "searched", self.searches.to_string()));
        }
        if self.fetches > 0 {
            out.push(("fetch", "fetched", plural(self.fetches, "page", "pages")));
        }
        if self.commands > 0 {
            out.push(("run", "ran", plural(self.commands, "command", "commands")));
        }
        if self.others > 0 {
            out.push(("call", "called", plural(self.others, "tool", "tools")));
        }
        out
    }
}

/// The word the run's row uses for calls still running: `● reading 1`.
pub fn running_word(kind: ToolKind) -> &'static str {
    match kind {
        ToolKind::Edit => "editing",
        ToolKind::File => "reading",
        ToolKind::Search => "searching",
        ToolKind::Directory => "listing",
        ToolKind::Fetch => "fetching",
        ToolKind::Command => "running",
        ToolKind::Other => "calling",
    }
}

/// A run of tool calls as one step, the way it reads in a sentence:
/// `       → read   9 files · searched 1 · ran 1 command          ✓ all exit 0`. A faint
/// arrow, the leading verb in bold ink in the verb column, what it did in secondary ink, lines added in
/// green and taken out in rust. Flush right where a turn's rows end: `✓ all exit 0` (added)
/// once commands ran and none failed, `· 1 failed` (alert) when a call failed.
pub fn tool_group_row(group: &ToolGroup, style: Style, width: usize) -> String {
    tool_group_row_in(group, None, &Look::new(style), width)
}

/// [`tool_group_row`] while the run goes on: `running` names the calls not back yet (`●
/// reading 1`, faint, flush right) in place of how they exited.
pub fn tool_group_live_row(group: &ToolGroup, running: Option<(ToolKind, usize)>, style: Style, width: usize) -> String {
    tool_group_row_in(group, running, &Look::new(style), width)
}

pub(crate) fn tool_group_row_in(group: &ToolGroup, running: Option<(ToolKind, usize)>, lk: &Look, width: usize) -> String {
    let phrases = group.phrases();
    let Some(((verb, _, first), rest)) = phrases.split_first() else {
        let Some((kind, n)) = running.filter(|(_, n)| *n > 0) else {
            return String::new();
        };
        let verb = match kind {
            ToolKind::Edit => "edit",
            ToolKind::File => "read",
            ToolKind::Search => "search",
            ToolKind::Directory => "list",
            ToolKind::Fetch => "fetch",
            ToolKind::Command => "run",
            ToolKind::Other => "call",
        };
        let status = lk.faint(&format!("● {} {n}", running_word(kind)));
        let left = step_line(&lk.faint("→"), &lk.strong(verb), usize::MAX / 2);
        return step_line_fit(&spread_to(&left, &status, crate::render::width::clamp_width(width)), width);
    };
    let mut detail = vec![first.clone()];
    detail.extend(rest.iter().map(|(_, past, what)| format!("{past} {what}")));
    let mut body = format!("{}{}", lk.strong(verb), lk.secondary(&format!("{}{}", &verb_cell(verb)[verb.len()..], detail.join(" · "))));
    let mut counts = Vec::new();
    if group.added > 0 {
        counts.push(lk.added(&format!("+{}", group.added)));
    }
    if group.removed > 0 {
        counts.push(lk.alert(&format!("−{}", group.removed)));
    }
    if !counts.is_empty() {
        body.push_str("   ");
        body.push_str(&counts.join(" "));
    }
    let status = match running {
        Some((kind, n)) if n > 0 => lk.faint(&format!("● {} {n}", running_word(kind))),
        _ if group.failed > 0 => lk.alert(&format!("· {} failed", group.failed)),
        _ if group.ran_commands() => lk.added("✓ all exit 0"),
        _ => String::new(),
    };
    let left = step_line(&lk.faint("→"), &body, usize::MAX / 2);
    step_line_fit(&spread_to(&left, &status, crate::render::width::clamp_width(width)), width)
}

/// A built step row cut to the screen.
fn step_line_fit(row: &str, width: usize) -> String {
    crate::render::width::truncate_to_width(row.trim_end(), crate::render::width::clamp_width(width))
}
