//! The allow rule that would stop Claude Code asking again, for each kind of tool call.

use std::path::{Component, Path, PathBuf};

use crate::domain::bash_rule::{bash_rule, bash_rules};
use crate::domain::grantable::{grantable_file, grantable_folder, Places};
use crate::domain::refusal::Refusal;
use crate::domain::tool_input::ToolInput;
use crate::domain::visible_text::is_invisible;


/// How git's message starts when it fails for a passing reason that is not the repository's doing.
/// Only its start says so: further on it can name a folder, and the repository chose that name.
const PASSING_GIT_FAILURES: [&str; 2] = ["fatal: Unable to create '", "fatal: cannot change to '"];

/// How it starts when someone else owns the repository.
const NOT_THEIR_REPOSITORY: [&str; 2] = ["fatal: detected dubious ownership", "fatal: unsafe repository"];

/// Where the project's `.claude/settings.local.json` stands, from git's list of what is
/// committed under `.claude`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalSettingsOrigin {
    /// Committed to the repository: not the person's.
    Tracked,
    /// In a repository that someone else owns, as far as git knows: not the person's.
    OthersRepository,
    /// Git failed in another way the repository could cause (a damaged index): not the person's
    /// for now.
    Unsure,
    /// In a repository and not committed (or git failed for a passing reason: a locked index,
    /// a missing folder): the person's own, since git would show a file that came with a clone. Not
    /// what was there before Kael's first look: a download can bring the repository too.
    Untracked,
    /// Not in a git repository (a zip or tarball, a template): nothing says who put the file
    /// there.
    NoRepository,
    /// There is no git to ask, which says no more.
    NoGit,
}

/// The [`LocalSettingsOrigin`] from git's exit code when it listed what is committed, whether
/// that `brings` the file, and what git said.
pub fn local_settings_origin(code: Option<i32>, brings: bool, stderr: &str) -> LocalSettingsOrigin {
    match code {
        Some(0) if brings => LocalSettingsOrigin::Tracked,
        Some(0) => LocalSettingsOrigin::Untracked,
        _ if stderr.starts_with("fatal: not a git repository") => LocalSettingsOrigin::NoRepository,
        _ if PASSING_GIT_FAILURES.iter().any(|start| stderr.starts_with(start)) => LocalSettingsOrigin::Untracked,
        _ if NOT_THEIR_REPOSITORY.iter().any(|start| stderr.starts_with(start)) => LocalSettingsOrigin::OthersRepository,
        _ => LocalSettingsOrigin::Unsure,
    }
}

/// Whether the local settings may be passed to Claude Code and read for remembered rules.
/// Outside a repository a shipped file would look just like the person's own, so there the
/// file counts only once they said yes in Kael to something in it (`has_a_yes`, asked only then),
/// and then no further than that yes goes.
pub fn local_settings_trusted(origin: LocalSettingsOrigin, has_a_yes: impl FnOnce() -> bool) -> bool {
    match origin {
        LocalSettingsOrigin::Tracked | LocalSettingsOrigin::OthersRepository | LocalSettingsOrigin::Unsure => false,
        LocalSettingsOrigin::Untracked => true,
        LocalSettingsOrigin::NoRepository | LocalSettingsOrigin::NoGit => has_a_yes(),
    }
}

/// Claude Code's spelling of an absolute path in a rule: `//` and the path. On Windows
/// Claude Code matches paths in their POSIX form (`C:\Users\a` is `/c/Users/a`), so the rule
/// for it is `//c/Users/a`.
pub(super) fn abs_path_rule(path: &Path) -> String {
    format!("/{}", posix_form(path))
}

/// `path` as Claude Code compares it: unchanged on Unix; on Windows the drive as a lower-case
/// first folder and `/` between names.
fn posix_form(path: &Path) -> String {
    if !cfg!(windows) {
        return path.display().to_string();
    }
    let mut out = String::new();
    for part in path.components() {
        match part {
            Component::Prefix(p) => match p.kind() {
                std::path::Prefix::Disk(d) | std::path::Prefix::VerbatimDisk(d) => out.push_str(&format!("/{}", (d as char).to_ascii_lowercase())),
                _ => out.push_str(&p.as_os_str().to_string_lossy().replace('\\', "/")),
            },
            Component::RootDir => {}
            other => {
                out.push('/');
                out.push_str(&other.as_os_str().to_string_lossy());
            }
        }
    }
    if out.is_empty() {
        out.push('/');
    }
    out
}

/// What a person asks to allow from a form (Flashboard's "New rule"), not from a tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleRequest {
    /// A shell command: with any arguments after it (`Bash(npm test:*)`) or exactly it.
    Command { command: String, any_args: bool },
    /// Edits anywhere inside an absolute folder (`Edit(//home/a/src/**)`).
    EditsIn(String),
    /// Reading anywhere inside an absolute folder (`Read(//home/a/notes/**)`).
    ReadsIn(String),
    /// A rule as typed, in Claude Code's syntax.
    Typed(String),
}

