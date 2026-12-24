use super::*;
use kael_shared::domain::acceptance::Rejection;
use kael_shared::domain::audit::Verdict;

const M: &str = "claude · claude-sonnet-5-5";

fn q(task: &str, acceptance: Acceptance, tokens: u64) -> Quality {
    Quality { task: task.into(), acceptance, spent_tokens: tokens, ..Quality::default() }
}

fn rejected() -> Acceptance {
    Acceptance::Rejected(Rejection::VerificationFailed)
}

#[test]
fn counts_by_model_and_task_and_never_calls_an_unverified_turn_accepted() {
    let mut o = Outcomes::default();
    o.add_turn("/p", M, true, &q("feature", Acceptance::Accepted, 1000));
    o.add_turn("/p", M, true, &q("feature", Acceptance::Unverified, 500));
    o.add_turn("/p", M, true, &q("docs", Acceptance::Unverified, 500));
    o.add_turn("/p", M, true, &q("feature", rejected(), 3000));
    let rows: Vec<_> = o.iter().map(|(m, t, tally)| (m.to_string(), t.to_string(), tally.accepted, tally.rejected, tally.unverified)).collect();
    assert_eq!(rows, [(M.to_string(), "docs".into(), 0, 0, 1), (M.to_string(), "feature".into(), 1, 1, 1)]);
    let t = o.iter().find(|r| r.1 == "feature").unwrap().2;
    assert_eq!(t.verified(), 2);
    assert_eq!(t.tokens_per_accepted(), Some(4000), "the failed turn's spend counts against the accepted one");
    assert!(!t.enough());
}

#[test]
fn a_turn_without_an_answer_is_never_counted_as_accepted() {
    let mut o = Outcomes::default();
    o.add_turn("/p", M, false, &q("feature", Acceptance::Accepted, 10));
    assert_eq!(o.by_model()[M].accepted, 0);
    o.add_turn("/p", "", true, &q("feature", Acceptance::Accepted, 10));
    assert_eq!(o.by_model().len(), 1);
}

#[test]
fn rework_after_a_revert_takes_the_earlier_acceptance_back_in_the_same_project_only() {
    let mut o = Outcomes::default();
    o.add_turn("/p", M, true, &q("feature", Acceptance::Accepted, 100));
    o.add_turn("/other", M, true, &q("feature", Acceptance::Accepted, 100));
    let redo = Quality { rework: Rework::AfterRevert, ..q("feature", Acceptance::Accepted, 100) };
    o.add_turn("/p", M, true, &redo);
    let t = &o.by_model()[M];
    assert_eq!((t.accepted, t.rejected, t.rework), (2, 1, 1));
}

#[test]
fn correction_feedback_is_idempotent_and_replayable_without_file_changes() {
    let first = q("explain", Acceptance::Unverified, 100);
    let correction = Quality { rework: Rework::AfterCorrection, ..q("explain", Acceptance::Unverified, 200) };
    let mut live = Outcomes::default();
    live.add_turn("/p", M, true, &first);
    live.reject_correction("/p");
    live.reject_correction("/p");
    live.add_turn("/p", "claude · opus", true, &correction);
    let mut replay = Outcomes::default();
    replay.add_turn("/p", M, true, &first);
    replay.add_turn("/p", "claude · opus", true, &correction);
    assert_eq!(snapshot(&live), snapshot(&replay));
    assert_eq!((live.by_model()[M].rejected, live.by_model()[M].unverified), (1, 0));
}

#[test]
fn routing_gets_records_only_for_known_models_and_tasks() {
    let mut o = Outcomes::default();
    for _ in 0..6 {
        o.add_turn("/p", M, true, &q("feature", Acceptance::Accepted, 100));
    }
    o.add_turn("/p", "claude · x", true, &q("not-a-task", Acceptance::Accepted, 1));
    o.add_turn("/p", "garbled", true, &q("feature", Acceptance::Accepted, 1));
    let r = o.records();
    let spec = kael_catalog::domain::model_table::find(ProviderId::Claude, "claude-sonnet-5-5").unwrap();
    let rec = r.get(spec, TaskType::Feature).unwrap();
    assert_eq!((rec.verified, rec.accepted, rec.tokens_per_accepted), (6, 6, Some(100)));
    assert!(rec.enough());
}

#[test]
fn it_reads_the_audit_entries() {
    let turn = |outcome, quality| Entry {
        ts_ms: 0,
        project: "/p".into(),
        event: Event::Turn {
            model: M.into(),
            outcome,
            measurement: kael_shared::Measurement::Reported,
            elapsed_ms: 1,
            in_tokens: 1,
            out_tokens: 1,
            prompt: String::new(),
            cached_tokens: 0,
            context_tokens: 0,
            tool_calls: 0,
            verdict: None,
            quality,
            why: None,
            surface: Default::default(),
            trial: Default::default(),
            route: None,
        },
    };
    let entries = [turn(Outcome::Answered, q("feature", Acceptance::Accepted, 5)), turn(Outcome::Failed, q("feature", Acceptance::Unverified, 5)), Entry { ts_ms: 0, project: "/p".into(), event: Event::Profile { name: "x".into() } }];
    let t = Outcomes::from_entries(&entries).by_model()[M].clone();
    assert_eq!((t.turns, t.accepted, t.unverified), (2, 1, 1));
}

