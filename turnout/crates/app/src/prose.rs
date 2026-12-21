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
    /// `[label](url)` or bare URL
    Link,
}

/// A paragraph's text with its marks; the markers themselves are removed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Line {
    pub text: String,
    pub marks: Vec<(Range<usize>, Mark)>,
    pub links: Vec<(Range<usize>, String)>,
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
    /// A Markdown table.
    Table {
        headers: Vec<Line>,
        rows: Vec<Vec<Line>>,
    },
    /// An inline image: `![alt](src)`.
    Image { alt: String, src: String },
}

/// Reads `text` as blocks. An unclosed fence (still streaming) shows what came so far.
pub fn blocks(text: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut para: Vec<&str> = Vec::new();
    let mut table: Vec<&str> = Vec::new();
    let mut code: Option<Vec<&str>> = None;
    let flush = |para: &mut Vec<&str>, out: &mut Vec<Block>| {
        if !para.is_empty() {
            out.push(Block::Para(inline(&para.join(" "))));
            para.clear();
        }
    };
    let flush_table = |table: &mut Vec<&str>, out: &mut Vec<Block>| {
        if table.is_empty() {
            return;
        }
        if table.len() >= 2 && is_separator_row(table[1]) {
            let headers = parse_table_row(table[0]);
            let rows: Vec<Vec<Line>> = table[2..].iter().map(|r| parse_table_row(r)).collect();
            out.push(Block::Table { headers, rows });
        } else {
            out.push(Block::Para(inline(&table.join(" "))));
        }
        table.clear();
    };
    for raw in text.lines() {
        let trimmed = raw.trim_start();
        if trimmed.starts_with("```") {
            match code.take() {
                Some(lines) => out.push(Block::Code(lines.join("\n"))),
                None => {
                    flush(&mut para, &mut out);
                    flush_table(&mut table, &mut out);
                    code = Some(Vec::new());
                }
            }
            continue;
        }
        if let Some(lines) = code.as_mut() {
            lines.push(raw);
            continue;
        }
        let end_trimmed = trimmed.trim_end();
        if end_trimmed.starts_with('|') && end_trimmed.matches('|').count() >= 2 {
            flush(&mut para, &mut out);
            table.push(end_trimmed);
            continue;
        }
        flush_table(&mut table, &mut out);
        if let Some((alt, src)) = parse_image_line(trimmed.trim_end()) {
            flush(&mut para, &mut out);
            out.push(Block::Image { alt, src });
        } else if trimmed.is_empty() {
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
    flush_table(&mut table, &mut out);
    if let Some(lines) = code {
        out.push(Block::Code(lines.join("\n")));
    }
    out
}

fn split_cells(row: &str) -> Vec<&str> {
    let s = row.trim();
    let s = s.strip_prefix('|').unwrap_or(s);
    let s = s.strip_suffix('|').unwrap_or(s);
    s.split('|').map(str::trim).collect()
}

fn is_separator_row(row: &str) -> bool {
    let cells = split_cells(row);
    !cells.is_empty()
        && cells.iter().all(|c| {
            !c.is_empty()
                && c.chars().all(|ch| matches!(ch, '-' | ':' | ' '))
                && c.contains('-')
        })
}

fn parse_table_row(row: &str) -> Vec<Line> {
    split_cells(row).into_iter().map(inline).collect()
}

fn parse_image_line(line: &str) -> Option<(String, String)> {
    let rest = line.strip_prefix("![")?;
    let mid = rest.find("](")?;
    let alt = rest[..mid].trim().to_owned();
    let after = rest[mid + 2..].strip_suffix(')')?;
    let src = after.split_whitespace().next()?.trim().to_owned();
    (!src.is_empty()).then_some((alt, src))
}

/// Takes out `code`, **bold**, and `[label](url)` markers, noting where each stretch is.
pub fn inline(src: &str) -> Line {
    let mut line = Line::default();
    let mut rest = src;
    while !rest.is_empty() {
        let tick = rest.find('`');
        let star = rest.find("**");
        let md_link = find_markdown_link(rest);
        let bare_url = find_bare_url(rest);

        enum Hit<'a> {
            Code(usize),
            Bold(usize),
            MdLink {
                at: usize,
                label: &'a str,
                url: &'a str,
                end: usize,
            },
            BareUrl {
                at: usize,
                url: &'a str,
                end: usize,
            },
        }

        let mut best: Option<Hit<'_>> = None;
        let pick_pos = |h: &Hit<'_>| match h {
            Hit::Code(p) | Hit::Bold(p) | Hit::MdLink { at: p, .. } | Hit::BareUrl { at: p, .. } => *p,
        };
        if let Some(p) = tick {
            best = Some(Hit::Code(p));
        }
        if let Some(p) = star {
            if best.as_ref().is_none_or(|b| p < pick_pos(b)) {
                best = Some(Hit::Bold(p));
            }
        }
        if let Some((at, label, url, end)) = md_link {
            if best.as_ref().is_none_or(|b| at < pick_pos(b)) {
                best = Some(Hit::MdLink { at, label, url, end });
            }
        }
        if let Some((at, url, end)) = bare_url {
            if best.as_ref().is_none_or(|b| at < pick_pos(b)) {
                best = Some(Hit::BareUrl { at, url, end });
            }
        }

        match best {
            None => break,
            Some(Hit::Code(at)) => {
                let after = &rest[at + 1..];
                let Some(close) = after.find('`') else {
                    break;
                };
                line.text.push_str(&rest[..at]);
                let start = line.text.len();
                line.text.push_str(&after[..close]);
                line.marks.push((start..line.text.len(), Mark::Code));
                rest = &after[close + 1..];
            }
            Some(Hit::Bold(at)) => {
                let after = &rest[at + 2..];
                let Some(close) = after.find("**") else {
                    break;
                };
                line.text.push_str(&rest[..at]);
                let start = line.text.len();
                line.text.push_str(&after[..close]);
                line.marks.push((start..line.text.len(), Mark::Bold));
                rest = &after[close + 2..];
            }
            Some(Hit::MdLink { at, label, url, end }) => {
                line.text.push_str(&rest[..at]);
                let start = line.text.len();
                line.text.push_str(label);
                let range = start..line.text.len();
                if !range.is_empty() {
                    line.marks.push((range.clone(), Mark::Link));
                    line.links.push((range, url.to_owned()));
                }
                rest = &rest[end..];
            }
            Some(Hit::BareUrl { at, url, end }) => {
                line.text.push_str(&rest[..at]);
                let start = line.text.len();
                line.text.push_str(url);
                let range = start..line.text.len();
                line.marks.push((range.clone(), Mark::Link));
                line.links.push((range, url.to_owned()));
                rest = &rest[end..];
            }
        }
    }
    line.text.push_str(rest);
    line
}

