//! Reading a JSON-lines log back: every line parsed, in order, spread over the cores when
//! the log is long.

use std::num::NonZeroUsize;

/// Below this many bytes a part is not worth a thread of its own.
const MIN_PART: usize = 512 * 1024;

/// Each line of `text` that `parse` accepts, oldest first. A long text is cut at line
/// boundaries into one part per core and the parts are parsed on scoped threads, so a
/// log of tens of thousands of lines reads in a fraction of the time one core takes.
pub fn parse_lines<T: Send>(text: &str, parse: impl Fn(&str) -> Option<T> + Sync) -> Vec<T> {
    let cores = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
    let parts = split_at_lines(text, cores.min(text.len() / MIN_PART).max(1));
    if parts.len() == 1 {
        return text.lines().filter_map(&parse).collect();
    }
    let parse = &parse;
    std::thread::scope(|s| {
        let handles: Vec<_> = parts.into_iter().map(|part| s.spawn(move || part.lines().filter_map(parse).collect::<Vec<T>>())).collect();
        let parsed: Vec<Vec<T>> = handles.into_iter().map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect();
        let mut out = Vec::with_capacity(parsed.iter().map(Vec::len).sum());
        parsed.into_iter().for_each(|p| out.extend(p));
        out
    })
}

/// `text` cut into at most `n` parts of about equal size, each ending at a line break
/// (the last at the end of the text), so no line is split.
fn split_at_lines(text: &str, n: usize) -> Vec<&str> {
    let mut parts = Vec::with_capacity(n);
    let mut rest = text;
    for left in (1..n).rev() {
        let target = rest.len() / (left + 1);
        let Some(cut) = rest.as_bytes()[target..].iter().position(|&b| b == b'\n').map(|i| target + i + 1) else { break };
        let (part, tail) = rest.split_at(cut);
        parts.push(part);
        rest = tail;
    }
    parts.push(rest);
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_end_at_line_breaks_and_cover_the_text() {
        let text: String = (0..1000).map(|i| format!("line {i}{}\n", "x".repeat(i % 13))).collect();
        for n in 1..9 {
            let parts = split_at_lines(&text, n);
            assert!(parts.len() <= n);
            assert_eq!(parts.concat(), text);
            assert!(parts[..parts.len() - 1].iter().all(|p| p.ends_with('\n')));
        }
        assert_eq!(split_at_lines("one line, no break", 4), vec!["one line, no break"]);
    }

    #[test]
    fn a_long_log_parses_in_order_with_bad_lines_skipped() {
        let text: String = (0..200_000u32).map(|i| if i % 7 == 0 { "not json\n".to_string() } else { format!("{i}\n") }).collect();
        assert!(text.len() > 2 * MIN_PART);
        let parsed = parse_lines(&text, |l| l.parse::<u32>().ok());
        let want: Vec<u32> = (0..200_000).filter(|i| i % 7 != 0).collect();
        assert_eq!(parsed, want);
    }
}
