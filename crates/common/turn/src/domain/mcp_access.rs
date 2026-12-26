//! MCP servers a turn names, and recognising a provider that says it cannot reach one.
use kael_shared::ProviderId;

/// A configured MCP server and the providers whose config lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpAccess {
    pub name: String,
    pub providers: Vec<ProviderId>,
}

impl McpAccess {
    /// Whether the prompt names this server as a word of its own. Words inside a URL or a
    /// path (`https://linear.app`, `src/linear/x.rs`) do not count: they name a site or a
    /// file, not the tool.
    pub fn mentioned(&self, prompt: &str) -> bool {
        let name = self.name.to_lowercase();
        if name.is_empty() {
            return false;
        }
        words(prompt).any(|word| word == name)
    }

    /// Whether the prompt speaks of this server only to go without it: "don't use linear", "tanpa
    /// linear".
    fn is_ruled_out(&self, prompt: &str) -> bool {
        let words: Vec<String> = words(prompt).collect();
        let name = self.name.to_lowercase();
        let mut all = words.iter().enumerate().filter(|(_, word)| **word == name).map(|(at, _)| at).peekable();
        all.peek().is_some() && all.all(|at| goes_without(&words[..at]))
    }

    /// Whether the prompt asks for this server and doesn't only speak of what it is called after:
    /// "use stripe", "pakai stripe" and "the stripe MCP", but not "fix the stripe webhook".
    pub fn is_asked_for(&self, prompt: &str) -> bool {
        const AFTER: [&str; 3] = ["mcp", "server", "plugin"];
        let name = self.name.to_lowercase();
        let words: Vec<String> = words(prompt).collect();
        let is_asked = |at: usize| {
            let before = words[..at].iter().rev().find(|word| !BETWEEN.contains(&word.as_str()));
            before.is_some_and(|word| BEFORE.contains(&word.as_str())) || words.get(at + 1).is_some_and(|word| AFTER.contains(&word.as_str()))
        };
        !name.is_empty() && words.iter().enumerate().any(|(at, word)| *word == name && is_asked(at) && !goes_without(&words[..at]))
    }
}

/// What stands before the name of a server that is asked for.
const BEFORE: [&str; 16] = ["use", "uses", "using", "with", "via", "through", "ask", "call", "mcp", "pakai", "pake", "memakai", "gunakan", "menggunakan", "dengan", "lewat"];
/// What can stand between that and the name.
const BETWEEN: [&str; 6] = ["the", "my", "our", "your", "a", "server"];

/// Whether `before`, the words up to a server's name, say to go without it.
fn goes_without(before: &[String]) -> bool {
    const NOT: [&str; 8] = ["without", "never", "avoid", "dont", "jangan", "jgn", "tanpa", "bukan"];
    const USING: [&str; 4] = ["using", "pakai", "memakai", "menggunakan"];
    const LESS: [&str; 7] = ["ever", "even", "want", "need", "you", "to", "me"];
    if before.windows(2).last().is_some_and(|two| ["stop", "berhenti"].contains(&two[0].as_str()) && USING.contains(&two[1].as_str())) {
        return true;
    }
    let mut before = before.iter().rev().map(String::as_str).skip_while(|word| BETWEEN.contains(word) || BEFORE.contains(word)).skip_while(|word| LESS.contains(word));
    match before.next() {
        Some("of") => before.next() == Some("instead"),
        Some("than") => before.next() == Some("rather"),
        Some("t") => before.next() == Some("don"),
        Some("not") => before.next() == Some("do"),
        Some(word) => NOT.contains(&word),
        None => false,
    }
}

/// The words of `prompt` in lower case, without those of an address.
fn words(prompt: &str) -> impl Iterator<Item = String> + '_ {
    let tokens = prompt.split_whitespace().filter(|token| !looks_like_location(token));
    tokens.flat_map(|token| token.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')).filter(|word| !word.is_empty()).map(str::to_lowercase)
}

/// A URL, a domain or a path: `https://x`, `linear.app`, `a/b`.
fn looks_like_location(token: &str) -> bool {
    let t = token.trim_matches(|c: char| !c.is_alphanumeric());
    t.contains("://") || t.contains('/') || t.contains('\\') || {
        let mut parts = t.split('.');
        let first = parts.next().unwrap_or_default();
        let rest: Vec<&str> = parts.collect();
        !first.is_empty() && !rest.is_empty() && rest.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric()))
    }
}

/// The servers `prompt` names, out of those configured, but for one that it wants to go without.
pub fn named_in(servers: Vec<McpAccess>, prompt: &str) -> Vec<McpAccess> {
    servers.into_iter().filter(|s| s.mentioned(prompt) && !s.is_ruled_out(prompt)).collect()
}

/// What makes a sentence an access failure, once it is about MCP or a named server.
const FAILURE_PHRASES: &[&str] = &[
    "failed to connect", "cannot connect", "can't connect", "could not connect",
    "unable to connect", "cannot access", "can't access", "don't have access",
    "do not have access", "no access to", "not connected", "no mcp servers", "no mcp tools",
    "mcp server unavailable", "mcp server is unavailable", "isn't available", "is not available",
    "not configured", "don't have a", "do not have a", "don't see", "do not see",
    "don't have any", "do not have any", "no tool", "no tools",
];

