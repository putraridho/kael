//! The text of a skill or command that comes with a plugin, as an AI gets it. It is written for
//! Claude Code, which fills in what was typed after its name and the plugin's folders. Kael does
//! the same, so that it works with every AI.
//! <https://code.claude.com/docs/en/skills.md>
//!
//! A shell line in the text (`` !`git status` ``) is one that Claude Code runs by itself before the
//! AI reads the text. Kael runs nothing: the AI is told to, under the rules for its commands.

/// What stands for a folder in the text. An empty one stays as it is written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folders {
    /// `${CLAUDE_PLUGIN_ROOT}`: the plugin's own.
    pub plugin: String,
    /// `${CLAUDE_PLUGIN_DATA}`: where it keeps files that outlive an update.
    pub data: String,
    /// `${CLAUDE_SKILL_DIR}`: that of the skill's file. A command has none.
    pub skill: String,
    /// `${CLAUDE_PROJECT_DIR}`.
    pub project: String,
}

/// `body` with `args`, what was typed after the name, and the `folders` filled in. `names`: what
/// the header calls the arguments, in their order. Arguments that the text has no place for go to
/// its end.
/// FOUND with claude 2.1.358 (2026-12-25), here and below, where the page above says nothing of it.
pub fn filled_in(body: &str, args: &str, names: &[String], folders: &Folders) -> String {
    let args = with_folders(args.trim(), folders);
    let words = words_of(&args);
    let mut out = String::with_capacity(body.len() + args.len());
    let placed = fill(&without_shell_lines(body), &args, &words, names, folders, &mut out);
    if !placed && !args.is_empty() {
        out.push_str(&format!("\n\nARGUMENTS: {args}"));
    }
    out
}

fn with_folders(text: &str, folders: &Folders) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("${") {
        let (len, value) = folder_at(&rest[at..], folders).unwrap_or((2, "${"));
        out.push_str(&rest[..at]);
        out.push_str(value);
        rest = &rest[at + len..];
    }
    out + rest
}

/// What `typed` holds, by the quotes at the start of a word: `"a b" c` is two words, and so is
/// `don't stop`. One that is never closed belongs to its word, which then has all the rest.
fn words_of(typed: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut rest = typed.trim_start();
    while let Some(first) = rest.chars().next() {
        let quoted = matches!(first, '"' | '\'').then(|| closing(&rest[1..], first).map(|end| (&rest[1..=end], &rest[end + 2..])));
        let (mut word, mut left) = match quoted {
            Some(None) => (rest.trim_end().to_string(), ""),
            Some(Some((inside, after))) => (inside.to_string(), after),
            None => (String::new(), rest),
        };
        while let Some(c) = left.chars().next().filter(|c| !c.is_whitespace()) {
            let escaped = left[c.len_utf8()..].chars().next().filter(|next| c == '\\' && (next.is_whitespace() || matches!(next, '"' | '\'')));
            word.push(escaped.unwrap_or(c));
            left = &left[c.len_utf8() + escaped.map_or(0, char::len_utf8)..];
        }
        words.push(word);
        rest = left.trim_start();
    }
    words
}

/// Where `quote` closes in `text`: not after a backslash in double quotes.
fn closing(text: &str, quote: char) -> Option<usize> {
    let mut is_escaped = false;
    text.char_indices().find(|(_, c)| {
        let closes = *c == quote && !is_escaped;
        is_escaped = quote == '"' && *c == '\\' && !is_escaped;
        closes
    }).map(|(at, _)| at)
}

/// `body` where each shell line asks the AI to run it.
pub fn without_shell_lines(body: &str) -> String {
    with_shell_lines(body, |lines, _| match lines.contains(['\n', '`']) {
        true => format!("Run this first and use its output here:\n```\n{lines}\n```"),
        false => format!("(run `{lines}` first and use its output here)"),
    })
}

