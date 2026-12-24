//! An answer written in several pieces, with tool calls between them.
//!
//! Some providers (Claude Code among them) report the turn's answer as every piece of text
//! the model wrote, run together with nothing in between: "…let me check the format:It
//! builds with no warnings." The pieces arrive on their own as they are written, so the
//! answer can be put back together with each piece as its own paragraph.

/// The separator between two pieces of an answer: a paragraph break.
pub const PIECE_BREAK: &str = "\n\n";

/// When `answer` is the pieces `segments[i..]` (for some `i`) run together, in order and
/// nothing else, every piece the model wrote, each as its own paragraph. A provider that
/// reports only its last words (Claude Code's result is its last message) is the case
/// `i > 0`: what it said between tool calls is part of the answer the person watched being
/// written, so it stays. `None` when the answer is something else, so the caller keeps it
/// as the provider gave it.
pub fn rejoin(answer: &str, segments: &[&str]) -> Option<String> {
    (0..segments.len())
        .any(|start| made_of(answer, &segments[start..]))
        .then(|| segments.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(PIECE_BREAK))
}

/// The last piece the model wrote, after its last tool call, when the answer has more than
/// one piece; `None` when it has one, so a caller keeps the whole answer.
pub fn last_piece(segments: &[&str]) -> Option<String> {
    let mut written = segments.iter().map(|s| s.trim()).filter(|s| !s.is_empty());
    let last = written.next_back()?;
    written.next().is_some().then(|| last.to_string())
}

fn made_of(answer: &str, pieces: &[&str]) -> bool {
    let mut remaining = answer;
    for piece in pieces {
        let Some(rest) = remaining.trim_start().strip_prefix(piece.trim()) else { return false };
        remaining = rest;
    }
    !pieces.is_empty() && remaining.trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_together_pieces_become_paragraphs() {
        let pieces = ["Let me check the format:", "It builds with no warnings."];
        assert_eq!(
            rejoin("Let me check the format:It builds with no warnings.", &pieces).as_deref(),
            Some("Let me check the format:\n\nIt builds with no warnings."),
        );
    }

    #[test]
    fn an_answer_of_only_the_later_pieces_keeps_the_earlier_ones_too() {
        let pieces = ["Checking.", "Found it.", "All tests pass."];
        let whole = Some("Checking.\n\nFound it.\n\nAll tests pass.");
        assert_eq!(rejoin("Found it.All tests pass.", &pieces).as_deref(), whole);
        assert_eq!(rejoin("All tests pass.", &pieces).as_deref(), whole, "what was said between tool calls stays");
    }

    #[test]
    fn an_answer_already_spaced_out_is_spaced_the_same_way() {
        let pieces = ["One.", "Two."];
        assert_eq!(rejoin("One.\n\nTwo.\n", &pieces).as_deref(), Some("One.\n\nTwo."));
    }

    #[test]
    fn the_last_piece_is_what_came_after_the_last_tool_call() {
        assert_eq!(last_piece(&["I'll check the news first.", "", "The digest:\n\n- one"]).as_deref(), Some("The digest:\n\n- one"));
        assert_eq!(last_piece(&["Only one piece."]), None, "a one-piece answer is kept whole");
        assert_eq!(last_piece(&["Only one piece.", "  "]), None);
        assert_eq!(last_piece(&[]), None);
    }

    #[test]
    fn an_answer_with_other_text_is_left_alone() {
        assert_eq!(rejoin("Something else entirely.", &["One.", "Two."]), None);
        assert_eq!(rejoin("One.Two.Three.", &["One.", "Two."]), None);
        assert_eq!(rejoin("anything", &[]), None);
    }
}
