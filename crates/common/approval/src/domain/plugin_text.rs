//! The text of a skill or command that comes with a plugin.
//! <https://code.claude.com/docs/en/skills.md>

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

    #[test]
    fn the_shell_lines_of_a_text_are_told() {
        assert_eq!(shell_lines("Now !`git status` and !`` no\n!`a b`!`c`\n```!\nx\ny\n```\nend"), ["git status", "a b", "x\ny"]);
        for (text, lines) in [("Now ```! a b\n```", ["a b"]), ("```!a```", ["a"]), ("x\n!`a |\nb` y", ["a |\nb"]), ("``` !`a` ```", ["a"]), ("  ```!\r\na\r\n  ```", ["a"])] {
            assert_eq!(shell_lines(text), lines, "{text:?}");
        }
        assert!(shell_lines("K=!`a` ```!``` ```!\nno end").is_empty());
    }
}
