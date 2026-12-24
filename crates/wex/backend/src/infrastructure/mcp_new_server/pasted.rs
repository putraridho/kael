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

pub fn is_url(word: &str) -> bool {
    ["http://", "https://"].iter().any(|scheme| word.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme)))
}

/// `word` as a shell would give it to the command: from the person's home folder for `~/`.
pub(super) fn from_home(word: String) -> String {
    let home = ["HOME", "USERPROFILE"].iter().find_map(|name| std::env::var(name).ok().filter(|home| !home.is_empty()));
    match (word.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => format!("{}/{rest}", home.trim_end_matches(['/', '\\'])),
        _ => word,
    }
}

/// Whether the address is of the older kind of server, by its last part.
pub fn speaks_sse(url: &str) -> bool {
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
    let inside = |open: char, close: char| text.trim().strip_prefix(open).and_then(|t| t.strip_suffix(close)).filter(|t| !t.contains(open));
    let text = inside('`', '`').or_else(|| inside('<', '>').filter(|t| is_url(t))).unwrap_or(text);
    let text = text.replace("\\\r\n", " ").replace("\\\n", " ");
    let lines = text.lines().map(without_a_prompt).skip_while(|line| line.trim().is_empty() || is_comment(line));
    lines.collect::<Vec<_>>().join("\n").trim().to_string()
}

/// `line` without what a terminal prints before a command: `$ `, `> `, `me@host:~$ `, `PS C:\> `.
fn without_a_prompt(line: &str) -> &str {
    let line = line.trim_start();
    let line = line.strip_prefix('(').and_then(|l| l.split_once(") ")).filter(|(env, _)| !env.contains(' ')).map_or(line, |(_, rest)| rest);
    if let Some((_, rest)) = line.strip_prefix('➜').and_then(|l| l.split_once(" ✗ ").or_else(|| l.split_once(") "))) {
        return rest;
    }
    if let Some(rest) = ["$ ", "% ", "> ", "❯ ", "➜ ", "PS> "].iter().find_map(|sign| line.strip_prefix(sign)) {
        return rest;
    }
    let host = line.split(' ').next().unwrap_or_default();
    let after = |signs: &[&str]| signs.iter().filter_map(|sign| line.find(sign).map(|at| at + sign.len())).min().map(|at| &line[at..]);
    match line.split_once(' ') {
        _ if host.contains('@') && !host.contains(['/', '=']) || host.contains('@') && host.contains(':') && host.ends_with(['$', '#']) => after(&["$ ", "% ", "# "]).unwrap_or(line),
        _ if host.contains(":\\") && line.split('>').next().is_some_and(|path| line.len() > path.len() && !path.contains(['"', '.', '-'])) => line.split_once('>').map_or(line, |(_, rest)| rest),
        Some(("PS", rest)) => rest.split_once("> ").map_or(line, |(_, rest)| rest),
        _ => line,
    }
}

fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with('#') || line.trim_start().starts_with("//")
}

fn has_a_windows_path(text: &str) -> bool {
    let chars: Vec<char> = std::iter::once(' ').chain(text.chars()).chain([' ']).collect();
    chars.windows(5).any(|c| !c[0].is_alphanumeric() && c[1].is_ascii_alphabetic() && c[2] == ':' && c[3] == '\\' && !['"', '\''].contains(&c[4]))
}

/// `words` as a line that [`words_of`] splits into the same ones.
pub(super) fn command_line<'a>(words: impl Iterator<Item = &'a String> + Clone) -> String {
    if words.clone().any(|word| has_a_windows_path(word)) {
        return words.map(|word| quoted(word)).collect::<Vec<_>>().join(" ");
    }
    shlex::try_join(words.map(String::as_str)).unwrap_or_default()
}

