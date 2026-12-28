//! Telling a key, or the example that stands for one, from the rest of a server's address and
//! arguments. When in doubt it is a key: then it is kept out of git, and still works.

use super::masked::{ends_before_a_secret, without_keys, HIDDEN};
use super::pasted::assignment;
use crate::infrastructure::mcp_project_file::McpSpec;

/// Words that name a secret in a flag (`--api-key`), a variable (`GITHUB_TOKEN`) or a query
/// (`?token=`).
const NAMES: [&str; 26] = [
    "key", "apikey", "token", "secret", "password", "passwd", "pwd", "pass", "passphrase", "passcode", "pat", "auth", "authorization", "bearer", "credential", "credentials", "header", "headers", "jwt",
    "cookie", "sig", "signature", "pin", "pw", "otp", "seed",
];

/// Last words of names that only sound like one: `--token-limit`, `--key-file`, `--token-env`, `--password-stdin`.
const NOT_NAMES: [&str; 9] = ["limit", "file", "path", "count", "type", "id", "env", "var", "stdin"];

/// What a setting named like a secret holds when it is a switch: `--auth none`.
const NOT_SECRETS: [&str; 4] = ["none", "true", "false", "null"];

/// Whether `name` says that its value is a secret: one of its words is in [`NAMES`]. `apiKey`
/// has the words `api` and `key`.
pub(super) fn names_a_secret(name: &str) -> bool {
    let mut spaced = String::new();
    let mut before = ' ';
    for c in name.chars() {
        if c.is_ascii_uppercase() && before.is_ascii_lowercase() {
            spaced.push(' ');
        }
        spaced.push(c.to_ascii_lowercase());
        before = c;
    }
    let words: Vec<&str> = spaced.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let ends = |word: &str| ["apikey", "token", "secret", "password"].iter().any(|end| word.ends_with(end));
    words.last().is_some_and(|last| !NOT_NAMES.contains(last)) && words.iter().any(|word| NAMES.contains(word) || ends(word))
}

/// Whether the word after the flag `word` is a secret: `--api-key`, `-H`; not `--no-auth`.
pub(super) fn is_a_secrets_flag(word: &str) -> bool {
    word == "-H" || word.starts_with('-') && !word.contains('=') && !word.starts_with("--no-") && !word.starts_with("--skip-") && names_a_secret(word)
}

/// Whether `word` can be the value of a secret, and not a variable's name, a switch's word or
/// the next flag. A key may start with a `-` too.
pub(super) fn is_a_secrets_value(word: &str) -> bool {
    let flag = word.starts_with("--") || word.starts_with('-') && word.chars().count() < 3;
    !is_a_reference(word) && !flag && !NOT_SECRETS.contains(&word)
}

/// Whether `value` is only a variable's name (`$KEY`, `${KEY}`), which is filled in when the
/// server starts, or no value at all. A password may start with a `$` too, so a name without
/// braces has capitals only.
pub(super) fn is_a_reference(value: &str) -> bool {
    let value = value.strip_prefix("Bearer ").unwrap_or(value);
    let Some(name) = value.strip_prefix('$') else { return value.is_empty() };
    let braced = name.strip_prefix('{').and_then(|n| n.strip_suffix('}'));
    is_a_name(braced.unwrap_or(name)) && (braced.is_some() || !name.contains(|c: char| c.is_ascii_lowercase()))
}

fn is_a_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Whether `text` holds a long run of letters and digits mixed, or a UUID, as keys do and words
/// do not. A commit or an image's digest is neither.
pub(super) fn has_a_token(text: &str) -> bool {
    if text.len() < 16 {
        return false;
    }
    let mixed = |run: &str| run.contains(|c: char| c.is_ascii_digit()) && run.contains(|c: char| c.is_ascii_alphabetic());
    let version = |run: &str| [40, 64].contains(&run.len()) && run.chars().all(|c| c.is_ascii_hexdigit()) && ["@", "sha256:", "#"].iter().any(|mark| text.contains(&format!("{mark}{run}")));
    let uuid = |part: &str| part.split('-').map(str::len).eq([8, 4, 4, 4, 12]) && part.chars().all(|c| c == '-' || c.is_ascii_hexdigit());
    text.split(|c: char| !c.is_ascii_alphanumeric()).any(|run| run.len() >= 16 && mixed(run) && !version(run))
        || text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-').any(uuid)
}

