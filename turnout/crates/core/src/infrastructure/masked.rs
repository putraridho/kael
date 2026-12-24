//! A server's command or address, with only the parts that say which one it is: its program, the
//! package, script or image it runs, the names of its options, and who an address belongs to. A
//! value can be a secret whatever it looks like, so the ones that aren't plainly none are masked.

use kael_embed as engine;

/// What stands in a secret's place.
pub const MASK: &str = "•••";

/// What a name has in it that says what follows is a secret.
const SECRET_NAMES: [&str; 9] = ["key", "token", "secret", "pass", "pwd", "credential", "auth", "bearer", "cookie"];

/// Options that take no value, so what follows is a word of its own.
const ALONE: [&str; 18] = [
    "-y", "--yes", "-i", "-t", "-it", "-ti", "--rm", "--interactive", "--tty", "-q", "--quiet", "-v", "--verbose", "--stdio",
    "--read-only", "--no-install", "--isolated", "-d",
];

/// Options whose value is the package, the module or the image that runs.
const NAMES: [&str; 5] = ["-m", "--package", "--from", "--with", "--python"];

/// `command` in one line, with every value that may be a secret masked.
pub fn masked(command: &str) -> String {
    let plain = engine::redact(command).replace("[REDACTED] (private key)", MASK).replace("[REDACTED]", MASK);
    let mut out: Vec<String> = Vec::new();
    // The option before a word, which may be its value.
    let mut option: Option<String> = None;
    // Once an option had a value a bare word may be more of that.
    let mut loose = false;
    // Once that option was for a secret, no bare word is shown until the next option.
    let mut hiding = false;
    for word in plain.split_whitespace() {
        let word: String = word.chars().filter(|c| !c.is_control()).collect();
        let before = option.take();
        // "-p" is a password, but for these it is the package; "-u" is who signs in, but not here.
        let runs = |names: &[&str]| out.iter().any(|word| names.contains(&word.rsplit(['/', '\\']).next().unwrap_or_default()));
        let of_name = before.as_deref().is_some_and(|name| NAMES.contains(&name) || name == "-p" && runs(&["npx", "bunx", "npm"]));
        let secret = !of_name && before.as_deref().is_some_and(is_secret_name);
        hiding = secret || hiding && !word.starts_with('-');
        let shown = if secret {
            loose = true;
            MASK.to_owned()
        } else if word.starts_with('-') {
            let (shown, alone) = of_option(&word);
            loose |= shown.ends_with(MASK);
            hiding = word.split_once('=').is_some_and(|(name, _)| is_secret_name(name));
            let alone = alone || word == "-u" && runs(&["python", "python3"]);
            option = (!alone).then_some(word);
            shown
        } else if word.contains("://") {
            address(&word)
        } else if hiding {
            MASK.to_owned()
        } else {
            let is_value = before.is_some() && !of_name;
            loose |= is_value;
            match is_value {
                true => value(&word, before.as_deref()),
                false if is_plain(&word) && (!loose || of_name || stands_for_itself(&word)) => word,
                false => value(&word, None),
            }
        };
        if shown != MASK || out.last().is_none_or(|last| last != MASK) {
            out.push(shown);
        }
    }
    out.join(" ")
}

/// An option by its name, and whether what follows is no value of it.
fn of_option(word: &str) -> (String, bool) {
    if let Some((name, value)) = word.split_once('=') {
        let port = is_number(value) && is_port(name);
        return (format!("{name}={}", if port { value } else { MASK }), true);
    }
    // "-phush": a value right after the letter.
    let joined = !word.starts_with("--") && word.len() > 2 && !ALONE.contains(&word);
    if joined || word.chars().any(|c| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))) || is_opaque(word) {
        let name: String = word.chars().take(2).collect();
        return (format!("{name}{MASK}"), false);
    }
    (word.to_owned(), ALONE.contains(&word))
}

/// The value of `option`, which isn't for a secret: shown when it is a port, a path, or the name
/// of a setting that goes along.
fn value(word: &str, option: Option<&str>) -> String {
    if let Some((name, _)) = word.split_once('=').filter(|(name, _)| is_setting(name)) {
        return format!("{name}={MASK}");
    }
    let path = word.starts_with(['/', '~']) || word.starts_with("./");
    let path = path && word.chars().all(|c| c.is_ascii_alphanumeric() || "/._:~-".contains(c)) && !word.split('/').any(is_opaque);
    let plain = option.is_some_and(|name| is_number(word) && is_port(name) || is_setting(word) && matches!(name, "-e" | "--env"));
    if plain || path { word.to_owned() } else { MASK.to_owned() }
}

