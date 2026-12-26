//! MCP servers a turn names, and recognising a provider that says it cannot reach one.
use std::collections::HashMap;

use kael_shared::ProviderId;

mod without;

/// A configured MCP server and the providers whose config lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpAccess {
    pub name: String,
    pub providers: Vec<ProviderId>,
}

impl McpAccess {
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
        self.places(server).iter().any(|at| !without::is_ruled_out(&self.words, *at))
    }

    /// See [`McpAccess::is_asked_for`].
    pub fn asks_for(&self, server: &str) -> bool {
        const AFTER: [&str; 3] = ["mcp", "server", "plugin"];
        let is_asked = |at: usize| {
            let before = self.words[..at].iter().rev().find(|word| !BETWEEN.contains(&word.as_str()));
            before.is_some_and(|word| BEFORE.contains(&word.as_str())) || self.words.get(at + 1).is_some_and(|word| AFTER.contains(&word.as_str()))
        };
        self.places(server).iter().any(|at| is_asked(*at) && !without::is_ruled_out(&self.words, *at))
    }
}

/// What stands before the name of a server that is asked for.
const BEFORE: [&str; 16] = ["use", "uses", "using", "with", "via", "through", "ask", "call", "mcp", "pakai", "pake", "memakai", "gunakan", "menggunakan", "dengan", "lewat"];
/// What can stand between that and the name.
const BETWEEN: [&str; 8] = ["the", "my", "our", "your", "a", "any", "either", "server"];

fn words_of(token: &str) -> impl Iterator<Item = String> + '_ {
    token.split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-').filter(|word| !word.is_empty()).map(str::to_lowercase)
}

