use super::check::judge;
use super::report::render;
use super::check::Verdict;
use super::cost;
use super::row::{Row, Spent};
use super::stats::{sign_test, wilson};
use super::task::Task;
use super::turn::{parse, Turn};

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn a_named_test_passes_only_when_libtest_says_ok() {
    let out = "running 2 tests\ntest domain::tests::a_thing ... ok\ntest other::b_thing ... FAILED\n";
    assert!(judge(out, &names(&["a_thing"])).passed);
    let failed = judge(out, &names(&["a_thing", "b_thing"]));
    assert_eq!((failed.passed, failed.why.as_str()), (false, "b_thing: FAILED"));
    assert_eq!(judge(out, &names(&["c_thing"])).why, "c_thing did not run");
    assert_eq!(judge("test x::thing_two ... ok\n", &names(&["two"])).why, "two did not run", "a name matches a whole path segment only");
}

#[test]
fn the_last_json_line_is_the_report() {
    let out = "progress\n{\"status\":\"answered\",\"exit_code\":0,\"answer\":\"x\",\"message\":\"\",\"provider\":\"claude\",\"model\":\"claude-sonnet-5-5\",\"attempts\":1,\"elapsed_ms\":1200,\"usage\":{\"input_tokens\":10,\"cached_input_tokens\":4,\"output_tokens\":2},\"files\":[]}\n";
    let report = parse(out);
    assert_eq!((report.status.as_str(), report.model.as_deref(), report.attempts), ("answered", Some("claude-sonnet-5-5"), 1));
    assert_eq!(report.usage.and_then(|u| u.cached_input_tokens), Some(4));
    assert_eq!(parse("nothing here").status, "no_report");
}

#[test]
fn intervals_and_the_sign_test_match_known_values() {
    let (lo, hi) = wilson(8, 10);
    assert!((lo - 0.490).abs() < 0.005 && (hi - 0.943).abs() < 0.005, "{lo} {hi}");
    assert_eq!(wilson(0, 0), (0.0, 1.0));
    assert!((sign_test(0, 6) - 0.03125).abs() < 1e-9);
    assert!((sign_test(1, 5) - 0.21875).abs() < 1e-9);
    assert_eq!(sign_test(0, 0), 1.0);
}

fn row(arm: &str, task: &str, passed: bool) -> Row {
    Row {
        arm: arm.into(),
        task: task.into(),
        kind: "feature".into(),
        rep: 1,
        status: "answered".into(),
        provider: Some("claude".into()),
        model: Some("m".into()),
        attempts: 1,
        elapsed_s: 60.0,
        input_tokens: Some(1000),
        cached_input_tokens: Some(400),
        output_tokens: Some(50),
        changed: true,
        passed,
        why: String::new(),
        turns: 1,
        spent: Vec::new(),
    }
}

#[test]
fn the_report_pairs_tasks_and_refuses_a_winner_on_few_of_them() {
    let rows = vec![row("sonnet", "a", true), row("auto", "a", true), row("sonnet", "b", false), row("auto", "b", true)];
    let text = render(&rows, None);
    assert!(text.contains("| sonnet | 1/2 (50%)"), "{text}");
    assert!(text.contains("both pass 1, only sonnet 0, only auto 1, neither 0. too few paired tasks"), "{text}");
    assert!(text.contains("| 0.6k |"), "fresh input leaves the cached share out: {text}");
}

const TWO_ATTEMPTS: &str = "{\"status\":\"answered\",\"provider\":\"codex\",\"model\":\"gpt-6-astra\",\"attempts\":2,\"elapsed_ms\":1000,\"usage\":{\"input_tokens\":3000,\"cached_input_tokens\":1000,\"output_tokens\":100},\"attempts_usage\":[{\"provider\":\"claude\",\"model\":\"claude-opus-5-5\",\"input_tokens\":2000,\"cached_input_tokens\":0,\"output_tokens\":50},{\"provider\":\"codex\",\"model\":\"gpt-6-astra\",\"input_tokens\":3000,\"cached_input_tokens\":1000,\"output_tokens\":100}]}";

