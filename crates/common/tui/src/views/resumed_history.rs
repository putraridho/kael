//! A resumed session on the screen: the turns it saved, laid out the way they looked when they
//! ran (what you sent, which model answered, the tools it used, the answer), so `/resume` and
//! `-c` bring the conversation back and not only a count of it.

use kael_session::domain::turn_record::TurnRecord;

use crate::render::look::{gutter, Look, GUTTER};
use crate::render::{answer_text, wrap_to_width, Style};

/// Turns shown when a session is longer; the earlier ones stay in the session, only off the screen.
pub const SHOWN_TURNS: usize = 30;
/// Tool rows shown under one turn before "and N more".
const TOOL_ROWS: usize = 6;

/// The saved turns as scrollback text, oldest first; empty for a session with no turns. Each
/// turn is two blocks with the speaker in the left column: `you` and what you sent, then the
/// provider with its model (faint), its steps (`→ Read src/a.rs`) and its answer.
pub fn history_block(turns: &[TurnRecord], style: Style, width: usize) -> String {
    let lk = Look::new(style);
    let body = width.min(crate::render::look::PROSE_MAX).saturating_sub(GUTTER).max(1);
    let skipped = turns.len().saturating_sub(SHOWN_TURNS);
    let mut out: Vec<String> = Vec::new();
    if skipped > 0 {
        out.extend(gutter("", &[lk.faint(&format!("… {skipped} earlier turns not shown"))], width, &lk));
        out.push(String::new());
    }
    for (i, t) in turns.iter().enumerate().skip(skipped) {
        if t.is_call_back() {
            out.extend(gutter("", &[lk.faint("workers finished, Kael went to collect their work")], width, &lk));
            out.push(String::new());
            out.extend(answer_of(t, style, body, width, &lk));
            continue;
        }
        if i > skipped && turns[i - 1].moved().is_some() {
            out.extend(answer_of(t, style, body, width, &lk));
            continue;
        }
        let prompt: String = t.prompt.trim().chars().filter(|c| *c == '\n' || !c.is_control()).collect();
        let sent: Vec<String> = wrapped(&prompt, body).iter().map(|l| lk.ink(l)).collect();
        out.extend(gutter("you", &sent, width, &lk));
        out.push(String::new());
        out.extend(answer_of(t, style, body, width, &lk));
    }
    while out.last().is_some_and(String::is_empty) {
        out.pop();
    }
    out.join("\n")
}

/// Who answered a turn, its steps and its answer, with an empty row after.
fn answer_of(t: &TurnRecord, style: Style, body: usize, width: usize, lk: &Look) -> Vec<String> {
    let mut said = vec![lk.faint(&t.model)];
    said.extend(t.tools.iter().take(TOOL_ROWS).map(|tool| format!("{} {}", lk.faint("→"), lk.secondary(tool))));
    if t.tools.len() > TOOL_ROWS {
        said.push(lk.faint(&format!("  and {} more tool calls", t.tools.len() - TOOL_ROWS)));
    }
    let reply = t.moved().or_else(|| t.stopped()).unwrap_or(t.reply.trim());
    if !reply.is_empty() {
        let laid_out = answer_text(reply, style, body);
        let lines = if style.enabled { laid_out.split('\n').map(str::to_string).collect() } else { wrapped(&laid_out, body) };
        said.extend(lines);
    }
    if t.moved().is_some() {
        said.push(lk.faint("→ you changed a setting, and the answer went on from here"));
    } else if t.stopped().is_some() {
        said.push(lk.faint("→ you stopped this answer here; files may be partly changed"));
    } else if !t.ok {
        said.push(lk.alert("✗ did not finish"));
    }
    let mut out = gutter(&crate::render::roles::prose::speaker_name(&t.provider.to_string(), &t.model), &said, width, lk);
    out.push(String::new());
    out
}

/// `text` wrapped to `width`, line by line, blank lines kept.
fn wrapped(text: &str, width: usize) -> Vec<String> {
    text.split('\n').flat_map(|l| if l.trim().is_empty() { vec![String::new()] } else { wrap_to_width(l, width) }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::strip_ansi;
    use kael_shared::ProviderId;

    fn turn(prompt: &str, reply: &str) -> TurnRecord {
        TurnRecord { prompt: prompt.into(), provider: ProviderId::Claude, model: "claude-sonnet-5-5".into(), reply: reply.into(), tools: vec!["Read src/a.rs".into()], ok: true, shown: Default::default() }
    }

    #[test]
    fn a_stopped_answer_is_there_as_far_as_it_had_come() {
        use kael_session::domain::turn_record::INTERRUPTED_NOTE;
        let stopped = |written: &str| TurnRecord { ok: false, tools: vec![], ..turn("explain it", format!("{written}\n{INTERRUPTED_NOTE}").trim_start()) };
        let text = |t| strip_ansi(&history_block(&[t], Style::off(), 80));
        let half = text(stopped("It starts with"));
        assert!(half.contains("It starts with\n") && half.contains("→ you stopped this answer here"), "{half}");
        assert!(!half.contains("interrupted by the user") && !half.contains("did not finish"), "{half}");
        assert!(text(stopped("")).contains("claude-sonnet-5-5\n       → you stopped this answer here"));
    }

    #[test]
    fn a_resumed_session_shows_what_was_asked_and_answered() {
        let text = strip_ansi(&history_block(&[turn("fix the bug", "Done, it was the cache."), turn("and the test", "Added.")], Style::off(), 60));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines,
            [
                "you    fix the bug",
                "",
                "sonnet claude-sonnet-5-5",
                "       → Read src/a.rs",
                "       Done, it was the cache.",
                "",
                "you    and the test",
                "",
                "sonnet claude-sonnet-5-5",
                "       → Read src/a.rs",
                "       Added.",
            ]
        );
    }

    #[test]
    fn a_long_session_shows_its_latest_turns_and_says_so() {
        let turns: Vec<TurnRecord> = (0..SHOWN_TURNS + 5).map(|i| turn(&format!("q{i}"), "a")).collect();
        let text = history_block(&turns, Style::off(), 60);
        assert!(text.starts_with("       … 5 earlier turns not shown") && text.contains("you    q34") && !text.contains("you    q0\n"), "{text}");
        assert_eq!(history_block(&[], Style::off(), 60), "");
    }

    #[test]
    fn long_text_wraps_beside_the_gutter_and_a_failed_turn_says_so() {
        let mut t = turn(&"word ".repeat(30), &"answer ".repeat(30));
        t.ok = false;
        let text = history_block(&[t], Style::off(), 40);
        assert!(text.lines().all(|l| crate::render::display_width(l) <= 40), "{text}");
        assert!(text.lines().filter(|l| l.starts_with("       word")).count() >= 2, "{text}");
        assert!(text.contains("       ✗ did not finish"), "{text}");
    }
}
