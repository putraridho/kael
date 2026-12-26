//! MCP servers a turn names, and recognising a provider that says it cannot reach one.
use std::collections::HashMap;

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

    /// Whether the prompt asks for this server and doesn't only speak of what it is called after:
    /// "use stripe", "pakai stripe" and "the stripe MCP", but not "fix the stripe webhook".
    pub fn is_asked_for(&self, prompt: &str) -> bool {
        Prompt::of(prompt).asks_for(&self.name)
    }
}

/// The words of a prompt, read once for all the servers that it may name.
pub struct Prompt {
    /// See [`with_breaks`].
    words: Vec<String>,
    /// Where each word stands.
    at: HashMap<String, Vec<usize>>,
}

impl Prompt {
    pub fn of(prompt: &str) -> Self {
        let words = with_breaks(prompt);
        let mut at: HashMap<String, Vec<usize>> = HashMap::new();
        words.iter().enumerate().filter(|(_, word)| !word.is_empty()).for_each(|(place, word)| at.entry(word.clone()).or_default().push(place));
        Self { words, at }
    }

    fn places(&self, server: &str) -> &[usize] {
        self.at.get(&server.to_lowercase()).map(Vec::as_slice).unwrap_or_default()
    }

    /// Whether it names the server, and not only to go without it: "don't use linear", "tanpa linear".
    fn names(&self, server: &str) -> bool {
        self.places(server).iter().any(|at| !goes_without(&self.words[..*at]))
    }

    /// See [`McpAccess::is_asked_for`].
    pub fn asks_for(&self, server: &str) -> bool {
        const AFTER: [&str; 3] = ["mcp", "server", "plugin"];
        let is_asked = |at: usize| {
            let before = self.words[..at].iter().rev().find(|word| !BETWEEN.contains(&word.as_str()));
            before.is_some_and(|word| BEFORE.contains(&word.as_str())) || self.words.get(at + 1).is_some_and(|word| AFTER.contains(&word.as_str()))
        };
        self.places(server).iter().any(|at| is_asked(*at) && !goes_without(&self.words[..*at]))
    }
}

/// What stands before the name of a server that is asked for.
const BEFORE: [&str; 16] = ["use", "uses", "using", "with", "via", "through", "ask", "call", "mcp", "pakai", "pake", "memakai", "gunakan", "menggunakan", "dengan", "lewat"];
/// What can stand between that and the name.
const BETWEEN: [&str; 6] = ["the", "my", "our", "your", "a", "server"];

/// Whether `before`, the words up to a server's name, say to go without it. What stands before a break
/// is of something else.
fn goes_without(before: &[String]) -> bool {
    const NOT: [&str; 10] = ["without", "never", "avoid", "skip", "dont", "jangan", "jgn", "tanpa", "bukan", "gausah"];
    const USING: [&str; 4] = ["using", "pakai", "memakai", "menggunakan"];
    const LESS: [&str; 7] = ["ever", "even", "want", "need", "you", "to", "me"];
    const NO: [&str; 6] = ["tidak", "tak", "gak", "ga", "nggak", "enggak"];
    let start = before.iter().rposition(String::is_empty).map_or(0, |at| at + 1);
    let mut before: Vec<&str> = before[start..].iter().map(String::as_str).collect();
    loop {
        while before.last().is_some_and(|word| BETWEEN.contains(word)) {
            before.pop();
        }
        match before[..] {
            [.., _, "or" | "nor" | "atau"] => before.truncate(before.len() - 2),
            [.., "stop" | "quit" | "berhenti", using] if USING.contains(&using) => return true,
            [.., "why", "not"] => return false,
            [.., "not"] => return true,
            [.., "anything" | "everything", "but"] => return true,
            _ => break,
        }
    }
    let used = before.iter().rposition(|word| !BETWEEN.contains(word) && !BEFORE.contains(word)).map_or(0, |at| at + 1);
    let end = before[..used].iter().rposition(|word| !LESS.contains(word)).map_or(0, |at| at + 1);
    let is_direct = end == used;
    match before[..end] {
        [.., "instead", "of"] | [.., "rather", "than"] | [.., "don", "t"] => true,
        [.., "shouldn" | "mustn", "t"] | [.., "do" | "should" | "must" | "rather" | "better", "not"] | [.., "let", "s", "not"] => is_direct || before[end - 2] == "do",
        [.., "no"] => !is_direct,
        [.., no, "usah" | "perlu"] => NO.contains(&no),
        [.., word] => NOT.contains(&word),
        [] => false,
    }
}

/// The words of `prompt` in lower case, without those of an address.
fn words(prompt: &str) -> impl Iterator<Item = String> + '_ {
    prompt.split_whitespace().filter(|token| !looks_like_location(token)).flat_map(words_of)
}

fn words_of(token: &str) -> impl Iterator<Item = String> + '_ {
    token.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-').filter(|word| !word.is_empty()).map(str::to_lowercase)
}

