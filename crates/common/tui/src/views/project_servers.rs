//! What the person sees of the MCP servers a project brings: that some wait for their yes, what
//! each runs, and what a provider goes without because of them. Must not decide who gets one.

use std::path::Path;

use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::mcp_project_servers::{Approval, KeptOut, ProjectServer, ProjectServers};
use serde_json::Value;

use crate::render::look::Look;

/// The notices of a session: the servers that wait and what is left out. `yes` is how to give
/// one from there.
pub fn notices(project: &ProjectServers, yes: &str) -> Vec<String> {
    waiting(project).map(|w| format!("{w}: {yes}")).into_iter().chain(project.kept_out.values().map(left_out)).collect()
}

/// `this project comes with an MCP server, db …`, off until the yes; `None` when none waits.
pub fn waiting(project: &ProjectServers) -> Option<String> {
    let mut names: Vec<&str> = project.waiting().map(|s| s.name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    let shown: Vec<String> = names.iter().take(3).map(|n| visible(n)).collect();
    let more = if names.len() > 3 { format!(" and {} more", names.len() - 3) } else { String::new() };
    let named = format!("{}{more}", shown.join(", "));
    let changed = project.waiting().all(|s| s.approval == Approval::Changed);
    match (names.len(), changed) {
        (0, _) => None,
        (1, true) => Some(format!("this project's MCP server {named} changed since your yes, so it is off again")),
        (_, true) => Some(format!("this project's MCP servers {named} changed since your yes, so they are off again")),
        (1, false) => Some(format!("this project comes with an MCP server, {named} (extra tools for the model). It is off until you say yes")),
        (_, false) => Some(format!("this project comes with MCP servers, {named} (extra tools for the model). They are off until you say yes")),
    }
}

/// What a provider goes without, why, and what to do about it.
pub fn left_out(out: &KeptOut) -> String {
    format!("{}: {}. {}.", out.without, visible(&out.why.to_string()), out.fix)
}

/// A server's name and file, and under it what it runs, everything in its entry shown.
pub fn described(server: &ProjectServer, dir: &Path, lk: &Look) -> String {
    let place = if server.is_in(dir) { server.file.name().to_string() } else { server.folder.join(server.file.name()).display().to_string() };
    let changed = if server.approval == Approval::Changed { " · changed since your yes" } else { "" };
    let head = format!("{} {}", lk.ink(&visible(&server.name)), lk.faint(&format!("· {}{changed}", visible(&place))));
    let runs = runs(&server.entry).into_iter().map(|(what, text)| format!("\n    {} {}", lk.faint(&format!("{what:<11}")), lk.secondary(&visible(&text))));
    std::iter::once(head).chain(runs).collect()
}

/// `runs npx -y x`, `connects to https://x`, `with KEY=value`; what has no such words is shown as
/// the entry has it.
pub fn runs(entry: &Value) -> Vec<(&'static str, String)> {
    let Some(entry) = entry.as_object() else { return vec![("holds", entry.to_string())] };
    let mut lines = Vec::new();
    let mut rest = entry.clone();
    if let Some(Value::String(command)) = entry.get("command") {
        rest.remove("command");
        let args: Option<Vec<&str>> = entry.get("args").map_or(Some(Vec::new()), |args| args.as_array()?.iter().map(Value::as_str).collect());
        if args.is_some() {
            rest.remove("args");
        }
        let words = std::iter::once(command.as_str()).chain(args.unwrap_or_default());
        lines.push(("runs", words.map(quoted).collect::<Vec<_>>().join(" ")));
    }
    if let Some(Value::String(url)) = entry.get("url") {
        rest.remove("url");
        lines.push(("connects to", url.clone()));
    }
    for key in ["env", "headers"] {
        let Some(pairs) = entry.get(key).and_then(Value::as_object).filter(|pairs| pairs.values().all(Value::is_string)) else { continue };
        rest.remove(key);
        lines.extend(pairs.iter().map(|(name, value)| ("with", format!("{name}={}", value.as_str().unwrap_or_default()))));
    }
    lines.extend(rest.into_iter().map(|(key, value)| ("and", format!("{key} = {value}"))));
    lines
}

/// `word` as a shell would need it, so that where one ends can be seen.
fn quoted(word: &str) -> String {
    let plain = !word.is_empty() && word.chars().all(|c| c.is_alphanumeric() || "-_./:@=+,%~${}".contains(c));
    if plain { word.to_string() } else { format!("'{}'", word.replace('\'', r"'\''")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_backend::infrastructure::mcp_project_servers::{Owner, ProjectFile, Why};
    use serde_json::json;

    fn server(name: &str, approval: Approval) -> ProjectServer {
        ProjectServer { name: name.into(), file: ProjectFile::Shared, folder: "/p".into(), entry: Value::Null, approval, taken_by: None }
    }

    fn told(servers: Vec<ProjectServer>) -> Vec<String> {
        notices(&ProjectServers { servers, ..Default::default() }, "/mcp approve")
    }

    #[test]
    fn servers_that_wait_and_what_is_left_out_are_named() {
        assert!(told(vec![server("ok", Approval::Approved), ProjectServer { taken_by: Some(Owner::Person), ..server("mine", Approval::Waiting) }]).is_empty());
        assert_eq!(told(vec![server("ok", Approval::Approved), server("db", Approval::Waiting)]), ["this project comes with an MCP server, db (extra tools for the model). It is off until you say yes: /mcp approve"]);
        assert_eq!(told(vec![server("db", Approval::Changed)]), ["this project's MCP server db changed since your yes, so it is off again: /mcp approve"]);
        let many = told(["a", "b", "c", "d", "e"].map(|n| server(n, Approval::Waiting)).to_vec());
        assert_eq!(many, ["this project comes with MCP servers, a, b, c and 2 more (extra tools for the model). They are off until you say yes: /mcp approve"]);
        let out = KeptOut { without: "Codex runs without x".into(), why: Why::of(Path::new("/p/.codex/config.toml"), "is not valid TOML"), fix: "Fix the file and they come back" };
        let project = ProjectServers { kept_out: [(ProjectFile::Codex, out)].into(), ..Default::default() };
        assert_eq!(notices(&project, ""), ["Codex runs without x: /p/.codex/config.toml is not valid TOML. Fix the file and they come back."]);
    }

    #[test]
    fn what_a_server_runs_is_shown_whole() {
        let local = json!({"command": "npx", "args": ["-y", "a b", ""], "env": {"K": "1"}, "cwd": "/x"});
        assert_eq!(runs(&local), [("runs", "npx -y 'a b' ''".to_string()), ("with", "K=1".into()), ("and", "cwd = \"/x\"".into())]);
        let remote = json!({"type": "http", "url": "https://x", "headers": {"A": "b"}, "headersHelper": "./x.sh"});
        assert_eq!(runs(&remote), [("connects to", "https://x".to_string()), ("with", "A=b".into()), ("and", "headersHelper = \"./x.sh\"".into()), ("and", "type = \"http\"".into())]);
        assert_eq!(runs(&json!({"command": "x", "args": [1], "env": {"K": 2}})).len(), 3, "an odd value is shown as it is, not dropped");
        let shown = described(&ProjectServer { entry: json!({"command": "a\u{1b}[2Kb"}), ..server("x", Approval::Changed) }, Path::new("/other"), &Look::new(crate::render::Style::off()));
        assert!(shown.starts_with("x · /p/.mcp.json · changed since your yes\n    runs") && !shown.contains('\u{1b}'), "{shown}");
    }
}
