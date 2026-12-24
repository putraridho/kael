//! A server's command or address with its secrets masked. The engine finds the ones that look like a
//! key; here go the ones that stand where secrets do, whatever they look like. When in doubt, it is
//! masked.

use kael_embed as engine;

/// What stands in a secret's place.
pub const MASK: &str = "•••";

/// What a name has in it that says its value is a secret.
const SECRET_NAMES: [&str; 9] = ["key", "token", "secret", "passw", "pwd", "credential", "auth", "bearer", "cookie"];

/// What may stand between a header's name and its secret.
const SCHEMES: [&str; 5] = ["bearer", "basic", "token", "digest", "apikey"];

/// The options whose value is a header, which can have spaces.
const HEADER_OPTIONS: [&str; 3] = ["-H", "--header", "--headers"];

/// What the next word is, as the ones before it say.
#[derive(Clone, Copy, PartialEq)]
enum Next {
    Plain,
    /// The value of the option before it.
    Value,
    /// A header, which starts with its name.
    Header,
    /// The first word of a secret.
    Secret,
    /// More of a secret, if it isn't another option or an address.
    More,
}

/// `command` in one line, with every secret masked.
pub fn masked(command: &str) -> String {
    let plain = engine::redact(command).replace("[REDACTED] (private key)", MASK).replace("[REDACTED]", MASK);
    let mut out: Vec<String> = Vec::new();
    let mut next = Next::Plain;
    for word in plain.split_whitespace() {
        let word: String = word.chars().filter(|c| !c.is_control()).collect();
        let stands = is_option(&word) || word.contains("://");
        next = match next {
            Next::Secret if is_scheme(&word) => Next::Secret,
            Next::Secret => Next::More,
            Next::More if !stands => Next::More,
            Next::Value if !is_option(&word) => {
                out.push(MASK.to_owned());
                Next::Plain
            }
            Next::Header => {
                let (shown, after) = header(&word);
                out.push(shown);
                after
            }
            _ => {
                let (shown, after) = of_word(&word);
                out.push(shown);
                after
            }
        };
    }
    out.join(" ")
}

fn is_option(word: &str) -> bool {
    word.starts_with("--") || word.len() == 2 && word.starts_with('-')
}

fn is_scheme(word: &str) -> bool {
    SCHEMES.iter().any(|scheme| word.eq_ignore_ascii_case(scheme))
}

fn is_secret_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SECRET_NAMES.iter().any(|secret| name.contains(secret)) || name.ends_with("pass")
}

/// `Name: value` with the value masked, and whether more of it comes.
fn header(word: &str) -> (String, Next) {
    match word.split_once(':') {
        Some((name, "")) => (format!("{name}: {MASK}"), Next::Secret),
        Some((name, value)) => (format!("{name}: {MASK}"), if is_scheme(value) { Next::Secret } else { Next::More }),
        None => (MASK.to_owned(), Next::More),
    }
}

/// A word by itself, and what it says of the next one.
fn of_word(word: &str) -> (String, Next) {
    if HEADER_OPTIONS.contains(&word) {
        return (word.to_owned(), Next::Header);
    }
    if let Some((option, value)) = word.split_once('=').filter(|(option, _)| HEADER_OPTIONS.contains(option)) {
        let (shown, next) = header(value);
        return (format!("{option}={shown}"), next);
    }
    match word.split_once(['=', ':']) {
        Some((name, _)) if is_secret_name(name) => {
            if word[name.len()..].starts_with(':') {
                return header(word);
            }
            (format!("{name}={MASK}"), Next::Plain)
        }
        None if word.starts_with('-') && is_secret_name(word) => (word.to_owned(), Next::Value),
        None if matches!(word, "-u" | "--user") => (word.to_owned(), Next::Value),
        None if is_opaque(word) => (MASK.to_owned(), Next::Plain),
        _ => (address(word), Next::Plain),
    }
}