/// "3000".
fn is_number(word: &str) -> bool {
    (1..=5).contains(&word.len()) && word.chars().all(|c| c.is_ascii_digit())
}

fn is_port(name: &str) -> bool {
    name.to_ascii_lowercase().contains("port") && !is_secret_name(name)
}

/// "GITHUB_TOKEN", without what it is set to.
fn is_setting(word: &str) -> bool {
    word.contains('_') && word.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

fn is_secret_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SECRET_NAMES.iter().any(|secret| name.contains(secret)) || matches!(name.as_str(), "-u" | "--user" | "-p" | "-pw" | "--pw" | "--pin" | "--pat" | "--otp" | "--dsn")
}

/// Whether `word` can be the name of a program, a package, a script or an image: no sign of who
/// signs in, of a value, or of a machine that made it up.
fn is_plain(word: &str) -> bool {
    let signs = word.chars().all(|c| c.is_ascii_alphanumeric() || "/._@:~+-\\".contains(c));
    // "@scope/name@1.2", and "image:tag" or "C:\path".
    let at = word.trim_start_matches('@').split_once('@');
    let version = at.is_none_or(|(name, version)| !name.contains(':') && !version.contains([':', '/']));
    signs && version && word.matches(':').count() < 2 && !word.split(['/', ':', '@']).any(is_opaque)
}

/// Whether `word` can't be more of a value with spaces: it is a path, a package or a file.
fn stands_for_itself(word: &str) -> bool {
    word.contains('/') && !word.contains(':') || word.starts_with('@') || [".js", ".mjs", ".ts", ".py", ".sh", ".jar"].iter().any(|end| word.ends_with(end))
}