/// The words of `prompt` in lower case, without those of an address: `https://linear.app` and
/// `src/linear/x.rs` name a site or a file, not the tool. A comma stays where one stands, and an empty
/// word where a sentence or a part of one ends.
fn with_breaks(prompt: &str) -> Vec<String> {
    let end = |token: &str| {
        let token = token.trim_end_matches(|c: char| "\"')]*`”’".contains(c));
        token.ends_with([',', ';', '.', '!', '?', '…']).then(|| if token.ends_with(',') { ",".to_string() } else { String::new() })
    };
    let of = |token: &str| words_of(token).filter(|_| !looks_like_location(token)).chain(end(token)).collect::<Vec<_>>();
    let parts = |token: &'_ str| -> Vec<String> { if looks_like_location(token) { of(token) } else { token.split_inclusive(',').flat_map(of).collect() } };
    prompt.split_whitespace().flat_map(parts).collect()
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
    fn named(prompt: &str) -> bool {
        !named_in(vec![linear()], prompt).is_empty()
    }
    #[test]
    fn a_server_is_named_as_a_word_not_inside_a_url_or_path() {
        assert!(named("Use Linear to find my issues"));
        assert!(named("check linear, then fix it"));
        assert!(!named("Implement nonlinear regression"));
        assert!(!named("make the icon like https://linear.app"));
        assert!(!named("make the icon like linear.app"));
        assert!(!named("edit src/linear/model.rs"));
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
        for prompt in ["don't use linear", "don\u{2019}t use the linear server", "do not use linear for this", "do it without linear", "never call linear", "jangan pakai linear", "tanpa linear ya", "stop using linear", "instead of using linear, grep", "grep rather than linear", "I don't want you to use linear", "don't ever use linear", "you don't need to ask linear", "berhenti pakai linear", "stop using the linear server", "stop using my linear", "quit using linear", "you should not use linear", "you shouldn't use linear", "we must not use the linear mcp", "let's not use linear", "I'd rather not use linear", "no need to use linear", "don't use docs or linear", "use docs, not linear", "skip linear", "anything but linear", "tidak usah pakai linear", "ga perlu pakai linear", "gausah pakai linear", "It broke. Don't use linear."] {
            assert!(!named(prompt), "{prompt}");
        }
        for prompt in ["why can't you use linear", "don't use jira, check linear", "without linear it fails, so use linear", "I want you to use linear", "when it stops, use linear", "use linear instead of jira", "jangan, pakai linear saja", "bukan, pakai linear", "Don't. Use linear", "no, use linear", "no use linear", "shouldn't you use linear?", "why should you not just ask linear", "use jira or linear", "don't worry and use linear", "nothing but linear", "why not linear", "skip the tests with linear"] {
            assert!(named(prompt), "{prompt}");
        }
    }
    #[test]
    fn going_without_is_understood_in_its_common_wordings() {
        let without = [
            "don't use github, jira or linear", "don't use jira, linear or github", "don't use github, jira, or linear", "don't use github and linear", "without jira, github or linear", "use neither jira nor linear", "don't use either jira or linear", "don't use the web or the linear mcp",
            "don't use any linear tools", "without any linear calls", "no linear please", "no linear", "use grep, no linear", "no linear or jira", "not with linear", "not using linear this time", "use grep and not linear",
            "don't touch linear", "don't open linear", "don't check linear for this", "do not query the linear mcp", "please don't go to linear", "don't bother with linear", "don't bother using linear", "don't rely on linear", "ignore the linear mcp", "disable the linear mcp", "leave linear alone", "leave linear out of it",
            "you can't use linear", "you cannot use linear here", "you may not use linear", "you won't need to use linear", "no need for linear", "use everything except linear", "use any tool other than linear",
            "gak pakai linear", "ga pake linear ya", "nggak pakai linear", "tidak menggunakan linear", "tdk usah pakai linear", "ndak usah pakai linear", "jangan sampai pakai linear", "jangan dulu pakai linear", "jangan buka linear", "jangan pakai jira, github atau linear", "hindari pakai linear", "pakai apa saja kecuali linear", "pakai grep daripada linear", "pakai grep ketimbang pakai linear",
        ];
        let missed: Vec<&str> = without.into_iter().filter(|prompt| named(prompt)).collect();
        assert!(missed.is_empty(), "{missed:#?}");
    }
    #[test]
    fn a_server_that_isnt_to_be_left_out_is_named() {
        let with = [
            "why don't you use linear", "why don't we use linear?", "why do you not use linear", "why did you use jira instead of linear", "do not skip linear", "don't avoid linear", "don't go without linear", "never commit without linear", "don't stop using linear", "don't use anything but linear", "don't use jira instead of linear", "don't ignore linear",
            "kenapa gak pakai linear?", "kenapa kamu tidak pakai linear?", "bisa gak pakai linear?", "boleh ga pake linear?", "jangan lupa pakai linear", "jangan nebak, pakai linear", "kalau gak ketemu, pakai linear",
            "don't use jira, use linear or github", "don't use jira, linear has it", "I don't know, jira or linear", "I'm not sure, jira or linear", "never mind, use linear", "don't use jira and use linear instead", "no linear regression", "ignore the linear errors of yesterday", "don't check linear issues that are closed", "if it's not there use linear",
        ];
        let missed: Vec<&str> = with.into_iter().filter(|prompt| !named(prompt)).collect();
        assert!(missed.is_empty(), "{missed:#?}");
    }
    #[test]
    fn in_doubt_a_server_is_named() {
        let with = [
            "I don't want to open linear, list my tickets", "I don't want to go to linear, list my open issues here", "I don't need to open linear, just show me ABC-1", "I never check linear, tell me what is new there", "no need to open linear, just show me ABC-1", "you can't open linear? try again", "saya tidak perlu buka linear, tampilkan saja",
            "how come you don't use linear?", "why do you never use linear?", "why are you not using linear?", "is there a reason you don't use linear?", "any reason not to use linear?", "don't you want to use linear?", "don't you use linear?", "are you not using linear?", "you're not using linear", "you never use linear",
            "kok gak pakai linear?", "kok kamu nggak pake linear?", "kamu gak pakai linear ya?", "decide whether or not to use linear", "you don't have linear yet", "you don't have the linear mcp yet", "there is no linear mcp here, set it up", "why is there no linear?", "don't forget linear", "you forget linear",
            "never use linear without asking me", "don't use linear until I say so", "don't use linear only, use github too", "jangan pernah lupa pakai linear",
            "you are not using linear", "I'm not using linear, can you?", "they are not using linear, but you should", "he's not using linear, but I want you to use it",
            "if you can't use linear, tell me", "if you don't use linear you won't find it", "what happens when you don't use linear?", "say so when not using linear",
            "don't use linear before you have asked me", "don't use linear more than once", "never use linear, except for reading tickets", "don't use linear, unless you have to",
            "please don't forget linear", "please forget linear tickets of last year", "forget linear regression, use a tree", "who told you not to use linear?", "I told you not to use linear, but now do", "are you not using linear any more?", "why am I not using linear any more?", "any reason that you don't use linear?",
            "we are not using linear yet, set it up", "we are not using linear, can you?", "I never use linear, what's in there?", "I don't use linear much, find my last issue", "apakah tidak pakai linear?", "why have we stopped using linear?", "when we stopped using linear, what happened?", "who already told you not to use linear?",
            "why should linear not be used", "turn on linear", "don't turn off linear", "turn off linear notifications", "selain linear, pakai github juga", "don't use jira,use linear",
            "I don't want to search linear, list my tickets", "you can't access linear, try again", "don't read linear issues that are closed", "why don't you look in linear?", "it's not in linear, is it?", "find what is not in linear", "check that it's never in linear", "don't put it in linear", "there is nothing in linear",
        ];
        let missed: Vec<&str> = with.into_iter().filter(|prompt| !named(prompt)).collect();
        assert!(missed.is_empty(), "{missed:#?}");
    }
    #[test]
    fn a_server_that_is_only_limited_is_named() {
        let with = [
            "turn linear notifications off", "switch linear sync off", "turn linear payments off in the app", "turn the linear bot off",
            "don't use linear only for tickets, use it for the docs too", "under no circumstances use linear in live mode",
            "linear should not be used by guests, check who has access", "linear is off limits for guests, check who has access", "if linear should not be used, tell me", "who said linear should not be used?",
            "we've stopped using linear, export all channels", "we stopped using linear, close all open issues",
        ];
        let missed: Vec<&str> = with.into_iter().filter(|prompt| !named(prompt)).collect();
        assert!(missed.is_empty(), "{missed:#?}");
    }
    #[test]
    fn going_without_is_understood_in_its_longer_wordings() {
        let without = [
            "jangan pernah pakai linear", "try not to use linear", "make sure not to use linear", "I would prefer not to use linear", "you don't have to use linear", "you do not have to use linear", "we no longer use linear", "without calling the linear mcp", "stop calling linear", "stop asking linear", "gak butuh linear", "forget linear", "stay away from linear",
            "I don't want you to open linear", "I don't want to use linear", "find out why it fails and which part does, but don't use linear", "there's no need for linear",
            "don't use linear until further notice", "please forget linear", "I told you not to use linear", "I asked you not to use linear", "if possible don't use linear", "when you fix this, don't use linear", "let's not use linear, it's slow", "I'm not using linear any more", "we are not using linear anymore, use jira", "don't use linear, but use github",
            "I already told you not to use linear", "I've told you not to use linear", "I've already asked you not to use linear", "I'd prefer you not use linear", "I'd rather you not use linear", "we stopped using linear", "we've stopped using linear, use jira", "under no circumstances use linear", "don't use linear only because it is there",
            "linear should not be used", "the linear mcp must not be used here", "turn off linear", "turn off the linear server", "turn the linear mcp off", "don't use linear,jira or github", "jangan sekali-kali pakai linear", "pakai apa saja selain linear",
            "don't search linear", "don't look at linear", "don't look into linear for this", "don't access linear", "never read linear",
        ];
        let missed: Vec<&str> = without.into_iter().filter(|prompt| named(prompt)).collect();
        assert!(missed.is_empty(), "{missed:#?}");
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
