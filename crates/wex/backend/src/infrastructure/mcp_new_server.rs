//! A server to add, as it was typed or pasted: a URL, a command line, the JSON or TOML of a
//! README, or somebody's `claude mcp add …` line ([`pasted`]). Whether it holds a key decides
//! where it may be saved ([`NewServer::private`]).

mod cli_line;
mod config;
mod masked;
mod pasted;
mod secrets;

pub use masked::{text_without_keys, without_keys};
pub use pasted::{named_in, read, typed, Named};

use super::json_file::Json;
use super::mcp_project_file::McpSpec;

/// What a server needs besides [`McpSpec`]'s address or command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewServer {
    pub spec: McpSpec,
    /// Sent with each request to a URL: keys, nearly always.
    pub headers: Vec<(String, String)>,
    /// The URL speaks the older SSE transport.
    pub sse: bool,
    /// Asked for with `--scope user`: Claude keeps it for every project.
    pub all_projects: bool,
}

impl From<McpSpec> for NewServer {
    fn from(spec: McpSpec) -> Self {
        Self { spec, headers: Vec::new(), sse: false, all_projects: false }
    }
}

impl NewServer {
    /// Whether something in it looks like a key: then it is never saved in a file that is
    /// shared in git. One that only looks like a key is kept private too, and says so.
    pub fn private(&self) -> bool {
        self.values().iter().any(|(_, value)| !secrets::is_a_reference(value)) || secrets::in_target(&self.spec)
    }

    /// Whether it goes to Claude's own config, not to the project's file.
    pub fn for_claude(&self) -> bool {
        self.all_projects || self.private()
    }

    /// The part of it that is still a README's example (`YOUR_API_KEY`), if one is.
    pub fn example(&self) -> Option<String> {
        self.values().iter().find(|(_, value)| secrets::example_value(value)).map(|(name, value)| format!("{name}={value}")).or_else(|| secrets::example_in(&self.spec))
    }

    /// Its environment values, or its headers.
    pub fn values(&self) -> &[(String, String)] {
        match &self.spec {
            McpSpec::Http { .. } => &self.headers,
            McpSpec::Stdio { env, .. } => env,
        }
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

#[cfg(test)]
mod tests;
