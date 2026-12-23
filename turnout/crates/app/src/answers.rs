//! Each turn's answer read as blocks once and kept between frames. A finished answer is read
//! when it first shows and again only when its text changes. An answer still coming in keeps
//! the blocks up to its last blank line, where every block has ended, and reads only the lines
//! after it each frame, so a long answer streams without the whole of it being read again.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use crate::prose::{blocks, closed_for_now, Block};

/// How many blocks of an answer are drawn as one piece,
const TOGETHER: usize = 4;

/// how many lines of a code block or of a message sent,
const LINES: usize = 40;

/// and how many rows of a table.
const ROWS: usize = 24;

/// A piece of an answer that is drawn, and left out when it isn't near the screen, by itself.
/// While an answer comes in its last piece changes and others come after it; the ones before
/// stay as they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Slice {
    /// A few blocks that follow each other.
    Blocks(Range<usize>),
    /// Some lines of a code block, as the bytes they are in it.
    Lines(usize, Cut),
    /// Some rows of a table.
    Rows(usize, Cut),
}

/// A stretch of something long, and whether it is the first and the last one of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cut {
    pub nth: usize,
    pub of: Range<usize>,
    pub last: bool,
}

/// The stretches `ends` cuts something into, given where each one starts and ends.
fn cuts(ranges: Vec<Range<usize>>) -> impl Iterator<Item = Cut> {
    let count = ranges.len();
    let cut = move |(nth, of)| Cut {
        nth,
        of,
        last: nth + 1 == count,
    };
    ranges.into_iter().enumerate().map(cut)
}

/// Stretches of a text, as the bytes they are.
type Ranges = Rc<Vec<Range<usize>>>;

/// `text` a few dozen lines at a time, as the bytes they are; the line end between two is in
/// neither.
pub fn line_cuts(text: &str) -> Vec<Range<usize>> {
    let ends = text.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(at, _)| at);
    let (mut out, mut from) = (Vec::new(), 0);
    for end in ends.skip(LINES - 1).step_by(LINES) {
        out.push(from..end);
        from = end + 1;
    }
    out.push(from..text.len());
    out
}

fn row_cuts(rows: usize) -> Vec<Range<usize>> {
    let from = (0..rows.max(1)).step_by(ROWS);
    from.map(|at| at..(at + ROWS).min(rows)).collect()
}

/// An answer's `blocks` in pieces.
fn slices<'a>(blocks: impl Iterator<Item = &'a Block>, streaming: bool) -> Vec<Slice> {
    let mut out: Vec<Slice> = Vec::new();
    for (at, block) in blocks.enumerate() {
        match (block, out.last_mut()) {
            (Block::Code(code), _) => {
                let ranges = line_cuts(shown_code(code, streaming));
                out.extend(cuts(ranges).map(|cut| Slice::Lines(at, cut)));
            }
            (Block::Table { rows, .. }, _) => {
                out.extend(cuts(row_cuts(rows.len())).map(|cut| Slice::Rows(at, cut)));
            }
            (_, Some(Slice::Blocks(few))) if few.len() < TOGETHER => few.end = at + 1,
            _ => out.push(Slice::Blocks(at..at + 1)),
        }
    }
    out
}

/// A code block's text as it is drawn: a line end that came in before its next line adds no
/// empty line yet.
pub fn shown_code(code: &str, streaming: bool) -> &str {
    if streaming {
        code.trim_end()
    } else {
        code
    }
}

/// A turn's answer as blocks: the settled part, then the lines still coming in.
#[derive(Clone, Default)]
pub struct AnswerBlocks {
    settled: Rc<Vec<Block>>,
    tail: Rc<Vec<Block>>,
    slices: Rc<Vec<Slice>>,
}

impl AnswerBlocks {
    /// Every block, in order.
    #[cfg(test)]
    pub fn iter(&self) -> impl Iterator<Item = &Block> {
        self.settled.iter().chain(self.tail.iter())
    }

    /// How many blocks there are.
    pub fn len(&self) -> usize {
        self.settled.len() + self.tail.len()
    }

    /// The `at`th block.
    pub fn block(&self, at: usize) -> Option<&Block> {
        let tail = || self.tail.get(at.checked_sub(self.settled.len())?);
        self.settled.get(at).or_else(tail)
    }

    /// The pieces the blocks are drawn in, in order.
    pub fn slices(&self) -> &[Slice] {
        &self.slices
    }
}

/// How much reading the cache has done since it was made.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reads {
    /// Answers asked for.
    pub asked: u64,
    /// Answers handed back as kept, with nothing read.
    pub kept: u64,
    /// Bytes of answer text read as Markdown.
    pub bytes: u64,
}

/// The answers' blocks, by turn.
#[derive(Default)]
pub struct Answers {
    turns: HashMap<usize, Entry>,
    /// The messages sent, by turn: how long each is and its stretches of lines.
    sent: HashMap<usize, (usize, Ranges)>,
    reads: Reads,
    /// The bytes [`Self::take_read`] told of.
    told: u64,
}

