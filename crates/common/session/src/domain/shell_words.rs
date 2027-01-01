//! Which paths stand in a text that a tool was given.

pub const QUOTES: [char; 3] = ['"', '\'', '`'];
/// What a command has right beside a path: `--file=a.rs`, `sort<a.rs`, `{a.rs,b.rs}`,
/// `HEAD:a.rs`.
const MARKS: [char; 9] = ['=', '<', '>', '|', '&', ';', '{', ',', ':'];
pub const FILE_ADDRESS: &str = "file://";

/// Where `text` may name a path that does not stand there as a word of its own, which is all that
/// the privacy rules look at: in quotes (`read({path:"a.rs"})`), beside a mark, in the address of a
/// file, and behind the escapes of a program that wrote it.
pub fn hidden_paths(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    add_hidden(text, &mut found);
    if text.contains('\\') {
        let text = without_escapes(text);
        found.extend(text.lines().map(String::from));
        add_hidden(&text, &mut found);
    }
    found
}

fn add_hidden(text: &str, found: &mut Vec<String>) {
    for line in text.lines() {
        for quoted in line.split(QUOTES) {
            let is_whole = quoted.len() == line.len();
            let named = quoted.split(MARKS).filter(|named| named.len() < quoted.len());
            let pieces = Some(quoted).filter(|_| !is_whole).into_iter().chain(named).map(without_code);
            found.extend(pieces.filter(|piece| !piece.is_empty()).map(String::from));
        }
    }
    found.extend(text.split(FILE_ADDRESS).skip(1).map(|rest| {
        let path = rest.split(|c: char| c.is_whitespace() || QUOTES.contains(&c) || matches!(c, ')' | '>')).next().unwrap_or_default();
        let path = path.strip_prefix("localhost").unwrap_or(path);
        percent_decoded(path).unwrap_or_else(|| path.to_string())
    }));
}

/// `piece` without the words of a program that were cut at its ends: `).env(` between two texts in
/// quotes is a call and no file `.env`.
fn without_code(piece: &str) -> &str {
    let piece = piece.trim();
    let first = piece.split_whitespace().next().filter(|word| word.starts_with([')', ']', '}']));
    let piece = piece[first.map_or(0, str::len)..].trim_start();
    let last = piece.split_whitespace().next_back().filter(|word| word.ends_with(['(', '[']));
    piece[..piece.len() - last.map_or(0, str::len)].trim_end().trim_end_matches(['\\', '}'])
}

/// `text` as it was before a program wrote it inside quotes.
pub fn without_escapes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('\\') {
        out.push_str(before);
        let sign = after.strip_prefix('u').and_then(|hex| Some((char::from_u32(u32::from_str_radix(hex.get(..4)?, 16).ok()?)?, &hex[4..])));
        rest = if let Some((sign, rest)) = sign {
            out.push(sign);
            rest
        } else if let Some(rest) = after.strip_prefix(['n', 'r', 't']) {
            out.push('\n');
            rest
        } else {
            after
        };
    }
    out + rest
}

pub fn percent_decoded(name: &str) -> Option<String> {
    let mut out = Vec::with_capacity(name.len());
    let mut bytes = name.bytes();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            out.push(b);
            continue;
        }
        let hex = [bytes.next()?, bytes.next()?];
        out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
    }
    String::from_utf8(out).ok()
}
