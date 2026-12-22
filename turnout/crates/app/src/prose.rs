//! The answer's text as blocks: paragraphs with inline marks, list items, quotes, headings,
//! tables, images and fenced code. Only what Kael's models write; everything else shows as
//! plain text.

use std::ops::Range;

/// A stretch styled inside a line. Marks may overlap: a link can hold bold text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// `code`
    Code,
    /// **bold**
    Bold,
    /// *italic*
    Italic,
    /// ~~struck~~
    Strike,
    /// `[label](url)`, `<url>` or a bare URL
    Link,
    /// `![alt](src)` inside a sentence: a chip with its words, not the picture itself.
    Picture,
}

/// A picture named inside a sentence: its words and where it is (an address or a path).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlinePicture {
    pub alt: String,
    pub src: String,
}

/// A paragraph's text with its marks; the markers themselves are removed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Line {
    pub text: String,
    pub marks: Vec<(Range<usize>, Mark)>,
    pub links: Vec<(Range<usize>, String)>,
    /// Pictures inside the line, shown as chips over these stretches. Never opened by the system:
    /// the conversation shows them by the same rules as a picture on a line of its own.
    pub pictures: Vec<(Range<usize>, InlinePicture)>,
}

/// One block of the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// A paragraph (its lines joined by spaces).
    Para(Line),
    /// A list item: how deep it is nested, its marker (`•`, `1.`, `☐`) and its text.
    Item {
        depth: usize,
        marker: String,
        line: Line,
    },
    /// A heading line, `level` 1 to 6.
    Heading { level: usize, line: Line },
    /// A `> quote`.
    Quote(Line),
    /// A horizontal rule.
    Rule,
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
    let mut quote: Vec<&str> = Vec::new();
    let mut table: Vec<&str> = Vec::new();
    let mut code: Option<Vec<&str>> = None;
    let flush = |para: &mut Vec<&str>, out: &mut Vec<Block>| {
        if !para.is_empty() {
            out.push(Block::Para(inline(&para.join(" "))));
            para.clear();
        }
    };
    let flush_quote = |quote: &mut Vec<&str>, out: &mut Vec<Block>| {
        if !quote.is_empty() {
            out.push(Block::Quote(inline(&quote.join(" "))));
            quote.clear();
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
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            match code.take() {
                Some(lines) => out.push(Block::Code(lines.join("\n"))),
                None => {
                    flush(&mut para, &mut out);
                    flush_quote(&mut quote, &mut out);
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
            flush_quote(&mut quote, &mut out);
            table.push(end_trimmed);
            continue;
        }
        flush_table(&mut table, &mut out);
        if let Some(rest) = end_trimmed.strip_prefix('>') {
            flush(&mut para, &mut out);
            let rest = rest.strip_prefix(' ').unwrap_or(rest).trim();
            if rest.is_empty() {
                flush_quote(&mut quote, &mut out);
            } else {
                quote.push(rest);
            }
            continue;
        }
        flush_quote(&mut quote, &mut out);
        if let Some((alt, src)) = parse_image_line(end_trimmed) {
            flush(&mut para, &mut out);
            out.push(Block::Image { alt, src });
        } else if trimmed.is_empty() {
            flush(&mut para, &mut out);
        } else if is_rule(end_trimmed) {
            flush(&mut para, &mut out);
            out.push(Block::Rule);
        } else if let Some((marker, rest)) = list_marker(end_trimmed) {
            flush(&mut para, &mut out);
            out.push(Block::Item {
                depth: depth_of(raw),
                marker,
                line: inline(rest),
            });
        } else if let Some((level, rest)) = heading(end_trimmed) {
            flush(&mut para, &mut out);
            out.push(Block::Heading {
                level,
                line: inline(rest),
            });
        } else {
            para.push(trimmed.trim_end());
        }
    }
    flush(&mut para, &mut out);
    flush_quote(&mut quote, &mut out);
    flush_table(&mut table, &mut out);
    if let Some(lines) = code {
        out.push(Block::Code(lines.join("\n")));
    }
    out
}

/// How deep a list line is nested: two spaces (or a tab) per level, at most four levels.
fn depth_of(raw: &str) -> usize {
    let width: usize = raw
        .chars()
        .take_while(|c| c.is_whitespace())
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum();
    (width / 2).min(4)
}

/// `---`, `***` or `___`, spaced or not.
fn is_rule(line: &str) -> bool {
    let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    compact.len() >= 3
        && ['-', '*', '_']
            .iter()
            .any(|m| compact.chars().all(|c| c == *m))
}

/// A bullet (`- `, `* `, `+ `), a task (`- [ ] `) or a number (`1. `, `1) `); gives the marker to
/// show and the text after it.
fn list_marker(line: &str) -> Option<(String, &str)> {
    for bullet in ["- ", "* ", "+ "] {
        if let Some(rest) = line.strip_prefix(bullet) {
            let rest = rest.trim_start();
            if let Some(task) = rest.strip_prefix("[ ] ") {
                return Some(("☐".to_owned(), task.trim_start()));
            }
            if let Some(task) = rest
                .strip_prefix("[x] ")
                .or_else(|| rest.strip_prefix("[X] "))
            {
                return Some(("☑".to_owned(), task.trim_start()));
            }
            return Some(("•".to_owned(), rest));
        }
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if (1..=9).contains(&digits) {
        let after = &line[digits..];
        let rest = after
            .strip_prefix(". ")
            .or_else(|| after.strip_prefix(") "))?;
        return Some((format!("{}.", &line[..digits]), rest.trim_start()));
    }
    None
}

/// `# Title` up to six hashes, then a space.
fn heading(line: &str) -> Option<(usize, &str)> {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &line[hashes..];
    if rest.is_empty() {
        return Some((hashes, ""));
    }
    let rest = rest.strip_prefix(' ')?;
    Some((hashes, rest.trim().trim_end_matches('#').trim_end()))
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

/// The last words of a line still coming in, in bands that grow fainter toward the end, so new
/// text arrives gently instead of popping in: (bytes, alpha) from the oldest band to the newest.
pub fn fading_tail(text: &str) -> Vec<(Range<usize>, f32)> {
    const BAND: usize = 6;
    const ALPHAS: [f32; 3] = [0.75, 0.5, 0.25];
    let starts: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    let n = starts.len();
    let at = |chars_from_end: usize| {
        n.checked_sub(chars_from_end)
            .and_then(|i| starts.get(i).copied())
            .unwrap_or(0)
    };
    ALPHAS
        .iter()
        .enumerate()
        .map(|(k, alpha)| {
            let from = at(BAND * (ALPHAS.len() - k));
            let to = if k + 1 == ALPHAS.len() {
                text.len()
            } else {
                at(BAND * (ALPHAS.len() - k - 1))
            };
            (from..to, *alpha)
        })
        .filter(|(r, _)| !r.is_empty())
        .collect()
}

/// Whether an unfinished last line would be drawn as one kind of block now and another once its
/// line ends (see [`closed_for_now`]).
fn changes_kind_when_whole(line: &str) -> bool {
    let t = line.trim_start();
    if t.is_empty() {
        return false;
    }
    let bare_marker = {
        let digits = t.trim_end_matches(['.', ')', ' ']);
        matches!(t.trim_end(), "-" | "*" | "+" | ">") || t.chars().all(|c| c == '#' || c == ' ')
            || (!digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) && t.len() > digits.len())
    };
    t.starts_with('|') || t.chars().all(|c| matches!(c, '-' | '=' | '*' | '_' | ' ')) || bare_marker
}

/// An answer still streaming, with its last line's open markers closed for now: an open
/// `**`, `*`, `~~` or `` ` `` is closed at the end, a link whose address is still coming shows
/// its label, and a marker the model has only started (`**` or `[` at the very end) is held back
/// until its words come. Only the last line changes, and nothing inside an open fence: an
/// answer that has finished is read as written.
///
/// A last line that would be drawn as one kind of block and then become another once it's
/// whole is held back until its line ends: a table row (it would show as a loose line under
/// the table, then jump into it), a rule or heading underline, and a bare list, heading or
/// quote marker. Drawn early, each makes a line appear and then vanish or move.
pub fn closed_for_now(text: &str) -> String {
    let fences = text
        .lines()
        .filter(|l| {
            let t = l.trim_start();
            t.starts_with("```") || t.starts_with("~~~")
        })
        .count();
    let start = text.rfind('\n').map_or(0, |i| i + 1);
    if fences % 2 == 1 {
        return text.to_owned();
    }
    let (before, last) = text.split_at(start);
    if changes_kind_when_whole(last) {
        return before.to_owned();
    }
    let last = last.trim_end_matches(['*', '~', '`', '[', '_']);

    #[derive(Clone, Copy, PartialEq)]
    enum Open {
        Code,
        Bold,
        Italic,
        Strike,
        /// A `[` at this byte, its label not closed yet.
        Label(usize),
        /// A label closed at `]` (its `[` at the first byte) whose `(address` is coming.
        Address(usize, usize),
    }
    let mut open: Vec<Open> = Vec::new();
    let bytes = last.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let rest = &last[i..];
        let next_is_word = |w: usize| rest[w..].starts_with(|c: char| !c.is_whitespace());
        // Every step lands on a character's start: a letter outside ASCII is more than a byte.
        let char_width = rest.chars().next().map_or(1, char::len_utf8);
        let step = match (open.last().copied(), bytes[i]) {
            (Some(Open::Code), b'`') => {
                open.pop();
                1
            }
            (Some(Open::Code), _) => char_width,
            (Some(Open::Address(..)), b')') => {
                open.pop();
                1
            }
            (Some(Open::Address(..)), _) => char_width,
            (_, b'`') => {
                open.push(Open::Code);
                1
            }
            (_, b'[') => {
                open.push(Open::Label(i));
                1
            }
            (Some(Open::Label(at)), b']') => {
                open.pop();
                if rest.starts_with("](") {
                    open.push(Open::Address(at, i));
                    2
                } else {
                    1
                }
            }
            (top, b'*' | b'~') => {
                let c = bytes[i];
                let double = bytes.get(i + 1) == Some(&c);
                let mark = match (c, double) {
                    (b'~', true) => Some(Open::Strike),
                    (b'*', true) => Some(Open::Bold),
                    (b'*', false) => Some(Open::Italic),
                    _ => None,
                };
                let width = if double { 2 } else { 1 };
                match mark {
                    Some(m) if top == Some(m) => {
                        open.pop();
                    }
                    Some(m) if next_is_word(width) && !open.contains(&m) => open.push(m),
                    _ => {}
                }
                width
            }
            _ => char_width,
        };
        i += step;
    }
    // A link whose address is still coming: its label alone, without the brackets.
    let mut shown = last.to_owned();
    if let Some(cut) = open.iter().position(|o| matches!(o, Open::Label(_) | Open::Address(..))) {
        let (at, end) = match open[cut] {
            Open::Label(at) => (at, shown.len()),
            Open::Address(at, close) => (at, close),
            _ => (shown.len(), shown.len()),
        };
        // A picture still coming in (`![alt](ad`) loses its `!` too.
        let from = if shown[..at].ends_with('!') { at - 1 } else { at };
        shown = format!("{}{}", &shown[..from], &shown[at + 1..end]);
        open.truncate(cut);
    }
    for o in open.iter().rev() {
        shown.push_str(match o {
            Open::Code => "`",
            Open::Bold => "**",
            Open::Italic => "*",
            Open::Strike => "~~",
            Open::Label(_) | Open::Address(..) => "",
        });
    }
    format!("{before}{shown}")
}

/// Takes out the `code`, **bold**, *italic*, ~~strike~~ and `[label](url)` markers, noting where
/// each stretch is. Marks nest: `**see [the docs](https://x.y)**` is bold and a link.
pub fn inline(src: &str) -> Line {
    let mut line = Line::default();
    push_inline(src, &mut line);
    line
}

/// What the next marker in a stretch of text is.
enum Hit<'a> {
    /// `code`: the text inside, and where the stretch ends.
    Code { inner: &'a str, end: usize },
    /// A styled stretch: the text inside, its mark, and where the stretch ends.
    Styled {
        inner: &'a str,
        mark: Mark,
        end: usize,
    },
    /// A link: the label, the target, and where the stretch ends.
    Link {
        label: &'a str,
        url: String,
        end: usize,
    },
    /// A URL shown as it is: `<url>` or bare.
    Bare { url: &'a str, end: usize },
    /// `![alt](src)`: its words, where it is, and where the stretch ends.
    Picture {
        alt: &'a str,
        src: &'a str,
        end: usize,
    },
}

fn push_inline(src: &str, line: &mut Line) {
    let mut rest = src;
    while !rest.is_empty() {
        let Some((at, hit)) = next_hit(rest) else {
            break;
        };
        line.text.push_str(&rest[..at]);
        let start = line.text.len();
        match hit {
            Hit::Code { inner, end } => {
                line.text.push_str(inner);
                line.marks.push((start..line.text.len(), Mark::Code));
                rest = &rest[end..];
            }
            Hit::Styled { inner, mark, end } => {
                push_inline(inner, line);
                line.marks.push((start..line.text.len(), mark));
                rest = &rest[end..];
            }
            Hit::Link { label, url, end } => {
                push_inline(label, line);
                let range = start..line.text.len();
                if !range.is_empty() {
                    line.marks.push((range.clone(), Mark::Link));
                    line.links.push((range, url));
                }
                rest = &rest[end..];
            }
            Hit::Bare { url, end } => {
                line.text.push_str(url);
                let range = start..line.text.len();
                line.marks.push((range.clone(), Mark::Link));
                line.links.push((range, url.to_owned()));
                rest = &rest[end..];
            }
            Hit::Picture { alt, src, end } => {
                let alt = alt.trim();
                // A space without a break on each side gives the chip some room.
                line.text.push('\u{a0}');
                line.text.push_str(if alt.is_empty() { "picture" } else { alt });
                line.text.push('\u{a0}');
                let range = start..line.text.len();
                line.marks.push((range.clone(), Mark::Picture));
                line.pictures.push((
                    range,
                    InlinePicture {
                        alt: alt.to_owned(),
                        src: src.to_owned(),
                    },
                ));
                rest = &rest[end..];
            }
        }
    }
    line.text.push_str(rest);
}

/// The first marker in `rest` that closes properly, with where it starts. Markers that never close
/// stay as typed.
fn next_hit(rest: &str) -> Option<(usize, Hit<'_>)> {
    let mut prev: Option<char> = None;
    for (i, c) in rest.char_indices() {
        let tail = &rest[i..];
        let hit = match c {
            '`' => tail[1..].find('`').filter(|n| *n > 0).map(|n| Hit::Code {
                inner: &tail[1..=n],
                end: i + n + 2,
            }),
            '*' | '_' | '~' => styled_hit(tail, i, prev),
            '!' if tail.starts_with("![") => picture_hit(tail).map(|(alt, src, len)| Hit::Picture {
                alt,
                src,
                end: i + len,
            }),
            '[' => markdown_link(tail).map(|(label, url, len)| Hit::Link {
                label,
                url,
                end: i + len,
            }),
            '<' => autolink(tail).map(|(url, len)| Hit::Bare { url, end: i + len }),
            'h' if tail.starts_with("http://") || tail.starts_with("https://") => {
                if prev.is_some_and(char::is_alphanumeric) {
                    None
                } else {
                    bare_url(tail).map(|(url, len)| Hit::Bare { url, end: i + len })
                }
            }
            _ => None,
        };
        if let Some(hit) = hit {
            return Some((i, hit));
        }
        prev = Some(c);
    }
    None
}

/// `**bold**`, `__bold__`, `*italic*`, `_italic_` or `~~strike~~` at the start of `tail`.
fn styled_hit(tail: &str, at: usize, prev: Option<char>) -> Option<Hit<'_>> {
    let c = tail.chars().next()?;
    let double = tail.starts_with(&format!("{c}{c}"));
    if c == '~' && !double {
        return None;
    }
    // Word_with_underscores and 2*3*4 stay as typed.
    if c == '_' && prev.is_some_and(char::is_alphanumeric) {
        return None;
    }
    let width = if double { 2 } else { 1 };
    let body = &tail[width..];
    if body.chars().next().is_none_or(char::is_whitespace) {
        return None;
    }
    let close = find_close(body, c, double)?;
    let inner = &body[..close];
    if inner.is_empty() || inner.ends_with(char::is_whitespace) {
        return None;
    }
    let end_in_tail = width + close + width;
    if c == '_' {
        let after = tail[end_in_tail..].chars().next();
        if after.is_some_and(char::is_alphanumeric) {
            return None;
        }
    }
    let mark = match (c, double) {
        ('~', _) => Mark::Strike,
        (_, true) => Mark::Bold,
        (_, false) => Mark::Italic,
    };
    Some(Hit::Styled {
        inner,
        mark,
        end: at + end_in_tail,
    })
}

/// Where the closing run of `c` is in `body`: two of them when `double`, else one on its own.
/// Code spans inside are skipped over.
fn find_close(body: &str, c: char, double: bool) -> Option<usize> {
    let mut chars = body.char_indices().peekable();
    while let Some((i, ch)) = chars.next() {
        if ch == '`' {
            // Jump over a code span so its stars do not close the stretch.
            if let Some(n) = body[i + 1..].find('`') {
                let skip_to = i + 1 + n;
                while chars.peek().is_some_and(|(j, _)| *j <= skip_to) {
                    chars.next();
                }
            }
            continue;
        }
        if ch != c {
            continue;
        }
        let next_same = body[i + 1..].starts_with(c);
        if double {
            if next_same {
                return Some(i);
            }
        } else if !next_same && !body[..i].ends_with(char::is_whitespace) {
            return Some(i);
        } else if next_same {
            // A `**` inside an italic stretch: step over both stars.
            chars.next();
        }
    }
    None
}

/// `![alt](src)` at the start of `tail`: its words, where it is (any address or path, relative
/// ones too: the conversation decides how to show it), and how long the whole stretch is.
fn picture_hit(tail: &str) -> Option<(&str, &str, usize)> {
    let (alt, target, len) = bracketed(&tail[1..])?;
    let src = target.split_whitespace().next()?.trim_matches(['<', '>']);
    (!src.is_empty()).then_some((alt, src, len + 1))
}

/// `[label](target)` at the start of `tail`: the label, where it opens (an absolute path opens as
/// a file), and how long the whole link is. A target that opens nothing is left as typed.
fn markdown_link(tail: &str) -> Option<(&str, String, usize)> {
    let (label, target, len) = bracketed(tail)?;
    // `[x](url "title")`: the title is dropped.
    let url = target.split_whitespace().next().unwrap_or("");
    let url = url.trim_matches(['<', '>']);
    let url = if url.starts_with("http://")
        || url.starts_with("https://")
        || url.starts_with("file://")
        || url.starts_with("mailto:")
    {
        url.to_owned()
    } else if url.starts_with('/') {
        format!("file://{url}")
    } else {
        return None;
    };
    Some((label, url, len))
}

/// `[label](target)` at the start of `tail`, brackets balanced and on one line: the label, the
/// whole target as written, and how long the stretch is.
fn bracketed(tail: &str) -> Option<(&str, &str, usize)> {
    let after_open = &tail[1..];
    let mut depth = 0usize;
    let mut mid = None;
    for (i, c) in after_open.char_indices() {
        match c {
            '[' => depth += 1,
            ']' if depth > 0 => depth -= 1,
            ']' => {
                mid = Some(i);
                break;
            }
            '\n' => return None,
            _ => {}
        }
    }
    let mid = mid?;
    let label = &after_open[..mid];
    let target = after_open[mid + 1..].strip_prefix('(')?;
    let mut parens = 0usize;
    let mut close = None;
    for (i, c) in target.char_indices() {
        match c {
            '(' => parens += 1,
            ')' if parens > 0 => parens -= 1,
            ')' => {
                close = Some(i);
                break;
            }
            '\n' => return None,
            _ => {}
        }
    }
    let close = close?;
    let len = 1 + mid + 2 + close + 1;
    Some((label, &target[..close], len))
}

/// `<https://x.y>` or `<name@host>` at the start of `tail`.
fn autolink(tail: &str) -> Option<(&str, usize)> {
    let close = tail.find('>')?;
    let inner = &tail[1..close];
    let looks_like_url = inner.starts_with("http://") || inner.starts_with("https://");
    (looks_like_url && !inner.contains(char::is_whitespace)).then_some((inner, close + 1))
}

/// A bare `http(s)://` address at the start of `tail`, without the punctuation that ends a
/// sentence after it.
fn bare_url(tail: &str) -> Option<(&str, usize)> {
    let mut parens = 0usize;
    let mut end = tail.len();
    for (i, c) in tail.char_indices() {
        match c {
            c if c.is_whitespace() => {
                end = i;
                break;
            }
            '<' | '>' | '"' | '\'' | '`' | ']' => {
                end = i;
                break;
            }
            '(' => parens += 1,
            ')' if parens == 0 => {
                end = i;
                break;
            }
            ')' => parens -= 1,
            _ => {}
        }
    }
    let mut url = &tail[..end];
    while let Some(trimmed) = url.strip_suffix(['.', ',', ';', ':', '!', '?']) {
        url = trimmed;
    }
    let scheme = if url.starts_with("https://") { 8 } else { 7 };
    (url.len() > scheme).then_some((url, url.len()))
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
        assert_eq!(inline("a **b").text, "a **b");
        assert_eq!(inline("2 * 3 * 4").text, "2 * 3 * 4");
        assert_eq!(inline("snake_case_name").text, "snake_case_name");
    }

    #[test]
    fn marks_nest() {
        let l = inline("**run `cargo` now**");
        assert_eq!(l.text, "run cargo now");
        assert!(l.marks.contains(&(4..9, Mark::Code)));
        assert!(l.marks.contains(&(0..13, Mark::Bold)));

        let l = inline("**see [the docs](https://x.y/a_(b))**");
        assert_eq!(l.text, "see the docs");
        assert_eq!(l.links, vec![(4..12, "https://x.y/a_(b)".to_owned())]);
        assert!(l.marks.contains(&(0..12, Mark::Bold)));
    }

    #[test]
    fn italic_and_strike() {
        let l = inline("a *b* and _c_ and ~~d~~");
        assert_eq!(l.text, "a b and c and d");
        assert_eq!(
            l.marks,
            vec![(2..3, Mark::Italic), (8..9, Mark::Italic), (14..15, Mark::Strike)]
        );
    }

    #[test]
    fn autolinks_and_bare_urls() {
        let l = inline("Go to <https://a.io/x> or https://b.io/y, then (https://c.io/z).");
        assert_eq!(l.text, "Go to https://a.io/x or https://b.io/y, then (https://c.io/z).");
        let urls: Vec<_> = l.links.iter().map(|(_, u)| u.as_str()).collect();
        assert_eq!(urls, ["https://a.io/x", "https://b.io/y", "https://c.io/z"]);
    }

    #[test]
    fn a_picture_inside_a_sentence_is_a_chip_not_a_link() {
        let l = inline("Inline one ![inl](http://127.0.0.1:1/a.png) and ![](pics/b.png \"t\").");
        assert_eq!(l.text, "Inline one \u{a0}inl\u{a0} and \u{a0}picture\u{a0}.");
        assert!(l.links.is_empty());
        assert_eq!(
            l.pictures,
            vec![
                (
                    11..18,
                    InlinePicture {
                        alt: "inl".into(),
                        src: "http://127.0.0.1:1/a.png".into()
                    }
                ),
                (
                    23..34,
                    InlinePicture {
                        alt: String::new(),
                        src: "pics/b.png".into()
                    }
                ),
            ]
        );
        assert_eq!(l.marks, vec![(11..18, Mark::Picture), (23..34, Mark::Picture)]);
        // A bang that opens no picture stays as typed.
        assert_eq!(inline("Wow! [a](https://a.io)").text, "Wow! a");
    }

    #[test]
    fn a_picture_still_coming_in_shows_its_words_without_marks() {
        assert_eq!(closed_for_now("See ![the chart](https://ex"), "See the chart");
    }

    #[test]
    fn absolute_paths_open_as_files_and_relative_ones_stay_text() {
        let l = inline("[a](/tmp/a.rs) [b](src/b.rs)");
        assert_eq!(l.text, "a [b](src/b.rs)");
        assert_eq!(l.links, vec![(0..1, "file:///tmp/a.rs".to_owned())]);
    }

    #[test]
    fn blocks_split_paragraphs_items_and_code() {
        let b = blocks("One\ntwo\n\n- item\n```rust\nlet x = 1;\n```\nend");
        assert_eq!(b.len(), 4);
        assert!(matches!(&b[0], Block::Para(l) if l.text == "One two"));
        assert!(matches!(&b[2], Block::Code(c) if c == "let x = 1;"));
    }

    #[test]
    fn lists_keep_numbers_nesting_and_tasks() {
        let b = blocks("1. first\n2) second\n  - nested\n- [x] done\n- [ ] todo");
        let items: Vec<_> = b
            .iter()
            .map(|b| match b {
                Block::Item {
                    depth,
                    marker,
                    line,
                } => (*depth, marker.as_str(), line.text.as_str()),
                other => panic!("expected item, got {other:?}"),
            })
            .collect();
        assert_eq!(
            items,
            [
                (0, "1.", "first"),
                (0, "2.", "second"),
                (1, "•", "nested"),
                (0, "☑", "done"),
                (0, "☐", "todo"),
            ]
        );
    }

    #[test]
    fn headings_quotes_and_rules() {
        let b = blocks("## Title\n> one\n> two\n\n---\ntext");
        assert!(matches!(&b[0], Block::Heading { level: 2, line } if line.text == "Title"));
        assert!(matches!(&b[1], Block::Quote(l) if l.text == "one two"));
        assert_eq!(b[2], Block::Rule);
        assert!(matches!(&b[3], Block::Para(l) if l.text == "text"));
    }

    #[test]
    fn a_hash_without_a_space_is_text() {
        let b = blocks("#hashtag");
        assert!(matches!(&b[0], Block::Para(l) if l.text == "#hashtag"));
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

    #[test]
    fn a_line_cut_off_while_streaming_shows_its_words_not_its_marks() {
        let shown = |t: &str| inline(&closed_for_now(t));
        let cut = shown("**[QAD-204](https://linear");
        assert_eq!(cut.text, "QAD-204");
        assert!(cut.marks.contains(&(0..7, Mark::Bold)), "{:?}", cut.marks);
        assert_eq!(shown("Done: **half").text, "Done: half");
        assert_eq!(shown("See [QAD-204").text, "See QAD-204");
        assert_eq!(shown("Then *(Product").text, "Then (Product");
        assert_eq!(shown("Run `cargo te").text, "Run cargo te");
        assert_eq!(shown("Almost **").text, "Almost ");
        assert_eq!(shown("2 ** 3 is 8").text, "2 ** 3 is 8");
    }

    #[test]
    fn letters_outside_ascii_never_split_while_streaming() {
        let answers = [
            "A `naïve` guess and **café** ~~déjà~~ vu",
            "See [le résumé](https://ex.am/plé) — `日本語` *ok* 🎉 `x🎉y`",
            "`ünïcödé` in code and [ß](ü",
        ];
        for answer in answers {
            for (cut, _) in answer.char_indices().chain([(answer.len(), ' ')]) {
                let shown = closed_for_now(&answer[..cut]);
                assert!(!inline(&shown).text.contains('`'), "{shown:?}");
            }
        }
        assert_eq!(closed_for_now("Use `naï"), "Use `naï`");
    }

    #[test]
    fn a_line_that_would_change_kind_waits_for_its_end() {
        // A table row being written stays out until its line ends, so it never shows as a loose
        // line under the table first.
        assert_eq!(closed_for_now("| a | b |\n|---|---|\n| 1 | 2"), "| a | b |\n|---|---|\n");
        assert_eq!(closed_for_now("Words\n--"), "Words\n");
        assert_eq!(closed_for_now("Words\n- "), "Words\n");
        assert_eq!(closed_for_now("Words\n12."), "Words\n");
        assert_eq!(closed_for_now("Words\n## "), "Words\n");
        // Once the words come, the line shows.
        assert_eq!(closed_for_now("Words\n- an item"), "Words\n- an item");
        assert_eq!(closed_for_now("Words\n12. Twelve"), "Words\n12. Twelve");
        assert_eq!(closed_for_now("Words\n2026 was"), "Words\n2026 was");
        assert_eq!(closed_for_now("Plain words"), "Plain words");
        assert_eq!(closed_for_now("[ß](ü"), "ß");
    }

    #[test]
    fn only_the_last_line_is_closed_and_never_inside_a_fence() {
        assert_eq!(closed_for_now("**open\nnext"), "**open\nnext");
        assert_eq!(closed_for_now("```\nlet a = **b"), "```\nlet a = **b");
        assert_eq!(
            closed_for_now("**[A](https://a.b)** and **[B](https://li"),
            "**[A](https://a.b)** and **B**"
        );
    }

    #[test]
    fn the_newest_words_fade_in_bands_that_never_overlap() {
        let text = "Here are all the tickets assigned to you";
        let bands = fading_tail(text);
        assert_eq!(bands.len(), 3);
        assert_eq!(bands.last().map(|(r, _)| r.end), Some(text.len()));
        for w in bands.windows(2) {
            assert_eq!(w[0].0.end, w[1].0.start);
            assert!(w[0].1 > w[1].1, "fainter toward the end");
        }
        let short = fading_tail("Hé!");
        assert_eq!(short, vec![(0..4, 0.25)]);
        assert!(fading_tail("").is_empty());
    }
}