/// `text` split into words as a shell would. A Windows path keeps its `\`.
pub(super) fn words_of(text: &str) -> Result<Vec<String>, String> {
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
    if let Some(at) = text.find("--add-mcp") {
        let words = words_of(&text[at..]).unwrap_or_default();
        let entry = words.get(1).or_else(|| words.first()).map(|word| word.trim_start_matches("--add-mcp=").to_string());
        return Some(entry.ok_or_else(|| "a quote is not closed".to_string()).and_then(|entry| config::json(&entry)));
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
    let values: Vec<(String, String)> = values.into_iter().map(|(name, value)| (name, for_claude(&value))).collect();
    if matches!(text.chars().next(), Some('{' | '[' | '}' | ']')) {
        return Err("this is not a URL or a command".into());
    }
    if is_url(&text) {
        if text.contains(char::is_whitespace) {
            return Err("a URL takes nothing after it".into());
        }
        if text.split('/').nth(2).is_some_and(|host| ["github.com", "www.github.com", "www.npmjs.com"].contains(&host)) {
            return Err("this is a page about the server, not its address: paste the setup that the page shows".into());
        }
        let (scheme, rest) = text.split_once(':').unwrap_or_default();
        let url = format!("{}:{rest}", scheme.to_ascii_lowercase());
        return Ok(NewServer { headers: values, sse: speaks_sse(&url), ..McpSpec::Http { url }.into() });
    }
    whole(&text)?;
    let mut words: Vec<String> = words_of(&text)?.iter().map(|word| from_home(for_claude(word))).collect();
    if words.iter().take_while(|word| !is_url(word)).any(|word| word.ends_with(':')) && words.iter().any(|word| is_url(word)) {
        return Err("there are words in front of the address: paste only the address".into());
    }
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
    if !command.contains(char::is_alphanumeric) {
        return Err(format!("`{command}` is not a command: paste the line without what stands before it"));
    }
    let args: Vec<String> = words.collect();
    if cli_line::is_one(&[vec![command.clone()], args.clone()].concat()) {
        return Err("paste the `mcp add` line alone, with its keys as -e KEY=value".into());
    }
    if installs(&command, &args) {
        return Err("this only installs the server: paste the line that starts it".into());
    }
    if command.contains("://") {
        return Err("this is an address, but not of an MCP server: that starts with https://, or it is a command".into());
    }
    if command.split_once('/').is_some_and(|(host, _)| host.contains('.') && !host.starts_with('.') && !host.contains(['\\', '@'])) {
        return Err("an address needs https:// in front".into());
    }
    env.retain(|(key, _)| !values.iter().any(|(other, _)| other == key));
    env.extend(values);
    Ok(NewServer::from(McpSpec::Stdio { command, args, env }))
}

fn installs(command: &str, args: &[String]) -> bool {
    let words: Vec<&str> = args.iter().map(String::as_str).filter(|arg| !arg.starts_with('-')).take(2).collect();
    matches!(
        (command, words.as_slice()),
        ("npm" | "pnpm" | "yarn" | "bun", ["install" | "i" | "add", ..])
            | ("pip" | "pip3" | "pipx" | "uv" | "brew" | "cargo" | "go", ["install" | "add", ..])
            | ("yarn", ["global", "add"])
            | ("apt" | "apt-get", ["install", ..])
            | ("uv" | "npx" | "bunx" | "sudo", [_, "install"])
    )
}

/// Commands that start a server from a package or a script: after `/mcp add` they are no name,
/// unless another command follows.
pub(super) const LAUNCHERS: [&str; 28] = [
    "npx", "uvx", "bunx", "pnpx", "pipx", "node", "deno", "bun", "npm", "pnpm", "yarn", "python", "python3", "uv", "docker", "podman", "env",
    "cmd", "sh", "bash", "sudo", "pip", "pip3", "java", "dotnet", "go", "tsx", "ruby",
];

fn each_once(found: Vec<(String, NewServer)>) -> Result<Vec<(String, NewServer)>, String> {
    match found.iter().enumerate().find(|(at, (name, _))| found[..*at].iter().any(|(other, _)| other == name)) {
        Some((_, (name, _))) => Err(format!("this has two servers named {name}: paste only one of them")),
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
    let mut start = text.split_whitespace();
    let (first, second) = (start.next().unwrap_or_default(), start.next().unwrap_or_default());
    let one_of_claude_s = if LAUNCHERS.contains(&first) {
        let option = second.split('=').next().unwrap_or_default();
        let no_flag_of_its_own = ["docker", "podman"].contains(&first) && second != "-H" || ["--transport", "--scope", "--header", "--url"].contains(&option);
        let starts_one = || text.split_once(" -- ").is_some_and(|(_, command)| command.split_whitespace().next().is_some_and(|word| LAUNCHERS.contains(&word)));
        cli_line::is_an_option(second) && (no_flag_of_its_own || starts_one())
    } else {
        valid_name(first) && cli_line::is_an_option(second)
    };
    if first.starts_with('-') || one_of_claude_s {
        return named_in(&format!("claude mcp add {text}"));
    }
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