/// Append `text` to `out`, filled in; whether an argument was. One backslash before a place for an
/// argument keeps it as it is, and more of them stay.
fn fill(text: &str, args: &str, words: &[String], names: &[String], folders: &Folders, out: &mut String) -> bool {
    let mut placed = false;
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        let (before, tail) = rest.split_at(at);
        let backslashes = before.len() - before.trim_end_matches('\\').len();
        let could_be_a_place = || tail[1..].starts_with(|c: char| c.is_ascii_digit()) || tail[1..].starts_with("ARGUMENTS") || argument_at(tail, args, words, names).is_some();
        if let Some((len, value)) = folder_at(tail, folders) {
            out.push_str(before);
            out.push_str(value);
            rest = &tail[len..];
        } else if let Some((len, value)) = argument_at(tail, args, words, names).filter(|_| backslashes % 2 == 0) {
            out.push_str(before);
            out.push_str(value.unwrap_or(&tail[..len]));
            placed |= value.is_some();
            rest = &tail[len..];
        } else {
            out.push_str(if backslashes == 1 && could_be_a_place() { &before[..before.len() - 1] } else { before });
            out.push('$');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    placed
}

/// The folder that `text` starts with the name of, and how long that name is. Grok has names of its
/// own for them: the guide of grok 1.0.116 (2026-12-25), `08-skills.md`.
fn folder_at<'a>(text: &str, folders: &'a Folders) -> Option<(usize, &'a str)> {
    let all = [
        ("CLAUDE_PLUGIN_ROOT", &folders.plugin), ("GROK_PLUGIN_ROOT", &folders.plugin), ("CLAUDE_PLUGIN_DATA", &folders.data), ("GROK_PLUGIN_DATA", &folders.data),
        ("CLAUDE_SKILL_DIR", &folders.skill), ("SKILL_DIR", &folders.skill), ("CLAUDE_PROJECT_DIR", &folders.project),
    ];
    let name = text.strip_prefix("${")?;
    let is_it = |known: &str| name.strip_prefix(known).is_some_and(|rest| rest.starts_with('}'));
    all.into_iter().find(|(known, value)| is_it(known) && !value.is_empty()).map(|(known, value)| (known.len() + 3, value.as_str()))
}