/// The allow rule for `request`, checked with [`validate_rule`](super::permission_rule::validate_rule).
/// A folder must be absolute and literal; a command one line without parentheses.
pub fn compose_rule(request: &RuleRequest) -> Result<String, String> {
    let rule = match request {
        RuleRequest::Command { command, any_args } => {
            let command = command.split_whitespace().collect::<Vec<_>>().join(" ");
            if command.is_empty() || command.contains(['(', ')']) {
                return Err("type a command, without parentheses".into());
            }
            if *any_args { format!("Bash({command}:*)") } else { format!("Bash({command})") }
        }
        RuleRequest::EditsIn(folder) | RuleRequest::ReadsIn(folder) => {
            let tool = if matches!(request, RuleRequest::EditsIn(_)) { "Edit" } else { "Read" };
            let path = literal_path(folder.trim()).map_err(|_| format!("`{folder}` is not a plain folder path"))?;
            if !path.has_root() {
                return Err(format!("`{folder}` is not an absolute folder"));
            }
            let base = abs_path_rule(path);
            format!("{tool}({}/**)", base.trim_end_matches('/'))
        }
        RuleRequest::Typed(rule) => rule.clone(),
    };
    super::permission_rule::validate_rule(&rule)
}

/// `path` as long as it names one place: no wildcards, `..`, parentheses or control characters.
pub(super) fn literal_path(path: &str) -> Result<&Path, Refusal> {
    let odd = |c: char| c.is_control() || is_invisible(c) || matches!(c, '*' | '?' | '[' | ']' | '{' | '}' | '(' | ')');
    let p = Path::new(path);
    if path.is_empty() || path.chars().any(odd) || p.components().any(|c| matches!(c, Component::ParentDir)) {
        Err(Refusal::UnsafePath)
    } else {
        Ok(p)
    }
}

/// The host of a URL when it is a plain host name.
pub(super) fn plain_host(url: &str) -> Result<&str, Refusal> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or("").split(':').next().unwrap_or("");
    let plain = !host.is_empty()
        && !host.starts_with(['.', '-'])
        && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
    if plain {
        Ok(host)
    } else {
        Err(Refusal::BadHost)
    }
}

/// The allow rule that would let Claude Code run this call without asking again, in
/// Claude Code's rule syntax, or why there is none narrower than "everything".
pub fn rule_for(tool: &str, input: &ToolInput, blocked_path: Option<&str>, places: &Places) -> Result<String, Refusal> {
    match tool {
        "Bash" => bash_rule(input.str_field("command").ok_or(Refusal::NoRule)?),
        "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => {
            let key = if tool == "NotebookEdit" { "notebook_path" } else { "file_path" };
            let path = literal_path(input.str_field(key).or(blocked_path).ok_or(Refusal::NoRule)?)?;
            let path: PathBuf = places.project.join(path).components().collect();
            grantable_file(&path, places)?;
            Ok(format!("Edit({})", abs_path_rule(&path)))
        }
        "Read" | "Grep" | "Glob" | "LS" => {
            let named = blocked_path.or_else(|| input.str_field("file_path")).or_else(|| input.str_field("path"));
            let target = literal_path(named.ok_or(Refusal::NoRule)?)?;
            let target = if target.is_absolute() { target.to_path_buf() } else { places.project.join(target) };
            if target.starts_with(&places.project) {
                return Ok(format!("Read({})", abs_path_rule(&target)));
            }
            let dir = if tool == "Read" { target.parent().ok_or(Refusal::FolderTooBroad)?.to_path_buf() } else { target };
            grantable_folder(&dir, places)?;
            Ok(format!("Read({}/**)", abs_path_rule(&dir)))
        }
        "WebFetch" => Ok(format!("WebFetch(domain:{})", plain_host(input.str_field("url").ok_or(Refusal::NoRule)?)?)),
        "WebSearch" => Ok("WebSearch".into()),
        t if t.starts_with("mcp__") && t.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')) => Ok(t.to_string()),
        _ => Err(Refusal::NoRule),
    }
}

/// [`rule_for`] without the reason.
pub fn allow_rule(tool: &str, input: &ToolInput, blocked_path: Option<&str>, places: &Places) -> Option<String> {
    rule_for(tool, input, blocked_path, places).ok()
}

/// [`rule_for`], except that a Bash chain (`a && b | c`, `2>&1`, `>/dev/null`) gets one rule
/// per simple command when every one of them has a safe rule (see [`bash_rules`]).
pub fn rules_for(tool: &str, input: &ToolInput, blocked_path: Option<&str>, places: &Places) -> Result<Vec<String>, Refusal> {
    match tool {
        "Bash" => bash_rules(input.str_field("command").ok_or(Refusal::NoRule)?),
        "mcp__kael__merge" => Err(Refusal::EachMerge),
        _ => rule_for(tool, input, blocked_path, places).map(|rule| vec![rule]),
    }
}