/// Explicit access failures only; a generic tool error is not a reason to replay a turn.
/// A sentence counts when it is about MCP or about one of `servers` (the servers the turn
/// named), and says it cannot reach it.
pub fn access_failure_for(text: &str, servers: &[String]) -> bool {
    let names: Vec<String> = servers.iter().map(|s| s.to_lowercase()).filter(|s| !s.is_empty()).collect();
    text.to_lowercase().split(['\n', '.', '!', '?']).any(|sentence| {
        let about = sentence.contains("mcp") || names.iter().any(|n| sentence.contains(n.as_str()));
        about && FAILURE_PHRASES.iter().any(|phrase| sentence.contains(phrase))
    })
}

/// [`access_failure_for`] with no named servers: the sentence has to say "MCP".
pub fn access_failure(text: &str) -> bool {
    access_failure_for(text, &[])
}

/// A refusal to perform the turn, rather than an explanation of a bug that was fixed.
pub fn access_refusal_for(text: &str, servers: &[String]) -> bool {
    let text = text.trim().to_lowercase();
    let starts_with_refusal = [
        "i cannot", "i can't", "i could not", "i couldn't", "i am unable", "i'm unable",
        "i don't have", "i do not have", "i don't see", "i do not see", "unable to", "cannot ",
        "can't ", "failed to", "error:", "mcp server", "no mcp", "sorry", "unfortunately",
    ].iter().any(|prefix| text.starts_with(prefix));
    starts_with_refusal && access_failure_for(&text, servers)
}

/// [`access_refusal_for`] with no named servers.
pub fn access_refusal(text: &str) -> bool {
    access_refusal_for(text, &[])
}

#[cfg(test)]
mod tests {
    use super::*;
    fn linear() -> McpAccess {
        McpAccess { name: "linear".into(), providers: vec![ProviderId::Claude] }
    }
    #[test]
    fn a_server_is_named_as_a_word_not_inside_a_url_or_path() {
        assert!(linear().mentioned("Use Linear to find my issues"));
        assert!(linear().mentioned("check linear, then fix it"));
        assert!(!linear().mentioned("Implement nonlinear regression"));
        assert!(!linear().mentioned("make the icon like https://linear.app"));
        assert!(!linear().mentioned("make the icon like linear.app"));
        assert!(!linear().mentioned("edit src/linear/model.rs"));
    }
    #[test]
    fn a_server_is_asked_for_and_not_only_spoken_of() {
        for prompt in ["Use Linear to find my issues", "find it with linear", "look it up via the linear server", "ask linear", "the Linear MCP has it", "with my mcp server linear: go", "cari pakai linear", "cek dengan menggunakan linear", "don't use the web, use linear", "do not forget to use linear"] {
            assert!(linear().is_asked_for(prompt), "{prompt}");
        }
        for prompt in ["fix the linear webhook with care", "push it to linear", "use https://linear.app", "linear regression", "don't use linear", "do not use the linear mcp", "without using linear", "jangan pakai linear", ""] {
            assert!(!linear().is_asked_for(prompt), "{prompt}");
        }
    }
    #[test]
    fn a_server_that_the_prompt_wants_to_go_without_is_not_named() {
        let named = |prompt: &str| !named_in(vec![linear()], prompt).is_empty();
        for prompt in ["don't use linear", "don\u{2019}t use the linear server", "do not use linear for this", "do it without linear", "never call linear", "jangan pakai linear", "tanpa linear ya", "stop using linear", "instead of using linear, grep", "grep rather than linear", "I don't want you to use linear", "don't ever use linear", "you don't need to ask linear", "berhenti pakai linear"] {
            assert!(!named(prompt), "{prompt}");
        }
        for prompt in ["why can't you use linear", "don't use jira, check linear", "without linear it fails, so use linear", "I want you to use linear", "when it stops, use linear", "use linear instead of jira"] {
            assert!(named(prompt), "{prompt}");
        }
    }
    #[test]
    fn a_refusal_naming_the_server_counts_without_the_word_mcp() {
        let named = ["linear".to_string()];
        assert!(access_refusal_for("I don't have access to Linear in this session.", &named));
        assert!(access_refusal_for("Sorry, I don't see a Linear tool here.", &named));
        assert!(!access_refusal_for("I don't have access to Linear.", &[]), "without the name it needs MCP");
        assert!(!access_refusal_for("Here are your Linear issues: none are blocked.", &named));
        assert!(!access_failure_for("The Linear issue says the build is not available on ARM.", &[]));
    }
    #[test]
    fn a_successful_fix_description_is_not_a_refusal() {
        assert!(!access_refusal("Fixed the MCP bug: failed to connect was incorrectly treated as success."));
        assert!(!access_failure("MCP tools worked. Cannot connect to the database."));
        assert!(access_refusal("I cannot access the Linear MCP server."));
    }
    #[test]
    fn distinguishes_access_failure_from_tool_errors() {
        assert!(access_failure("I cannot access the Linear MCP server."));
        assert!(!access_failure("MCP tool failed: invalid issue id"));
        assert!(!access_failure("Cannot connect to the test database"));
    }
}
