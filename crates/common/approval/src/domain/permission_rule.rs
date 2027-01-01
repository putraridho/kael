//! Claude Code's allow-rule syntax: checking a rule and matching a call against rules.

use kael_shared::domain::kbd::{text, word};
use crate::domain::shell_words::split_chain;


/// A rule as Claude Code reads one: a tool name, or `Tool(content)`. Rejects what would
/// be written to the file and then never match (or break the parser).
pub fn validate_rule(rule: &str) -> Result<String, String> {
    let rule = rule.trim();
    let bad = |why: &str| Err(format!("not a permission rule ({why}); examples: Bash(cargo test:*), Read(//tmp/**), WebFetch(domain:docs.rs)"));
    let (tool, content) = match rule.split_once('(') {
        Some((tool, rest)) => match rest.strip_suffix(')') {
            Some(content) => (tool, Some(content)),
            None => return bad("missing the closing parenthesis"),
        },
        None => (rule, None),
    };
    if matches!(rule.to_ascii_lowercase().as_str(), "all" | "any" | "everything" | "*" | "yes") {
        return Err(text!("not a permission rule: no rule allows everything. To be asked less, press ", word::SHIFT_TAB, " or use /mode auto; to allow one tool or command, name it, e.g. Bash(cargo test:*), Edit or WebFetch(domain:docs.rs)").to_string());
    }
    let first_ok = tool.starts_with("mcp__") || tool.chars().next().is_some_and(|c| c.is_ascii_uppercase());
    let name_ok = first_ok && tool.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '*' | '-' | '.'));
    if !name_ok {
        return bad("it should start with a tool name such as Bash, Read, Write or WebFetch");
    }
    if content.is_some_and(|c| c.trim().is_empty() || c.contains('\n')) {
        return bad("the part in parentheses is empty or has a line break");
    }
    Ok(rule.to_string())
}


/// The rules of a `CODE_ALLOWED_TOOLS` list, as Claude Code's `--allowedTools` reads it:
/// separated by spaces or commas, except inside parentheses (`Bash(cargo test) Edit`).
pub fn split_rules(list: &str) -> Vec<String> {
    let (mut rules, mut rule, mut depth) = (Vec::new(), String::new(), 0usize);
    for c in list.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 && (c == ',' || c.is_whitespace()) {
            if !rule.is_empty() {
                rules.push(std::mem::take(&mut rule));
            }
        } else {
            rule.push(c);
        }
    }
    if !rule.is_empty() {
        rules.push(rule);
    }
    rules
}

/// Whether `rules` (Claude Code's allow-rule syntax, e.g. from `CODE_ALLOWED_TOOLS`) allow this
/// call without asking. Claude Code applies such rules itself; a CLI that asks Kael about
/// every call instead (Antigravity) gets the same answer here. Only forms whose meaning is
/// certain match: a bare tool name (`Edit`), and for Bash an exact command (`Bash(cargo test)`),
/// a prefix (`Bash(git status:*)`) or a `*` wildcard (`Bash(python3 *)`). Every simple command
/// of a chain must match, and a command [`split_chain`] refuses (`$`, backticks, subshells, a
/// redirection to a file) never does. Anything else (`Edit(src/**)`) is left to asking.
pub fn allowed_by(rules: &[String], tool: &str, command: Option<&str>) -> bool {
    if rules.iter().any(|r| r == tool) {
        return true;
    }
    if tool != "Bash" {
        return false;
    }
    let specs = || rules.iter().filter_map(|r| r.strip_prefix("Bash(")?.strip_suffix(')'));
    let Some(command) = command else { return false };
    if specs().next().is_none() {
        return false;
    }
    let Ok(segments) = split_chain(command) else { return false };
    let mut words: Vec<&str> = Vec::new();
    let mut joined = String::new();
    segments.iter().all(|segment| {
        words.clear();
        words.extend(segment.iter().map(|w| w.text.as_str()));
        joined.clear();
        specs().any(|spec| bash_spec_matches(spec, &words, &mut joined))
    })
}

/// One simple command's words against the part of a `Bash(...)` rule in parentheses.
/// `joined` caches the words joined by spaces for the wildcard form: empty until a wildcard
/// rule first needs it, then reused by the rest of the rules for this command.
fn bash_spec_matches(spec: &str, words: &[&str], joined: &mut String) -> bool {
    if let Some(prefix) = spec.strip_suffix(":*") {
        let mut want = prefix.split_whitespace().peekable();
        if want.peek().is_none() {
            return false;
        }
        let mut have = words.iter();
        return want.all(|w| have.next() == Some(&w));
    }
    if spec.contains('*') {
        if joined.is_empty() && !words.is_empty() {
            for (i, word) in words.iter().enumerate() {
                if i > 0 {
                    joined.push(' ');
                }
                joined.push_str(word);
            }
        }
        return wildcard_matches(spec, joined);
    }
    spec.split_whitespace().eq(words.iter().copied())
}

/// `*` matches any run of characters (spaces too); everything else matches itself.
/// `pattern` holds at least one `*`.
fn wildcard_matches(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let first = parts.next().unwrap_or("");
    let last = parts.next_back().unwrap_or("");
    if !text.starts_with(first) || text.len() < first.len() + last.len() || !text[first.len()..].ends_with(last) {
        return false;
    }
    let mut rest = &text[first.len()..text.len() - last.len()];
    for part in parts {
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    true
}
