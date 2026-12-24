//! What this session's turns were, kept in memory by the REPL: the source of `/cost`
//! (tokens and time by model), `/export` (the conversation as Markdown) and `/copy` (the
//! last answer). Pure data and formatting; the REPL fills it after every turn.

use super::plan_text::whole_markdown;
use kael_backend::Usage;
use crate::domain::turn_status::TurnStatus;

/// One turn as the REPL saw it.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnRecord {
    pub prompt: String,
    /// The answer; empty unless the turn answered.
    pub answer: String,
    pub status: TurnStatus,
    /// `provider · model` that answered or failed last; empty when no model was started.
    pub model: String,
    /// The same as ids, to look the model up in the catalog.
    pub route: Option<(kael_backend::ProviderId, String)>,
    pub usage: Option<Usage>,
    pub elapsed_ms: u64,
    /// When the turn ended, in ms since 1970 (the cache window counts from it).
    pub ended_ms: u64,
    /// Tool calls the model made in the attempt that ended the turn.
    pub tool_calls: u32,
    /// What the project's tests said about the turn's changes, when they ran and decided.
    pub verdict: Option<kael_shared::domain::audit::Verdict>,
}

/// Tokens and time of one model over the session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelTotal {
    pub model: String,
    pub turns: usize,
    pub in_tokens: u64,
    pub cached_tokens: u64,
    pub out_tokens: u64,
    pub elapsed_ms: u64,
    pub unreported_turns: usize,
}

/// The turns of this session, oldest first.
#[derive(Debug, Clone, Default)]
pub struct SessionLog {
    turns: Vec<TurnRecord>,
    /// How many of the first turns came from a resumed session: they are part of the
    /// conversation (`/export`, `/copy`) but spent nothing in this run (`/cost`).
    resumed: usize,
}

impl SessionLog {
    /// The log of a resumed session, from its saved transcript. The notes that stand in for
    /// an undo are not turns; a turn stopped before it answered reads as stopped.
    pub fn resumed(records: &[crate::domain::turn_record::TurnRecord]) -> Self {
        use crate::domain::turn_record::UNDO_NOTE;
        let turns: Vec<TurnRecord> = records
            .iter()
            .enumerate()
            .filter(|(i, r)| r.reply != UNDO_NOTE && (r.moved().is_none() || i + 1 == records.len()))
            .map(|(_, r)| {
                let status = match (r.ok, r.written().is_some()) {
                    (true, _) => TurnStatus::Answered,
                    (false, true) => TurnStatus::Cancelled,
                    (false, false) => TurnStatus::Failed,
                };
                let model = if r.model.is_empty() { r.provider.to_string() } else { format!("{} · {}", r.provider, r.model) };
                TurnRecord {
                    prompt: if r.is_call_back() { super::turn_record::CALL_BACK_LABEL.into() } else { r.prompt.clone() },
                    answer: if r.ok { r.reply.clone() } else { r.written().unwrap_or_default().to_string() },
                    status,
                    model,
                    route: Some((r.provider, r.model.clone())),
                    usage: None,
                    elapsed_ms: 0,
                    ended_ms: 0,
                    tool_calls: u32::try_from(r.tools.len()).unwrap_or(u32::MAX),
                    verdict: None,
                }
            })
            .collect();
        Self { resumed: turns.len(), turns }
    }

    pub fn push(&mut self, record: TurnRecord) {
        self.turns.push(record);
    }

    /// `/new`, `/clear`: forget the turns.
    pub fn clear(&mut self) {
        self.turns.clear();
        self.resumed = 0;
    }

    pub fn is_empty(&self) -> bool {
        self.turns.is_empty()
    }

    pub fn turns(&self) -> &[TurnRecord] {
        &self.turns
    }

    /// The newest whole answer, for `/copy`: not one that was stopped halfway.
    pub fn last_answer(&self) -> Option<&str> {
        self.turns.iter().rev().filter(|t| t.status != TurnStatus::Cancelled).map(|t| t.answer.as_str()).find(|a| !a.trim().is_empty())
    }

