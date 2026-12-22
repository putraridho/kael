//! The line that stands for the model's reasoning while its block is closed, as Claude's own app
//! shows it: what it's thinking about now while it thinks, and what it set out from once it's done.

/// How many characters the line keeps before it ends in "…".
const MOST: usize = 120;

/// The line for `reasoning` (paragraphs split by a blank line): the newest paragraph's first
/// sentence while the model thinks (`thinking`), the first paragraph's once it has answered.
/// Markdown marks are dropped, since the line is drawn as plain text.
pub(crate) fn gist(reasoning: &str, thinking: bool) -> String {
    let mut paragraphs = reasoning.split("\n\n").map(str::trim).filter(|p| !p.is_empty());
    let paragraph = if thinking { paragraphs.last() } else { paragraphs.next() };
    let Some(paragraph) = paragraph else {
        return String::new();
    };
    let line = paragraph.lines().map(plain).find(|l| !l.is_empty()).unwrap_or_default();
    let sentence = match line.find(". ") {
        Some(end) => &line[..=end],
        None => line.as_str(),
    };
    let sentence = sentence.trim_end_matches(':').trim();
    if sentence.chars().count() <= MOST {
        return sentence.to_owned();
    }
    let cut: String = sentence.chars().take(MOST).collect();
    format!("{}…", cut.trim_end())
}

/// "Thought for 12s" for `ms` of thinking; under a second reads as a moment.
pub(crate) fn thought_for(ms: u64) -> String {
    match ms / 1000 {
        0 => "Thought for a moment".to_owned(),
        s if s < 60 => format!("Thought for {s}s"),
        s => format!("Thought for {}m {}s", s / 60, s % 60),
    }
}

/// The paragraphs of `reasoning` to show in its open block, each with the bold title it opens
/// with, if any (summaries often start "**Checking the callers**"), and the rest of its text,
/// with bold marks dropped since the block is plain text.
pub(crate) fn paragraphs(reasoning: &str) -> Vec<(Option<String>, String)> {
    reasoning
        .split("\n\n")
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| {
            let titled = p
                .strip_prefix("**")
                .and_then(|rest| rest.split_once("**"))
                .filter(|(title, _)| !title.trim().is_empty() && !title.contains('\n'));
            match titled {
                Some((title, rest)) => {
                    (Some(title.trim().to_owned()), rest.trim().replace("**", ""))
                }
                None => (None, p.replace("**", "")),
            }
        })
        .collect()
}

/// One line without its heading, list and emphasis marks.
fn plain(line: &str) -> String {
    let line = line.trim().trim_start_matches(['#', '>', '-', '*']).trim();
    line.replace("**", "").replace('`', "").replace("__", "")
}

#[cfg(test)]
mod tests {
    use super::gist;

    #[test]
    fn while_thinking_it_names_the_newest_thought() {
        let r = "First I read the parser.\n\nThen I check the callers. They pass a slice.";
        assert_eq!(gist(r, true), "Then I check the callers.");
    }

    #[test]
    fn once_answered_it_names_where_it_started() {
        let r = "First I read the parser.\n\nThen I check the callers.";
        assert_eq!(gist(r, false), "First I read the parser.");
    }

    #[test]
    fn markdown_marks_are_dropped() {
        assert_eq!(gist("**Planning the fix**\n\nmore", false), "Planning the fix");
        assert_eq!(gist("## Looking at `run.rs`:", false), "Looking at run.rs");
        assert_eq!(gist("- a list item", false), "a list item");
    }

    #[test]
    fn a_long_line_ends_in_an_ellipsis() {
        let r = "word ".repeat(60);
        let g = gist(&r, true);
        assert!(g.ends_with('…'));
        assert!(g.chars().count() <= 121);
    }

    #[test]
    fn a_bold_opening_becomes_the_paragraph_title() {
        let r = "**Reading the parser.** Lines are split here.\n\nThen **two** callers.";
        assert_eq!(
            super::paragraphs(r),
            vec![
                (Some("Reading the parser.".to_owned()), "Lines are split here.".to_owned()),
                (None, "Then two callers.".to_owned()),
            ]
        );
        assert_eq!(super::paragraphs("**Only a title**"), vec![(Some("Only a title".to_owned()), String::new())]);
    }

    #[test]
    fn how_long_it_thought_reads_in_seconds() {
        assert_eq!(super::thought_for(400), "Thought for a moment");
        assert_eq!(super::thought_for(12_900), "Thought for 12s");
        assert_eq!(super::thought_for(83_000), "Thought for 1m 23s");
    }

    #[test]
    fn nothing_gives_nothing() {
        assert_eq!(gist("", true), "");
        assert_eq!(gist("\n\n  \n\n", false), "");
    }

    #[test]
    fn letters_beyond_ascii_are_cut_whole() {
        let r = "é".repeat(200);
        assert_eq!(gist(&r, true).chars().count(), 121);
    }
}