/// What is kept for one turn.
struct Entry {
    /// The text the blocks were read from.
    text: String,
    /// Whether the last line was closed for now, as it is while the answer streams.
    streaming: bool,
    /// Where the settled part of `text` ends: just after its last blank line outside a fence.
    settled_at: usize,
    blocks: AnswerBlocks,
}

impl Answers {
    /// The blocks of turn `turn`'s answer `text`. While `streaming`, the last line's open
    /// markers are closed for now (see [`closed_for_now`]). Reads only what changed since the
    /// last call for this turn.
    pub fn blocks(&mut self, turn: usize, text: &str, streaming: bool) -> AnswerBlocks {
        self.reads.asked += 1;
        if let Some(e) = self.turns.get(&turn) {
            if e.streaming == streaming && e.text == text {
                self.reads.kept += 1;
                return e.blocks.clone();
            }
        }
        // The settled part is kept when the text only grew past it; anything else is read anew.
        let (mut settled_at, mut settled) = match self.turns.remove(&turn) {
            Some(e)
                if text
                    .as_bytes()
                    .starts_with(&e.text.as_bytes()[..e.settled_at]) =>
            {
                let AnswerBlocks { settled, tail, .. } = e.blocks;
                // Drop the tail's hold so the settled blocks can grow in place.
                drop(tail);
                (e.settled_at, settled)
            }
            _ => (0, Rc::new(Vec::new())),
        };
        let cut = settled_at + settled_end(&text[settled_at..]);
        if cut > settled_at {
            let more = &text[settled_at..cut];
            self.reads.bytes += more.len() as u64;
            Rc::make_mut(&mut settled).extend(blocks(more));
            settled_at = cut;
        }
        let rest = &text[settled_at..];
        self.reads.bytes += rest.len() as u64;
        let tail = if streaming {
            blocks(&closed_for_now(rest))
        } else {
            blocks(rest)
        };
        let tail = Rc::new(tail);
        let pieces = slices(settled.iter().chain(tail.iter()), streaming);
        let shown = AnswerBlocks {
            settled,
            tail,
            slices: Rc::new(pieces),
        };
        self.turns.insert(
            turn,
            Entry {
                text: text.to_owned(),
                streaming,
                settled_at,
                blocks: shown.clone(),
            },
        );
        shown
    }

    /// The stretches of lines of `text`, the message that started turn `turn`: see
    /// [`line_cuts`].
    pub fn sent(&mut self, turn: usize, text: &str) -> Ranges {
        let cut = self.sent.entry(turn).or_default();
        if cut.0 != text.len() || cut.1.is_empty() {
            *cut = (text.len(), Rc::new(line_cuts(text)));
        }
        cut.1.clone()
    }

    /// Forgets the answers of the turns that `kept` says no to: the ones far from the screen.
    pub fn keep(&mut self, kept: impl Fn(usize) -> bool) {
        self.turns.retain(|turn, _| kept(*turn));
        self.sent.retain(|turn, _| kept(*turn));
    }

    /// How many bytes were read since this was last asked.
    pub fn take_read(&mut self) -> u64 {
        let new = self.reads.bytes - self.told;
        self.told = self.reads.bytes;
        new
    }

    /// How much reading has been done.
    #[cfg(test)]
    pub fn reads(&self) -> Reads {
        self.reads
    }
}

