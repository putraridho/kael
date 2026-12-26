//! A server's command or address, or what a provider says of it, as it may stand on the screen:
//! with what looks like a key hidden and the rest readable. When in doubt it is hidden.

use serde_json::Value;

use super::secrets::{has_a_token, holds_a_key, is_a_reference, is_a_secrets_flag, is_a_secrets_value, names_a_secret};

/// What stands for a key on the screen.
pub(super) const HIDDEN: &str = "••••";

/// What stands before the key in an `Authorization` header.
const SCHEMES: [&str; 4] = ["basic", "bearer", "digest", "token"];

/// What the words before say of the next one.
enum Next {
    Plain,
    Secret,
    /// The value of `-u`, which holds a key when it is `user:password`.
    Login,
    /// Inside a secret's quotes, which this closes.
    Quoted(char),
    /// The line of a shell (`sh -c`), which has settings and commands in it.
    Shell,
}

/// `words` as a line, with what looks like a key hidden.
pub fn without_keys(words: &[&str]) -> String {
    hidden(words, false)
}

/// [`without_keys`], where a quote can go on from one word to the next when `is_a_line`.
fn hidden(words: &[&str], is_a_line: bool) -> String {
    let mut shown: Vec<String> = Vec::new();
    let mut next = Next::Plain;
    let mut open = None;
    for word in words {
        open = open_after(word, open.filter(|_| is_a_line));
        let goes_on = open.map_or(Next::Plain, Next::Quoted);
        let hide = match next {
            Next::Plain | Next::Shell => false,
            Next::Secret => is_a_secrets_value(unquoted(word)),
            Next::Login => word.contains(':') && !word.contains("://"),
            Next::Quoted(_) => true,
        };
        if hide {
            next = match next {
                Next::Quoted(quote) => open_after(word, Some(quote)).map_or(Next::Plain, Next::Quoted),
                _ if SCHEMES.contains(&bare(word).to_ascii_lowercase().as_str()) => Next::Secret,
                _ if says_a_secret_follows(word) => Next::Secret,
                _ => goes_on,
            };
            if shown.last().is_none_or(|last| !last.ends_with(HIDDEN)) {
                shown.push(HIDDEN.into());
            }
            continue;
        }
        let seen = match word.strip_prefix("-p") {
            _ if matches!(next, Next::Shell) => text_without_keys(word),
            Some(password) if is_a_secrets_value(unquoted(password)) && takes_a_password(&shown) => {
                next = goes_on;
                shown.push(format!("-p{HIDDEN}"));
                continue;
            }
            _ => without_key(word),
        };
        next = match word.split_once('=') {
            Some(_) if seen.ends_with(HIDDEN) => goes_on,
            _ if ["--user", "--login"].contains(word) || is_a_login_flag(word) => Next::Login,
            _ if ["-c", "-lc", "-ic", "/c", "/C"].contains(word) => Next::Shell,
            _ if *word == "-p" && takes_a_password(&shown) => Next::Secret,
            _ if says_a_secret_follows(word) => Next::Secret,
            _ => Next::Plain,
        };
        shown.push(seen);
    }
    shown.join(" ")
}

/// [`without_keys`] for a sentence or a shell's line.
pub fn text_without_keys(text: &str) -> String {
    hidden(&text.split_whitespace().collect::<Vec<_>>(), true)
}

/// The entry of a server or of a hook with every value hidden that could be a key, however deep:
/// those of an environment and of headers, and what is named like one. The name of a variable stays, and so does what gets a key
/// (`headersHelper`).
pub fn entry_without_keys(entry: &Value) -> Value {
    let entry = match entry {
        Value::Object(entry) => entry,
        Value::Array(all) => return all.iter().map(entry_without_keys).collect::<Vec<_>>().into(),
        _ => return entry.clone(),
    };
    let holds_keys = |key: &str| {
        let low = key.to_ascii_lowercase();
        !["helper", "_vars"].iter().any(|end| low.ends_with(end)) && (names_a_secret(key) || ["env", "header"].iter().any(|word| low.contains(word)))
    };
    let names_variables = |key: &str| key == "env_http_headers" || ["_env_var", "env_vars"].iter().any(|end| key.ends_with(end));
    entry.iter().map(|(key, value)| (key.clone(), if names_variables(key) { with_variables(value) } else if holds_keys(key) { without_values(value) } else { entry_without_keys(value) })).collect::<serde_json::Map<_, _>>().into()
}

