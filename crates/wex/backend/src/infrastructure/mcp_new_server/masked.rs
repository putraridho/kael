//! A server's command or address, or what a provider says of it, as it may stand on the screen:
//! with what looks like a key hidden and the rest readable. When in doubt it is hidden.

use std::collections::BTreeMap;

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
    /// The value of curl's `-b`: cookies, `session=…`, or else the name of a file.
    Cookies,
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
    let mut shown: Vec<String> = Vec::with_capacity(words.len());
    let mut recent = Recent::default();
    let mut next = Next::Plain;
    let mut open = None;
    let piped = piped(words);
    for (at, word) in words.iter().enumerate() {
        open = open_after(word, open.filter(|_| is_a_line));
        let goes_on = open.map_or(Next::Plain, Next::Quoted);
        let hide = match next {
            _ if piped.contains_key(&at) => true,
            Next::Plain | Next::Shell => false,
            Next::Secret => is_a_secrets_value(unquoted(word)) && !["|", "||", "&&", ";", ">", ">>"].contains(word),
            Next::Login => word.contains(':') && !word.contains("://"),
            Next::Cookies => holds_cookies(word),
            Next::Quoted(_) => true,
        };
        if hide {
            next = match next {
                Next::Quoted(quote) => open_after(word, Some(quote)).map_or(Next::Plain, Next::Quoted),
                _ if piped.contains_key(&at) => goes_on,
                _ if SCHEMES.contains(&bare(word).to_ascii_lowercase().as_str()) => Next::Secret,
                _ if says_a_secret_follows(word) || at > 0 && recent.logs_in_to_redis(shown.len(), words[at - 1]) && !word.ends_with(';') => Next::Secret,
                _ => goes_on,
            };
            if shown.last().is_none_or(|last| !last.ends_with(HIDDEN)) {
                let mut entry = HIDDEN.to_string();
                if let Some(pipe) = piped.get(&at).copied().flatten() {
                    entry.push_str(&format!("|{}", without_key(pipe)));
                }
                recent.record(&shown, shown.len(), &entry);
                shown.push(entry);
            } else if let Some((pipe, last)) = piped.get(&at).copied().flatten().zip(shown.last_mut()) {
                last.push_str(&format!("|{}", without_key(pipe)));
                let last_idx = shown.len() - 1;
                let updated = shown[last_idx].clone();
                recent.record(&shown[..last_idx], last_idx, &updated);
            }
            continue;
        }
        let seen = match word.strip_prefix("-p") {
            _ if matches!(next, Next::Shell) => text_without_keys(word),
            Some(password) if is_a_secrets_value(unquoted(password)) && !is_a_port(password) && recent.takes_a_password(&shown) => {
                next = goes_on;
                let entry = format!("-p{HIDDEN}");
                recent.record(&shown, shown.len(), &entry);
                shown.push(entry);
                continue;
            }
            _ => match recent.flag_before_its_key(shown.len(), word) {
                Some(flag) => {
                    next = goes_on;
                    let entry = format!("{flag}{HIDDEN}");
                    recent.record(&shown, shown.len(), &entry);
                    shown.push(entry);
                    continue;
                }
                None => without_key(word),
            },
        };
        next = match word.split_once('=') {
            Some(_) if seen.ends_with(HIDDEN) => goes_on,
            _ if ["--user", "--login", "--proxy-user"].contains(word) || is_a_short_flag(word, 'u') || is_a_short_flag(word, 'U') && recent.runs_curl(shown.len()) => Next::Login,
            _ if is_a_short_flag(word, 'b') && recent.runs_curl(shown.len()) => Next::Cookies,
            _ if ["-c", "-lc", "-ic", "/c", "/C"].contains(word) => Next::Shell,
            _ if *word == "-p" && recent.takes_a_password(&shown) && !words.get(at + 1).is_some_and(|value| is_a_port(value)) => Next::Secret,
            _ if recent.is_password_flag(shown.len(), word) || recent.is_a_secret_setting(&shown, word) => Next::Secret,
            _ if says_a_secret_follows(word) || recent.logs_in_to_redis(shown.len(), word) || ["-b", "--body"].contains(word) && recent.sets_githubs_secret(shown.len()) => Next::Secret,
            _ => Next::Plain,
        };
        recent.record(&shown, shown.len(), &seen);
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
fn is_a_short_flag(word: &str, letter: char) -> bool {
    word.strip_prefix('-').and_then(|word| word.strip_suffix(letter)).is_some_and(|before| before.chars().all(|c| c.is_ascii_alphabetic()))
}

fn holds_cookies(word: &str) -> bool {
    word.split_once('=').is_some_and(|(_, value)| is_a_secrets_value(unquoted(value)))
}

/// The name of the program that `word` calls, by its path or behind a quote or a bracket.
fn program(word: &str) -> &str {
    word.rsplit(['/', '\\', '=', '(', '\'', '"', '`', '|']).next().unwrap_or(word)
}

/// How many words before one are looked at to know its command: a line can go on without end.
const REACH: usize = 100;

/// Rolling O(1) index of the command words seen within the last `REACH` words of the current
/// command (since the last `;`, `|`, or `&`).
#[derive(Default)]
struct Recent {
    cmd_start: usize,
    curl: Option<usize>,
    redis: Option<usize>,
    sqlcmd: Option<usize>,
    ldap: Option<usize>,
    gh: Option<usize>,
    secret_set: Option<usize>,
    config_tool: Option<usize>,
    config_read: Option<usize>,
    pass_prog: Option<usize>,
    non_flags: [Option<usize>; 2],
}

impl Recent {
    fn win_start(&self, len: usize) -> usize {
        self.cmd_start.max(len.saturating_sub(REACH))
    }

    fn has(&self, slot: Option<usize>, len: usize) -> bool {
        slot.is_some_and(|at| at >= self.win_start(len))
    }

    fn record(&mut self, before: &[String], idx: usize, word: &str) {
        if word.ends_with([';', '|', '&']) {
            self.cmd_start = idx + 1;
            return;
        }
        let name = program(word);
        if name == "curl" {
            self.curl = Some(idx);
        }
        if matches!(name, "redis-cli" | "valkey-cli") {
            self.redis = Some(idx);
        }
        if name == "sqlcmd" {
            self.sqlcmd = Some(idx);
        }
        if matches!(name, "ldapsearch" | "ldapmodify" | "ldapadd" | "ldapwhoami" | "ldapdelete") {
            self.ldap = Some(idx);
        }
        if name == "gh" {
            self.gh = Some(idx);
        }
        if word == "set" && idx > self.cmd_start && before.last().is_some_and(|prev| prev == "secret") {
            self.secret_set = Some(idx - 1);
        }
        if matches!(name, "git" | "npm" | "pnpm" | "yarn" | "aws" | "gcloud" | "pip" | "pip3") {
            self.config_tool = Some(idx);
        }
        if matches!(word, "--get" | "--get-all" | "--unset" | "--unset-all") {
            self.config_read = Some(idx);
        }
        if name == "login" || name.starts_with("mysql") || name.starts_with("mariadb") || MONGO.contains(&name) {
            self.pass_prog = Some(idx);
        }
        if !word.starts_with('-') && self.non_flags[0] != Some(idx) {
            self.non_flags = [Some(idx), self.non_flags[0]];
        }
    }

    fn runs_curl(&self, len: usize) -> bool {
        self.has(self.curl, len)
    }

    /// Whether the word after `word` is what `redis-cli AUTH` in the current command gets.
    fn logs_in_to_redis(&self, len: usize, word: &str) -> bool {
        word.eq_ignore_ascii_case("auth") && self.has(self.redis, len)
    }

    /// Whether the current command is `gh secret set`.
    fn sets_githubs_secret(&self, len: usize) -> bool {
        self.has(self.gh, len) && self.has(self.secret_set, len)
    }

    /// Which programs take a password after a flag that is something else in others: `grep -a`, `ssh -w`.
    fn is_password_flag(&self, len: usize, word: &str) -> bool {
        match word {
            "-a" => self.has(self.redis, len),
            "-P" => self.has(self.sqlcmd, len),
            "-w" => self.has(self.ldap, len),
            _ => false,
        }
    }

    /// The flag that `word` starts with, right before a key, where only the current command tells
    /// that it is one: `curl -Ume:password`.
    fn flag_before_its_key(&self, len: usize, word: &str) -> Option<&'static str> {
        if !word.starts_with('-') {
            return None;
        }
        let has = |flag: &str, is_a_key: fn(&str) -> bool| word.strip_prefix(flag).is_some_and(is_a_key);
        let is_one = |value: &str| is_a_secrets_value(unquoted(value));
        let of_curl = [("-b", has("-b", holds_cookies)), ("-U", has("-U", |login| login.contains(':')))];
        let of_gh = [("-b", has("-b", is_one)), ("--body=", has("--body=", is_one))];
        let first = |flags: [(&'static str, bool); 2]| flags.into_iter().find(|(_, is_there)| *is_there).map(|(flag, _)| flag);
        first(of_curl).filter(|_| self.runs_curl(len)).or_else(|| first(of_gh).filter(|_| self.sets_githubs_secret(len)))
    }

    /// Whether `word` is the name of a setting that holds a key and is set by the current command:
    /// `npm config set //registry.npmjs.org/:_authToken`, `git config github.token`, but not `credential.helper`.
    fn is_a_secret_setting(&self, shown: &[String], word: &str) -> bool {
        if word.contains('=') || word.trim_end_matches(['"', '\'']).ends_with([')', '`', ';']) {
            return false;
        }
        let len = shown.len();
        let win = self.win_start(len);
        let first = self.non_flags[0].filter(|&at| at >= win).map(|at| shown[at].as_str());
        let is_set = match first {
            Some("config") => true,
            Some("set") => self.non_flags[1]
                .filter(|&at| at >= win)
                .is_some_and(|at| ["config", "configure", "npm", "pnpm", "yarn"].contains(&shown[at].as_str())),
            _ => false,
        };
        if !is_set || !unquoted(word).rsplit(['/', ':', '.']).next().is_some_and(names_a_secret) {
            return false;
        }
        self.has(self.config_tool, len) && !self.has(self.config_read, len)
    }

    /// Whether `-p` is a password in the current command: for `mysql` and `mongosh`, in
    /// `docker login`, and right after `sshpass`. For most it is a port or a folder.
    fn takes_a_password(&self, shown: &[String]) -> bool {
        if self.pass_prog.is_some_and(|at| at >= self.cmd_start) {
            return true;
        }
        shown.len() > self.cmd_start && shown.last().is_some_and(|word| program(word) == "sshpass")
    }
}

/// Which of `words` are what a command gets as its password on a pipe, `echo … | docker login --password-stdin`,
/// or in a here-string, each with what follows its pipe in the same word. What a command prints isn't known, so it stays, and so does the name of a variable.
fn piped<'a>(words: &[&'a str]) -> BTreeMap<usize, Option<&'a str>> {
    let is_a_key = |word: &str| is_a_secrets_value(unquoted(word)) && !["-ne", "-en", "%s", "%s\\n"].contains(&unquoted(word));
    let is_printed = |word: &&str| word.contains("$(") || word.contains('`');
    let takes_one = |command: &[&str]| {
        command.iter().any(|word| ["--password-stdin", "--with-token"].contains(&bare(word))) || command.windows(2).any(|pair| program(pair[0]) == "sudo" && ["-S", "--stdin"].contains(&pair[1]) || program(pair[0]) == "passwd" && pair[1] == "--stdin")
    };
    let mut found = BTreeMap::new();
    let mut last_sep: Option<usize> = None;
    let mut last_echo: Option<usize> = None;
    for (at, word) in words.iter().enumerate() {
        let start = last_sep.map_or(0, |s| s + 1).max(at.saturating_sub(REACH));
        if let Some((before, after)) = word.split_once('|').filter(|(before, after)| !after.starts_with('|') && !before.ends_with('|')) {
            if let Some(echo_at) = last_echo.filter(|&e| e >= start) {
                let end = words[at + 1..].iter().take(REACH).position(|word| word.contains(['|', ';', '&'])).map_or(words.len().min(at + REACH), |end| at + 2 + end);
                let gets_it: Vec<&str> = std::iter::once(after).chain(words[at + 1..end].iter().copied()).filter(|word| !word.is_empty()).collect();
                if takes_one(&gets_it) {
                    let first = echo_at + 1;
                    if !words[first..=at].iter().any(is_printed) {
                        let first = first + words[first..at].iter().take_while(|word| !is_a_key(word)).count();
                        let mut open = None;
                        let end = (first..at).find(|at| { open = open_after(words[*at], open); open.is_none() }).map_or(at, |end| end + 1);
                        found.extend((first..end).filter(|at| is_a_key(words[*at])).map(|at| (at, None)));
                        found.extend(Some(at).filter(|_| (first == at || open.is_some()) && is_a_key(before) && !before.is_empty()).map(|at| (at, after_the_pipe(word, open))));
                    }
                }
            }
        }
        if let Some(said) = word.strip_prefix("<<<") {
            let key = if said.is_empty() { at + 1 } else { at };
            found.extend(Some(key).filter(|key| takes_one(&words[start..at]) && words.get(*key).is_some_and(|word| is_a_key(word.trim_start_matches('<')) && !is_printed(word))).map(|key| (key, None)));
        }
        if word.ends_with(['|', ';', '&']) {
            last_sep = Some(at);
        } else if ["echo", "printf"].contains(&program(word)) {
            last_echo = Some(at);
        }
    }
    found
}

