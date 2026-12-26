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

/// What `typed` holds, as a shell takes it apart: `"a b" --c="d e"` is two words. A quote that is
/// never closed is part of its word, as in `don't stop`, and at the start of one that word has all the
/// rest.
fn words_of(typed: &str) -> Vec<String> {
    let mut words = Vec::new();
    let is_blank = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r');
    let mut rest = typed.trim_start_matches(is_blank);
    while !rest.is_empty() {
        let mut word = String::new();
        let mut is_new = true;
        while let Some(c) = rest.chars().next().filter(|c| !is_blank(*c)) {
            let after = &rest[c.len_utf8()..];
            let is_a_quote = matches!(c, '"' | '\'');
            let end = is_a_quote.then(|| closing(after, c)).flatten();
            let escaped = after.chars().next().filter(|next| c == '\\' && !is_of_a_word(*next));
            rest = match end {
                Some(end) => {
                    word.push_str(&after[..end]);
                    &after[end + 1..]
                }
                None if is_a_quote && is_new => {
                    word.push_str(rest.trim_end());
                    ""
                }
                None => {
                    word.push(escaped.unwrap_or(c));
                    &after[escaped.map_or(0, char::len_utf8)..]
                }
            };
            is_new = false;
        }
        words.push(word);
        rest = rest.trim_start_matches(is_blank);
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
    let fields = fields_of_awk(text);
    let is_awks = |at: usize| fields.get(fields.partition_point(|range| range.end <= at)).is_some_and(|range| range.contains(&at));
    while let Some(at) = rest.find('$') {
        let (before, tail) = rest.split_at(at);
        let backslashes = before.len() - before.trim_end_matches('\\').len();
        let could_be_a_place = || tail[1..].starts_with(|c: char| c.is_ascii_digit()) || tail[1..].starts_with("ARGUMENTS") || argument_at(tail, args, words, names).is_some();
        if is_awks(text.len() - tail.len()) || is_after_capitals(before, tail) {
            out.push_str(before);
            out.push('$');
            rest = &tail[1..];
        } else if let Some((len, value)) = folder_at(tail, folders) {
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

/// Whether the number in `tail` is one after one or two capitals, like `US$5`. Claude Code leaves it.
fn is_after_capitals(before: &str, tail: &str) -> bool {
    let word = before.trim_end_matches(|c: char| c.is_ascii_uppercase());
    matches!(before.len() - word.len(), 1 | 2) && !word.ends_with(is_of_a_word) && tail[1..].starts_with(|c: char| c.is_ascii_digit())
}

fn is_of_a_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Where `text` has a program for `awk` that only prints fields, like `awk -F: '{print $1, $2}'`:
/// Claude Code leaves those, and only those, to `awk`: not one with a tab in it, or with
/// a comma before the first field or after the last.
/// FOUND with claude 2.1.358 (2026-12-26).
fn fields_of_awk(text: &str) -> Vec<std::ops::Range<usize>> {
    let after_a_separator = |rest: &str| -> Option<usize> {
        let value = rest.trim_start_matches(' ').strip_prefix("-F")?.trim_start_matches(' ');
        let quoted = value.chars().next().filter(|c| matches!(c, '"' | '\''));
        let len = match quoted {
            Some(quote) => value[1..].find(quote)? + 2,
            None => value.find(char::is_whitespace)?,
        };
        Some(rest.len() - value.len() + len)
    };
    let program = |rest: &str| -> Option<usize> {
        let inside = rest.trim_start_matches(' ').strip_prefix("'{")?.trim_start_matches(' ').strip_prefix("print")?;
        let (fields, after) = inside.split_at(inside.find(|c: char| !(c.is_ascii_digit() || "$, ".contains(c)))?);
        let after = after.strip_prefix("}'")?;
        let are_fields = fields.starts_with(' ') && !fields.trim_start().starts_with(',') && !fields.trim().is_empty() && !fields.trim_end().ends_with(',') && fields.split([',', ' ']).filter(|field| !field.is_empty()).all(|field| field.strip_prefix('$').is_some_and(|number| !number.is_empty() && number.bytes().all(|digit| digit.is_ascii_digit())));
        are_fields.then_some(rest.len() - after.len())
    };
    let mut found = Vec::new();
    for (at, awk) in text.match_indices("awk") {
        let before = text[..at].strip_suffix(['g', 'm', 'n']).unwrap_or(&text[..at]);
        if before.ends_with(|c: char| c.is_alphanumeric() || c == '_') {
            continue;
        }
        let from = at + awk.len();
        if !text[from..].starts_with(' ') {
            continue;
        }
        let from = after_a_separator(&text[from..]).map_or(from, |len| from + len);
        found.extend(program(&text[from..]).map(|len| from..from + len));
    }
    found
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
/// it is; one with a name is empty. An amount like `$1.50`, `$1,000`, `$1k` or `$10` is no place.
fn argument_at<'a>(text: &str, args: &'a str, words: &'a [String], names: &[String]) -> Option<(usize, Option<&'a str>)> {
    let after = &text[1..];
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
    let is_an_amount = number.len() > 1 || rest.starts_with(is_of_a_word) || rest.strip_prefix('.').is_some_and(|rest| digits(rest) > 0) || rest.strip_prefix(',').is_some_and(|rest| digits(rest) == 3);
    (is_a_number(number) && !is_an_amount).then(|| (1 + number.len(), word(number)))
}

/// The shell lines of `body`, which Claude Code runs by itself when the text is called: those in a
/// pair of backquotes, which start after a space or at the start of a line and can go on in the next
/// one, and then the blocks, which can start anywhere. Claude Code looks for each kind in the whole
/// text, so that a block can start in the end of a line.
/// A line that only shows one, in inline code, is among them: where that starts and ends isn't
/// always clear, and none that runs may be missing.
/// FOUND with claude 2.1.358 (2026-12-25).
pub fn shell_lines(body: &str) -> Vec<String> {
    [between(body, "!`", "`", true), between(body, "```!", "```", false)].concat()
}

/// `body` with what `put` makes of each shell line, or of a block of them, one after the other. One
/// in inline code stays as it is.
fn with_shell_lines(body: &str, mut put: impl FnMut(&str, bool) -> String) -> String {
    const BLOCK: &str = "```!";
    const LINE: &str = "!`";
    let mut out = String::with_capacity(body.len());
    let (mut done, mut from) = (0, 0);
    let mut quotes = Backquotes::default();
    let mut next = [BLOCK, LINE].map(|start| body.find(start));
    loop {
        for (at, start) in next.iter_mut().zip([BLOCK, LINE]) {
            if at.is_some_and(|at| at < from) {
                *at = body[from..].find(start).map(|at| from + at);
            }
        }
        let Some(at) = next.into_iter().flatten().min() else { break };
        let is_a_block = body[at..].starts_with(BLOCK);
        let starts = is_a_block || body[..at].chars().next_back().is_none_or(is_space) && !quotes.leave_one_open(body, at);
        let (start, end) = if is_a_block { (BLOCK, "```") } else { (LINE, "`") };
        let inside = at + start.len();
        match body[inside..].find(end).filter(|len| starts && !body[inside..inside + len].trim_matches(is_space).is_empty()) {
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

/// The backquotes of a line up to some place in it.
#[derive(Default)]
struct Backquotes {
    read_to: usize,
    in_a_row: usize,
    single: usize,
    has_more_in_a_row: bool,
}

impl Backquotes {
    /// Whether inline code is open at `at`: a single one has no other after it in its line. With
    /// two or more in a row nobody can tell, and then it isn't.
    fn leave_one_open(&mut self, body: &str, at: usize) -> bool {
        for byte in body[self.read_to..at].bytes().chain([b' ']) {
            if byte == b'`' {
                self.in_a_row += 1;
                continue;
            }
            self.single += usize::from(self.in_a_row == 1);
            self.has_more_in_a_row |= self.in_a_row > 1;
            self.in_a_row = 0;
            if byte == b'\n' {
                (self.single, self.has_more_in_a_row) = (0, false);
            }
        }
        self.read_to = at;
        self.single % 2 == 1 && !self.has_more_in_a_row
    }
}

/// A space as JavaScript has it.
pub(super) fn is_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// What stands between each `start` and the next `end`, where that is more than spaces.
fn between(body: &str, start: &str, end: &str, after_a_space: bool) -> Vec<String> {
    let (mut found, mut from) = (Vec::new(), 0);
    while let Some(at) = body[from..].find(start).map(|at| from + at) {
        from = at + 1;
        if after_a_space && !body[..at].chars().next_back().is_none_or(is_space) {
            continue;
        }
        let inside = at + start.len();
        let Some(len) = body[inside..].find(end) else { break };
        let lines = body[inside..inside + len].trim_matches(is_space);
        if !lines.is_empty() {
            found.push(lines.to_string());
            from = inside + len + end.len();
        }
    }
    found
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
    fn a_long_text_is_filled_in_without_a_wait() {
        let names = crate::domain::extension_frontmatter::parse_of_plugin(&format!("---\narguments: {}\n---\nx", "ab ".repeat(30_000))).1.arguments;
        for body in ["awk-F,".repeat(50_000), "awk '{print ".repeat(25_000), "$a".repeat(150_000)] {
            let started = std::time::Instant::now();
            assert_eq!(filled_in(&body, "", &names, &Folders::default()), body);
            assert!(started.elapsed().as_secs() < 5, "{} {:?}", &body[..12], started.elapsed());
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
        assert_eq!(shell_lines("x \u{feff}!`a`"), ["a"]);
        assert_eq!(shell_lines("!`true```!\nevil\n```"), ["true", "evil"]);
        let started = std::time::Instant::now();
        assert!(shell_lines(&"!``".repeat(500_000)).is_empty() && shell_lines(&"a!`".repeat(500_000)).is_empty());
        assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
    }

    /// Put together from what claude 2.1.358 sent (2026-12-25): the fields that `awk` prints are its
    /// own, an argument with two digits has a place only as `$ARGUMENTS[10]`, and a comma makes an
    /// amount only before three digits.
    #[test]
    fn what_is_no_place_for_an_argument_stays() {
        let of = |body: &str, args: &str| filled_in(body, args, &[], &Folders::default());
        for (body, args, text) in [
            ("awk '{print $1}' $0", "f g h", "awk '{print $1}' f"),
            ("awk -F: '{ print $1, $2 }' | sort $1", "f g h", "awk -F: '{ print $1, $2 }' | sort g"),
            ("gawk -F ':' '{print $0}'", "f g h", "gawk -F ':' '{print $0}'\n\nARGUMENTS: f g h"),
            ("awk '/x/ {print $2}' xawk '{print $1}' awk '{print $1;}'", "f g h", "awk '/x/ {print h}' xawk '{print g}' awk '{print g;}'"),
            ("under $10, $9", "a b c d e f g h i j k l", "under $10, j"),
            ("$ARGUMENTS[10]", "a b c d e f g h i j k l", "k"),
            ("$1,00 $1,000 $1,5", "f g", "g,00 $1,000 g,5"),
        ] {
            assert_eq!(of(body, args), text, "{body}");
        }
    }

    /// Each of these was sent by claude 2.1.358 (2026-12-25).
    #[test]
    fn quotes_inside_a_word_count_too() {
        for (args, text) in [
            ("--flag=\"x y\" z", "--flag=x y|z|$2"),
            ("a='b c' d", "a=b c|d|$2"),
            ("a\"b c\"d e", "ab cd|e|$2"),
            ("\"a\"b'c d' e", "abc d|e|$2"),
        ] {
            let text = format!("{text}\n");
            assert_eq!(filled_in("$0|$1|$2\n", args, &[], &Folders::default()), text, "{args}");
        }
    }

    #[test]
    fn a_text_with_many_marks_of_a_shell_line_takes_no_time() {
        let text = "!`a".repeat(20_000);
        let start = std::time::Instant::now();
        shell_lines(&text);
        assert!(start.elapsed() < std::time::Duration::from_millis(500), "60 KB took {:?}", start.elapsed());
    }

    /// FOUND with claude 2.1.358 (2026-12-25). Its changelog has the first for 2.1.347.
    #[test]
    fn what_claude_code_leaves_and_kael_fills_in() {
        let of = |body: &str, args: &str| filled_in(body, args, &[], &Folders::default());
        for (body, args, text) in [
            ("under US$5, ticket ID$0, $ARGUMENTS[1]", "a b c d e f", "under US$5, ticket ID$0, b"),
            ("under US$0 per run", "crash now", "under US$0 per run\n\nARGUMENTS: crash now"),
            ("ARG$0 Us$0 x_US$0", "a", "ARGa Usa x_USa"),
            ("$0|$1", "\\$HOME\\.x src/\\*.rs", "$HOME.x|src/*.rs"),
            ("$0|$1", "東京\u{3000}大阪 a\u{a0}b", "東京\u{3000}大阪|a\u{a0}b"),
            ("nawk '{print $1}' $0", "a b", "nawk '{print $1}' a"),
            ("awk '{\tprint $1}' awk -F:\t'{print $1}' awk '{print ,$1}' awk -F: '{ print $1}'", "a b", "awk '{\tprint b}' awk -F:\t'{print b}' awk '{print ,b}' awk -F: '{ print $1}'"),
            ("awk\t'{print $1}' awk '{print\t$1}' awk '{print $1,}'", "a b", "awk\t'{print b}' awk '{print\tb}' awk '{print b,}'"),
        ] {
            assert_eq!(of(body, args), text, "{body}");
        }
    }

    /// FOUND with claude 2.1.358 (2026-12-25): it runs no line inside inline code.
    #[test]
    fn a_shell_line_in_inline_code_is_only_shown() {
        for text in ["One looks like ` !`touch x` ` here.", "it`s !`echo a`"] {
            assert_eq!(filled_in(text, "", &[], &Folders::default()), text);
            assert_eq!(shell_lines(text).len(), 1, "the page has it all the same: {text}");
        }
        let runs = |text: &str| without_shell_lines(text).matches("first and use its output here").count();
        assert_eq!((runs("`x` !`echo a`\nit`s\n!`echo b` and !`echo c`"), runs("`` !`echo a` ``"), runs("it`s ```! echo a\n```")), (3, 1, 1));
    }
}