fn task(followups: &[&str]) -> Task {
    Task { id: "t".into(), kind: "feature".into(), commit: "abc".into(), hidden: Vec::new(), checks: Vec::new(), prompt: "first".into(), followups: names(followups) }
}

fn turn(json: &str) -> Turn {
    Turn { report: parse(json), wall_ms: 0, progress: String::new() }
}

#[test]
fn a_task_sends_its_prompt_then_its_follow_ups() {
    assert_eq!(task(&["second", "third"]).messages().collect::<Vec<_>>(), vec!["first", "second", "third"]);
    assert_eq!(task(&[]).messages().count(), 1);
}

#[test]
fn a_failed_attempt_and_a_follow_up_turn_count_toward_the_run() {
    let one = "{\"status\":\"answered\",\"provider\":\"claude\",\"model\":\"claude-sonnet-5-5\",\"attempts\":1,\"elapsed_ms\":500,\"usage\":{\"input_tokens\":1000,\"cached_input_tokens\":0,\"output_tokens\":20}}";
    let row = Row::new("auto", &task(&["more"]), 1, &[turn(TWO_ATTEMPTS), turn(one)], Verdict { passed: true, why: String::new() }, true);
    assert_eq!((row.turns, row.attempts, row.spent.len()), (2, 3, 3));
    assert_eq!((row.input_tokens, row.cached_input_tokens, row.output_tokens), (Some(6000), Some(1000), Some(170)), "the failed Opus attempt is counted");
    assert_eq!(row.model.as_deref(), Some("claude-sonnet-5-5"), "the run's model is the last turn's");
    assert!(!row.missing_usage());
}

#[test]
fn a_kael_that_lists_only_the_answering_attempt_leaves_the_run_a_floor() {
    let old = "{\"status\":\"answered\",\"provider\":\"codex\",\"model\":\"gpt-6-astra\",\"attempts\":2,\"usage\":{\"input_tokens\":3000,\"cached_input_tokens\":1000,\"output_tokens\":100}}";
    let row = Row::new("auto", &task(&[]), 1, &[turn(old)], Verdict { passed: true, why: String::new() }, true);
    assert_eq!(row.spent.len(), 1);
    assert!(row.missing_usage(), "two models started, one listed");
}

#[test]
fn list_price_covers_fresh_input_and_output_and_skips_what_it_cannot_price() {
    let spent = |model: &str, input: Option<u64>| Spent { provider: "claude".into(), model: model.into(), input_tokens: input, cached_input_tokens: Some(500_000), output_tokens: Some(100_000) };
    let sonnet = cost::usd(&spent("claude-sonnet-5-5", Some(1_500_000))).unwrap();
    assert!((sonnet - 3.0).abs() < 1e-9, "1M fresh input at $2 and 0.1M output at $10: {sonnet}");
    assert_eq!(cost::usd(&spent("no-such-model", Some(1_000_000))), None);
    assert_eq!(cost::usd(&spent("claude-sonnet-5-5", None)), None, "unreported tokens are not priced as zero");
    let (total, unpriced) = cost::total(&[spent("claude-sonnet-5-5", Some(1_500_000)), spent("no-such-model", Some(1))]);
    assert!((total - 3.0).abs() < 1e-9 && unpriced == 1);
}

#[test]
fn the_report_prices_each_arm_and_splits_it_by_provider() {
    let routed = Row::new("auto", &task(&[]), 1, &[turn(TWO_ATTEMPTS)], Verdict { passed: true, why: String::new() }, true);
    let mut unreported = row("sonnet", "t", true);
    unreported.output_tokens = None;
    let text = render(&[unreported, routed], None);
    assert!(text.contains("| sonnet | 1/1 (100%)") && text.contains("| - | - | 1 | 0 |"), "a run missing its tokens is flagged: {text}");
    assert!(text.contains("| auto | claude | 1 |") && text.contains("| auto | codex | 1 |"), "both providers of the failover show: {text}");
}