#[test]
fn an_old_line_with_only_a_verdict_still_counts() {
    let line = |verdict| Entry {
        ts_ms: 0,
        project: "/p".into(),
        event: Event::Turn { model: M.into(), outcome: Outcome::Answered, measurement: kael_shared::Measurement::Reported, elapsed_ms: 1, in_tokens: 1, out_tokens: 1, prompt: String::new(), cached_tokens: 0, context_tokens: 0, tool_calls: 0, verdict, quality: Quality::default(), why: None, surface: Default::default(), trial: Default::default(), route: None },
    };
    let t = Outcomes::from_entries(&[line(Some(Verdict::Passed)), line(Some(Verdict::Failed)), line(None)]).by_model()[M].clone();
    assert_eq!((t.accepted, t.rejected, t.unverified), (1, 1, 1));
}

fn synthetic_entries(n: usize) -> Vec<Entry> {
    let models = ["claude · claude-sonnet-5-5", "claude · claude-opus-5-5", "codex · gpt-6", "gemini · gemini-3-pro", "grok · grok-5", "deepseek · deepseek-v4"];
    let tasks = ["feature", "bugfix", "docs", "security", "refactor", "", "test", "review"];
    let projects = ["/home/u/a", "/home/u/b", "/home/u/c", "/srv/project-d"];
    let acc = [Acceptance::Accepted, Acceptance::Unverified, rejected()];
    let verdicts = [None, Some(Verdict::Passed), Some(Verdict::Failed)];
    (0..n)
        .map(|i| {
            let quality = Quality { rework: if i % 17 == 0 { Rework::AfterRevert } else { Rework::None }, retries: (i % 3) as u32, ..q(tasks[i % tasks.len()], acc[i % 3], (i as u64 * 37) % 5000) };
            let event = if i % 11 == 0 {
                Event::Profile { name: "x".into() }
            } else {
                Event::Turn { model: models[(i * 7) % models.len()].into(), outcome: if i % 13 == 0 { Outcome::Failed } else { Outcome::Answered }, measurement: kael_shared::Measurement::Reported, elapsed_ms: 1, in_tokens: 1, out_tokens: 1, prompt: String::new(), cached_tokens: 0, context_tokens: 0, tool_calls: 0, verdict: verdicts[(i / 3) % 3], quality, why: None, surface: Default::default(), trial: Default::default(), route: None }
            };
            Entry { ts_ms: i as u64, project: projects[(i * 5) % projects.len()].into(), event }
        })
        .collect()
}

fn snapshot(o: &Outcomes) -> Vec<(String, String, Tally)> {
    o.iter().map(|(m, t, tally)| (m.to_string(), t.to_string(), tally.clone())).collect()
}

/// The tallies as the first version counted them: one map keyed by a fresh (model, task)
/// pair per turn and the last turn removed on an undo, kept to check the borrowed lookups.
fn reference(entries: &[Entry]) -> Vec<(String, String, Tally)> {
    let mut by: BTreeMap<(String, String), Tally> = BTreeMap::new();
    let mut last: HashMap<String, ((String, String), Acceptance, u64)> = HashMap::new();
    for e in entries {
        let Event::Turn { model, outcome, quality, verdict, .. } = &e.event else { continue };
        let mut q = quality.clone();
        if q.acceptance == Acceptance::Unverified {
            q.acceptance = match verdict {
                Some(Verdict::Passed) => Acceptance::Accepted,
                Some(Verdict::Failed) => rejected(),
                None => Acceptance::Unverified,
            };
        }
        if model.is_empty() {
            continue;
        }
        let key = (model.clone(), if q.task.is_empty() { UNKNOWN_TASK.to_string() } else { q.task.clone() });
        if q.rework == Rework::AfterRevert {
            if let Some((k, acc, tokens)) = last.remove(&e.project) {
                let t = by.get_mut(&k).unwrap();
                match acc {
                    Acceptance::Rejected(_) => {}
                    Acceptance::Accepted => {
                        t.accepted = t.accepted.saturating_sub(1);
                        t.rejected += 1;
                    }
                    Acceptance::Unverified => {
                        t.unverified = t.unverified.saturating_sub(1);
                        t.rejected += 1;
                        t.checked_tokens += tokens;
                    }
                }
            }
        }
        let acceptance = if *outcome == Outcome::Answered { q.acceptance } else { Acceptance::Unverified };
        by.entry(key.clone()).or_default().add(&q, acceptance);
        last.insert(e.project.clone(), (key, acceptance, q.spent_tokens));
    }
    by.into_iter().map(|((m, t), tally)| (m, t, tally)).collect()
}

#[test]
fn from_entries_counts_what_the_first_version_counted() {
    let entries = synthetic_entries(5000);
    let fast = Outcomes::from_entries(&entries);
    let expected = reference(&entries);
    assert_eq!(snapshot(&fast), expected);
    assert!(expected.iter().any(|r| r.2.rejected > 0 && r.2.unverified > 0 && r.2.rework > 0));
    let mut by_hand = Outcomes::default();
    for e in &entries {
        let Event::Turn { model, outcome, quality, verdict, .. } = &e.event else { continue };
        let acceptance = match (quality.acceptance, verdict) {
            (Acceptance::Unverified, Some(Verdict::Passed)) => Acceptance::Accepted,
            (Acceptance::Unverified, Some(Verdict::Failed)) => rejected(),
            (a, _) => a,
        };
        by_hand.add_turn(&e.project, model, *outcome == Outcome::Answered, &Quality { acceptance, ..quality.clone() });
    }
    assert_eq!(snapshot(&by_hand), expected);
    assert_eq!(fast.by_model(), by_hand.by_model());
}

#[test]
#[ignore]
fn time_from_entries() {
    for n in [30_000, 100_000] {
        let entries = synthetic_entries(n);
        let best = (0..15)
            .map(|_| {
                let t = std::time::Instant::now();
                std::hint::black_box(Outcomes::from_entries(std::hint::black_box(&entries)));
                t.elapsed()
            })
            .min()
            .unwrap();
        println!("from_entries {n}: {best:?}");
    }
}