/// Whether `text` carries a password, as `user:pass@host` and `redis://:pass@host` do.
/// `npm:name@1.0` does not.
fn has_a_login(text: &str) -> bool {
    if !text.contains('@') || !text.contains(':') {
        return false;
    }
    text.split_whitespace().any(|word| {
        let address = word.split_once("://");
        let host = address.map_or(word, |(_, rest)| rest).split(['/', '?']).next().unwrap_or_default();
        let login = host.rsplit_once('@').and_then(|(login, _)| login.split_once(':'));
        login.is_some_and(|(user, password)| !is_a_reference(password) && (address.is_some() || !["npm", "jsr", "file", "workspace", ""].contains(&user)))
    })
}

/// `text` cut where one setting in it ends: at spaces, quotes, brackets, and what separates
/// the parts of a query or a connection string.
fn pieces(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || "{}[]();,&?#".contains(c)).filter(|piece| !piece.is_empty())
}

/// Whether one of `words` names a secret and has its value after it: `--api-key abc`,
/// `KEY=abc`, `{"key": "abc"}`, `Authorization: Bearer abc`.
fn sets_a_secret(words: &[&str]) -> bool {
    if let [word] = words {
        if !word.contains(['=', ':']) && !word.contains(|c: char| c.is_whitespace() || "{}[]();,&?#".contains(c)) {
            return false;
        }
    }
    let unquoted: Vec<String> = words.iter().map(|word| word.replace(['"', '\''], "").replace("${", "$")).collect();
    let pieces: Vec<&str> = unquoted.iter().flat_map(|word| pieces(word)).collect();
    pieces.iter().enumerate().any(|(at, piece)| {
        let parts: Vec<&str> = piece.split(['=', ':']).collect();
        let inside = parts.windows(2).any(|pair| names_a_secret(pair[0]) && is_a_secrets_value(pair[1]));
        let open = parts.len() > 1 && parts.last() == Some(&"") && names_a_secret(parts[parts.len() - 2]);
        let flag = parts.len() == 1 && is_a_secrets_flag(piece);
        inside || (open || flag) && pieces.get(at + 1).is_some_and(|value| is_a_secrets_value(value))
    })
}

fn words(spec: &McpSpec) -> Vec<&str> {
    match spec {
        McpSpec::Http { url } => vec![url],
        McpSpec::Stdio { command, args, .. } => std::iter::once(command).chain(args).map(String::as_str).collect(),
    }
}

pub(super) fn holds_a_key(word: &str) -> bool {
    sets_a_secret(&[word]) || has_a_login(word) || has_a_token(word)
}

/// Whether the address, the command or an argument of `spec` looks like it holds a key.
pub(super) fn in_target(spec: &McpSpec) -> bool {
    in_words(&words(spec))
}

/// Whether `new` has a key that the words of `old` have not: one that is there already may stay,
/// also in another place.
pub(super) fn adds_one(old: &[&str], new: &[&str]) -> bool {
    let mut keys = Vec::new();
    let mut before = Vec::new();
    for word in old {
        before.push(*word);
        let flag = !word.contains('=') && (word.starts_with("--") || word.starts_with('-') && word.chars().count() < 3);
        if in_words(&before) && !flag && !ends_before_a_secret(word) {
            keys.push(*word);
            before.pop();
            before.push("$THERE");
        }
    }
    in_words(&new.iter().map(|word| if keys.contains(word) { "$THERE" } else { word }).collect::<Vec<_>>())
}

