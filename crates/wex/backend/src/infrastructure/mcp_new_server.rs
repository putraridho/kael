//! A server to add, as it was typed or pasted: a URL, a command line, the JSON or TOML of a
//! README, or somebody's `claude mcp add …` line ([`pasted`]). Whether it holds a key decides
//! where it may be saved ([`NewServer::private`]).

mod cli_line;
mod config;
mod masked;
mod name;
mod pasted;
mod secrets;

pub(super) use config::strict as without_comments;
pub(super) use config::{as_it_is as entry_of, matters};
pub use masked::{text_without_keys, without_keys};
pub(super) use name::suggested as suggested_name;
pub use pasted::{is_url, named_in, read, speaks_sse, typed, Named};

use super::json_file::Json;
use super::mcp_list::Place;
use super::mcp_project_file::McpSpec;

/// What a server needs besides [`McpSpec`]'s address or command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewServer {
    pub spec: McpSpec,
    /// Sent with each request to a URL: keys, nearly always.
    pub headers: Vec<(String, String)>,
    /// The URL speaks the older SSE transport.
    pub sse: bool,
    /// Where it was asked to be saved, with `--scope`: for every project, or for this one.
    pub place: Option<Place>,
    /// Settings it came with that matter and are not saved: those that limit it, like
    /// `disabled_tools`, and how long it may take.
    pub left_out: Vec<String>,
}

/// What a README has where the person's own value goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Example {
    /// It is an environment value or a header; `of` is its name then, and else the example itself.
    pub of_a_value: bool,
    pub of: String,
}

impl std::fmt::Display for Example {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.of_a_value {
            true => write!(f, "{} still holds an example, or something only a shell or an editor fills in: put your own value there", self.of),
            false => write!(f, "{} is an example, or something only a shell or an editor fills in: put your own value there", self.of),
        }
    }
}

impl From<McpSpec> for NewServer {
    fn from(spec: McpSpec) -> Self {
        Self { spec, headers: Vec::new(), sse: false, place: None, left_out: Vec::new() }
    }
}

impl NewServer {
    /// Whether something in it looks like a key: then it is never saved in a file that is
    /// shared in git. One that only looks like a key is kept private too, and says so.
    pub fn private(&self) -> bool {
        self.values().iter().any(|(_, value)| !secrets::is_a_reference(value)) || secrets::in_target(&self.spec)
    }

    /// The same server, with every word and value that `old` has too as it is there: reading what a
    /// person types fills in their home folder and writes a variable as `${NAME}`.
    pub(super) fn keeping(&self, old: &Self) -> Self {
        let words = |spec: &McpSpec| match spec {
            McpSpec::Http { url } => vec![url.clone()],
            McpSpec::Stdio { command, args, .. } => std::iter::once(command).chain(args).cloned().collect(),
        };
        let mut new = self.clone();
        let mut old_words: Vec<&String> = Vec::new();
        let of_old = words(&old.spec);
        old_words.extend(&of_old);
        match &mut new.spec {
            McpSpec::Http { url } => as_before(url, &old_words),
            McpSpec::Stdio { command, args, env } => {
                std::iter::once(command).chain(args).for_each(|word| as_before(word, &old_words));
                env.iter_mut().for_each(|value| value_as_before(value, old));
            }
        }
        new.headers.iter_mut().for_each(|value| value_as_before(value, old));
        new
    }

    /// Whether it has something that looks like a key and that `old` has not.
    pub(super) fn adds_a_key(&self, old: &Self) -> bool {
        let is_new = |value: &&(String, String)| !secrets::is_a_reference(&value.1) && !old.values().contains(value);
        self.values().iter().any(|value| is_new(&value)) || self.target() != old.target() && secrets::in_target(&self.spec)
    }

    /// Whether a part of it is still a README's example (`YOUR_API_KEY`), and which.
    pub fn example(&self) -> Option<Example> {
        let value = self.values().iter().find(|(_, value)| secrets::example_value(value)).map(|(name, _)| Example { of_a_value: true, of: name.clone() });
        value.or_else(|| secrets::example_in(&self.spec).map(|of| Example { of_a_value: false, of }))
    }

    /// What it came with that is not saved, and what that means, in a sentence.
    pub fn not_saved(&self) -> Option<String> {
        let more = if self.left_out.iter().any(|key| config::LIMITS.contains(&key.as_str())) { ". Without that it may do more than what you pasted lets it" } else { "" };
        (!self.left_out.is_empty()).then(|| format!("not saved with it: {}{more}", self.left_out.join(", ")))
    }

    /// The same server with these environment values or headers in place of its own.
    pub fn with_values(&self, values: Vec<(String, String)>) -> Self {
        let values = values.into_iter().map(|(name, value)| (name, pasted::for_claude(&value))).collect();
        let mut server = self.clone();
        match &mut server.spec {
            McpSpec::Http { .. } => server.headers = values,
            McpSpec::Stdio { env, .. } => *env = values,
        }
        server
    }

    /// Its environment values, or its headers.
    pub fn values(&self) -> &[(String, String)] {
        match &self.spec {
            McpSpec::Http { .. } => &self.headers,
            McpSpec::Stdio { env, .. } => env,
        }
    }

    /// Its environment values or headers for the screen, with all that is not a variable hidden.
    pub fn values_without_keys(&self) -> String {
        let between = if matches!(self.spec, McpSpec::Http { .. }) { ": " } else { "=" };
        let shown = |(name, value): &(String, String)| format!("{name}{between}{}", if secrets::is_a_reference(value) { value } else { masked::HIDDEN });
        self.values().iter().map(shown).collect::<Vec<_>>().join("  ")
    }

    /// Its URL or command line, as [`typed`] reads it back.
    pub fn target(&self) -> String {
        match &self.spec {
            McpSpec::Http { url } => url.clone(),
            McpSpec::Stdio { command, args, .. } => pasted::command_line(std::iter::once(command).chain(args)),
        }
    }

    /// The entry `.mcp.json` holds for it.
    pub(super) fn to_json(&self) -> Json {
        let mut json = self.spec.to_json();
        let Some(entry) = json.as_object_mut() else { return json };
        if self.sse {
            entry.insert("type".into(), Json::from("sse"));
        }
        if !self.headers.is_empty() {
            entry.insert("headers".into(), self.headers.iter().map(|(name, value)| (name.as_str(), Json::from(value.as_str()))).collect());
        }
        json
    }
}

/// `word` as it stands among `old`, when it is only read in another way.
fn as_before(word: &mut String, old: &[&String]) {
    let read = |word: &str| pasted::from_home(pasted::for_claude(word));
    if let Some(old) = old.iter().find(|old| read(old) == *word).filter(|_| !old.contains(&&*word)) {
        *word = old.to_string();
    }
}

fn value_as_before((name, value): &mut (String, String), old: &NewServer) {
    let of_it: Vec<&String> = old.values().iter().filter(|(of, _)| of == name).map(|(_, value)| value).collect();
    as_before(value, &of_it);
}

#[cfg(test)]
mod tests;
