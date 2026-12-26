//! Reading a provider's history file a line at a time, whatever its size.

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::ops::ControlFlow;
use std::path::Path;

/// A line longer than this is left out, so that no file can fill the memory. Several pictures in
/// one message stay under it.
const LONGEST_LINE: u64 = 128 * 1024 * 1024;

/// Which part of a file to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Whole,
    /// The lines that begin in its first bytes, for what a chat begins with.
    Start(u64),
    /// Its last bytes, from the first line that begins in them.
    End(u64),
}

/// Gives `take` each line of `path`, until it breaks. The last line may still be being written by
/// the provider's app: it is given as it is, and does not parse. Only a file is read: opening a
/// pipe would wait for someone to write into it.
pub(super) fn each_line(path: &Path, part: Part, mut take: impl FnMut(&str) -> ControlFlow<()>) -> std::io::Result<()> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(std::io::Error::other("not a file"));
    }
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let from = match part {
        Part::End(last) if last < len => len - last,
        _ => 0,
    };
    let to = match part {
        Part::Start(first) => first.min(len),
        _ => u64::MAX,
    };
    if from > 0 {
        file.seek(SeekFrom::Start(from - 1))?;
    }
    let mut reader = BufReader::new(file);
    if from > 0 {
        skip_line(&mut reader)?;
    }
    let (mut line, mut at) = (Vec::new(), 0);
    while at < to {
        line.clear();
        let read = (&mut reader).take(LONGEST_LINE).read_until(b'\n', &mut line)? as u64;
        at += read;
        if read == 0 {
            break;
        }
        if line.last() != Some(&b'\n') && read == LONGEST_LINE {
            at += skip_line(&mut reader)?;
            continue;
        }
        if take(String::from_utf8_lossy(&line).trim_matches(['\u{feff}', '\0', ' ', '\r', '\n'])).is_break() {
            break;
        }
    }
    Ok(())
}

/// A line's JSON as a `T`. JavaScript writes half an emoji when it cuts a text inside one, which
/// is no character: it reads as the sign for a missing one, so the message is not lost over it.
pub(super) fn read_json<T: serde::de::DeserializeOwned>(line: &str) -> Option<T> {
    serde_json::from_str(line).ok().or_else(|| serde_json::from_str(&whole_characters(line)?).ok())
}

/// `line` with every `\ud83d` that has no other half replaced; `None` when there is none.
fn whole_characters(line: &str) -> Option<String> {
    let unit = |at: usize| line.get(at..at + 6).and_then(|e| e.strip_prefix("\\u")).and_then(|hex| u16::from_str_radix(hex, 16).ok());
    let (mut out, mut from, mut at) = (String::new(), 0, 0);
    while let Some(found) = line[at..].find('\\') {
        at += found;
        match unit(at) {
            Some(0xD800..=0xDBFF) if matches!(unit(at + 6), Some(0xDC00..=0xDFFF)) => at += 12,
            Some(0xD800..=0xDFFF) => {
                out.push_str(&line[from..at]);
                out.push_str("\\ufffd");
                at += 6;
                from = at;
            }
            Some(_) => at += 6,
            None => at += 1 + line[at + 1..].chars().next().map_or(0, char::len_utf8),
        }
    }
    (from > 0).then(|| out + &line[from..])
}

/// Goes past the end of the line the reader is in, keeping none of it; how many bytes that was.
fn skip_line(reader: &mut impl BufRead) -> std::io::Result<u64> {
    let mut skipped = 0;
    loop {
        let (used, done) = {
            let bytes = reader.fill_buf()?;
            match bytes.iter().position(|b| *b == b'\n') {
                Some(at) => (at + 1, true),
                None => (bytes.len(), bytes.is_empty()),
            }
        };
        reader.consume(used);
        skipped += used as u64;
        if done {
            return Ok(skipped);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(path: &Path, part: Part) -> Vec<String> {
        let mut out = Vec::new();
        each_line(path, part, |l| {
            out.push(l.to_string());
            ControlFlow::Continue(())
        })
        .unwrap();
        out
    }

    #[test]
    fn the_end_of_a_file_begins_with_a_whole_line() {
        let dir = std::env::temp_dir().join(format!("kael-lines-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.jsonl");
        std::fs::write(&path, b"one\ntwo\nthree\nfo\xffr\nfiv").unwrap();
        assert_eq!(lines(&path, Part::Whole), ["one", "two", "three", "fo\u{fffd}r", "fiv"]);
        assert_eq!(lines(&path, Part::End(9)), ["fo\u{fffd}r", "fiv"], "the cut line is left out");
        assert_eq!(lines(&path, Part::End(14)), ["three", "fo\u{fffd}r", "fiv"], "a line that begins right there is whole");
        assert_eq!(lines(&path, Part::End(999)).len(), 5);
        assert_eq!(lines(&path, Part::Start(4)), ["one"]);
        assert_eq!(lines(&path, Part::Start(5)), ["one", "two"], "a line that begins there is read to its end");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn half_an_emoji_loses_no_message() {
        let read = |json: &str| read_json::<String>(json);
        assert_eq!(read(r#""cut \ud83d here""#).as_deref(), Some("cut \u{fffd} here"));
        assert_eq!(read(r#""\udc00\ud83d\ude00 \\ud83d \ud83d""#).as_deref(), Some("\u{fffd}😀 \\ud83d \u{fffd}"));
        assert_eq!(read(r#""not closed \ud83d"#), None);
    }

    #[cfg(unix)]
    #[test]
    fn only_files_are_read() {
        let dir = std::env::temp_dir().join(format!("kael-no-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pipe = dir.join("a.jsonl");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status().unwrap();
        assert!(made.success() && each_line(&pipe, Part::Whole, |_| ControlFlow::Continue(())).is_err());
        assert!(each_line(&dir, Part::Whole, |_| ControlFlow::Continue(())).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_line_too_long_to_be_a_message_is_left_out() {
        let dir = std::env::temp_dir().join(format!("kael-long-line-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.jsonl");
        let mut text = vec![b'x'; LONGEST_LINE as usize + 10];
        text.extend(b"\nafter\n");
        std::fs::write(&path, text).unwrap();
        assert_eq!(lines(&path, Part::Whole), ["after"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
