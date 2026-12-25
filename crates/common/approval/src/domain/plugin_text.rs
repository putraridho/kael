//! The text of a skill or command that comes with a plugin, as an AI gets it. It is written for
//! Claude Code, which fills in what was typed after its name and the plugin's folders. Kael does
//! the same, so that it works with every AI.
//! <https://code.claude.com/docs/en/skills.md>
//!
//! A shell line in the text (`` !`git status` ``) is one that Claude Code runs by itself before the
//! AI reads the text. Kael runs nothing: the AI is told to, under the rules for its commands.

/// What stands for a folder in the text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folders {
    /// `${CLAUDE_PLUGIN_ROOT}`: the plugin's own.
    pub plugin: String,
    /// `${CLAUDE_SKILL_DIR}`: that of the skill's file.
    pub skill: String,
    /// `${CLAUDE_PROJECT_DIR}`.
    pub project: String,
}

/// `body` with `args`, what was typed after the name, and the `folders` filled in. `names`: what
/// the header calls the arguments, in their order. Arguments that the text has no place for go to
/// its end.
pub fn filled_in(body: &str, args: &str, names: &[String], folders: &Folders) -> String {
    let args = args.trim();
    let words = words_of(args);
    let mut out = String::with_capacity(body.len() + args.len());
    let mut placed = false;
    for line in without_shell_lines(body).split_inclusive('\n') {
        placed |= fill(line, args, &words, names, folders, &mut out);
    }
    if !placed && !args.is_empty() {
        out.push_str(&format!("\n\nARGUMENTS: {args}"));
    }
    out
}

/// What `typed` holds, by its quotes: `"a b" c` is two words.
fn words_of(typed: &str) -> Vec<String> {
    let (mut words, mut word, mut quote) = (Vec::new(), None::<String>, None);
    for c in typed.chars() {
        match quote {
            Some(open) if c == open => quote = None,
            None if matches!(c, '"' | '\'') => {
                quote = Some(c);
                word.get_or_insert_with(String::new);
            }
            None if c.is_whitespace() => words.extend(word.take()),
            _ => word.get_or_insert_with(String::new).push(c),
        }
    }
    words.extend(word);
    words
}

/// `body` where each shell line asks the AI to run it.
pub fn without_shell_lines(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut lines = body.split_inclusive('\n');
    while let Some(line) = lines.next() {
        if line.trim() == "```!" {
            let block: Vec<&str> = lines.by_ref().take_while(|line| line.trim() != "```").collect();
            out.push_str(&format!("Run this first and use its output here:\n```\n{}```\n", block.concat()));
            continue;
        }
        let mut rest = line;
        while let Some(at) = rest.find("!`") {
            let starts = rest[..at].chars().next_back().map_or(rest.len() == line.len(), char::is_whitespace);
            let command = rest[at + 2..].split_once('`').filter(|(command, _)| starts && !command.trim().is_empty());
            let Some((command, after)) = command else {
                out.push_str(&rest[..at + 2]);
                rest = &rest[at + 2..];
                continue;
            };
            out.push_str(&format!("{}(run `{command}` first and use its output here)", &rest[..at]));
            rest = after;
        }
        out.push_str(rest);
    }
    out
}

/// Append `text` to `out`, filled in; whether an argument was.
fn fill(text: &str, args: &str, words: &[String], names: &[String], folders: &Folders, out: &mut String) -> bool {
    let mut placed = false;
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        let (before, tail) = rest.split_at(at);
        let folder = folder_at(tail, folders).map(|(len, value)| (len, Some(value)));
        let is_argument = folder.is_none();
        match folder.or_else(|| argument_at(tail, args, words, names)) {
            Some((len, _)) if is_argument && before.ends_with('\\') => {
                out.push_str(&before[..before.len() - 1]);
                out.push_str(&tail[..len]);
                rest = &tail[len..];
            }
            Some((len, value)) => {
                out.push_str(before);
                out.push_str(value.unwrap_or(&tail[..len]));
                placed |= is_argument && value.is_some();
                rest = &tail[len..];
            }
            None => {
                out.push_str(before);
                out.push('$');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    placed
}

/// The folder that `text` starts with the name of, and how long that name is.
fn folder_at<'a>(text: &str, folders: &'a Folders) -> Option<(usize, &'a str)> {
    let all = [("CLAUDE_PLUGIN_ROOT", &folders.plugin), ("CLAUDE_SKILL_DIR", &folders.skill), ("CLAUDE_PROJECT_DIR", &folders.project)];
    let name = text.strip_prefix("${")?;
    let is_it = |known: &str| name.strip_prefix(known).is_some_and(|rest| rest.starts_with('}'));
    all.into_iter().find(|(known, value)| is_it(known) && !value.is_empty()).map(|(known, value)| (known.len() + 3, value.as_str()))
}

/// The place of an argument that `text` starts with, `$ARGUMENTS`, `$ARGUMENTS[0]`, `$0` or `$name`:
/// how long it is and what goes there. A numbered one that was not typed has nothing, and stays as
/// it is; one with a name is empty.
fn argument_at<'a>(text: &str, args: &'a str, words: &'a [String], names: &[String]) -> Option<(usize, Option<&'a str>)> {
    let after = &text[1..];
    if let Some(more) = after.strip_prefix("ARGUMENTS") {
        let digits = |more: &'_ str| more.len() - more.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let index = more.strip_prefix('[').map(|more| (&more[..digits(more)], &more[digits(more)..])).filter(|(index, rest)| !index.is_empty() && rest.starts_with(']')).map(|(index, _)| index);
        return match index {
            Some(index) => Some((12 + index.len(), words.get(index.parse::<usize>().ok()?).map(String::as_str))),
            None => Some((10, Some(args))),
        };
    }
    let digits = after.len() - after.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits > 0 {
        return Some((1 + digits, words.get(after[..digits].parse::<usize>().ok()?).map(String::as_str)));
    }
    let end = after.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-'))).unwrap_or(after.len());
    let place = names.iter().enumerate().filter(|(_, name)| !name.is_empty() && after[..end].starts_with(name.as_str())).max_by_key(|(_, name)| name.len());
    let (at, name) = place.filter(|(_, name)| !after[name.len()..end].starts_with(|c: char| c.is_alphanumeric() || c == '_'))?;
    Some((1 + name.len(), Some(words.get(at).map_or("", String::as_str))))
}

