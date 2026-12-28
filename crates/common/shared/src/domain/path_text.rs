//! Paths named in a prompt, and glob matching on them. Pure text work: no policy, no IO.

use std::borrow::Cow;
use std::path::Path;

use super::glob_meet::can_be_covered;

/// The raw and unwrapped words of a prompt, relative to `root`.
pub fn mentioned_paths(root: &Path, prompt: &str, home: Option<&str>) -> Vec<String> {
    let prompt = without_a_spaced_root(root, prompt);
    let wrapper = |c: char| matches!(c, '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '<' | '>' | ',' | ';' | '?' | '!' | ':');
    prompt
        .split_whitespace()
        .flat_map(|raw| {
            let mut unwrapped = raw.trim_start_matches(|c| wrapper(c) || c == '@');
            loop {
                let next = strip_location_suffixes(unwrapped.trim_end_matches(|c| wrapper(c) || c == '.'));
                if next == unwrapped {
                    break;
                }
                unwrapped = next;
            }
            [raw, unwrapped]
        })
        .filter(|w| !w.is_empty())
        .map(|w| relative(root, w, home))
        .collect()
}

/// A `root` with a space in it would be cut into words: its paths are written from there instead.
pub fn without_a_spaced_root<'a>(root: &Path, prompt: &'a str) -> Cow<'a, str> {
    let root = root.to_string_lossy();
    let root = root.trim_end_matches('/');
    if !root.contains(char::is_whitespace) {
        return Cow::Borrowed(prompt);
    }
    Cow::Owned(prompt.replace(&format!("{root}/"), "./").replace(&format!("{}/", root.replace(' ', "\\ ")), "./"))
}

fn strip_location_suffixes(mut path: &str) -> &str {
    fn digits(text: &str) -> bool {
        !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
    }

    loop {
        if let Some((base, location)) = path.rsplit_once(':') {
            let is_location = match location.split_once('-') {
                Some((start, end)) => digits(start) && digits(end),
                None => digits(location),
            };
            if is_location {
                path = base;
                continue;
            }
        }
        if let Some((base, location)) = path.rsplit_once("#L") {
            let is_location = match location.split_once("-L") {
                Some((start, end)) => digits(start) && digits(end),
                None => digits(location),
            };
            if is_location {
                path = base;
                continue;
            }
        }
        return path;
    }
}

/// `path` as the policy sees it: `~` expanded, `.` and `..` resolved (so `a/../secrets/x`
/// is `secrets/x`), and the project root taken off the front.
pub fn relative(root: &Path, path: &str, home: Option<&str>) -> String {
    let home = home.filter(|h| h.starts_with('/'));
    let expanded = match (path, home) {
        ("~", Some(h)) => h.to_string(),
        (p, Some(h)) if p.starts_with("~/") => format!("{}/{}", h.trim_end_matches('/'), &p[2..]),
        _ => path.to_string(),
    };
    let absolute = expanded.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in expanded.split('/') {
        match seg {
            "" | "." => {}
            ".." => match parts.last() {
                Some(last) if *last != ".." => {
                    parts.pop();
                }
                _ if absolute => {}
                _ => parts.push(".."),
            },
            s => parts.push(s),
        }
    }
    let normal = parts.join("/");
    let root = root.to_string_lossy();
    let root = root.trim_end_matches('/');
    if absolute && !root.is_empty() {
        let root_normal = root.trim_start_matches('/');
        if normal.eq_ignore_ascii_case(root_normal) {
            return String::new();
        }
        if let Some(prefix) = normal.get(..root_normal.len()) {
            if prefix.eq_ignore_ascii_case(root_normal) {
                if let Some(rest) = normal[root_normal.len()..].strip_prefix('/') {
                    return rest.to_string();
                }
            }
        }
    }
    normal
}

/// `*` and `?` inside a path segment, `**` as a whole segment for any number of segments.
/// A trailing `/` means everything below. A pattern with no `/` is tried on every segment
/// of the path, so `.env` and `*.pem` match at any depth. ASCII case is ignored. An accent that is
/// written as a sign of its own (as macOS names files) makes one letter with the one before it,
/// which then matches any.
pub fn glob_matches(pattern: &str, path: &str) -> bool {
    if [pattern, path].iter().any(|text| text.contains(is_an_accent)) {
        return can_be_covered(&with_whole_letters(pattern), &with_whole_letters(path));
    }
    let pattern = if pattern.ends_with('/') { format!("{pattern}**") } else { pattern.to_string() };
    let path_segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if pattern.contains('/') {
        let pat: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
        return segments_match(&pat, &path_segments);
    }
    path_segments.iter().any(|s| segment_matches(&pattern, s))
}

