//! Unit tests for the provider eval. Fake data in temp dirs; no network, no quota.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use serde_json::{json, Value};

use super::answers::{call_ask_within, pending_answers, run_answers, snapshot_problem};
use super::config::TASK_MAP;
use super::data::{load_graded_items, Item};
use super::grading::{blind_order, deblind, grading_prompt, parse_grades, read_grades, run_grading, GradeBase, GradeRow};
use super::helpers::{parse_spec, provider_of, read_jsonl, OrdMap};
use super::plan::{count_calls, select_sample, Calls, Plan};
use super::report::{build_report, quality_table};
use super::stats::{baseline_sonnet, beats_baseline, call_stats, score_of, self_preference, suggest_chains, tally, wilson, Counts};
use super::testutil::{write_jsonl, TempDir};

fn make_data(root: &Path) {
    let n_sec = 6;
    let mut rows: Vec<Value> = (0..n_sec)
        .map(|i| json!({"id": format!("S-{i}"), "category": "security", "prompt": format!("p{i}"), "context": "", "files": ["a.ts"], "expected": "e"}))
        .collect();
    rows.extend((0..2).map(|i| json!({"id": format!("D-{i}"), "category": "debug", "prompt": format!("d{i}"), "context": "ctx", "files": [], "expected": "e"})));
    rows.push(json!({"id": "X-0", "category": "weird", "prompt": "x", "context": "", "files": [], "expected": ""}));
    rows.push(json!({"id": "U-0", "category": "debug", "prompt": "u", "context": "", "files": [], "expected": ""}));
    write_jsonl(&root.join("runs/sample1.jsonl"), &rows);
    let ids: Vec<String> = rows.iter().map(|r| r["id"].as_str().unwrap().to_string()).filter(|i| i != "U-0").collect();
    write_jsonl(&root.join("runs/sample1.sonnet.jsonl"), &ids.iter().map(|i| json!({"id": i, "model": "sonnet", "answer": format!("sonnet {i}")})).collect::<Vec<_>>());
    write_jsonl(
        &root.join("grade/s-00.out.jsonl"),
        &ids.iter().map(|i| json!({"id": i, "verdict": if i == "S-0" { "partial" } else { "correct" }, "why": ""})).collect::<Vec<_>>(),
    );
    write_jsonl(&root.join("runs/sample9.opus.jsonl"), &[json!({"id": "S-0", "model": "opus", "answer": "opus S-0"})]);
    write_jsonl(&root.join("grade/o-00.out.jsonl"), &[json!({"id": "S-0", "verdict": "correct", "why": ""})]);
}

fn quiet(_: &str) {}