    /// Tokens and time per model, in the order each was first used, then the sum of all.
    pub fn totals(&self) -> (Vec<ModelTotal>, ModelTotal) {
        let mut rows: Vec<ModelTotal> = Vec::new();
        let mut all = ModelTotal { model: "total".into(), ..ModelTotal::default() };
        for t in self.turns.iter().skip(self.resumed).filter(|t| !t.model.is_empty()) {
            let at = match rows.iter().position(|r| r.model == t.model) {
                Some(i) => i,
                None => {
                    rows.push(ModelTotal { model: t.model.clone(), ..ModelTotal::default() });
                    rows.len() - 1
                }
            };
            for row in [&mut rows[at], &mut all] {
                row.turns += 1;
                row.elapsed_ms += t.elapsed_ms;
                if let Some(u) = &t.usage.filter(|usage| usage.measurement == kael_shared::Measurement::Reported) {
                    row.in_tokens += u.input_tokens;
                    row.cached_tokens += u.cached_input_tokens;
                    row.out_tokens += u.output_tokens;
                } else {
                    row.unreported_turns += 1;
                }
            }
        }
        (rows, all)
    }

    /// The conversation as Markdown: each prompt as a quote, each answer as written, with
    /// a dim line saying which model answered.
    pub fn to_markdown(&self, project: &str, started: &str) -> String {
        let mut out = format!("# Kael session\n\n- Project: `{project}`\n- Exported: {started}\n- Turns: {}\n", self.turns.len());
        for (i, t) in self.turns.iter().enumerate() {
            out.push_str(&format!("\n## {}. You\n\n", i + 1));
            for line in t.prompt.lines() {
                out.push_str(&format!("> {line}\n"));
            }
            let who = if t.model.is_empty() { "Kael".to_string() } else { t.model.clone() };
            out.push_str(&format!("\n### {who}\n\n"));
            let body = match t.status {
                TurnStatus::Answered => t.answer.trim_end().to_string(),
                TurnStatus::Cancelled if t.answer.trim().is_empty() => "_(stopped)_".to_string(),
                TurnStatus::Cancelled => format!("{}\n\n_(stopped)_", whole_markdown(&t.answer)),
                TurnStatus::Failed => "_(the turn failed)_".to_string(),
                TurnStatus::NoRoute => "_(no model could take the turn)_".to_string(),
            };
            out.push_str(&body);
            out.push('\n');
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(model: &str, answer: &str, tokens: (u64, u64, u64)) -> TurnRecord {
        TurnRecord {
            prompt: "fix it\nplease".into(),
            answer: answer.into(),
            status: if answer.is_empty() { TurnStatus::Cancelled } else { TurnStatus::Answered },
            model: model.into(),
            route: None,
            usage: Some(Usage { input_tokens: tokens.0, cached_input_tokens: tokens.1, output_tokens: tokens.2, context_tokens: None, ..Usage::default() }),
            elapsed_ms: 1000,
            ended_ms: 0,
            tool_calls: 0,
            verdict: None,
        }
    }

    #[test]
    fn totals_add_up_by_model_in_first_use_order() {
        let mut log = SessionLog::default();
        log.push(record("codex · g", "a", (10, 5, 1)));
        log.push(record("claude · s", "b", (100, 50, 10)));
        log.push(record("codex · g", "c", (20, 0, 2)));
        log.push(TurnRecord { model: String::new(), usage: None, ..record("", "", (0, 0, 0)) });
        let (rows, all) = log.totals();
        assert_eq!(rows.iter().map(|r| r.model.as_str()).collect::<Vec<_>>(), ["codex · g", "claude · s"]);
        assert_eq!((rows[0].turns, rows[0].in_tokens, rows[0].out_tokens), (2, 30, 3));
        assert_eq!((all.turns, all.in_tokens, all.cached_tokens, all.out_tokens, all.elapsed_ms), (3, 130, 55, 13, 3000));
    }

    #[test]
    fn totals_distinguish_unreported_consumption_from_a_reported_zero() {
        let mut log = SessionLog::default();
        log.push(record("gemini", "known zero", (0, 0, 0)));
        log.push(TurnRecord { usage: Some(Usage { measurement: kael_shared::Measurement::Unavailable, ..Usage::default() }), ..record("gemini", "unknown", (0, 0, 0)) });
        log.push(TurnRecord { usage: None, ..record("gemini", "", (0, 0, 0)) });
        let (rows, total) = log.totals();
        assert_eq!(rows[0].turns, 3);
        assert_eq!(rows[0].unreported_turns, 2);
        assert_eq!(total.unreported_turns, 2);
    }

    #[test]
    fn the_last_answer_skips_turns_without_one() {
        let mut log = SessionLog::default();
        assert_eq!(log.last_answer(), None);
        log.push(record("m", "first", (0, 0, 0)));
        log.push(record("m", "", (0, 0, 0)));
        assert_eq!(log.last_answer(), Some("first"));
        log.clear();
        assert!(log.is_empty());
    }

    #[test]
    fn markdown_quotes_prompts_and_names_the_model() {
        let mut log = SessionLog::default();
        log.push(record("claude · s", "Done.\n", (0, 0, 0)));
        log.push(record("codex · g", "", (0, 0, 0)));
        let md = log.to_markdown("/p", "2026-11-17 10:00");
        assert!(md.starts_with("# Kael session\n\n- Project: `/p`"), "{md}");
        assert!(md.contains("## 1. You\n\n> fix it\n> please\n\n### claude · s\n\nDone.\n"), "{md}");
        assert!(md.contains("### codex · g\n\n_(stopped)_"), "{md}");
    }

    #[test]
    fn a_resumed_transcript_is_the_conversation_but_costs_nothing_in_this_run() {
        use crate::domain::turn_record::{TurnRecord as Saved, INTERRUPTED_NOTE, UNDO_NOTE};
        use kael_shared::ProviderId;
        let saved = |prompt: &str, reply: &str, ok: bool| Saved { prompt: prompt.into(), provider: ProviderId::Claude, model: "sonnet".into(), reply: reply.into(), tools: vec!["Edit a.rs".into()], ok, shown: Default::default() };
        let mut log = SessionLog::resumed(&[saved("first", "the answer", true), saved("/undo", UNDO_NOTE, false), saved("second", INTERRUPTED_NOTE, false)]);
        assert_eq!(log.turns().len(), 2, "the undo note is not a turn");
        assert_eq!((log.turns()[0].status, log.turns()[0].model.as_str(), log.turns()[0].tool_calls), (TurnStatus::Answered, "claude · sonnet", 1));
        assert_eq!((log.turns()[1].status, log.turns()[1].answer.as_str()), (TurnStatus::Cancelled, ""));
        assert_eq!(log.last_answer(), Some("the answer"));
        let half = SessionLog::resumed(&[saved("first", "the answer", true), saved("second", &format!("Half of\n{INTERRUPTED_NOTE}"), false)]);
        assert_eq!((half.turns()[1].status, half.turns()[1].answer.as_str()), (TurnStatus::Cancelled, "Half of"));
        assert_eq!(half.last_answer(), Some("the answer"), "/copy takes a whole one");
        assert!(half.to_markdown("/p", "now").contains("Half of\n\n_(stopped)_"));
        let listed = "* ```sh\n  ls\n  ```\n```\nshort";
        assert!(SessionLog::resumed(&[saved("first", listed, true)]).to_markdown("/p", "now").ends_with(&format!("{listed}\n")), "a whole answer is as it was written");
        let code = SessionLog::resumed(&[saved("second", &format!("So:\n```rust\nfn a\n{INTERRUPTED_NOTE}"), false)]);
        assert!(code.to_markdown("/p", "now").contains("fn a\n```\n\n_(stopped)_"), "what follows is no code");
        let md = log.to_markdown("/p", "now");
        assert!(md.contains("> first") && md.contains("the answer") && md.contains("_(stopped)_"), "{md}");
        assert_eq!(log.totals().1.turns, 0, "resumed turns were paid for in another run");
        log.push(record("claude · opus", "new", (10, 0, 5)));
        let (rows, total) = log.totals();
        assert_eq!((rows.len(), total.turns, total.in_tokens), (1, 1, 10));
        log.clear();
        log.push(record("claude · opus", "new", (10, 0, 5)));
        assert_eq!(log.totals().1.turns, 1);
    }
}