/// [`words`], with an empty one where a sentence or a part of one ends.
fn with_breaks(prompt: &str) -> Vec<String> {
    let ends = |token: &str| token.trim_end_matches(|c: char| "\"')]*`”’".contains(c)).ends_with([',', ';', '.', '!', '?', '…']);
    let of = |token: &str| words_of(token).filter(|_| !looks_like_location(token)).chain(ends(token).then(String::new)).collect::<Vec<_>>();
    prompt.split_whitespace().flat_map(of).collect()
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
    let prompt = Prompt::of(prompt);
    servers.into_iter().filter(|server| prompt.names(&server.name)).collect()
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

/// What a project has that is called after a tool: "a playwright config" is no server.
const THINGS: [&str; 14] = ["config", "configs", "configuration", "file", "files", "test", "tests", "script", "scripts", "package", "dependency", "setup", "workflow", "workflows"];

/// How the address of a site ends: "linear.app" is the server, and "playwright.config.ts" a file.
const SITES: [&str; 8] = [".app", ".com", ".io", ".dev", ".ai", ".so", ".org", ".net"];

/// Whether `token` is the name of a file: with a dot in it, and no address of a site.
fn is_a_file(token: &str) -> bool {
    let host = token.trim_matches(|c: char| !c.is_alphanumeric()).split('/').next().unwrap_or_default();
    looks_like_location(token) && token.trim_end_matches('.').contains('.') && !token.contains("://") && !SITES.iter().any(|site| host.ends_with(site))
}

/// Whether `sentence` speaks of the server called `name`, or of a tool of it (`linear_search`). Its
/// "configuration" is the server's own where it can't be reached, and a file where there is none.
fn speaks_of(sentence: &str, name: &str) -> bool {
    let is_it = |word: &str| word.strip_prefix(name).is_some_and(|rest| rest.is_empty() || rest.starts_with(['_', '-']));
    let is_out_of_reach = ["access", "connect", "available"].iter().any(|word| sentence.contains(word));
    let is_thing = |next: &str| THINGS.contains(&next) && !(is_out_of_reach && ["configuration", "setup"].contains(&next));
    let mut words = sentence.split_whitespace().flat_map(words_of).peekable();
    while let Some(word) = words.next() {
        if is_it(&word) && !words.peek().is_some_and(|next| is_thing(next)) {
            return true;
        }
    }
    false
}

/// Explicit access failures only; a generic tool error is not a reason to replay a turn.
/// A sentence counts when it is about MCP or about one of `servers` (the servers the turn
/// named), and says it cannot reach it. The names of files say nothing of a server.
pub fn access_failure_for(text: &str, servers: &[String]) -> bool {
    let names: Vec<String> = servers.iter().map(|s| s.to_lowercase()).filter(|s| !s.is_empty()).collect();
    let text = text.to_lowercase();
    text.split(['\n', '!', '?']).flat_map(|line| line.split(". ")).any(|sentence| {
        let sentence = sentence.split_whitespace().filter(|token| !is_a_file(token)).collect::<Vec<_>>().join(" ");
        let about = sentence.contains("mcp") || names.iter().any(|name| speaks_of(&sentence, name));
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
    fn a_long_prompt_is_read_once_for_all_servers() {
        let text = "lorem ipsum dolor sit amet ".repeat(4000);
        let once = std::time::Instant::now();
        let prompt = Prompt::of(&text);
        let once = once.elapsed();
        let all = std::time::Instant::now();
        assert!((0..600).all(|n| !prompt.asks_for(&format!("srv{n}"))));
        assert!(all.elapsed() < once * 10, "asking took {:?}, reading {once:?}", all.elapsed());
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
        for prompt in ["don't use linear", "don\u{2019}t use the linear server", "do not use linear for this", "do it without linear", "never call linear", "jangan pakai linear", "tanpa linear ya", "stop using linear", "instead of using linear, grep", "grep rather than linear", "I don't want you to use linear", "don't ever use linear", "you don't need to ask linear", "berhenti pakai linear", "stop using the linear server", "stop using my linear", "quit using linear", "you should not use linear", "you shouldn't use linear", "we must not use the linear mcp", "let's not use linear", "I'd rather not use linear", "no need to use linear", "don't use docs or linear", "use docs, not linear", "skip linear", "anything but linear", "tidak usah pakai linear", "ga perlu pakai linear", "gausah pakai linear", "It broke. Don't use linear."] {
            assert!(!named(prompt), "{prompt}");
        }
        for prompt in ["why can't you use linear", "don't use jira, check linear", "without linear it fails, so use linear", "I want you to use linear", "when it stops, use linear", "use linear instead of jira", "jangan, pakai linear saja", "bukan, pakai linear", "Don't. Use linear", "no, use linear", "no use linear", "shouldn't you use linear?", "why should you not just ask linear", "use jira or linear", "don't worry and use linear", "nothing but linear", "why not linear", "skip the tests with linear"] {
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
    fn an_answer_about_what_is_called_after_a_server_is_no_refusal() {
        let named = ["playwright".to_string()];
        for answer in ["I can't find a playwright config: you do not have a playwright.config.ts yet.", "I don't see any Playwright tests here.", "I don't have a file called .mcp.json. It is not available.", "I don't see a Playwright configuration here."] {
            assert!(!access_refusal_for(answer, &named), "{answer}");
        }
        for answer in ["I don't have a playwright_navigate tool.", "I can't use Playwright. The playwright server is not available", "Sorry, I don't have access to Playwright's tools.", "I cannot connect to the MCP server at https://mcp.example.com/mcp."] {
            assert!(access_refusal_for(answer, &named), "{answer}");
        }
        for answer in ["I don't have access to linear.app.", "Sorry, I cannot access https://linear.app/team from here"] {
            assert!(access_refusal_for(answer, &["linear".to_string()]), "{answer}");
        }
    }
    #[test]
    fn a_refusal_that_speaks_of_its_configuration_counts() {
        let named = ["linear".to_string()];
        for answer in ["I don't have access to a Linear configuration in this session.", "Unfortunately the Linear setup is not available in this session."] {
            assert!(access_refusal_for(answer, &named), "{answer}");
        }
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