fn strs(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn graded_items() -> (TempDir, Vec<Item>) {
    let tmp = TempDir::new();
    make_data(tmp.path());
    let items = load_graded_items(tmp.path());
    (tmp, items)
}

#[test]
fn load_joins_answers_and_verdicts_and_drops_unusable_rows() {
    let (_tmp, items) = graded_items();
    let by_id: BTreeMap<&str, &Item> = items.iter().map(|i| (i.id.as_str(), i)).collect();
    assert!(!by_id.contains_key("X-0"));
    assert!(!by_id.contains_key("U-0"));
    assert_eq!(by_id["S-0"].task_type, "security");
    assert!(by_id["S-0"].miss);
    assert_eq!(by_id["S-0"].opus_verdict.as_deref(), Some("correct"));
    let names: Vec<&str> = by_id["S-0"].baselines.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(names, ["sonnet", "opus"]);
    assert!(!by_id["S-1"].miss);
    assert_eq!(by_id["D-0"].task_type, "hard_debug");
}

#[test]
fn sample_always_has_misses_and_n_per_type() {
    let (_tmp, items) = graded_items();
    let chosen = select_sample(&items, 2, None, 1);
    let sec: Vec<&Item> = chosen.iter().filter(|i| i.task_type == "security").collect();
    let mut strata: Vec<&str> = sec.iter().map(|i| i.stratum.as_deref().unwrap()).collect();
    strata.sort();
    assert_eq!(strata, ["miss", "sample", "sample"]);
    assert!(sec.iter().any(|i| i.id == "S-0"));
    assert_eq!(chosen.iter().filter(|i| i.task_type == "hard_debug").count(), 2);
}

#[test]
fn sample_is_deterministic_and_respects_types() {
    let (_tmp, items) = graded_items();
    let types = strs(&["security"]);
    let a = select_sample(&items, 2, Some(&types), 7);
    let b = select_sample(&items, 2, Some(&types), 7);
    assert_eq!(a.iter().map(|i| &i.id).collect::<Vec<_>>(), b.iter().map(|i| &i.id).collect::<Vec<_>>());
    assert!(a.iter().all(|i| i.task_type == "security"));
}

#[test]
fn task_map_targets_are_router_task_types() {
    let valid = ["security", "hard_debug", "review", "feature", "frontend", "docs", "explain", "current_info", "simple_edit", "unclear"];
    assert!(TASK_MAP.iter().all(|(_, t)| valid.contains(t)));
}

#[test]
fn count_calls_counts_answers_grading_and_cross() {
    assert_eq!(count_calls(10, 3, 4), Calls { answers: 30, grading: 10, cross_grading: 4, total: 44 });
    assert_eq!(count_calls(2, 1, 9).cross_grading, 2);
}

#[test]
fn plan_dry_run_writes_plan_and_makes_no_calls() {
    let (tmp, _) = graded_items();
    let out = tmp.path().join("out");
    let args = strs(&[
        "plan", "--providers", "codex:m1,gemini:m2", "--per-type", "1", "--data", tmp.path().to_str().unwrap(), "--out", out.to_str().unwrap(), "--cross-grader", "gemini:m2",
        "--cross-n", "3",
    ]);
    assert_eq!(super::cli::main(&args).unwrap(), 0);
    let plan: Value = serde_json::from_str(&std::fs::read_to_string(out.join("plan.json")).unwrap()).unwrap();
    assert_eq!(plan["calls"]["answers"].as_u64().unwrap(), plan["items"].as_array().unwrap().len() as u64 * 2);
    assert_eq!(plan["cross_n"], 3);
}

#[test]
fn parse_spec_accepts_known_providers_only() {
    assert_eq!(parse_spec("codex:gpt-6.1-sol").unwrap(), ("codex".to_string(), "gpt-6.1-sol".to_string()));
    for bad in ["codex", "nope:m", "codex:"] {
        assert!(parse_spec(bad).is_err());
    }
}

#[test]
fn provider_of_baseline_is_claude() {
    assert_eq!(provider_of("baseline:sonnet"), "claude");
    assert_eq!(provider_of("gemini:x"), "gemini");
}

#[test]
fn blind_order_is_reproducible_and_labelled() {
    let cands = ["codex:a", "gemini:b", "baseline:sonnet"];
    let o1 = blind_order(&cands, 1, "claude:opus", "P-1");
    let reversed: Vec<&str> = cands.iter().rev().copied().collect();
    assert_eq!(o1, blind_order(&reversed, 1, "claude:opus", "P-1"));
    assert_eq!(o1.iter().map(|(l, _)| *l).collect::<String>(), "ABC");
    let mut got: Vec<&str> = o1.iter().map(|(_, c)| c.as_str()).collect();
    got.sort();
    let mut want = cands.to_vec();
    want.sort();
    assert_eq!(got, want);
}

#[test]
fn blind_order_varies_with_seed_and_grader() {
    let cands: Vec<String> = (0..8).map(|i| format!("codex:m{i}")).collect();
    let orders: HashSet<Vec<(char, String)>> = [1, 2].iter().flat_map(|s| ["claude:opus", "codex:x"].map(|g| blind_order(&cands, *s, g, "P"))).collect();
    assert!(orders.len() > 1);
}

#[test]
fn python_random_matches_known_values() {
    use super::helpers::stable_int;
    use super::pyrandom::Random;
    assert_eq!(stable_int(&["1", "claude:opus", "P-1"]), 7540412903251583486);
    let mut shuffled: Vec<usize> = (0..8).collect();
    Random::from_int(7540412903251583486).shuffle(&mut shuffled);
    assert_eq!(shuffled, [2, 4, 7, 3, 5, 1, 6, 0]);
    let mut r = Random::from_int(42);
    let first: Vec<usize> = (0..5).map(|_| r.randbelow(100)).collect();
    assert_eq!(first, [81, 14, 3, 94, 35]);
    let mut s = Random::from_str("1:security");
    let picked = s.sample(&(0..10).collect::<Vec<_>>(), 3);
    assert_eq!(picked, [6, 8, 0]);
    let wide = Random::from_str("1:security").sample(&(0..100).collect::<Vec<_>>(), 8);
    assert_eq!(wide, [54, 68, 3, 20, 42, 12, 74, 73]);
}

#[test]
fn prompt_hides_identities() {
    let item = Item { category: "debug".into(), prompt: "why".into(), files: strs(&["f"]), expected: "e".into(), ..Item::default() };
    let answers: BTreeMap<String, String> = [("codex:secret-model".to_string(), "ans one".to_string()), ("baseline:sonnet".to_string(), "ans two".to_string())].into();
    let cands: Vec<&String> = answers.keys().collect();
    let order = blind_order(&cands, 1, "claude:opus", "P");
    let text = grading_prompt(&item, &order, &answers);
    assert!(!text.contains("secret-model"));
    assert!(!text.to_lowercase().replace("not gospel", "").contains("sonnet"));
    assert!(text.contains("=== Answer A ==="));
    assert!(text.contains("ans one"));
}

#[test]
fn deblind_maps_labels_back_and_marks_missing_unparsed() {
    let order = vec![('A', "codex:m".to_string()), ('B', "baseline:sonnet".to_string())];
    let parsed = [('A', ("wrong".to_string(), "x".to_string())), ('B', ("correct".to_string(), "y".to_string()))].into();
    let rows = deblind(&parsed, &order, &GradeBase { prompt_id: "P".into(), ..GradeBase::default() });
    let got: BTreeMap<&str, &str> = rows.iter().map(|r| (r.candidate.as_str(), r.verdict.as_str())).collect();
    assert_eq!(got, [("codex:m", "wrong"), ("baseline:sonnet", "correct")].into());
    let only_a = [('A', ("correct".to_string(), String::new()))].into();
    let rows = deblind(&only_a, &[('A', "x:y".to_string()), ('B', "z:w".to_string())], &GradeBase::default());
    assert_eq!(rows.iter().map(|r| (r.label.as_str(), r.verdict.as_str())).collect::<Vec<_>>(), [("A", "correct"), ("B", "unparsed")]);
}

fn labels(text: &str) -> HashSet<char> {
    text.chars().collect()
}

#[test]
fn parse_json_lines() {
    let text = "ok\n{\"label\":\"A\",\"verdict\":\"Correct\",\"why\":\"file.ts:3\"}\n{\"label\":\"B\",\"verdict\":\"wrong\",\"why\":\"x\"}";
    let got = parse_grades(text, &labels("AB"));
    assert_eq!(got[&'A'], ("correct".to_string(), "file.ts:3".to_string()));
    assert_eq!(got[&'B'].0, "wrong");
}

#[test]
fn parse_prose_fallback_and_label_filter() {
    let got = parse_grades("A: partial\nB - wrong\nZ: correct", &labels("AB"));
    let mut verdicts: Vec<(char, String)> = got.into_iter().map(|(k, v)| (k, v.0)).collect();
    verdicts.sort();
    assert_eq!(verdicts, [('A', "partial".to_string()), ('B', "wrong".to_string())]);
}

#[test]
fn parse_junk_and_bad_verdicts_ignored() {
    assert!(parse_grades("{\"label\":\"A\",\"verdict\":\"great\"}", &labels("A")).is_empty());
    assert!(parse_grades("", &labels("A")).is_empty());
}

fn grade(pid: &str, cand: &str, verdict: &str, grader: &str) -> GradeRow {
    GradeRow { prompt_id: pid.into(), task_type: "security".into(), candidate: cand.into(), grader: grader.into(), verdict: verdict.into(), ..GradeRow::default() }
}

#[test]
fn tally_and_score() {
    let rows = [grade("1", "codex:m", "correct", "g"), grade("2", "codex:m", "partial", "g"), grade("3", "codex:m", "wrong", "g"), grade("4", "codex:m", "unparsed", "g")];
    let counts = tally(&rows);
    let c = counts.get(&("security".to_string(), "codex:m".to_string())).unwrap();
    assert_eq!(c, &Counts { n: 3, correct: 1, partial: 1, wrong: 1 });
    assert!((score_of(c).unwrap() - 0.5).abs() < 1e-12);
}

#[test]
fn wilson_bounds() {
    let (lo, hi) = wilson(5, 10);
    assert!(0.0 < lo && lo < 0.5 && 0.5 < hi && hi < 1.0);
    assert_eq!(wilson(0, 0), (0.0, 0.0));
    assert!(wilson(10, 10).0 > 0.6);
}

#[test]
fn beats_baseline_is_paired() {
    let mut rows = Vec::new();
    for (pid, cand, base) in [("1", "correct", "wrong"), ("2", "correct", "correct"), ("3", "partial", "wrong")] {
        rows.push(grade(pid, "codex:m", cand, "claude:opus"));
        rows.push(grade(pid, "baseline:sonnet", base, "claude:opus"));
    }
    rows.push(grade("9", "codex:m", "correct", "claude:opus"));
    let wins = beats_baseline(&rows, &baseline_sonnet());
    assert_eq!(wins.len(), 1);
    assert_eq!(wins[0].0, ("security".to_string(), "codex:m".to_string()));
    assert_eq!(wins[0].1.n, 3);
    assert!((wins[0].1.delta - 0.5).abs() < 1e-12);
}

#[test]
fn no_win_when_not_better() {
    let rows = [grade("1", "codex:m", "wrong", "g"), grade("1", "baseline:sonnet", "correct", "g")];
    assert!(beats_baseline(&rows, &baseline_sonnet()).is_empty());
}

#[test]
fn self_preference_flagged_when_own_provider_favored() {
    let mut rows = Vec::new();
    for i in 0..6 {
        rows.push(grade(&i.to_string(), "baseline:sonnet", "correct", "claude:opus"));
        rows.push(grade(&i.to_string(), "baseline:sonnet", "wrong", "codex:x"));
    }
    let flags = self_preference(&rows);
    assert!(flags.iter().find(|f| f.grader == "claude:opus").unwrap().flagged);
    assert!(flags.iter().all(|f| f.grader != "codex:x"));
}

#[test]
fn self_preference_needs_enough_data() {
    let rows = [grade("1", "baseline:sonnet", "correct", "claude:opus"), grade("1", "baseline:sonnet", "wrong", "codex:x")];
    assert!(self_preference(&rows).is_empty());
}

#[test]
fn call_stats_uses_latest_row_per_key() {
    let rows = [
        json!({"prompt_id": "1", "candidate": "codex:m", "ok": false, "error_kind": "quota", "wall_ms": 5}),
        json!({"prompt_id": "1", "candidate": "codex:m", "ok": true, "wall_ms": 2000}),
        json!({"prompt_id": "2", "candidate": "codex:m", "ok": false, "error_kind": "quota", "wall_ms": 5}),
        json!({"prompt_id": "3", "candidate": "codex:m", "ok": false, "error_kind": "other", "wall_ms": 5}),
    ];
    let s = &call_stats(&rows)["codex:m"];
    assert_eq!((s.calls, s.ok, s.quota, s.errors), (3, 1, 1, 1));
    assert_eq!(s.wall_mean, Some(2.0));
}

#[test]
fn suggest_chains_orders_by_score_and_needs_n() {
    let mut counts = OrdMap::new();
    let c = |n, correct, wrong| Counts { n, correct, partial: 0, wrong };
    counts.insert(("security".to_string(), "a:x".to_string()), c(10, 9, 1));
    counts.insert(("security".to_string(), "b:y".to_string()), c(10, 5, 5));
    counts.insert(("security".to_string(), "c:z".to_string()), c(3, 3, 0));
    counts.insert(("security".to_string(), "baseline:sonnet".to_string()), c(10, 10, 0));
    let chains = suggest_chains(&counts);
    assert_eq!(chains.get(&"security".to_string()).unwrap(), &strs(&["a:x", "b:y"]));
    assert_eq!(chains.iter().count(), 1);
}

#[test]
fn small_n_is_caveated_in_report() {
    let mut counts = OrdMap::new();
    counts.insert(("security".to_string(), "a:x".to_string()), Counts { n: 3, correct: 3, partial: 0, wrong: 0 });
    assert!(quality_table(&counts).contains("low confidence"));
}

fn run_plan() -> Plan {
    let items = (0..3)
        .map(|i| Item { id: format!("P{i}"), task_type: "security".into(), category: "security".into(), prompt: "q".into(), baselines: vec![("sonnet".into(), "sonnet answer".into())], stratum: Some("sample".into()), ..Item::default() })
        .collect();
    Plan { seed: 1, providers: strs(&["codex:m", "gemini:g"]), items, ..Plan::default() }
}

#[test]
fn run_is_resumable_and_stops_provider_on_quota() {
    let tmp = TempDir::new();
    let plan = run_plan();
    let calls = std::sync::Mutex::new(Vec::<String>::new());
    let fake = |_: &str, spec: &str, _: &str, _: &str| -> Value {
        calls.lock().unwrap().push(spec.to_string());
        if spec == "gemini:g" {
            json!({"ok": false, "text": "", "error_kind": "quota", "error": "limit", "wall_ms": 1})
        } else {
            json!({"ok": true, "text": "ans", "error_kind": null, "wall_ms": 10})
        }
    };
    let count = |name: &str| calls.lock().unwrap().iter().filter(|c| *c == name).count();
    run_answers(&plan, tmp.path(), "ask", "/snap", 1, &fake, &quiet);
    assert_eq!(count("gemini:g"), 1);
    assert_eq!(count("codex:m"), 3);
    calls.lock().unwrap().clear();
    run_answers(&plan, tmp.path(), "ask", "/snap", 1, &fake, &quiet);
    assert_eq!(count("codex:m"), 0);
    assert_eq!(count("gemini:g"), 1);
    let rows = read_jsonl(&tmp.path().join("answers.jsonl"));
    assert_eq!(pending_answers(&plan, &rows).len(), 3);
}

#[test]
fn grading_end_to_end_with_fake_grader() {
    let tmp = TempDir::new();
    let plan = run_plan();
    write_jsonl(&tmp.path().join("answers.jsonl"), &[json!({"prompt_id": "P0", "candidate": "codex:m", "ok": true, "text": "codex says"})]);
    let grader = |_: &str, _: &str, _: &str, prompt: &str| -> Value {
        let sections = regex::Regex::new(r"=== Answer (\w) ===\n(.*)\n").unwrap();
        let rows: Vec<String> = sections
            .captures_iter(prompt)
            .map(|c| json!({"label": &c[1], "verdict": if c[2].contains("codex says") { "correct" } else { "wrong" }, "why": "w"}).to_string())
            .collect();
        json!({"ok": true, "text": rows.join("\n")})
    };
    let base = ["sonnet".to_string()];
    let run = || run_grading(&plan, tmp.path(), "ask", "/snap", "claude:opus", None, &base, 2, &grader, &quiet);
    assert_eq!(run(), 1);
    let rows = read_grades(&tmp.path().join("grades.jsonl"));
    let got: BTreeMap<&str, &str> = rows.iter().map(|r| (r.candidate.as_str(), r.verdict.as_str())).collect();
    assert_eq!(got, [("codex:m", "correct"), ("baseline:sonnet", "wrong")].into());
    assert_eq!(run(), 0);
}

#[test]
fn call_ask_wraps_a_fake_binary() {
    let tmp = TempDir::new();
    let fake = tmp.path().join("ask");
    crate::util::write_program(&fake, "#!/bin/sh\ncat >/dev/null\necho '{\"ok\":true,\"text\":\"hi\",\"wall_ms\":3}'\n");
    let snap = tmp.path().to_str().unwrap();
    let within = std::time::Duration::from_secs(60);
    assert_eq!(call_ask_within(fake.to_str().unwrap(), "codex:m", snap, "q", within)["text"], "hi");
    let broken = call_ask_within(tmp.path().join("missing").to_str().unwrap(), "codex:m", snap, "q", within);
    assert_eq!(broken["ok"], false);
    assert_eq!(broken["error_kind"], "other");
}

#[test]
fn snapshot_problem_reports_missing_dirs() {
    let tmp = TempDir::new();
    assert!(snapshot_problem(&tmp.path().join("nope")).unwrap().contains("does not exist"));
    assert!(snapshot_problem(tmp.path()).is_none());
}

#[test]
fn report_builds_without_grades() {
    let plan = run_plan();
    assert!(build_report(&plan, &[], &[], None).contains("No grades yet"));
}
