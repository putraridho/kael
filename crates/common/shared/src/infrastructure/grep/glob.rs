//! `-g` globs for `kael-grep`, with the meaning `rg` gives them.

use regex::Regex;

/// The `-g` globs of one search. The last one that matches a path decides.
pub(super) struct Globs {
    rules: Vec<Rule>,
    includes: bool,
}

struct Rule {
    exclude: bool,
    folders_only: bool,
    /// A glob without a slash looks at the name alone, at any depth.
    name_only: bool,
    /// What every path it matches starts with.
    start: String,
    regex: Regex,
}

impl Rule {
    fn parse(raw: &str) -> Result<Self, String> {
        let invalid = |why: String| format!("invalid glob `{raw}`: {why}");
        let (exclude, glob) = raw.strip_prefix('!').map_or((false, raw), |rest| (true, rest));
        let (folders_only, glob) = glob.strip_suffix('/').map_or((false, glob), |rest| (true, rest));
        let name_only = !glob.contains('/');
        let glob = glob.strip_prefix("./").or_else(|| glob.strip_prefix('/')).unwrap_or(glob);
        if glob.is_empty() {
            return Err(invalid("it is empty".to_string()));
        }
        let source = regex_source(glob, exclude).map_err(invalid)?;
        let regex = Regex::new(&source).map_err(|e| invalid(e.to_string()))?;
        let start = glob.chars().take_while(|c| !r"*?[{\".contains(*c)).collect();
        Ok(Self { exclude, folders_only, name_only, start, regex })
    }

    fn matches(&self, path: &str, is_folder: bool) -> bool {
        let text = if self.name_only { path.rsplit('/').next().unwrap_or(path) } else { path };
        (is_folder || !self.folders_only) && self.regex.is_match(text)
    }
}

impl Globs {
    pub(super) fn parse(globs: &[String]) -> Result<Self, String> {
        let rules = globs.iter().map(|raw| Rule::parse(raw)).collect::<Result<Vec<_>, _>>()?;
        let includes = rules.iter().any(|rule| !rule.exclude);
        Ok(Self { rules, includes })
    }

    pub(super) fn include_some(&self) -> bool {
        self.includes
    }

    /// Whether to search the file `inner` of the searched folder `base`. Both use `/`, and `base` is
    /// relative to the folder that globs with a slash start at.
    pub(super) fn allow(&self, base: &str, inner: &str) -> bool {
        if self.excludes_a_folder(base, inner) {
            return false;
        }
        self.decides(&join(base, inner), false).map_or(!self.includes, |rule| !rule.exclude)
    }

    /// Whether the folder `inner` of `base` may hold a file to search.
    pub(super) fn may_fit_in(&self, base: &str, inner: &str) -> bool {
        let folder = format!("{}/", join(base, inner));
        let fits = |rule: &Rule| rule.name_only || rule.start.starts_with(&folder) || folder.starts_with(&rule.start);
        !self.excludes_a_folder(base, &format!("{inner}/")) && (!self.includes || self.rules.iter().any(|rule| !rule.exclude && fits(rule)))
    }

    /// Whether a glob names the folder `inner` of `base`, or a place in it.
    pub(super) fn ask_for(&self, base: &str, inner: &str) -> bool {
        let folder = format!("{}/", join(base, inner));
        self.rules.iter().any(|rule| !rule.exclude && !rule.name_only && rule.start.starts_with(&folder))
    }

    fn excludes_a_folder(&self, base: &str, inner: &str) -> bool {
        inner.match_indices('/').any(|(at, _)| self.decides(&join(base, &inner[..at]), true).is_some_and(|rule| rule.exclude))
    }

    fn decides(&self, path: &str, is_folder: bool) -> Option<&Rule> {
        self.rules.iter().rev().find(|rule| rule.matches(path, is_folder))
    }
}

fn join(base: &str, inner: &str) -> String {
    if base.is_empty() { inner.to_string() } else { format!("{base}/{inner}") }
}

/// The regular expression that matches the same whole paths as `glob`. To `rg`, the `**` of
/// `src/**.ts` is a `*` that stays in one folder. That holds here for a glob that excludes; one that
/// includes looks in the folders below as well, since a file left out would go unnoticed.
fn regex_source(glob: &str, exclude: bool) -> Result<String, String> {
    let chars: Vec<char> = glob.chars().collect();
    let mut out = String::from(r"(?s)\A(?:");
    let mut open_braces = 0usize;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        match c {
            '*' => {
                let starts_a_part = i == 1 || chars[i - 2] == '/' || (open_braces > 0 && matches!(chars[i - 2], '{' | ','));
                let more = chars[i..].iter().take_while(|c| **c == '*').count();
                i += more;
                let next = chars.get(i);
                let ends_a_part = next.is_none() || (open_braces > 0 && matches!(next, Some('}' | ',')));
                out.push_str(if more > 0 && starts_a_part && next == Some(&'/') {
                    i += 1;
                    "(?:.*/)?"
                } else if more > 0 && (!exclude || (starts_a_part && ends_a_part)) {
                    ".*"
                } else {
                    "[^/]*"
                });
            }
            '?' => out.push_str("[^/]"),
            '[' => i = push_class(&chars, i, &mut out)?,
            '{' => {
                open_braces += 1;
                out.push_str("(?:");
            }
            '}' if open_braces > 0 => {
                open_braces -= 1;
                out.push(')');
            }
            ',' if open_braces > 0 => out.push('|'),
            '\\' => {
                let escaped = chars.get(i).ok_or("nothing follows its last `\\`")?;
                i += 1;
                push_literal(*escaped, &mut out);
            }
            c => push_literal(c, &mut out),
        }
    }
    if open_braces > 0 {
        return Err("a `{` is never closed".to_string());
    }
    out.push_str(r")\z");
    Ok(out)
}

fn push_literal(c: char, out: &mut String) {
    out.push_str(&format!(r"\x{{{:X}}}", u32::from(c)));
}

/// Add the character class whose `[` is just before `at`, and say where the glob goes on. Like `*`
/// and `?`, a class never matches a slash.
fn push_class(chars: &[char], at: usize, out: &mut String) -> Result<usize, String> {
    let negated = matches!(chars.get(at), Some('!' | '^'));
    let first = at + usize::from(negated);
    let length = chars.iter().skip(first + 1).position(|c| *c == ']').ok_or("a `[` is never closed")? + 1;
    let members = &chars[first..first + length];
    out.push_str(if negated { "[^/" } else { "[[" });
    let mut i = 0;
    while i < members.len() {
        push_literal(members[i], out);
        if let (Some('-'), Some(end)) = (members.get(i + 1), members.get(i + 2)) {
            if *end < members[i] {
                return Err(format!("the range `{}-{end}` runs backwards", members[i]));
            }
            out.push('-');
            push_literal(*end, out);
            i += 2;
        }
        i += 1;
    }
    out.push_str(if negated { "]" } else { "]&&[^/]]" });
    Ok(first + length + 1)
}

#[cfg(test)]
mod tests;