/// `value`, which is to name variables, as it is; what doesn't look like such a name is hidden, since a key
/// can stand there by mistake: `GITHUB_TOKEN` and `my_token`, but not `hunter2` or anything with 20 letters and digits in a row.
fn with_variables(value: &Value) -> Value {
    let has = |text: &str, is: fn(char) -> bool| text.contains(is);
    let is_written_as_one = |text: &str| !has(text, |c| c.is_ascii_lowercase()) || text.contains('_') && !has(text, |c| c.is_ascii_digit());
    let has_words = |text: &str| text.split('_').all(|word| word.len() < 20);
    let is_a_variable = |text: &str| has_words(text) && !text.starts_with(|c: char| c.is_ascii_digit()) && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && is_written_as_one(text) && !holds_a_key(text);
    match value {
        Value::Object(all) => all.iter().map(|(name, value)| (name.clone(), with_variables(value))).collect::<serde_json::Map<_, _>>().into(),
        Value::Array(all) => all.iter().map(|one| if one.is_string() { with_variables(one) } else { entry_without_keys(one) }).collect::<Vec<_>>().into(),
        Value::String(text) if is_a_variable(text) => value.clone(),
        _ => without_values(value),
    }
}

/// `value` with all that it says hidden, besides the names of variables.
fn without_values(value: &Value) -> Value {
    match value {
        Value::Object(all) => all.iter().map(|(name, value)| (name.clone(), without_values(value))).collect::<serde_json::Map<_, _>>().into(),
        Value::Array(all) => all.iter().map(without_values).collect::<Vec<_>>().into(),
        Value::String(text) if is_a_reference(text) => value.clone(),
        Value::Null | Value::Bool(_) => value.clone(),
        _ => HIDDEN.into(),
    }
}

/// `word` without the quotes and brackets around it.
fn bare(word: &str) -> &str {
    word.trim_matches(|c: char| "\"'{}[](),;".contains(c))
}

fn unquoted(word: &str) -> &str {
    word.trim_matches(['"', '\''])
}

/// The quote that is open after `text`, where `open` was before it, as a shell reads them.
fn open_after(text: &str, open: Option<char>) -> Option<char> {
    let mut is_said = false;
    text.chars().fold(open, |open, c| match open {
        _ if std::mem::take(&mut is_said) => open,
        Some('"') | None if c == '\\' => {
            is_said = true;
            open
        }
        None => Some(c).filter(|c| ['"', '\''].contains(c)),
        Some(quote) => Some(quote).filter(|quote| *quote != c),
    })
}

/// `-u`, also after other letters: `curl -su me:password`.
fn is_a_login_flag(word: &str) -> bool {
    word.strip_prefix('-').and_then(|word| word.strip_suffix('u')).is_some_and(|before| before.chars().all(|c| c.is_ascii_alphabetic()))
}

/// Whether `-p` is a password in the command that `words` start: for `mysql`, in `docker login`, and
/// right after `sshpass`. For most it is a port or a folder.
fn takes_a_password(words: &[String]) -> bool {
    let ends = |word: &String| word.ends_with([';', '|', '&']);
    words.iter().rev().take_while(|word| !ends(word)).enumerate().any(|(before, word)| {
        let name = word.rsplit(['/', '\\', '=', '(', '\'', '"']).next().unwrap_or(word);
        name == "login" || name == "sshpass" && before == 0 || ["mysql", "mariadb"].iter().any(|start| name.starts_with(start))
    })
}

/// `--api-key`, `Authorization:`, `Bearer`.
fn says_a_secret_follows(word: &str) -> bool {
    let word = bare(word);
    let name = word.strip_suffix(':').map(|name| bare(name.rsplit(['{', ',']).next().unwrap_or(name)));
    is_a_secrets_flag(word) || word.eq_ignore_ascii_case("bearer") || name.is_some_and(names_a_secret)
}

/// Whether the word after `word` is a key because of how `word` ends.
pub(super) fn ends_before_a_secret(word: &str) -> bool {
    let end = word.rsplit(|c: char| c.is_whitespace() || ":=;".contains(c)).next().unwrap_or(word);
    word.ends_with([':', '=']) || SCHEMES.contains(&bare(end).to_ascii_lowercase().as_str()) || says_a_secret_follows(end)
}