fn is_an_accent(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}')
}

fn with_whole_letters(text: &str) -> String {
    let mut whole = String::with_capacity(text.len());
    for c in text.chars() {
        if is_an_accent(c) {
            if whole.pop().is_some() {
                whole.push('?');
            }
        } else {
            whole.push(c);
        }
    }
    whole
}

fn segments_match(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|skip| segments_match(rest, &path[skip..])),
        Some((first, rest)) => path.split_first().is_some_and(|(p, tail)| segment_matches(first, p) && segments_match(rest, tail)),
    }
}

fn segment_matches(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    fn go(p: &[char], t: &[char]) -> bool {
        match p.split_first() {
            None => t.is_empty(),
            Some(('*', rest)) => (0..=t.len()).any(|n| go(rest, &t[n..])),
            Some(('?', rest)) => t.split_first().is_some_and(|(_, tail)| go(rest, tail)),
            Some((c, rest)) => t.split_first().is_some_and(|(x, tail)| x.eq_ignore_ascii_case(c) && go(rest, tail)),
        }
    }
    go(&p, &t)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = "/work/app";

    #[test]
    fn globs() {
        let yes = [("secrets/**", "secrets/a/b.txt"), ("secrets/", "secrets/x"), ("*.pem", "deploy/keys/a.pem"), (".env", "app/.env"), ("src/*.rs", "src/a.rs"), ("**/prod/**", "a/b/prod/c"), ("a?c", "abc")];
        for (pat, path) in yes {
            assert!(glob_matches(pat, path), "{pat} should match {path}");
        }
        let no = [("secrets/**", "src/secrets.rs"), ("src/*.rs", "src/a/b.rs"), ("*.pem", "a.pem.txt"), ("secrets/**", "a/secrets/x"), (".env", ".environment")];
        for (pat, path) in no {
            assert!(!glob_matches(pat, path), "{pat} should not match {path}");
        }
    }

    #[test]
    fn an_accent_is_part_of_its_letter_however_it_is_written() {
        for (glob, path) in [("caf\u{e9}/**", "cafe\u{301}/k.txt"), ("cafe\u{301}/**", "caf\u{e9}/k.txt"), ("cafe\u{301}.md", "a/cafe\u{301}.md")] {
            assert!(glob_matches(glob, path), "{glob} {path}");
        }
        assert!(!glob_matches("caf\u{e9}/**", "cafe\u{301}s/k.txt") && !glob_matches("secrets/**", "cafe\u{301}/k.txt"));
    }

    #[test]
    fn a_root_with_a_space_in_it_is_taken_off_too() {
        for prompt in ["cat \"/work/my app/secrets/a key\"", "read /work/my\\ app/secrets/key now", "/work/my app/src/../secrets/key"] {
            assert!(mentioned_paths(Path::new("/work/my app"), prompt, None).iter().any(|path| glob_matches("secrets/**", path)), "{prompt}");
        }
        assert!(!mentioned_paths(Path::new("/work/my app"), "/work/other app/secrets/key", None).iter().any(|path| glob_matches("secrets/**", path)));
    }

    #[test]
    fn non_location_suffixes_are_preserved() {
        assert_eq!(relative(Path::new("/home/user/project"), "~/project/src/main.rs", Some("/home/user")), "src/main.rs");
        assert_eq!(relative(Path::new(ROOT), "~/secret", None), "~/secret");
        for prompt in ["x.pem:12-x", "x.pem:12-", "x.pem#L", "x.pem#L1-L", "x.pem#L1-extra", "C:\\work\\x.pem"] {
            assert_eq!(mentioned_paths(Path::new(ROOT), prompt, None), vec![prompt, prompt]);
        }
        assert_eq!(mentioned_paths(Path::new(ROOT), "host:8080", None), vec!["host:8080", "host"]);
    }
}