/// `word` with the secrets of the address in it masked: who signs in, each value asked with, and a
/// part of the path that looks made up by a machine.
fn address(word: &str) -> String {
    let Some(at) = word.find("://").map(|at| at + 3) else { return word.to_owned() };
    let (scheme, mut rest) = word.split_at(at);
    let mut out = scheme.to_owned();
    let host = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let no_port = host.rsplit_once(':').is_some_and(|(_, port)| !port.chars().all(|c| c.is_ascii_digit()));
    let user = host.rfind('@').or_else(|| rest.rfind('@').filter(|_| no_port));
    if let Some(end) = user {
        out.push_str(MASK);
        rest = &rest[end..];
    }
    let (rest, fragment) = rest.split_once('#').map_or((rest, None), |(rest, fragment)| (rest, Some(fragment)));
    let (path, query) = rest.split_once('?').map_or((rest, None), |(path, query)| (path, Some(query)));
    let parts: Vec<&str> = path.split('/').map(|part| if is_opaque(part) { MASK } else { part }).collect();
    out.push_str(&parts.join("/"));
    if let Some(query) = query {
        let asked = query.split('&').map(|pair| pair.split_once('=').map_or(MASK.to_owned(), |(name, _)| format!("{name}={MASK}")));
        out.push('?');
        out.push_str(&asked.collect::<Vec<_>>().join("&"));
    }
    if fragment.is_some() {
        out.push('#');
        out.push_str(MASK);
    }
    out
}

/// Whether `word` looks like a machine made it up: long, and with digits as no name has them.
fn is_opaque(word: &str) -> bool {
    let count = |is: fn(&char) -> bool| word.chars().filter(is).count();
    let digits = count(char::is_ascii_digit);
    let mixed = digits > 0 && count(char::is_ascii_uppercase) > 0 && count(char::is_ascii_lowercase) > 0;
    word.len() >= 20 && (digits >= 4 || mixed) && word.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '='))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_masked_wherever_it_stands() {
        for (command, shown) in [
            ("https://me:hush@x.dev/mcp", "https://•••@x.dev/mcp"),
            ("https://hush@x.dev/mcp", "https://•••@x.dev/mcp"),
            ("run postgres://me:hu/sh@db:5432/app", "run postgres://•••@db:5432/app"),
            ("https://x.dev:8080/mcp?key=hush&b=hush#hush", "https://x.dev:8080/mcp?key=•••&b=•••#•••"),
            ("https://x.dev/mcp?hush", "https://x.dev/mcp?•••"),
            ("https://x.dev/s/hush0123456789012345/mcp", "https://x.dev/s/•••/mcp"),
            ("npx mcp-remote https://x.dev/mcp --header Authorization: Bearer hush --port 1", "npx mcp-remote https://x.dev/mcp --header Authorization: ••• --port 1"),
            ("npx r --header Authorization:hush", "npx r --header Authorization: •••"),
            ("npx r --header=X-Mine: hush hush https://x.dev", "npx r --header=X-Mine: ••• https://x.dev"),
            ("npx r -H X-Mine:Basic -hush -y", "npx r -H X-Mine: ••• -y"),
            ("npx r --header hush", "npx r --header •••"),
            ("sh -c \"curl -s -d a 'Authorization: Bearer hush'\"", "sh -c \"curl -s -d a 'Authorization: •••"),
            ("run --api-key hush --port 3000", "run --api-key ••• --port 3000"),
            ("run --apiKey=hush server.js", "run --apiKey=••• server.js"),
            ("run --password -hush", "run --password •••"),
            ("curl -u me:hush x", "curl -u ••• x"),
            ("docker run -e GITHUB_TOKEN=hush ghcr.io/a/b", "docker run -e GITHUB_TOKEN=••• ghcr.io/a/b"),
            ("run DB_PASS=hush DB_URL=redis://:hush@db", "run DB_PASS=••• DB_URL=redis://•••@db"),
            ("run sk-ant-api03-hushhushhushhushhushhush", "run •••"),
            ("run hush0123456789012345", "run •••"),
        ] {
            assert_eq!(masked(command), shown, "{command}");
            assert!(!masked(command).contains("hush"), "{command}");
            assert_eq!(masked(shown), shown, "masked twice: {command}");
        }
    }

    #[test]
    fn what_is_no_secret_is_shown() {
        for plain in [
            "",
            "npx -y @modelcontextprotocol/server-filesystem /home/me/projects",
            "https://mcp.linear.app/mcp",
            "http://localhost:3845/mcp",
            "docker run -i --rm -e GITHUB_PERSONAL_ACCESS_TOKEN ghcr.io/github/github-mcp-server",
            "uvx mcp-server-fetch@2025.4.7 --port 8000",
            "https://esm.sh/@scope/server",
        ] {
            assert_eq!(masked(plain), plain);
        }
        assert_eq!(masked("run\u{1b}[2J\n  it"), "run[2J it");
    }
}