/// The place of an argument that `text` starts with, `$ARGUMENTS`, `$ARGUMENTS[0]`, `$0` or `$name`:
/// how long it is and what goes there. A numbered one that was not typed has nothing, and stays as
/// it is; one with a name is empty. An amount like `$1.50` or `$1k` is no place.
fn argument_at<'a>(text: &str, args: &'a str, words: &'a [String], names: &[String]) -> Option<(usize, Option<&'a str>)> {
    let after = &text[1..];
    let is_of_a_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let named = |name: &&String| !name.is_empty() && after.strip_prefix(name.as_str()).is_some_and(|rest| !rest.starts_with(|c| is_of_a_word(c) || c == '['));
    if let Some(name) = names.iter().filter(named).max_by_key(|name| name.len()) {
        let at = names.iter().position(|known| known == name)?;
        return Some((1 + name.len(), Some(words.get(at).map_or("", String::as_str))));
    }
    let digits = |text: &str| text.len() - text.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let is_a_number = |text: &str| !text.is_empty() && (text == "0" || !text.starts_with('0'));
    let word = |number: &str| words.get(number.parse::<usize>().ok()?).map(String::as_str);
    if let Some(more) = after.strip_prefix("ARGUMENTS") {
        let index = more.strip_prefix('[').map(|more| more.split_at(digits(more))).filter(|(index, rest)| is_a_number(index) && rest.starts_with(']'));
        return Some(index.map_or((10, Some(args)), |(index, _)| (12 + index.len(), word(index))));
    }
    let (number, rest) = after.split_at(digits(after));
    let is_an_amount = rest.starts_with(is_of_a_word) || rest.strip_prefix(['.', ',']).is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
    (is_a_number(number) && !is_an_amount).then(|| (1 + number.len(), word(number)))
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
        let folders = Folders { plugin: "/p".into(), data: "/d".into(), skill: "/p/skills/s".into(), project: "/w".into() };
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
            ("$ARGUMENTS / $0", "$0 ${CLAUDE_PLUGIN_ROOT} !`rm x`", "$0 /p !`rm x` / $0"),
        ] {
            assert_eq!(filled(body, args), text, "{body}");
        }
    }

    /// Each of these was sent by claude 2.1.358 (2026-12-25), which left `ARGUMENTS:` out where the
    /// text has a place for them.
    #[test]
    fn a_text_is_filled_in_as_claude_code_does() {
        let of = |names: &[&str], body: &str, args: &str| {
            let names: Vec<String> = names.iter().map(|name| name.to_string()).collect();
            let text = filled_in(body, args, &names, &Folders { plugin: "/p".into(), ..Folders::default() });
            text.strip_suffix(&format!("\n\nARGUMENTS: {}", args.trim())).map_or(text.clone(), |text| format!("{text} +"))
        };
        for (body, args, text) in [
            (r"a \\$1 b \\\$1", "x y", r"a \\y b \\\$1"),
            (r"cost \$5 and \$ARGUMENTS and \$HOME", "", r"cost $5 and $ARGUMENTS and \$HOME"),
            (r"cost \$5.00 and \$ARGUMENTS", "x", "cost $5.00 and $ARGUMENTS +"),
            ("$0foo $0_x $1st $0-a $0.5 $0é", "x y", "$0foo $0_x $1st x-a $0.5 xé"),
            ("costs $1.00, $1k, $1,000", "a b", "costs $1.00, $1k, $1,000 +"),
            ("$ARGUMENTS_X $ARGUMENTSfoo $ARGUMENTS[x] $ARGUMENTS[0]z $ARGUMENTS.", "x y", "x y_X x yfoo x y[x] xz x y."),
            ("${ARGUMENTS} ${0} ${1}", "x y", "${ARGUMENTS} ${0} ${1} +"),
            ("$99999999999999999999999 $ARGUMENTS[99999999999999999999999]", "x", "$99999999999999999999999 $ARGUMENTS[99999999999999999999999] +"),
            ("$00 $01", "x y", "$00 $01 +"),
            ("$0|$1|$2", r#"a\ b "c\"d" e"#, r#"a b|c\"d|e"#),
            ("$0|$1|$2", "don't do that", "don't|do|that"),
            ("$0|$1|$2", "say \"hello world", "say|\"hello world|$2"),
            ("$0|$1|$2|$3", "a | b $HOME", "a|||b|$HOME"),
            ("$0|$1|$2", "\"\" b", "|b|$2"),
            ("$ARGUMENTS / $0 / $1", "\"$1\" \"$ARGUMENTS\"", "\"$1\" \"$ARGUMENTS\" / $1 / $ARGUMENTS"),
            ("$0|$1|$ARGUMENTS", "a\nb c", "a|b|a\nb c"),
            ("see $5.", "x", "see $5. +"),
            ("$ARGUMENTS", "${CLAUDE_PLUGIN_ROOT}", "/p"),
        ] {
            assert_eq!(of(&[], body, args), text, "{body}");
        }
        for (names, body, args, text) in [
            (&["issue", "kind"][..], "$issue $issue-kind $issues $issue_x $issue[0] $kind.", "1 2", "1 1-kind $issues $issue_x $issue[0] 2."),
            (&["issue-kind", "issue"], "$issue-kind $issue", "1 2", "1 2"),
            (&["ARGUMENTS", "x"], "$ARGUMENTS $x", "p q", "p q"),
            (&["a", "b"], "see $b.", "x", "see ."),
            (&["a"], r"\$a $a", "x", "$a x"),
            (&["größe"], "$größe", "x", "x"),
        ] {
            assert_eq!(of(names, body, args), text, "{body}");
        }
    }

    #[test]
    fn folders_are_filled_in_and_an_unknown_one_stays() {
        let text = "${CLAUDE_PLUGIN_ROOT}/a ${CLAUDE_SKILL_DIR}/b ${CLAUDE_PROJECT_DIR} ${CLAUDE_PLUGIN_DATA}/c ${CLAUDE_EFFORT} ${";
        assert_eq!(filled(text, ""), "/p/a /p/skills/s/b /w /d/c ${CLAUDE_EFFORT} ${");
        assert_eq!(filled("${GROK_PLUGIN_DATA} ${SKILL_DIR} \\${GROK_PLUGIN_ROOT}", ""), "/d /p/skills/s \\/p");
        assert_eq!(filled_in("${CLAUDE_SKILL_DIR}", "", &[], &Folders::default()), "${CLAUDE_SKILL_DIR}", "a command has no such folder");
    }

    #[test]
    fn a_shell_line_is_left_to_the_ai() {
        let text = "- Now: !`git diff $0` and !`ls`\nHi!`x` !`` `!`\n```!\nnode -v\n```\nend";
        let want = "- Now: (run `git diff HEAD` first and use its output here) and (run `ls` first and use its output here)\nHi!`x` !`` `!`\n(run `node -v` first and use its output here)\nend";
        assert_eq!(filled(text, "HEAD"), want);
        assert_eq!(filled("a\n```!\necho hi\necho $0\n```\nb", "x"), "a\nRun this first and use its output here:\n```\necho hi\necho x\n```\nb");
        assert_eq!(filled("a ```!echo hi``` b", ""), "a (run `echo hi` first and use its output here) b");
        assert_eq!(filled("a\n```!\necho hi\nand prose", ""), "a\n```!\necho hi\nand prose", "nobody runs one that is never closed");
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
