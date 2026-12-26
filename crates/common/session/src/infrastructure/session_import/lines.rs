//! Reading a provider's history file a line at a time, whatever its size.

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::ops::ControlFlow;
use std::path::Path;

/// A line longer than this is left out: a pasted picture or a huge tool result, never a message
/// that someone typed or read.
const LONGEST_LINE: u64 = 16 * 1024 * 1024;

/// Which part of a file to read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Whole,
    /// The lines that begin in its first bytes, for what a chat begins with.
    Start(u64),
    /// Its last bytes, from the first line that begins in them.
    End(u64),
}

/// Gives `take` each line of `path` that is text, until it breaks. The last line may still be
/// being written by the provider's app: it is given as it is, and does not parse.
pub(super) fn each_line(path: &Path, part: Part, mut take: impl FnMut(&str) -> ControlFlow<()>) -> std::io::Result<()> {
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
        if let Ok(text) = std::str::from_utf8(&line) {
            if take(text.trim_end()).is_break() {
                break;
            }
        }
    }
    Ok(())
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
        std::fs::write(&path, b"one\ntwo\nthree\n\xff\xfe\nfou").unwrap();
        assert_eq!(lines(&path, Part::Whole), ["one", "two", "three", "fou"]);
        assert_eq!(lines(&path, Part::End(8)), ["fou"], "the cut line is left out");
        assert_eq!(lines(&path, Part::End(12)), ["three", "fou"], "a line that begins right there is whole");
        assert_eq!(lines(&path, Part::End(999)).len(), 4);
        assert_eq!(lines(&path, Part::Start(4)), ["one"]);
        assert_eq!(lines(&path, Part::Start(5)), ["one", "two"], "a line that begins there is read to its end");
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