/// Where the settled part of `text` ends: the byte just after its last blank line that is
/// outside a fence and has its line end. Every block before that point has ended (a blank line
/// closes a paragraph, a quote and a table, and a fence is closed), so the blocks before it
/// never change as more text comes in, and reading the two parts apart gives the same blocks
/// as reading the whole. 0 when there is no such line yet.
fn settled_end(text: &str) -> usize {
    let mut in_fence = false;
    let mut at = 0;
    let mut end = 0;
    for line in text.split_inclusive('\n') {
        at += line.len();
        if !line.ends_with('\n') {
            break;
        }
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
        } else if trimmed.is_empty() && !in_fence {
            end = at;
        }
    }
    end
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(b: &AnswerBlocks) -> Vec<Block> {
        b.iter().cloned().collect()
    }

    const SAMPLE: &str = "# Plan\n\nFirst **bold** and `code e` with a [link](https://a.b/c).\n\
        Still the same paragraph.\n\n- one\n  - two\n- [x] done\n\n> quoted\n> more\n\n\
        | a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nlet a = 1;\n\nlet b = 2;\n```\n\n\
        ![pic](https://example.com/p.png)\n\n---\n\nLast *italic* words, ~~gone~~ 日本語.";

    #[test]
    fn a_streaming_answer_read_in_parts_matches_reading_it_whole() {
        let mut cache = Answers::default();
        let mut at = 0;
        // Grow the text a character at a time, as it streams, and compare every frame.
        for (i, c) in SAMPLE.char_indices() {
            at = i + c.len_utf8();
            let text = &SAMPLE[..at];
            assert_eq!(
                all(&cache.blocks(0, text, true)),
                blocks(&closed_for_now(text)),
                "after {text:?}"
            );
        }
        assert_eq!(at, SAMPLE.len());
        assert_eq!(all(&cache.blocks(0, SAMPLE, false)), blocks(SAMPLE));
    }

    #[test]
    fn a_finished_answer_is_read_once() {
        let mut cache = Answers::default();
        let first = cache.blocks(3, SAMPLE, false);
        let bytes = cache.reads().bytes;
        assert_eq!(bytes, SAMPLE.len() as u64);
        for _ in 0..10 {
            let again = cache.blocks(3, SAMPLE, false);
            assert!(Rc::ptr_eq(&first.settled, &again.settled));
            assert!(Rc::ptr_eq(&first.tail, &again.tail));
        }
        assert_eq!(cache.reads().bytes, bytes, "nothing read again");
        assert_eq!(cache.reads().kept, 10);
    }

    #[test]
    fn streaming_reads_only_what_came_since_the_last_blank_line() {
        let mut cache = Answers::default();
        let head = "One paragraph.\n\nAnother one.\n\n";
        cache.blocks(0, head, true);
        let before = cache.reads().bytes;
        let grown = format!("{head}And a third");
        let b = cache.blocks(0, &grown, true);
        assert_eq!(cache.reads().bytes - before, "And a third".len() as u64);
        assert_eq!(b.len(), 3);
    }

    #[test]
    fn long_text_is_cut_between_lines_and_nothing_is_lost() {
        assert_eq!(line_cuts("").len(), 1);
        let lines: Vec<String> = (0..95).map(|n| format!("line {n}")).collect();
        for n in [1, 40, 41, 80, 95] {
            let text = lines[..n].join("\n");
            let cuts = line_cuts(&text);
            assert_eq!(cuts.len(), n.div_ceil(LINES));
            let parts: Vec<_> = cuts.iter().map(|r| &text[r.clone()]).collect();
            assert_eq!(parts.join("\n"), text);
        }
    }

    #[test]
    fn an_answer_that_comes_in_only_adds_pieces_at_its_end() {
        let mut text = String::from("One.\n\nTwo.\n\n- a\n- b\n- c\n\n```\n");
        for n in 0..90 {
            text.push_str(&format!("code {n}\n"));
        }
        text.push_str("```\n\n| a | b |\n|---|---|\n");
        for n in 0..60 {
            text.push_str(&format!("| {n} | x |\n"));
        }
        text.push_str("\nEnd.\n");
        let mut cache = Answers::default();
        let mut before: Vec<Slice> = Vec::new();
        for end in (1..=text.len()).step_by(7) {
            let now = cache.blocks(0, &text[..end], true);
            let same = before.len().saturating_sub(1);
            assert!(now.slices().len() >= before.len(), "at {end}");
            for (was, is) in before.iter().zip(now.slices()).take(same) {
                // Only whether it is the last of its block may change.
                let of = |s: &Slice| match s {
                    Slice::Blocks(r) => (0, r.clone()),
                    Slice::Lines(b, c) | Slice::Rows(b, c) => (b + 1, c.of.clone()),
                };
                assert_eq!(of(was), of(is), "at {end}");
            }
            before = now.slices().to_vec();
        }
        let all = cache.blocks(0, &text, false);
        assert_eq!(all.slices().len(), 2 + 3 + 3 + 1);
        assert_eq!(all.block(all.len() - 1), blocks("End.").first());
    }

    #[test]
    fn a_changed_answer_is_read_again() {
        let mut cache = Answers::default();
        cache.blocks(0, "Old text.\n\nMore old.", false);
        // A retry that starts the answer over: nothing of the old one is kept.
        let b = cache.blocks(0, "New.", false);
        assert_eq!(all(&b), blocks("New."));
        // The same text once finished is read without the streaming close.
        let streaming = cache.blocks(1, "Half **bold", true);
        assert_eq!(all(&streaming), blocks(&closed_for_now("Half **bold")));
        let done = cache.blocks(1, "Half **bold", false);
        assert_eq!(all(&done), blocks("Half **bold"));
    }

    #[test]
    fn each_turn_keeps_its_own_answer() {
        let mut cache = Answers::default();
        cache.blocks(0, "Zero.", false);
        cache.blocks(1, "One.", false);
        assert_eq!(all(&cache.blocks(0, "Zero.", false)), blocks("Zero."));
        assert_eq!(cache.reads().kept, 1);
        cache.keep(|turn| turn < 1);
        let before = cache.reads().bytes;
        cache.blocks(1, "One.", false);
        assert_eq!(
            cache.reads().bytes - before,
            4,
            "a forgotten turn is read again"
        );
    }

    #[test]
    fn the_settled_part_ends_at_the_last_blank_line_outside_a_fence() {
        assert_eq!(settled_end("a\n\nb"), 3);
        assert_eq!(settled_end("a\n\nb\n\n"), 6);
        assert_eq!(settled_end("a\n"), 0);
        assert_eq!(
            settled_end("a\n  "),
            0,
            "a last line still coming is not settled"
        );
        assert_eq!(settled_end("```\na\n\nb\n"), 0, "inside an open fence");
        assert_eq!(settled_end("```\na\n\n```\n\nc"), 12);
        assert_eq!(settled_end("a\r\n\r\nb"), 5);
    }
}
