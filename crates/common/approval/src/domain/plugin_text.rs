//! The text of a skill or command that comes with a plugin.
//! <https://code.claude.com/docs/en/skills.md>

/// The shell lines of `body`, which Claude Code runs by itself when the text is called: those in a
/// pair of backquotes, which start after a space or at the start of a line and can go on in the next
/// one, and then the blocks, which can start anywhere. Claude Code looks for each kind in the whole
/// text, so that a block can start in the end of a line.
/// FOUND with claude 2.1.358 (2026-12-25).
pub fn shell_lines(body: &str) -> Vec<String> {
    [between(body, "!`", "`", true), between(body, "```!", "```", false)].concat()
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
}
