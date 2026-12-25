//! Reading a `claude mcp add …` line, or that of another provider's command.

use super::config;
use super::pasted::{assignment, for_claude, from_home, is_url, speaks_sse, usable_name, Named};
use super::NewServer;
use crate::infrastructure::mcp_list::Place;
use crate::infrastructure::mcp_project_file::McpSpec;

/// The commands that talk about MCP servers with `mcp` and one of these words after it.
const COMMANDS: [&str; 5] = ["claude", "codex", "grok", "agy", "gemini"];
const OTHER_WORDS: [&str; 6] = ["list", "get", "remove", "login", "enable", "add-from-claude-desktop"];

/// Whether `words` are a provider's `… mcp add …` line, or another one that talks about its
/// servers. `claude mcp serve` is a server's own command.
pub(super) fn is_one(words: &[String]) -> bool {
    let [command, mcp, word, ..] = words else { return false };
    mcp == "mcp" && (word == "add" || word == "add-json" || COMMANDS.contains(&command.as_str()) && OTHER_WORDS.contains(&word.as_str()))
}

/// Whether `word` is an option of `claude mcp add`.
pub(super) fn is_an_option(word: &str) -> bool {
    let word = with_dashes(word);
    ["--", "-s", "--scope", "-t", "--transport", "-e", "--env", "-H", "--header", "--url", "--bearer-token-env-var"].contains(&word.split('=').next().unwrap_or_default())
}

/// The server the line adds.
pub(super) fn read(words: &[String]) -> Result<Named, String> {
    let line = words.iter().take(3).map(String::as_str).collect::<Vec<_>>().join(" ");
    let json = words[2] == "add-json";
    if words[2] != "add" && !json {
        return Err(format!("`{line}` adds no server: paste a URL, a command, or its `mcp add` line"));
    }
    let mut seen = Seen::default();
    seen.take(&words[3..]).map_err(|why| format!("`{line}`: {why}"))?;
    let Seen { positional, env, headers, url, transport, place } = seen;
    let mut positional = positional.into_iter();
    let name = positional.next().ok_or_else(|| format!("`{line}` names no server"))?;
    let rest: Vec<String> = positional.collect();
    let server = if json {
        let entry = rest.first().and_then(|text| serde_json::from_str(text).ok()).ok_or_else(|| format!("the JSON in this `{line}` line can't be read"))?;
        config::server(&name, entry)?
    } else {
        let nothing = || format!("this `{line}` line has no command or address that /mcp add can save");
        match (url, rest.split_first()) {
            (None, Some((command, args))) if !is_url(command) && headers.is_empty() && transport.as_deref().is_none_or(|t| t == "stdio") => {
                NewServer::from(McpSpec::Stdio { command: from_home(command.clone()), args: args.iter().map(|arg| from_home(for_claude(arg))).collect(), env })
            }
            (Some(url), None) => remote(url, env, headers, transport).ok_or_else(nothing)?,
            (None, Some((url, []))) => remote(url.clone(), env, headers, transport).ok_or_else(nothing)?,
            _ => return Err(nothing()),
        }
    };
    Ok(Named { name: Some(usable_name(&name)), server: NewServer { place, ..server } })
}

type Pairs = Vec<(String, String)>;

fn remote(url: String, env: Pairs, headers: Pairs, transport: Option<String>) -> Option<NewServer> {
    let sse = transport.map_or_else(|| speaks_sse(&url), |t| t == "sse");
    (is_url(&url) && env.is_empty()).then(|| NewServer { headers, sse, ..McpSpec::Http { url }.into() })
}

/// `word` with the `--` that a blog has made a long dash of.
fn with_dashes(word: &str) -> String {
    word.strip_prefix(['—', '–']).map_or_else(|| word.to_string(), |rest| format!("--{rest}"))
}

#[derive(Default)]
struct Seen {
    positional: Vec<String>,
    env: Pairs,
    headers: Pairs,
    url: Option<String>,
    transport: Option<String>,
    place: Option<Place>,
}

impl Seen {
    /// Options may stand anywhere before the server's own command; from there on, or after
    /// `--`, every word is the command's.
    fn take(&mut self, words: &[String]) -> Result<(), String> {
        let mut words = words.iter().peekable();
        while let Some(word) = words.next() {
            let word = &with_dashes(word);
            let command_began = self.positional.get(1).is_some_and(|w| !is_url(w));
            if word == "--" || command_began {
                self.positional.extend((word != "--").then(|| word.clone()));
                self.positional.extend(words.cloned());
                return Ok(());
            }
            if !word.starts_with('-') {
                self.positional.push(word.clone());
                continue;
            }
            let short = word.char_indices().nth(2).filter(|_| !word.starts_with("--")).map(|(at, _)| word.split_at(at));
            let (flag, joined) = short.or_else(|| word.split_once('=')).map_or((word.as_str(), None), |(flag, value)| (flag, Some(value.to_string())));
            let value = joined.or_else(|| words.next().cloned()).ok_or_else(|| format!("nothing follows `{flag}`"))?;
            match flag {
                "-s" | "--scope" => self.place = Some(if value == "user" { Place::Everywhere } else { Place::Project }),
                "-t" | "--transport" => self.transport = Some(value),
                "-e" | "--env" => {
                    let pair = |word: &str| assignment(word).map(|(key, value)| (key, for_claude(&value)));
                    self.env.push(pair(&value).ok_or_else(|| format!("`{flag}` needs KEY=value"))?);
                    while let Some(pair) = words.peek().and_then(|word| pair(word)) {
                        self.env.push(pair);
                        words.next();
                    }
                }
                "-H" | "--header" => {
                    let (key, value) = value.split_once(':').ok_or_else(|| format!("`{flag}` needs `Name: value`"))?;
                    self.headers.push((key.trim().to_string(), for_claude(value.trim())));
                }
                "--url" => self.url = Some(value),
                "--bearer-token-env-var" => self.headers.push(("Authorization".into(), format!("Bearer ${{{value}}}"))),
                _ => return Err(format!("/mcp add can't save what `{flag}` sets yet")),
            }
        }
        Ok(())
    }
}
