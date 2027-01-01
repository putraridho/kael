//! Whether two patterns can stand for the same path: a rule's glob, and a path of which only a
//! part is known. Pure text work.

use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token {
    One(char),
    /// `?`: any one character of a name.
    AnyOne,
    /// `*`: the rest of a name, or none of it.
    AnyName,
    /// `**`: any names, with what stands between them.
    AnyPath,
}

/// Whether a file that `glob` (as [`super::path_text::glob_matches`] reads it) covers can be one
/// that `path` stands for. In `path`, `**` is any path also inside a name (`**.yml`, `src/**`),
/// and as in a shell, `*` and `?` leave out names that begin with a dot. A folder that the glob
/// covers all of is no such file itself.
pub fn can_be_covered(glob: &str, path: &str) -> bool {
    let path = tokens(path);
    readings(glob).iter().any(|glob| meet(&tokens(glob), &path))
}

fn tokens(text: &str) -> Vec<Token> {
    let mut found = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        found.push(match c {
            '*' if chars.next_if_eq(&'*').is_some() => Token::AnyPath,
            '*' => Token::AnyName,
            '?' => Token::AnyOne,
            c => Token::One(c.to_ascii_lowercase()),
        });
    }
    found
}

/// The ways to read a glob in which `**` is always at least one name. A name alone covers all that
/// is in a folder of that name, unless it looks like the name of a file.
fn readings(glob: &str) -> Vec<String> {
    let glob = if glob.ends_with('/') { format!("{glob}**") } else { glob.to_string() };
    if !glob.contains('/') {
        let is_a_file = looks_like_a_file(&glob);
        return ["", "**/"].iter().flat_map(|before| ["", "/**"].iter().take(if is_a_file { 1 } else { 2 }).map(|after| format!("{before}{glob}{after}")).collect::<Vec<_>>()).collect();
    }
    let names: Vec<&str> = glob.split('/').filter(|name| !name.is_empty()).collect();
    let mut all: Vec<Vec<&str>> = vec![Vec::new()];
    for (at, name) in names.iter().enumerate() {
        let without = if *name == "**" && at + 1 < names.len() { all.clone() } else { Vec::new() };
        all.iter_mut().for_each(|reading| reading.push(name));
        all.extend(without);
    }
    all.into_iter().map(|names| names.join("/")).collect()
}

/// `a.pem`, `.env.local` and `.npmrc`, and not `.aws` or `conf.d`.
fn looks_like_a_file(name: &str) -> bool {
    let has_an_ending = name.trim_start_matches('.').contains('.') && !name.ends_with(".d");
    has_an_ending || name.starts_with(".env") || (name.starts_with('.') && ["rc", "pass", "passwd", "credentials", "_history"].iter().any(|end| name.ends_with(end)))
}

/// Walks both at once: `(at in a, at in b, a name begins here)`.
fn meet(a: &[Token], b: &[Token]) -> bool {
    let letters: HashSet<char> = a.iter().chain(b).filter_map(|t| if let Token::One(c) = t { Some(*c) } else { None }).chain(['/', '.', '\0']).collect();
    let mut seen = HashSet::new();
    let mut next = vec![(0, 0, true)];
    while let Some((i, j, begins)) = next.pop() {
        if !seen.insert((i, j, begins)) {
            continue;
        }
        if i == a.len() && j == b.len() {
            return true;
        }
        if matches!(a.get(i), Some(Token::AnyName | Token::AnyPath)) {
            next.push((i + 1, j, begins));
        }
        if matches!(b.get(j), Some(Token::AnyName | Token::AnyPath)) {
            next.push((i, j + 1, begins));
        }
        let (Some(one), Some(other)) = (a.get(i), b.get(j)) else { continue };
        for c in &letters {
            let hidden = begins && *c == '.' && matches!(other, Token::AnyOne | Token::AnyName);
            if let (Some(i), Some(j), false) = (after(*one, i, *c), after(*other, j, *c), hidden) {
                next.push((i, j, *c == '/'));
            }
        }
    }
    false
}

/// Where a pattern goes on after `c`, when `token` at `at` can stand for it.
fn after(token: Token, at: usize, c: char) -> Option<usize> {
    match token {
        Token::One(own) => (own == c).then_some(at + 1),
        Token::AnyOne => (c != '/').then_some(at + 1),
        Token::AnyName => (c != '/').then_some(at),
        Token::AnyPath => Some(at),
    }
}

#[cfg(test)]
mod tests {
    use super::can_be_covered;

    #[test]
    fn a_path_that_is_known_in_part_meets_the_globs_it_can_be_covered_by() {
        for (glob, path) in [
            ("secrets/**", "**"),
            ("secrets/**", "secrets/*"),
            ("secrets/**", "*/prod.yml"),
            ("secrets/**", "**/prod.yml"),
            ("secrets/", "s*/a/b"),
            ("SECRETS/**", "secrets/?.yml"),
            ("*.pem", "keys/*"),
            ("*.pem", "**"),
            (".env", "**"),
            (".env", "app/.e*"),
            ("credentials", "$x/credentials/*"),
            ("**/prod/**", "ops/prod/*.yml"),
            ("**/prod/**", "prod/*"),
            ("ops/**/key", "ops/k*"),
            ("src/*.rs", "src/m**"),
            (".secrets", "**/a.yml"),
            ("conf.d", "etc/*/a"),
        ] {
            assert!(can_be_covered(glob, path), "{glob} {path}");
        }
        for (glob, path) in [
            ("secrets/**", "*"),
            ("secrets/**", "src/**"),
            ("secrets/**", "*.md"),
            ("secrets/**", "a/secrets/*"),
            (".env", "*"),
            (".env", "app/*"),
            (".env", "**/a.yml"),
            ("*.pem", "**.yml"),
            ("*.pem", "docs/*.md"),
            ("src/*.rs", "src/*/b.rs"),
            ("ops/live/**", "ops/*.yml"),
        ] {
            assert!(!can_be_covered(glob, path), "{glob} {path}");
        }
    }
}