/// What stands after the first pipe in `word` that is in no quotes, where `open` was before it.
fn after_the_pipe(word: &str, open: Option<char>) -> Option<&str> {
    let is_one = |at: usize| open_after(&word[..at], open).is_none() && !word[..at].ends_with('\\');
    word.match_indices('|').find(|(at, _)| is_one(*at)).map(|(at, _)| &word[at + 1..])
}

/// The programs of MongoDB that take a password: `mongodb-mcp-server` and a network `mongo-net` are none.
const MONGO: [&str; 10] = ["mongo", "mongosh", "mongodump", "mongorestore", "mongoexport", "mongoimport", "mongofiles", "mongostat", "mongotop", "bsondump"];

/// `27017:27017`, `127.0.0.1:80:80`: what `docker run -p` takes, also for a container called `mongo`.
fn is_a_port(word: &str) -> bool {
    word.contains(':') && word.chars().all(|c| c.is_ascii_digit() || ":.-".contains(c))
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
        None if word.starts_with('-') && ["-u", "--user=", "--login=", "--proxy-user="].iter().any(|flag| word.strip_prefix(flag).is_some_and(|login| login.contains(':'))) => {
            return format!("{}{HIDDEN}", ["--user=", "--login=", "--proxy-user="].into_iter().find(|flag| word.starts_with(flag)).unwrap_or("-u"));
        }
        Some((scheme, rest)) => format!("{scheme}://{}", address(rest)),
        None if word.contains(['/', '\\']) && !word.contains(['=', ':']) => return path(word),
        None if !word.contains('=') => return if holds_a_key(word) { HIDDEN.into() } else { word.into() },
        None => setting(word),
    };
    if shown == HIDDEN || shown.contains("/nix/store/") {
        return shown;
    }
    let still = if shown.contains(HIDDEN) {
        std::borrow::Cow::Owned(shown.replace(&format!("={HIDDEN}"), " ").replace(HIDDEN, "$K"))
    } else {
        std::borrow::Cow::Borrowed(shown.as_str())
    };
    if !holds_a_key(&still) { shown } else { HIDDEN.into() }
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