/// [`in_target`], for its words.
pub(super) fn in_words(words: &[&str]) -> bool {
    sets_a_secret(words) || words.iter().any(|word| has_a_login(word) || has_a_token(word)) || sets_a_value(words) || without_keys(words).contains(HIDDEN)
}

/// Whether one of `words` gives a program that the command starts an environment value, as
/// `docker run -e NAME=value` does.
fn sets_a_value(words: &[&str]) -> bool {
    let value = |word: &str| assignment(word).is_some_and(|(_, value)| !is_a_reference(&value));
    words.windows(2).any(|pair| ["-e", "--env"].contains(&pair[0]) && value(pair[1])) || words.iter().any(|word| ["--env=", "-e"].iter().any(|flag| word.strip_prefix(flag).is_some_and(value)))
}

/// Whether `value` is what a README has where the person's own value goes: `<your key>`,
/// `YOUR_API_KEY`, `sk-xxxxxxxx`, or something that only an editor (`${input:key}`,
/// `${workspaceFolder}`) or a shell (`$(cat key)`) fills in.
pub(super) fn example_value(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let starts = |start: &str| lower.match_indices(start).any(|(at, _)| !lower[..at].ends_with(|c: char| c.is_ascii_alphanumeric()));
    let bracketed = value.split_once('<').is_some_and(|(_, rest)| rest.contains('>'));
    let filled_by_an_editor = value.split("${").skip(1).any(|rest| rest.split('}').next().is_some_and(|name| name.starts_with("workspace") || name.contains(':') && !name.contains(":-")));
    bracketed || filled_by_an_editor || has_a_blank(value) || ["your_", "your-", "your ", "your.", "replace_me", "replace-me", "replace_with", "replace-with", "changeme", "path/to/", "users/username"].iter().any(|s| starts(s)) || value.contains("$(") || value.contains('`') || ["xxxx", "****"].iter().any(|s| lower.contains(s)) || ["-here", "_here"].iter().any(|s| lower.ends_with(s)) || (lower.ends_with("...") || lower.ends_with('…')) && !lower.contains('/')
}

/// Whether `value` has a name in capitals in brackets, as in `https://x.dev/{API_KEY}/mcp`.
fn has_a_blank(value: &str) -> bool {
    [('{', '}'), ('[', ']')].iter().any(|(open, close)| {
        value.match_indices(*open).any(|(at, _)| {
            let name = value[at + 1..].split(*close).next().unwrap_or_default();
            !value[..at].ends_with('$') && value[at + 1..].contains(*close) && name.len() > 3 && name.chars().all(|c| c.is_ascii_uppercase() || c == '_')
        })
    })
}

/// The part of `text` that is the example: `{API_KEY}` or `YOUR_KEY` in an address.
fn example_part(text: &str) -> &str {
    let part = if text.contains("://") { text.split('/').find(|part| example_value(part)).unwrap_or(text) } else { text };
    let bracketed = [('{', '}'), ('[', ']'), ('<', '>')].iter().find_map(|(open, close)| {
        let start = part.find(*open)?;
        let end = start + part[start..].find(*close)? + 1;
        Some(&part[start..end]).filter(|part| example_value(part))
    });
    let words = || part.split(|c: char| !c.is_ascii_alphanumeric() && !"_-*…".contains(c));
    bracketed.or_else(|| words().find(|word| example_value(word))).unwrap_or(part)
}

/// The first address, command or argument of `spec` that is still an example.
pub(super) fn example_in(spec: &McpSpec) -> Option<String> {
    if matches!(spec, McpSpec::Stdio { command, .. } if ["sh", "bash", "zsh"].contains(&command.rsplit('/').next().unwrap_or_default())) {
        return None;
    }
    words(spec).into_iter().flat_map(|word| word.split(['?', '&'])).find(|part| example_value(part)).map(|part| example_part(part).to_string())
}
