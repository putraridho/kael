//! The answer's text as blocks: paragraphs with inline code and bold, list items, and fenced
//! code. Only what jev-code's models write; everything else shows as plain text.

use std::ops::Range;

/// A stretch styled inside a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// `code`
    Code,
    /// **bold**
    Bold,
}

/// A paragraph's text with its marks; the markers themselves are removed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Line {
    pub text: String,
    pub marks: Vec<(Range<usize>, Mark)>,
}

/// One block of the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// A paragraph (its lines joined by spaces).
    Para(Line),
    /// A list item.
    Item(Line),
    /// A heading line.
    Heading(Line),
    /// Fenced code.
    Code(String),
}

/// Reads `text` as blocks. An unclosed fence (still streaming) shows what came so far.
pub fn blocks(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut para: Vec<&str> = Vec::new();
    let mut code: Option<Vec<&str>> = None;
    let flush = |para: &mut Vec<&str>, out: &mut Vec<Block>| {
        if !para.is_empty() {
            out.push(Block::Para(inline(&para.join(" "))));
            para.clear();
        }
    };
    for raw in text.lines() {
        let trimmed = raw.trim_start();
        if trimmed.starts_with("```") {
            match code.take() {
                Some(lines) => out.push(Block::Code(lines.join("\n"))),
                None => {
                    flush(&mut para, &mut out);
                    code = Some(Vec::new());
                }
            }
            continue;
        }
        if let Some(lines) = code.as_mut() {
            lines.push(raw);
            continue;
        }
        if trimmed.is_empty() {
            flush(&mut para, &mut out);
        } else if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
        {
            flush(&mut para, &mut out);
            out.push(Block::Item(inline(rest)));
        } else if trimmed.starts_with('#') {
            flush(&mut para, &mut out);
            out.push(Block::Heading(inline(
                trimmed.trim_start_matches('#').trim(),
            )));
        } else {
            para.push(trimmed);
        }
    }
    flush(&mut para, &mut out);
    if let Some(lines) = code {
        out.push(Block::Code(lines.join("\n")));
    }
    out
}

/// Takes out `code` and **bold** markers, noting where each stretch is.
pub fn inline(src: &str) -> Line {
    let mut line = Line::default();
    let mut rest = src;
    while !rest.is_empty() {
        let tick = rest.find('`');
        let star = rest.find("**");
        let (at, marker, mark) = match (tick, star) {
            (Some(a), Some(b)) if b < a => (b, "**", Mark::Bold),
            (Some(a), _) => (a, "`", Mark::Code),
            (None, Some(b)) => (b, "**", Mark::Bold),
            (None, None) => break,
        };
        let after = &rest[at + marker.len()..];
        let Some(close) = after.find(marker) else {
            break;
        };
        line.text.push_str(&rest[..at]);
        let start = line.text.len();
        line.text.push_str(&after[..close]);
        line.marks.push((start..line.text.len(), mark));
        rest = &after[close + marker.len()..];
    }
    line.text.push_str(rest);
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_marks_lose_their_markers() {
        let l = inline("Use `cargo test` and **then** ship");
        assert_eq!(l.text, "Use cargo test and then ship");
        assert_eq!(l.marks, vec![(4..14, Mark::Code), (19..23, Mark::Bold)]);
    }

    #[test]
    fn an_unclosed_marker_stays_as_typed() {
        assert_eq!(inline("a `b").text, "a `b");
    }

    #[test]
    fn blocks_split_paragraphs_items_and_code() {
        let b = blocks("One\ntwo\n\n- item\n```rust\nlet x = 1;\n```\nend");
        assert_eq!(b.len(), 4);
        assert!(matches!(&b[0], Block::Para(l) if l.text == "One two"));
        assert!(matches!(&b[2], Block::Code(c) if c == "let x = 1;"));
    }

    #[test]
    fn a_fence_still_streaming_shows_its_code() {
        assert!(matches!(blocks("```\nfn a").last(), Some(Block::Code(c)) if c == "fn a"));
    }
}
