//! The audit log file: where `audit.jsonl` lives, how an entry is appended and read back,
//! and the entry for a finished turn. The entry types and the text built from them are in
//! [`kael_shared::domain::audit`].

use std::path::{Path, PathBuf};

use kael_shared::domain::acceptance::Quality;
use kael_shared::domain::audit::{preview, reason, Entry, Event, Outcome, Surface};
use kael_shared::domain::route_note::RouteNote;
use kael_shared::domain::trial::TrialFacts;
use kael_shared::infrastructure::audit_wire::EntryWire;
use kael_shared::Measurement;
use kael_session::domain::session_log::TurnRecord;
use kael_session::domain::turn_status::TurnStatus;
use crate::application::turn_report::TurnReport;

/// The file inside the state folder.
pub const FILE: &str = "audit.jsonl";

/// How a turn that ended with `s` is recorded in the audit log.
fn outcome_of(s: TurnStatus) -> Outcome {
    match s {
        TurnStatus::Answered => Outcome::Answered,
        TurnStatus::NoRoute => Outcome::NoRoute,
        TurnStatus::Failed => Outcome::Failed,
        TurnStatus::Cancelled => Outcome::Cancelled,
    }
}

/// The log entry for a finished turn, with nothing recorded about its quality.
pub fn turn_entry(ts_ms: u64, project: &str, t: &TurnRecord) -> Entry {
    turn_entry_with(ts_ms, project, Surface::Tui, t, Quality::default(), "", TrialFacts::default(), None)
}

/// The log entry for a finished turn, how its work fared, and `message`: what the user was
/// told, kept as the entry's `why` when the turn failed or found no route, the trial's
/// facts about it, and why it went to its model (the report's `route`).
#[allow(clippy::too_many_arguments)]
pub fn turn_entry_with(ts_ms: u64, project: &str, surface: Surface, t: &TurnRecord, quality: Quality, message: &str, trial: TrialFacts, route: Option<RouteNote>) -> Entry {
    let failed = matches!(t.status, TurnStatus::Failed | TurnStatus::NoRoute);
    let why = (failed && !message.trim().is_empty()).then(|| reason(message));
    let usage = t.usage.unwrap_or_default();
    let measurement = t.usage.map(|usage| usage.measurement).unwrap_or(Measurement::Unavailable);
    Entry {
        ts_ms,
        project: project.to_string(),
        event: Event::Turn {
            model: t.model.clone(),
            outcome: outcome_of(t.status),
            measurement,
            elapsed_ms: t.elapsed_ms,
            in_tokens: usage.input_tokens,
            out_tokens: usage.output_tokens,
            prompt: preview(&t.prompt),
            cached_tokens: usage.cached_input_tokens,
            context_tokens: usage.context_tokens.unwrap_or(0),
            tool_calls: t.tool_calls,
            verdict: t.verdict,
            quality,
            why,
            surface,
            trial,
            route,
        },
    }
}

/// `audit.jsonl` in `state_dir`.
pub fn path_in(state_dir: &Path) -> PathBuf {
    state_dir.join(FILE)
}

/// Append a finished turn to the audit log in `state_dir`: the entry a front end that keeps no
/// session log of its own (the editor agent) writes. `prompt` is as the person typed it.
/// Records no trial facts; [`record_report_in_trial`] does.
pub fn record_report(state_dir: &Path, ts_ms: u64, project: &str, surface: Surface, prompt: &str, report: &TurnReport, elapsed_ms: u64) {
    record_report_in_trial(state_dir, ts_ms, project, surface, prompt, report, elapsed_ms, TrialFacts::default());
}

/// [`record_report`] with the trial's facts about the turn (the engine's
/// `last_trial_facts` after it ran).
#[allow(clippy::too_many_arguments)]
pub fn record_report_in_trial(state_dir: &Path, ts_ms: u64, project: &str, surface: Surface, prompt: &str, report: &TurnReport, elapsed_ms: u64, trial: TrialFacts) {
    let record = report.log_record(prompt, elapsed_ms, ts_ms);
    append(&path_in(state_dir), &turn_entry_with(ts_ms, project, surface, &record, report.quality.clone(), &report.message, trial, report.route.clone()));
}

/// Append `entry`; never fails the caller (an audit line is not worth a lost turn).
pub fn append(path: &Path, entry: &Entry) {
    if let Ok(line) = serde_json::to_string(&EntryWire::from(entry)) {
        kael_shared::infrastructure::jsonl_log::append_line(&path.to_string_lossy(), &line);
    }
}

