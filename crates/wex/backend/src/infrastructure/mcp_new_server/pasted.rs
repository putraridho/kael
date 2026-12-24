//! What was typed or pasted for a new server, read into what to save.

use super::secrets::is_a_reference;
use super::{cli_line, config, NewServer};
use crate::infrastructure::mcp_project_file::{quoted, quoted_words, valid_name, McpSpec};

/// A server and the name it came with, if it did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub name: Option<String>,
    pub server: NewServer,
}

/// `name` with what a server's name cannot hold turned into `-`.
pub(super) fn usable_name(name: &str) -> String {
    let name: String = name.trim().chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '-' }).collect();
    name.trim_matches('-').to_string()
}

/// `KEY=value`, with a key that can name a variable.
pub(super) fn assignment(word: &str) -> Option<(String, String)> {
    let (key, value) = word.split_once('=')?;
    let named = !key.is_empty() && !key.starts_with(|c: char| c.is_ascii_digit()) && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    named.then(|| (key.to_string(), value.to_string()))
}

pub(super) fn is_url(word: &str) -> bool {
    word.starts_with("http://") || word.starts_with("https://")
}

/// Whether the address is of the older kind of server, by its last part.
pub(super) fn speaks_sse(url: &str) -> bool {
    url.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/').ends_with("/sse")
}

/// `value` with a variable as Claude writes it, `${NAME}`: from an editor's `${env:NAME}`, and
/// from the `$NAME` that a shell would have filled in.
pub(super) fn for_claude(value: &str) -> String {
    let value = value.replace("${env:", "${");
    let at = value.rfind([' ', '=', ':']).map_or(0, |at| at + 1);
    let end = value[at..].find('/').map_or(value.len(), |slash| at + slash);
    match value[at..end].strip_prefix('$') {
        Some(name) if !name.starts_with('{') && is_a_reference(&value[at..end]) => format!("{}${{{name}}}{}", &value[..at], &value[end..]),
        _ => value,
    }
}

/// What an error may repeat of a word: nothing after a sign that a value follows.
fn shown(word: &str) -> String {
    word.split(['=', '?', ':']).next().unwrap_or_default().chars().take(40).collect()
}

/// The text without a README's code fence, prompt signs, blank lines and comment lines around
/// it, its `\` line ends joined.
fn unwrapped(text: &str) -> String {
    let text = text.trim();
    let text = text.strip_prefix("```").and_then(|t| t.split_once('\n')).map_or(text, |(_, rest)| rest.trim_end().trim_end_matches("```"));
    let text = text.replace("\\\r\n", " ").replace("\\\n", " ");
    let lines = text.lines().map(|line| line.strip_prefix("$ ").unwrap_or(line)).skip_while(|line| line.trim().is_empty() || is_comment(line));
    lines.collect::<Vec<_>>().join("\n").trim().to_string()
}

fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with('#') || line.trim_start().starts_with("//")
}

fn has_a_windows_path(text: &str) -> bool {
    text.contains(":\\")
}

/// `words` as a line that [`words_of`] splits into the same ones.
pub(super) fn command_line<'a>(words: impl Iterator<Item = &'a String> + Clone) -> String {
    if words.clone().any(|word| has_a_windows_path(word)) {
        return words.map(|word| quoted(word)).collect::<Vec<_>>().join(" ");
    }
    shlex::try_join(words.map(String::as_str)).unwrap_or_default()
}

/// `text` split into words as a shell would. A Windows path keeps its `\`.
fn words_of(text: &str) -> Result<Vec<String>, String> {
    if has_a_windows_path(text) { quoted_words(text) } else { shlex::split(text).ok_or_else(|| "a quote is not closed".into()) }
}

/// The servers in a pasted settings text or in `mcp add` lines; `None` when `text` is neither,
/// and may be a URL or a command. Text that starts like one but cannot be read is an error, never
/// a command.
pub fn read(text: &str) -> Option<Result<Vec<Named>, String>> {
    let text = unwrapped(text);
    if text.starts_with('{') || text.starts_with('"') && text.contains('{') {
        return Some(config::json(&text));
    }
    if text.starts_with('[') || text.lines().any(|line| line.trim_start().starts_with("[mcp_servers")) {
        return Some(config::toml(&text));
    }
    let lines: Vec<&str> = text.lines().filter(|line| !line.trim().is_empty() && !is_comment(line)).collect();
    let words: Vec<Vec<String>> = lines.iter().filter_map(|line| words_of(line).ok()).collect();
    if !words.iter().any(|words| cli_line::is_one(words)) {
        return (lines.len() > 1).then(|| Err(format!("this is {} lines: paste one URL or command", lines.len())));
    }
    if words.len() < lines.len() {
        return Some(Err("a quote is not closed".into()));
    }
    Some(words.iter().zip(lines).map(|(words, line)| if cli_line::is_one(words) { whole(line).and_then(|()| cli_line::read(words)) } else { Err("not every line adds a server: paste only the `mcp add` ones".into()) }).collect())
}