fn find_markdown_link(src: &str) -> Option<(usize, &str, &str, usize)> {
    let mut offset = 0;
    while let Some(rel) = src[offset..].find('[') {
        let open = offset + rel;
        let after_open = &src[open + 1..];
        if let Some(mid) = after_open.find("](") {
            let label = &after_open[..mid];
            if !label.contains('\n') && !label.contains('[') {
                let after_mid = &after_open[mid + 2..];
                if let Some(close) = after_mid.find(')') {
                    let url = after_mid[..close].trim();
                    if url.starts_with("http://")
                        || url.starts_with("https://")
                        || url.starts_with("file://")
                        || url.starts_with("mailto:")
                    {
                        let end = open + 1 + mid + 2 + close + 1;
                        return Some((open, label, url, end));
                    }
                }
            }
        }
        offset = open + 1;
    }
    None
}

fn find_bare_url(src: &str) -> Option<(usize, &str, usize)> {
    let pos = match (src.find("https://"), src.find("http://")) {
        (Some(a), Some(b)) => a.min(b),
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => return None,
    };
    let tail = &src[pos..];
    let raw_end = tail
        .find(|c: char| c.is_whitespace() || matches!(c, ')' | ']' | '>' | '"' | '\''))
        .unwrap_or(tail.len());
    let mut url = &tail[..raw_end];
    while let Some(trimmed) = url.strip_suffix(['.', ',', ';', ':', '!']) {
        url = trimmed;
    }
    (!url.is_empty()).then_some((pos, url, pos + url.len()))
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

    #[test]
    fn parses_markdown_tables() {
        let src = "| | PRS | Cort |\n|---|---|---|\n| **Design** | Classic | Modern |\n| Tone | Warm | Bright |";
        let bs = blocks(src);
        assert_eq!(bs.len(), 1);
        match &bs[0] {
            Block::Table { headers, rows } => {
                assert_eq!(headers.len(), 3);
                assert_eq!(headers[1].text, "PRS");
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[0][0].text, "Design");
                assert_eq!(rows[1][2].text, "Bright");
            }
            other => panic!("expected table, got {other:?}"),
        }
    }

    #[test]
    fn parses_images_and_cleans_links() {
        let bs = blocks("Look:\n![PRS guitar](https://example.com/prs.jpg)\nSee [PRS site](https://example.com) and [prose.rs](file:///tmp/prose.rs#L1).");
        assert_eq!(bs.len(), 3);
        assert_eq!(
            bs[1],
            Block::Image {
                alt: "PRS guitar".into(),
                src: "https://example.com/prs.jpg".into()
            }
        );
        match &bs[2] {
            Block::Para(l) => {
                assert_eq!(l.text, "See PRS site and prose.rs.");
                assert_eq!(
                    l.links,
                    vec![
                        (4..12, "https://example.com".to_owned()),
                        (17..25, "file:///tmp/prose.rs#L1".to_owned()),
                    ]
                );
            }
            other => panic!("expected para, got {other:?}"),
        }
    }
}