/// `word` with the secrets of the address in it masked: who signs in, what it is asked with, and
/// each part of the path that isn't a plain short name.
fn address(word: &str) -> String {
    let Some(at) = word.find("://").map(|at| at + 3) else { return MASK.to_owned() };
    let (scheme, mut rest) = word.split_at(at);
    if !scheme.trim_end_matches("://").chars().all(|c| c.is_ascii_alphanumeric() || c == '+') {
        return MASK.to_owned();
    }
    let mut out = scheme.to_owned();
    let host = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let no_port = host.rsplit_once(':').is_some_and(|(_, port)| !port.chars().all(|c| c.is_ascii_digit()));
    // A password can have a "/" in it, so the last "@" of all counts then, and also where a
    // package's name has one.
    let user = host.rfind('@').or_else(|| rest.split(['?', '#']).next().and_then(|rest| rest.rfind('@')).filter(|at| no_port || rest[..*at].contains(':')));
    if let Some(end) = user {
        out.push_str(MASK);
        rest = &rest[end..];
    }
    let (rest, fragment) = rest.split_once('#').map_or((rest, None), |(rest, fragment)| (rest, Some(fragment)));
    let (path, query) = rest.split_once('?').map_or((rest, None), |(path, query)| (path, Some(query)));
    let mut secret = false;
    let mut parts = path.split('/');
    out.push_str(parts.next().unwrap_or_default());
    for part in parts {
        let plain = !secret && part.len() < 32 && part.chars().all(|c| c.is_ascii_alphanumeric() || "._@~-".contains(c)) && !is_opaque(part) && !is_long_word(part);
        secret = is_secret_name(part);
        out.push('/');
        out.push_str(if plain { part } else { MASK });
    }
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

/// Whether `word` is one run of letters longer than names are.
fn is_long_word(word: &str) -> bool {
    word.len() >= 24 && word.chars().all(|c| c.is_ascii_alphanumeric())
}

/// Whether `word` looks like a machine made it up: long, and with digits as no name has them.
fn is_opaque(word: &str) -> bool {
    let count = |is: fn(&char) -> bool| word.chars().filter(is).count();
    let digits = count(char::is_ascii_digit);
    let mixed = digits > 0 && count(char::is_ascii_uppercase) > 0 && count(char::is_ascii_lowercase) > 0;
    word.len() >= 20 && (digits >= 4 || mixed) || is_long_word(word)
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
            ("run postgres://me:12/34hush@db/app", "run postgres://•••@db/app"),
            ("https://x.dev:8080/mcp?key=hush&b=hush#hush", "https://x.dev:8080/mcp?key=•••&b=•••#•••"),
            ("https://x.dev/mcp?hush", "https://x.dev/mcp?•••"),
            ("https://x.dev/s/hush0123456789012345/mcp", "https://x.dev/s/•••/mcp"),
            ("https://x.dev/bot1234:hush/", "https://x.dev/•••/"),
            ("https://x.dev/token/hush/a", "https://x.dev/token/•••/a"),
            ("https://x.dev/key=hush/a;token=hush", "https://x.dev/•••/•••"),
            ("https://x.dev/hushhushhushhushhushhush/mcp", "https://x.dev/•••/mcp"),
            ("npx mcp-remote https://x.dev/mcp --header Authorization: Bearer hush --port 1", "npx mcp-remote https://x.dev/mcp --header ••• --port 1"),
            ("npx r --header=X-Mine: hush hush https://x.dev", "npx r --header=••• ••• https://x.dev"),
            ("sh -c \"curl -s -b s=hush 'Authorization: Bearer hush'\"", "sh -c ••• -s -b •••"),
            ("run --api-key hush --port 3000", "run --api-key ••• --port 3000"),
            ("run --apiKey=hush server.js", "run --apiKey=••• •••"),
            ("run --password -hush", "run --password •••"),
            ("run --password my hush pass --port 1", "run --password ••• --port 1"),
            ("db --password 12345 --port 80", "db --password ••• --port 80"),
            ("db --password=12345 --code 1234 --pin=12", "db --password=••• --code ••• --pin=•••"),
            ("db --password HUNTER_2 --code HUNTER_2", "db --password ••• --code •••"),
            ("db --token /abc/hush --secret ~hush --auth ./hush", "db --token ••• --secret ••• --auth •••"),
            ("db --password my /hush 123 A_B", "db --password •••"),
            ("db --password=my /hush 123", "db --password=••• •••"),
            ("db --token https://hush.dev/x", "db --token •••"),
            ("mysql-mcp -u root -p /hush", "mysql-mcp -u ••• -p •••"),
            ("run --passphrase hush --pat hush --jwt hush", "run --passphrase ••• --pat ••• --jwt •••"),
            ("run --user=me:hush -ume:hush -phush -pw hush", "run --user=••• -u••• -p••• -p••• •••"),
            ("run -HX-Mine:hush", "run -H•••"),
            ("curl -u me:hush x", "curl -u •••"),
            ("run --dsn me:hush@tcp(db:3306)/app", "run --dsn •••"),
            ("run --proxy me:hush@proxy:8080", "run --proxy •••"),
            ("run jdbc:oracle:thin:me/hush@db", "run •••"),
            ("run Server=db;Uid=sa;Pwd=hush;", "run •••"),
            ("run --config {\"region\":\"eu\",\"linearKey\":\"hush\"}", "run --config •••"),
            ("docker run -e GITHUB_TOKEN=hush ghcr.io/a/b", "docker run -e GITHUB_TOKEN=••• ghcr.io/a/b"),
            ("run DB_PASS=hush DB_URL=redis://:hush@db", "run DB_PASS=••• •••"),
            ("run sk-ant-api03-hushhushhushhushhushhush", "run •••"),
            ("run hush0123456789012345", "run •••"),
        ] {
            assert_eq!(masked(command), shown, "{command}");
            assert!(!masked(command).contains("hush"), "{command}");
        }
    }

    #[test]
    fn what_says_which_server_it_is_is_shown() {
        for plain in [
            "",
            "npx -y @modelcontextprotocol/server-filesystem /home/me/projects",
            "https://mcp.linear.app/mcp",
            "http://localhost:3845/mcp",
            "docker run -i --rm -e GITHUB_PERSONAL_ACCESS_TOKEN ghcr.io/github/github-mcp-server",
            "uvx mcp-server-fetch@2025.4.7 --port 8000",
            "python -m mcp_server --port 80",
            "node /home/me/tokens/server.js --stdio",
            "npx --package @scope/tools serve",
            "npx -p @scope/tools serve",
            "/usr/bin/python3 -u server.py --transport /tmp/x",
            "https://esm.sh/@scope/server",
        ] {
            assert_eq!(masked(plain), plain);
        }
        assert_eq!(masked("run\u{1b}[2J\n  it"), "••• it");
    }
}
