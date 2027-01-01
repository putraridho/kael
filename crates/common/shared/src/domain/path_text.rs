//! Paths named in a prompt, and glob matching on them. Pure text work: no policy, no IO.

use std::borrow::Cow;
use std::path::Path;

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
    if !absolute && parts.first() == Some(&"..") && root.is_absolute() {
        let whole = format!("{}/{normal}", root.to_string_lossy());
        let from_root = relative(root, &whole, None);
        if from_root != relative(Path::new(""), &whole, None) {
            return from_root;
        }
    }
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
/// written as a sign of its own (as macOS names files) makes one letter with the one before it.
pub fn glob_matches(pattern: &str, path: &str) -> bool {
    let pattern = if pattern.ends_with('/') { format!("{pattern}**") } else { pattern.to_string() };
    let path_segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if pattern.contains('/') {
        let pat: Vec<&str> = pattern.split('/').filter(|s| !s.is_empty()).collect();
        return segments_match(&pat, &path_segments);
    }
    path_segments.iter().any(|s| segment_matches(&pattern, s))
}

/// A path in or beside `root` as one from the top of the disk, without its first `/`.
pub fn from_the_top(root: &Path, path: &str) -> String {
    relative(Path::new(""), &format!("{}/{path}", root.to_string_lossy()), None)
}

/// A rule's glob as [`relative`] writes the paths that it is matched with, where it begins with
/// `~`, `/`, `./` or `..`.
pub fn relative_glob<'a>(root: &Path, glob: &'a str, home: Option<&str>) -> Cow<'a, str> {
    if !["~/", "/", "./", "../"].iter().any(|start| glob.starts_with(start)) {
        return Cow::Borrowed(glob);
    }
    let whole = relative(root, glob, home);
    let whole = if whole.starts_with("..") { from_the_top(root, &whole) } else { whole };
    Cow::Owned(if glob.ends_with('/') || !whole.contains('/') { format!("{whole}/") } else { whole })
}

/// A letter, and whether an accent follows it as a sign of its own.
#[derive(Clone, Copy)]
struct Letter {
    c: char,
    has_an_accent: bool,
}

impl Letter {
    fn all(text: &str) -> Vec<Self> {
        let mut all: Vec<Self> = Vec::with_capacity(text.len());
        for c in text.chars() {
            match all.last_mut().filter(|_| matches!(c, '\u{300}'..='\u{36f}')) {
                Some(last) => last.has_an_accent = true,
                None => all.push(Self { c, has_an_accent: false }),
            }
        }
        all
    }

    fn is(self, sign: char) -> bool {
        self.c == sign && !self.has_an_accent
    }

    /// `e\u{301}` is the same as `\u{e9}`, and as every other letter that is no plain one.
    fn is_same(self, other: Self) -> bool {
        let is_one_letter = || self.c.eq_ignore_ascii_case(&other.c) || (!self.c.is_ascii() && self.c.to_lowercase().eq(other.c.to_lowercase()));
        match (self.has_an_accent, other.has_an_accent) {
            (false, true) => !self.c.is_ascii() && self.c.is_alphabetic(),
            (true, false) => !other.c.is_ascii() && other.c.is_alphabetic(),
            _ => is_one_letter(),
        }
    }
}

fn segments_match(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|skip| segments_match(rest, &path[skip..])),
        Some((first, rest)) => path.split_first().is_some_and(|(p, tail)| segment_matches(first, p) && segments_match(rest, tail)),
    }
}

fn segment_matches(pattern: &str, text: &str) -> bool {
    let (pattern, text) = (Letter::all(pattern), Letter::all(text));
    let (mut at, mut next, mut star) = (0, 0, None);
    while next < text.len() {
        match pattern.get(at) {
            Some(letter) if letter.is('*') => {
                star = Some((at, next));
                at += 1;
            }
            Some(letter) if letter.is('?') || letter.is_same(text[next]) => {
                at += 1;
                next += 1;
            }
            _ => {
                let Some((star_at, from)) = star else { return false };
                star = Some((star_at, from + 1));
                at = star_at + 1;
                next = from + 1;
            }
        }
    }
    pattern[at..].iter().all(|letter| letter.is('*'))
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
        for (glob, path) in [("caf\u{e9}/**", "cafe\u{301}/k.txt"), ("cafe\u{301}/**", "caf\u{e9}/k.txt"), ("cafe\u{301}.md", "a/cafe\u{301}.md"), ("CAF\u{c9}/**", "caf\u{e9}/k.txt")] {
            assert!(glob_matches(glob, path), "{glob} {path}");
        }
        assert!(!glob_matches("secrets/**", "**U\u{308}berblick**") && !glob_matches("*.pem", "**U\u{308}berblick**"), "a star in a text is no pattern");
        assert!(!glob_matches("caf\u{e9}/**", "cafe\u{301}s/k.txt") && !glob_matches("secrets/**", "cafe\u{301}/k.txt"));
    }

    #[test]
    fn a_path_that_leaves_the_project_and_comes_back_is_one_of_it() {
        assert_eq!(relative(Path::new(ROOT), "../app/secrets/a", None), "secrets/a");
        assert_eq!(relative(Path::new(ROOT), "../../work/app/secrets/a", None), "secrets/a");
        assert_eq!(relative(Path::new(ROOT), "../other/secrets/a", None), "../other/secrets/a");
        assert_eq!(from_the_top(Path::new(ROOT), "../other/secrets/a"), "work/other/secrets/a");
    }

    #[test]
    fn a_glob_can_say_where_it_begins() {
        let matches = |glob: &str, path: &str| glob_matches(&relative_glob(Path::new(ROOT), glob, Some("/home/u")), &relative(Path::new(ROOT), path, Some("/home/u")));
        assert!(matches("~/private/**", "~/private/k") && matches("~/private/", "/home/u/private/a/k"));
        assert!(matches("/work/app/secrets/**", "secrets/k") && matches("./secrets/", "secrets/k"));
        assert!(matches("../shared/**", "/work/shared/k"));
        assert!(matches("~/key", "/home/u/key") && !matches("~/private/**", "private/k"));
    }

    #[test]
    fn many_stars_take_no_time() {
        assert!(!glob_matches(&format!("{}b", "*a".repeat(40)), &"a".repeat(4000)));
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