/// Every entry in the file, oldest first; lines that are not entries are skipped.
pub fn read(path: &Path) -> Vec<Entry> {
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    kael_shared::infrastructure::jsonl_lines::parse_lines(&text, |l| serde_json::from_str::<EntryWire>(l).ok().map(Into::into))
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_backend::Usage;
    use kael_shared::domain::audit::{audit_text, history, history_text, PREVIEW_CHARS};

    fn record(prompt: &str, model: &str, status: TurnStatus) -> TurnRecord {
        TurnRecord {
            prompt: prompt.into(),
            answer: "SECRET answer text".into(),
            status,
            model: model.into(),
            route: None,
            usage: Some(Usage { input_tokens: 10, cached_input_tokens: 0, output_tokens: 4, context_tokens: None, ..Usage::default() }),
            elapsed_ms: 2500,
            ended_ms: 0,
            tool_calls: 0,
            verdict: None,
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jev-audit-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(FILE)
    }

    #[test]
    fn a_reported_turn_is_appended_with_its_surface_and_without_its_answer() {
        let dir = temp("report").parent().unwrap().to_path_buf();
        let report = TurnReport {
            skipped: Vec::new(),
            last_piece: None,
            text: "SECRET answer text".into(),
            provider: Some(kael_backend::ProviderId::Claude),
            model: Some("claude-sonnet-5-5".into()),
            attempts: 1,
            tool_calls: 2,
            status: TurnStatus::Answered,
            message: String::new(),
            requested_model: None,
            usage: None,
            attempt_usage: Vec::new(),
            changes: None,
            verification: None,
            quality: Quality::default(),
            route: Some(RouteNote { rule: "first_turn".into(), task: "bugfix".into(), confidence: Some(88), ..RouteNote::default() }),
        };
        record_report(&dir, 7, "/p", Surface::Acp, "fix the bug", &report, 1500);
        let line = std::fs::read_to_string(path_in(&dir)).unwrap();
        assert!(!line.contains("SECRET"), "{line}");
        let entries = read(&path_in(&dir));
        assert_eq!(entries.len(), 1, "{line}");
        let Event::Turn { model, surface, elapsed_ms, tool_calls, outcome, .. } = &entries[0].event else { panic!("{line}") };
        assert_eq!((model.as_str(), *surface, *elapsed_ms, *tool_calls, *outcome), ("claude · claude-sonnet-5-5", Surface::Acp, 1500, 2, Outcome::Answered));
        assert_eq!(entries[0].ts_ms, 7);
        let Event::Turn { route, .. } = &entries[0].event else { panic!() };
        assert_eq!(route, &report.route, "the route is kept beside the turn: {line}");
    }

    #[test]
    fn a_turn_line_keeps_its_route_and_quota_compactly_and_an_older_line_has_none() {
        let route = RouteNote {
            rule: "steered_off".into(),
            shaped_by: vec!["learned".into()],
            task: "unclear".into(),
            confidence: Some(64),
            quota: kael_shared::domain::route_note::quota_rows("codex", &[("five_hour", 0.91, Some(1_766_451_600))], None)
                .into_iter()
                .chain(kael_shared::domain::route_note::quota_rows("gemini", &[], Some(120_000)))
                .collect(),
        };
        let e = turn_entry_with(1, "/p", Surface::Tui, &record("x", "m", TurnStatus::Answered), Quality::default(), "", TrialFacts::default(), Some(route));
        let line = serde_json::to_string(&EntryWire::from(&e)).unwrap();
        assert!(
            line.contains(r#""route":{"rule":"steered_off","by":["learned"],"task":"unclear","confidence":0.64,"quota":[{"provider":"codex","window":"five_hour","used":91,"resets_at":1766451600},{"provider":"gemini","cooldown_s":120}]}"#),
            "{line}"
        );
        assert_eq!(Entry::from(serde_json::from_str::<EntryWire>(&line).unwrap()), e, "it reads back as written");
        assert!(audit_text(std::slice::from_ref(&e), 1).contains("· steered off"), "/audit names the rule");
        let older = serde_json::to_string(&EntryWire::from(&turn_entry(1, "/p", &record("x", "m", TurnStatus::Answered)))).unwrap();
        assert!(!older.contains("route"), "{older}");
        let Event::Turn { route, .. } = Entry::from(serde_json::from_str::<EntryWire>(&older).unwrap()).event else { panic!() };
        assert_eq!(route, None);
    }

    #[test]
    fn a_turn_that_did_not_answer_keeps_why_redacted_and_an_answered_one_does_not() {
        let message = "[error] Nothing usable for explain.\nReady providers: none. XAI_API_KEY=hunter2hunter2";
        let e = turn_entry_with(1, "/p", Surface::Tui, &record("x", "", TurnStatus::NoRoute), Quality::default(), message, TrialFacts::default(), None);
        let value = serde_json::to_value(EntryWire::from(&e)).unwrap();
        let why = value["why"].as_str().unwrap();
        assert!(why.starts_with("[error] Nothing usable for explain. Ready providers: none."), "{why}");
        assert!(!why.contains("hunter2"), "{why}");
        assert_eq!(Entry::from(serde_json::from_value::<EntryWire>(value).unwrap()), e);

        let answered = turn_entry_with(1, "/p", Surface::Tui, &record("x", "m", TurnStatus::Answered), Quality::default(), message, TrialFacts::default(), None);
        assert!(serde_json::to_value(EntryWire::from(&answered)).unwrap().get("why").is_none());
        let long = turn_entry_with(1, "/p", Surface::Tui, &record("x", "m", TurnStatus::Failed), Quality::default(), &"e".repeat(500), TrialFacts::default(), None);
        let Event::Turn { why: Some(why), .. } = long.event else { panic!() };
        assert_eq!(why.chars().count(), kael_shared::domain::audit::REASON_CHARS + 1);
    }

    #[test]
    fn a_turn_entry_keeps_a_redacted_preview_and_never_the_answer() {
        let e = turn_entry(1_000, "/p", &record("use ANTHROPIC_API_KEY=hunter2hunter2\nsecond line", "claude · s", TurnStatus::Answered));
        let line = serde_json::to_string(&EntryWire::from(&e)).unwrap();
        assert!(line.contains(r#""event":"turn""#) && line.contains("[REDACTED]"), "{line}");
        assert!(!line.contains("hunter2") && !line.contains("SECRET answer") && !line.contains("second line"), "{line}");
    }

    #[test]
    fn a_turn_entry_records_cache_context_and_tool_calls_and_old_lines_still_read() {
        let mut r = record("x", "claude · s", TurnStatus::Answered);
        r.usage = Some(Usage { input_tokens: 900, cached_input_tokens: 800, output_tokens: 5, context_tokens: Some(70_000), ..Usage::default() });
        r.tool_calls = 12;
        let line = serde_json::to_string(&EntryWire::from(&turn_entry(1, "/p", &r))).unwrap();
        assert_eq!(line, r#"{"ts_ms":1,"project":"/p","event":"turn","model":"claude · s","outcome":"answered","elapsed_ms":2500,"in_tokens":900,"out_tokens":5,"prompt":"x","cached_tokens":800,"context_tokens":70000,"tool_calls":12}"#);
        let Event::Turn { cached_tokens, context_tokens, tool_calls, .. } = Entry::from(serde_json::from_str::<EntryWire>(&line).unwrap()).event else { panic!("{line}") };
        assert_eq!((cached_tokens, context_tokens, tool_calls), (800, 70_000, 12));

        let old = r#"{"ts_ms":1,"project":"/p","event":"turn","model":"m","outcome":"answered","elapsed_ms":5,"in_tokens":1,"out_tokens":2,"prompt":"p"}"#;
        let Event::Turn { cached_tokens, context_tokens, tool_calls, measurement, .. } = Entry::from(serde_json::from_str::<EntryWire>(old).unwrap()).event else { panic!() };
        assert_eq!((cached_tokens, context_tokens, tool_calls), (0, 0, 0));
        assert_eq!(measurement, Measurement::Reported);
    }

    #[test]
    fn a_verdict_is_written_only_when_there_is_one_and_round_trips() {
        let mut r = record("x", "claude · s", TurnStatus::Answered);
        let none = serde_json::to_value(EntryWire::from(&turn_entry(1, "/p", &r))).unwrap();
        assert!(none.get("verdict").is_none(), "{none}");
        r.verdict = Some(kael_shared::domain::audit::Verdict::Failed);
        let entry = turn_entry(1, "/p", &r);
        let value = serde_json::to_value(EntryWire::from(&entry)).unwrap();
        assert_eq!(value["verdict"], "failed");
        assert_eq!(Entry::from(serde_json::from_value::<EntryWire>(value).unwrap()), entry);
    }

    #[test]
    fn unavailable_consumption_preserves_occupancy_and_round_trips_with_null_counts() {
        let mut turn = record("x", "grok · m", TurnStatus::Answered);
        turn.usage = Some(Usage { measurement: Measurement::Unavailable, context_tokens: Some(50_000), ..Usage::default() });
        let entry = turn_entry(1, "/p", &turn);
        let value = serde_json::to_value(EntryWire::from(&entry)).unwrap();
        assert_eq!(value["measurement"], "unavailable");
        assert_eq!(value["context_tokens"], 50_000);
        for field in ["in_tokens", "out_tokens", "cached_tokens"] {
            assert_eq!(value.get(field), Some(&serde_json::Value::Null), "{value}");
        }
        let back = Entry::from(serde_json::from_value::<EntryWire>(value).unwrap());
        assert_eq!(back, entry);
    }

    #[test]
    fn missing_usage_is_unknown_for_every_status_but_explicit_zero_is_reported() {
        for status in [TurnStatus::Answered, TurnStatus::NoRoute, TurnStatus::Failed, TurnStatus::Cancelled] {
            let mut turn = record("x", "", status);
            turn.usage = None;
            let entry = turn_entry(1, "/p", &turn);
            let value = serde_json::to_value(EntryWire::from(&entry)).unwrap();
            assert_eq!(value["measurement"], "unavailable");
            for field in ["in_tokens", "out_tokens", "cached_tokens"] {
                assert_eq!(value.get(field), Some(&serde_json::Value::Null), "{status:?}: {value}");
            }
            let back = Entry::from(serde_json::from_value::<EntryWire>(value).unwrap());
            assert_eq!(back, entry);
            turn.usage = Some(Usage::default());
            let value = serde_json::to_value(EntryWire::from(&turn_entry(1, "/p", &turn))).unwrap();
            assert!(value.get("measurement").is_none());
            assert_eq!(value["in_tokens"], 0);
            assert_eq!(value["out_tokens"], 0);
            assert_eq!(value["cached_tokens"], 0);
        }
    }

    #[test]
    fn legacy_numeric_zero_is_reported_unless_explicitly_marked_unavailable() {
        for measurement in [Measurement::Reported, Measurement::Unavailable] {
            let mut value = serde_json::json!({
                "ts_ms":1,"project":"/p","event":"turn","model":"m","outcome":"no_route",
                "elapsed_ms":5,"in_tokens":0,"out_tokens":0,"prompt":"p"
            });
            if measurement == Measurement::Unavailable {
                value["measurement"] = serde_json::json!("unavailable");
            }
            let entry = Entry::from(serde_json::from_value::<EntryWire>(value).unwrap());
            let Event::Turn { measurement: actual, in_tokens, out_tokens, cached_tokens, .. } = &entry.event else { panic!() };
            assert_eq!(*actual, measurement);
            assert_eq!((*in_tokens, *out_tokens, *cached_tokens), (0, 0, 0));
            let serialized = serde_json::to_value(EntryWire::from(&entry)).unwrap();
            if measurement == Measurement::Reported {
                assert!(serialized.get("measurement").is_none());
                assert_eq!(serialized["in_tokens"], 0);
            } else {
                assert_eq!(serialized["measurement"], "unavailable");
                assert!(serialized["in_tokens"].is_null());
            }
        }
    }

    #[test]
    fn a_long_prompt_is_cut_on_a_character_boundary() {
        let p = preview(&"é".repeat(300));
        assert_eq!(p.chars().count(), PREVIEW_CHARS + 1);
        assert!(p.ends_with('…'));
    }

    #[test]
    fn entries_round_trip_through_the_file_and_bad_lines_are_skipped() {
        let path = temp("roundtrip");
        let _ = std::fs::remove_file(&path);
        let a = turn_entry(1, "/p", &record("one", "m", TurnStatus::Answered));
        let b = Entry { ts_ms: 2, project: "/p".into(), event: Event::Export { path: "a.md".into() } };
        append(&path, &a);
        std::fs::write(&path, format!("{}not json\n{{\"event\":\"from_the_future\"}}\n", std::fs::read_to_string(&path).unwrap())).unwrap();
        append(&path, &b);
        assert_eq!(read(&path), vec![a, b]);
        assert!(read(&path.with_file_name("missing.jsonl")).is_empty());
    }

    #[test]
    fn history_groups_by_utc_day_newest_first() {
        let day = 86_400_000;
        let entries = vec![
            turn_entry(day, "/p", &record("a", "m1", TurnStatus::Answered)),
            turn_entry(day + 5, "/p", &record("b", "m2", TurnStatus::Failed)),
            turn_entry(2 * day, "/p", &record("c", "m1", TurnStatus::Answered)),
            Entry { ts_ms: 2 * day, project: "/p".into(), event: Event::Profile { name: "strict".into() } },
        ];
        let days = history(&entries);
        assert_eq!(days.iter().map(|d| d.day.as_str()).collect::<Vec<_>>(), ["1970-01-03", "1970-01-02"]);
        assert_eq!((days[1].turns, days[1].failed, days[1].in_tokens, days[1].out_tokens), (2, 1, 20, 8));
        assert_eq!(days[1].by_model.get("m1"), Some(&1));
        assert!(history_text(&days).contains("1970-01-02  2 turns (1 failed)"));
    }

    #[test]
    fn audit_text_shows_the_newest_and_says_when_empty() {
        assert!(audit_text(&[], 5).contains("empty"));
        let entries: Vec<Entry> = (1..=4).map(|i| turn_entry(i * 1000, "/p", &record(&format!("task {i}"), "m", TurnStatus::Answered))).collect();
        let text = audit_text(&entries, 2);
        assert!(text.contains("last 2 of 4") && text.contains("task 3") && text.contains("task 4") && !text.contains("task 2"), "{text}");
    }
}