fn without_key(word: &str) -> String {
    let shown = match word.split_once("://") {
        _ if word.contains(char::is_whitespace) => return spaced(word),
        None if word.starts_with('-') && ["-u", "--user=", "--login="].iter().any(|flag| word.strip_prefix(flag).is_some_and(|login| login.contains(':'))) => {
            return format!("{}{HIDDEN}", ["--user=", "--login="].into_iter().find(|flag| word.starts_with(flag)).unwrap_or("-u"));
        }
        Some((scheme, rest)) => format!("{scheme}://{}", address(rest)),
        None if word.contains(['/', '\\']) && !word.contains(['=', ':']) => return path(word),
        None => setting(word),
    };
    let still = shown.replace(&format!("={HIDDEN}"), " ").replace(HIDDEN, "$K");
    if shown.contains("/nix/store/") || !holds_a_key(&still) { shown } else { HIDDEN.into() }
}

/// One argument with spaces in it: all that follows a secret's name in `NAME=value` or
/// `NAME: value` is its value, and JSON with a key in it is hidden whole.
fn spaced(word: &str) -> String {
    let text = unquoted(word.trim());
    if let Some(at) = text.find(['=', ':']).filter(|at| is_a_name(text[..*at].trim())) {
        if names_a_secret(&text[..at]) && is_a_secrets_value(text[at + 1..].trim()) {
            return format!("{}{HIDDEN}", &text[..=at]);
        }
    }
    let tight = text.split_whitespace().collect::<Vec<_>>().join(" ").replace(" :", ":").replace(" =", "=");
    if text.starts_with(['{', '[']) && holds_a_key(&tight) { HIDDEN.into() } else { text_without_keys(word) }
}

fn is_a_name(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

/// `user:pass@host/path?query#fragment`. An `@` further on belongs to a password with a `/` in
/// it when what stands before the path cannot be a host and its port.
fn address(rest: &str) -> String {
    let end = |text: &str| text.find(['/', '?', '#']).unwrap_or(text.len());
    let host = &rest[..end(rest)];
    let odd = !host.contains('@') && host.split_once(':').is_some_and(|(_, port)| !port.chars().all(|c| c.is_ascii_digit())) && !host.starts_with('[');
    let at = if odd { rest.rfind('@') } else { host.rfind('@') };
    let login = at.map(|at| match rest[..at].split_once(':') {
        Some((user, password)) if is_a_reference(password) => format!("{}:{password}@", named(user)),
        Some((user, _)) => format!("{}:{HIDDEN}@", named(user)),
        None => format!("{}@", named(&rest[..at])),
    });
    let rest = at.map_or(rest, |at| &rest[at + 1..]);
    let (host, after) = rest.split_at(end(rest));
    let (before, fragment) = after.split_once('#').map_or((after, None), |(before, fragment)| (before, Some(fragment)));
    let (folders, query) = before.split_once('?').map_or((before, None), |(folders, query)| (folders, Some(query)));
    let settings = |mark: &str, text: Option<&str>| text.map(|text| format!("{mark}{}", text.split('&').map(query_part).collect::<Vec<_>>().join("&"))).unwrap_or_default();
    let host = host.split('.').map(|label| if has_a_token(label) { HIDDEN } else { label }).collect::<Vec<_>>().join(".");
    format!("{}{host}{}{}{}", login.unwrap_or_default(), path(folders), settings("?", query), settings("#", fragment))
}

/// A login's user as it is when it is a plain name; a service may take its key there.
fn named(user: &str) -> &str {
    let plain = user.len() < 16 && user.chars().all(|c| c.is_ascii_alphabetic());
    if plain || is_a_reference(user) { user } else { HIDDEN }
}

fn query_part(part: &str) -> String {
    match part.split_once('=') {
        Some(("code", value)) if !is_a_reference(value) => format!("code={HIDDEN}"),
        _ => setting(part),
    }
}

/// A path with the folders that look like a key hidden, but not the name Nix gives a package.
fn path(path: &str) -> String {
    let nix = path.starts_with("/nix/store/");
    let part = |(at, part): (usize, &str)| match part {
        part if nix && at == 3 => part.to_string(),
        part => part.split(';').map(setting).collect::<Vec<_>>().join(";"),
    };
    path.split('/').enumerate().map(part).collect::<Vec<_>>().join("/")
}

/// `NAME=value` with a secret's value hidden, or a word that may be a key itself.
fn setting(word: &str) -> String {
    match word.split_once('=') {
        Some((name, value)) if is_a_name(name) => {
            let secret = names_a_secret(name) && is_a_secrets_value(unquoted(value)) || holds_a_key(value);
            format!("{name}={}", if secret { HIDDEN } else { value })
        }
        _ if holds_a_key(word) => HIDDEN.into(),
        _ => word.into(),
    }
}
