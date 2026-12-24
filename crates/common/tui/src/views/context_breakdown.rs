//! The `/context` sheet's "what fills it" part, from a [`Breakdown`]: the sources that
//! shade the window bar and the notes under it.

use kael_session::domain::context_intelligence::{AutoCompact, Breakdown};
use kael_shared::domain::wording::human_count;
use crate::render::look::Look;
use crate::render::session::{context_text, ContextFacts, Fill};
use crate::render::Style;

/// The sources with something in them, in the order the bar shades them.
pub fn fills(b: &Breakdown) -> Vec<Fill> {
    [("your messages", b.prompts), ("answers", b.answers), ("waiting", b.waiting), ("memory", b.memory)]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .map(|(label, tokens)| Fill { label: label.into(), tokens })
        .collect()
}

/// The faint notes under the legend: that the split is estimated, the heaviest turn, and
/// when the conversation compacts itself.
pub fn notes(b: &Breakdown, auto: AutoCompact, style: Style) -> Vec<String> {
    let lk = Look::new(style);
    let mut lines = Vec::new();
    if b.total() > 0 {
        lines.push(lk.faint("the split is estimated from the transcript"));
    }
    if let Some((n, tokens)) = b.heaviest_turn {
        lines.push(lk.faint(&format!("heaviest turn: {n} (about {})", human_count(tokens))));
    }
    lines.push(lk.faint(&match auto {
        AutoCompact::Off => "auto-compaction is off (JEV_AUTOCOMPACT=<percent> turns it on)".to_string(),
        AutoCompact::At(p) => format!("compacts itself at {p}% (JEV_AUTOCOMPACT=off or a percent)"),
    }));
    lines
}

/// The whole `/context` sheet: the window from `facts`, shaded by what fills it.
pub fn breakdown_text(facts: Option<&ContextFacts>, b: &Breakdown, auto: AutoCompact, width: usize, style: Style) -> String {
    context_text(facts, &fills(b), &notes(b, auto, style), width, style)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_session::domain::context_intelligence::breakdown;
    use kael_session::domain::session_log::TurnRecord;
    use kael_session::domain::turn_status::TurnStatus;

    fn turn(prompt: &str, answer: &str) -> TurnRecord {
        TurnRecord { prompt: prompt.into(), answer: answer.into(), status: TurnStatus::Answered, model: String::new(), route: None, usage: None, elapsed_ms: 0, ended_ms: 0, tool_calls: 0, verdict: None }
    }

    #[test]
    fn the_sheet_shades_only_sources_with_something_in_them() {
        let b = breakdown(&[turn(&"a".repeat(400), &"b".repeat(400))], &[], None);
        assert_eq!(fills(&b).iter().map(|f| f.label.as_str()).collect::<Vec<_>>(), ["your messages", "answers"]);
        let facts = ContextFacts { model: "claude · opus".into(), used: Some(42_000), window: Some(200_000), turns: 1, carried: 0 };
        let text = breakdown_text(Some(&facts), &b, AutoCompact::At(90), 80, Style::off());
        assert!(text.contains("● your messages 100   ● answers 100   158K free"), "{text}");
        assert!(!text.contains("waiting") && !text.contains("memory"), "{text}");
        assert!(text.contains("estimated") && text.contains("heaviest turn: 1") && text.contains("compacts itself at 90%"), "{text}");
        let empty = breakdown_text(None, &Breakdown::default(), AutoCompact::Off, 80, Style::off());
        assert!(empty.contains("auto-compaction is off") && !empty.contains("estimated"), "{empty}");
    }
}
