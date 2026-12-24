//! Which lines of a Rust file are non-doc `//` comment lines. A `//` line that is not a doc
//! comment (`///`, `//!`) and not `// SAFETY:` is banned. The scanner tracks raw strings and
//! block comments so it never mistakes string content for a comment: a `//` inside
//! `r#"..."#` or `/* ... */` is left alone.

/// The scanner's state between lines: inside a block comment, or inside a raw string with
/// this many `#`s.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct State {
    in_block: bool,
    raw: Option<usize>,
}

/// A full-line `//` comment that is not a doc comment.
fn is_line_comment(line: &[char]) -> bool {
    let rest = skip_space(line);
    rest.len() >= 2 && rest[0] == '/' && rest[1] == '/' && !matches!(rest.get(2), Some('!' | '/'))
}

/// A `// SAFETY:` comment, which stays.
fn is_allowed(line: &[char]) -> bool {
    let rest = skip_space(line);
    if rest.len() < 2 || rest[0] != '/' || rest[1] != '/' {
        return false;
    }
    skip_space(&rest[2..]).starts_with(&['S', 'A', 'F', 'E', 'T', 'Y', ':'])
}

fn skip_space(line: &[char]) -> &[char] {
    let start = line.iter().position(|c| !c.is_whitespace()).unwrap_or(line.len());
    &line[start..]
}

fn find(line: &[char], from: usize, needle: &[char]) -> Option<usize> {
    if needle.is_empty() || from > line.len() {
        return None;
    }
    (from..=line.len().saturating_sub(needle.len())).find(|&i| line[i..].starts_with(needle))
}

/// Skip a single-line string or char literal starting at the opening quote.
fn skip_quoted(line: &[char], mut i: usize, quote: char) -> usize {
    i += 1;
    while i < line.len() {
        if line[i] == '\\' {
            i += 2;
            continue;
        }
        if line[i] == quote {
            return i + 1;
        }
        i += 1;
    }
    line.len()
}

/// If a raw string starts at `i` (`r"`, `r#"`, ..., `br"`, `br#"`), its `#` count and the
/// index of its opening quote.
fn raw_at(line: &[char], i: usize) -> Option<(usize, usize)> {
    let mut j = i;
    if line[j] == 'b' {
        j += 1;
        if j >= line.len() || line[j] != 'r' {
            return None;
        }
    }
    if line[j] != 'r' {
        return None;
    }
    let mut k = j + 1;
    let mut hashes = 0;
    while k < line.len() && line[k] == '#' {
        hashes += 1;
        k += 1;
    }
    (k < line.len() && line[k] == '"').then_some((hashes, k))
}

/// Advance the block-comment and raw-string state through one kept line.
fn scan(line: &[char], mut state: State) -> State {
    let n = line.len();
    let mut i = 0;
    while i < n {
        if state.in_block {
            match find(line, i, &['*', '/']) {
                None => return state,
                Some(j) => {
                    state.in_block = false;
                    i = j + 2;
                }
            }
            continue;
        }
        if let Some(hashes) = state.raw {
            let Some(j) = find(line, i, &['"']) else { return state };
            let after = &line[(j + 1).min(n)..(j + 1 + hashes).min(n)];
            if after.len() == hashes && after.iter().all(|c| *c == '#') {
                state.raw = None;
                i = j + 1 + hashes;
            } else {
                i = j + 1;
            }
            continue;
        }
        let c = line[i];
        let d = line.get(i + 1).copied();
        match (c, d) {
            ('/', Some('/')) => return state,
            ('/', Some('*')) => {
                state.in_block = true;
                i += 2;
                continue;
            }
            ('"', _) => {
                i = skip_quoted(line, i, '"');
                continue;
            }
            ('\'', _) => {
                i = skip_quoted(line, i, '\'');
                continue;
            }
            ('b', Some('"')) => {
                i = skip_quoted(line, i + 1, '"');
                continue;
            }
            ('r' | 'b', _) => {
                if let Some((hashes, quote)) = raw_at(line, i) {
                    let mut close = vec!['"'];
                    close.extend(std::iter::repeat_n('#', hashes));
                    match find(line, quote + 1, &close) {
                        Some(at) => i = at + 1 + hashes,
                        None => {
                            state.raw = Some(hashes);
                            return state;
                        }
                    }
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }
    state
}

/// The 0-based indices of the banned full-line `//` comment lines of `text` (lines split on `\n`).
pub fn comment_lines(text: &str) -> Vec<usize> {
    let mut state = State::default();
    let mut out = Vec::new();
    for (idx, line) in text.split('\n').enumerate() {
        let chars: Vec<char> = line.chars().collect();
        if is_line_comment(&chars) && !is_allowed(&chars) && state == State::default() {
            out.push(idx);
            continue;
        }
        state = scan(&chars, state);
    }
    out
}

/// `text` without the lines at `banned` (indices into its `\n`-split lines).
pub fn without_lines(text: &str, banned: &[usize]) -> String {
    text.split('\n').enumerate().filter(|(i, _)| !banned.contains(i)).map(|(_, l)| l).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bare_comment_line_is_banned() {
        assert_eq!(comment_lines("fn a() {}\n// why\n    // indented\nfn b() {}\n"), [1, 2]);
    }

    #[test]
    fn doc_comments_and_safety_stay() {
        assert!(comment_lines("/// doc\n//! inner\n// SAFETY: fine\n  //   SAFETY: spaced\n").is_empty());
    }

    #[test]
    fn a_trailing_comment_is_not_a_comment_line() {
        assert!(comment_lines("let a = 1; // trailing\n").is_empty());
    }

    #[test]
    fn comment_lines_inside_raw_strings_stay() {
        let text = "let s = r#\"\n// not a comment\n\"#;\n// banned\n";
        assert_eq!(comment_lines(text), [3]);
    }

    #[test]
    fn byte_raw_strings_are_tracked_too() {
        let text = "let s = br##\"\n// inside \"# still inside\n\"##;\n// banned\n";
        assert_eq!(comment_lines(text), [3]);
    }

    #[test]
    fn comment_lines_inside_block_comments_stay() {
        let text = "/* start\n// inside\n*/\n// banned\n";
        assert_eq!(comment_lines(text), [3]);
    }

    #[test]
    fn a_raw_string_closed_on_its_line_does_not_carry_over() {
        assert_eq!(comment_lines("let s = r\"// x\";\n// banned\n"), [1]);
    }

    #[test]
    fn quotes_and_escapes_inside_strings_do_not_open_anything() {
        assert_eq!(comment_lines("let s = \"\\\" /* \";\n// banned\nlet c = '\"';\n// banned too\n"), [1, 3]);
    }

    #[test]
    fn removing_keeps_the_other_lines_and_their_order() {
        let text = "a\n// x\nb\n// y\n";
        assert_eq!(without_lines(text, &comment_lines(text)), "a\nb\n");
    }
}