/// The shell lines of `body`, which Claude Code runs by itself when the text is called.
pub fn shell_lines(body: &str) -> Vec<String> {
    let mut found = Vec::new();
    with_shell_lines(body, |lines, _| {
        found.push(lines.trim().to_string());
        String::new()
    });
    found
}

/// `body` with what `put` makes of each shell line, or of a block of them. A line in one pair of
/// backquotes starts after a space or at the start of a line, and can go on in the next one; a block
/// can start anywhere.
fn with_shell_lines(body: &str, mut put: impl FnMut(&str, bool) -> String) -> String {
    const BLOCK: &str = "```!";
    const LINE: &str = "!`";
    let mut out = String::with_capacity(body.len());
    let mut done = 0;
    let mut from = 0;
    while let Some(at) = [BLOCK, LINE].iter().filter_map(|start| body[from..].find(start)).min().map(|at| from + at) {
        let is_a_block = body[at..].starts_with(BLOCK);
        let starts = is_a_block || body[..at].chars().next_back().is_none_or(char::is_whitespace);
        let (start, end) = if is_a_block { (BLOCK, "```") } else { (LINE, "`") };
        let inside = at + start.len();
        match body[inside..].find(end).filter(|len| starts && !body[inside..inside + len].trim().is_empty()) {
            Some(len) => {
                out.push_str(&body[done..at]);
                let lines = &body[inside..inside + len];
                out.push_str(&put(if is_a_block { lines.trim() } else { lines }, is_a_block));
                done = inside + len + end.len();
                from = done;
            }
            None => from = at + 1,
        }
    }
    out.push_str(&body[done..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(body: &str, args: &str) -> String {
        let folders = Folders { plugin: "/p".into(), skill: "/p/skills/s".into(), project: "/w".into() };
        filled_in(body, args, &["issue".into(), "issue-kind".into()], &folders)
    }

    #[test]
    fn arguments_go_where_the_text_has_a_place_for_them() {
        for (body, args, text) in [
            ("Do $ARGUMENTS now", " a b ", "Do a b now"),
            ("$0 then $1 and $ARGUMENTS[1]", "\"a b\" c", "a b then c and c"),
            ("costs \\$1.00 or $2", "x", "costs $1.00 or $2\n\nARGUMENTS: x"),
            ("Fix $issue ($issue-kind), $issues", "12", "Fix 12 (), $issues"),
            ("No place", "x y", "No place\n\nARGUMENTS: x y"),
            ("No place, $HOME, $", "", "No place, $HOME, $"),
            ("$ARGUMENTS", "$0 ${CLAUDE_PLUGIN_ROOT} !`rm x`", "$0 ${CLAUDE_PLUGIN_ROOT} !`rm x`"),
        ] {
            assert_eq!(filled(body, args), text, "{body}");
        }
    }

    #[test]
    fn folders_are_filled_in_and_an_unknown_one_stays() {
        let text = "${CLAUDE_PLUGIN_ROOT}/a ${CLAUDE_SKILL_DIR}/b ${CLAUDE_PROJECT_DIR} ${CLAUDE_EFFORT} ${";
        assert_eq!(filled(text, ""), "/p/a /p/skills/s/b /w ${CLAUDE_EFFORT} ${");
    }

    #[test]
    fn a_shell_line_is_left_to_the_ai() {
        let text = "- Now: !`git diff $0` and !`ls`\nHi!`x` !`` `!`\n```!\nnode -v\n```\nend";
        let want = "- Now: (run `git diff HEAD` first and use its output here) and (run `ls` first and use its output here)\nHi!`x` !`` `!`\nRun this first and use its output here:\n```\nnode -v\n```\nend";
        assert_eq!(filled(text, "HEAD"), want);
    }

    #[test]
    fn the_shell_lines_of_a_text_are_told() {
        assert_eq!(shell_lines("Now !`git status` and !`` no\n!`a b`!`c`\n```!\nx\ny\n```\nend"), ["git status", "a b", "x\ny"]);
        for (text, lines) in [("Now ```! a b\n```", ["a b"]), ("```!a```", ["a"]), ("x\n!`a |\nb` y", ["a |\nb"]), ("``` !`a` ```", ["a"]), ("  ```!\r\na\r\n  ```", ["a"])] {
            assert_eq!(shell_lines(text), lines, "{text:?}");
        }
        assert!(shell_lines("K=!`a` ```!``` ```!\nno end").is_empty());
    }
}