/// Refuses what only a shell can run: two commands on a line, or one that feeds another. In
/// quotes the signs are text.
fn whole(line: &str) -> Result<(), String> {
    let mut quote = None;
    let mut before = ' ';
    for c in line.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            None if c == '"' || c == '\'' => quote = Some(c),
            None if before != '\\' && (c == ';' || c == '|' || c == '&' && before == '&') => {
                let sign = if c == '&' { "&&".to_string() } else { c.to_string() };
                return Err(format!("`{sign}` starts another command: paste one"));
            }
            _ => {}
        }
        before = c;
    }
    Ok(())
}

/// The server in a URL or a command line, whose first words may set variables for it
/// (`API_KEY=abc npx …`). `values` are its other environment values, or its headers.
pub fn typed(text: &str, values: Vec<(String, String)>) -> Result<NewServer, String> {
    let text = unwrapped(text);
    if matches!(text.chars().next(), Some('{' | '[' | '}' | ']')) {
        return Err("this is not a URL or a command".into());
    }
    if is_url(&text) {
        if text.contains(char::is_whitespace) {
            return Err("a URL takes nothing after it".into());
        }
        return Ok(NewServer { headers: values, sse: speaks_sse(&text), ..McpSpec::Http { url: text }.into() });
    }
    whole(&text)?;
    let mut words: Vec<String> = words_of(&text)?.iter().map(|word| for_claude(word)).collect();
    if let [url] = words.as_slice() {
        if is_url(url) {
            return typed(url, values);
        }
    }
    if let [env, set, ..] = words.as_slice() {
        if env == "env" && assignment(set).is_some() {
            words.remove(0);
        }
    }
    let mut env: Vec<(String, String)> = words.iter().map_while(|word| assignment(word)).collect();
    let mut words = words.into_iter().skip(env.len());
    let command = words.next().ok_or(if env.is_empty() { "paste a URL or a command first" } else { "a command goes after its keys" })?;
    if command.starts_with('-') {
        return Err(format!("`{}` is an option, not a command", shown(&command)));
    }
    if command.split_once('/').is_some_and(|(host, _)| host.contains('.') && !host.starts_with('.') && !host.contains(['\\', '@'])) {
        return Err("an address needs https:// in front".into());
    }
    env.retain(|(key, _)| !values.iter().any(|(other, _)| other == key));
    env.extend(values);
    Ok(NewServer::from(McpSpec::Stdio { command, args: words.collect(), env }))
}

/// Commands that start a server from a package or a script: after `/mcp add` they are no name,
/// unless another command follows.
pub(super) const LAUNCHERS: [&str; 17] = [
    "npx", "uvx", "bunx", "pnpx", "pipx", "node", "deno", "bun", "npm", "pnpm", "yarn", "python", "python3", "uv", "docker", "podman", "env",
];

fn each_once(found: Vec<(String, NewServer)>) -> Result<Vec<(String, NewServer)>, String> {
    match found.iter().enumerate().find(|(at, (name, _))| found[..*at].iter().any(|(other, _)| other == name)) {
        Some((_, (name, _))) => Err(format!("this has two servers named {name}")),
        None => Ok(found),
    }
}

/// The servers in what follows `/mcp add`: a name and one of what [`read`] and [`typed`] take,
/// or what names itself.
pub fn named_in(text: &str) -> Result<Vec<(String, NewServer)>, String> {
    let text = text.trim();
    let itself = |found: Vec<Named>| -> Vec<(String, NewServer)> {
        found.into_iter().map(|Named { name, server }| (name.filter(|n| !n.is_empty()).unwrap_or_else(|| server.spec.suggested_name()), server)).collect()
    };
    if let Some(found) = read(text) {
        let mut words = text.split_whitespace();
        let named = words.next().is_some_and(valid_name) && words.next().is_some_and(|word| word.starts_with(['{', '`', '[', '"']));
        if found.is_ok() || !named {
            return found.map(itself).and_then(each_once);
        }
    }
    let text = unwrapped(text);
    let first = text.split_whitespace().next().unwrap_or_default();
    let target = text[first.len()..].trim();
    let second = target.split_whitespace().next().unwrap_or_default();
    let launches = LAUNCHERS.contains(&first) && !LAUNCHERS.contains(&second) && !is_url(second);
    if is_url(first) || launches || assignment(first).is_some() {
        return Ok(itself(vec![Named { name: None, server: typed(&text, Vec::new())? }]));
    }
    if first.contains('.') && first.contains('/') {
        return Err("an address needs https:// in front, a command its name before it".into());
    }
    if !valid_name(first) {
        return Err(format!("`{}` is not a usable name (letters, digits, - and _)", shown(first)));
    }
    match read(target) {
        None => Ok(vec![(first.to_string(), typed(target, Vec::new())?)]),
        Some(found) => match found?.as_slice() {
            [one] => Ok(vec![(first.to_string(), one.server.clone())]),
            many => Err(format!("this has {} servers: leave the name out to add them all", many.len())),
        },
    }
}
