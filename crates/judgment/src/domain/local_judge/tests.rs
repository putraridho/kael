use super::*;

fn task(request: &str) -> TaskType {
    rules(request).task
}

#[test]
fn a_plain_question_is_light_work_and_confident() {
    for q in ["where is the retry policy configured in this repo?", "how does the cache layer expire old entries", "explain the build pipeline", "jelaskan alur build di repo ini"] {
        let j = rules(q);
        assert_eq!(j.task, TaskType::Explain, "{q}");
        assert!(j.task_confidence >= 0.7, "{q}");
    }
}

#[test]
fn a_question_that_asks_for_a_change_a_fix_or_touches_security_is_not_light() {
    assert_ne!(task("how do I add a retry to the http client"), TaskType::Explain);
    assert_ne!(task("why does the upload fail with a timeout after the second chunk is sent to the server"), TaskType::Explain);
    assert_ne!(task("where are the session tokens stored"), TaskType::Explain);
}

#[test]
fn failures_described_at_length_are_hard_debugging() {
    let long = "the worker crashes with a panic in the scheduler after about ten minutes and only on the second run of the nightly job";
    assert_eq!(task(long), TaskType::HardDebug);
    assert_eq!(task("fix the crash"), TaskType::Feature, "short: a fix, not an investigation");
}

#[test]
fn review_simple_edits_features_and_frontend_are_recognised() {
    assert_eq!(task("please review the changes in the parser module"), TaskType::Review);
    assert_eq!(task("rename the helper to parse_header"), TaskType::SimpleEdit);
    assert_eq!(task("add pagination to the orders endpoint"), TaskType::Feature);
    assert_eq!(task("add a loading state to the checkout button component"), TaskType::Frontend);
}

#[test]
fn a_short_follow_up_continues_and_anything_unrecognised_is_unclear() {
    let j = rules("yes, go ahead");
    assert_eq!(j.task, TaskType::Unclear);
    assert!(j.continues_p >= 0.99 && j.task_confidence == 0.0);
    let j = rules("the numbers on the quarterly dashboard look off compared with last month somehow");
    assert_eq!(j.task, TaskType::Unclear);
    assert!(j.task_confidence < 0.5, "no cue: never confident enough to switch");
}

/// How the rules agree with Jev on a labelled set, by route group. Run with
/// `JEV_LOCAL_JUDGE_DATA=<dir of *.jsonl> cargo test -p kael-judgment local_judge_agreement -- --ignored --nocapture`.
/// Each row needs `id`, `prompt` and Jev's `task`; only counts are printed, never a prompt.
#[test]
#[ignore = "needs a labelled data set"]
fn local_judge_agreement() {
    let Ok(dir) = std::env::var("JEV_LOCAL_JUDGE_DATA") else { return };
    let group = |t: TaskType| match t {
        TaskType::Explain | TaskType::SimpleEdit | TaskType::CurrentInfo => 0usize,
        TaskType::HardDebug | TaskType::Security | TaskType::Review => 2,
        _ => 1,
    };
    let mut seen = std::collections::HashSet::new();
    let mut grid = [[0usize; 3]; 3];
    let mut entries: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries.into_iter().filter(|p| p.extension().is_some_and(|e| e == "jsonl")) {
        for line in std::fs::read_to_string(&path).unwrap().lines().filter(|l| !l.trim().is_empty()) {
            let row: serde_json::Value = serde_json::from_str(line).unwrap();
            let (Some(id), Some(prompt), Some(jev)) = (row["id"].as_str(), row["prompt"].as_str(), row["task"].as_str()) else { continue };
            let Ok(jev) = jev.parse::<TaskType>() else { continue };
            if !seen.insert(id.to_string()) {
                continue;
            }
            let mut local = judge(prompt).task;
            if crate::domain::security::security_level(prompt) == crate::domain::security::Security::Strong {
                local = TaskType::Security;
            }
            grid[group(jev)][group(local)] += 1;
        }
    }
    let total: usize = grid.iter().flatten().sum();
    let agree: usize = (0..3).map(|i| grid[i][i]).sum();
    let to_light: usize = (0..3).map(|i| grid[i][0]).sum();
    println!("rows {total}; route group agrees with Jev {:.1}%", 100.0 * agree as f64 / total as f64);
    println!("sent to light {:.1}% of turns; of those Jev calls light {:.1}%, top {:.1}%", 100.0 * to_light as f64 / total as f64, 100.0 * grid[0][0] as f64 / to_light as f64, 100.0 * grid[2][0] as f64 / to_light as f64);
    for (i, name) in ["light", "everyday", "top"].iter().enumerate() {
        let row: usize = grid[i].iter().sum();
        println!("Jev {name:8} {row:5}: light {:5.1}% everyday {:5.1}% top {:5.1}%", 100.0 * grid[i][0] as f64 / row as f64, 100.0 * grid[i][1] as f64 / row as f64, 100.0 * grid[i][2] as f64 / row as f64);
    }
}

/// The local rules over real gateway prompts, against the Claude tier Jev picked for each.
/// Run with `JEV_LOCAL_JUDGE_PROMPTS=<gateway.jsonl> cargo test -p kael-judgment
/// local_judge_on_gateway_prompts -- --ignored --nocapture`. Prints counts only, never a prompt.
#[test]
#[ignore = "needs the user's gateway log"]
fn local_judge_on_gateway_prompts() {
    let Ok(path) = std::env::var("JEV_LOCAL_JUDGE_PROMPTS") else { return };
    let tier = |model: &str| if model.contains("haiku") { 0usize } else if model.contains("opus") || model.contains("fable") { 2 } else { 1 };
    let mut grid = [[0usize; 4]; 3];
    let mut kinds: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for line in std::fs::read_to_string(path).unwrap().lines().filter(|l| !l.trim().is_empty()) {
        let Ok(row) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        let (Some(prompt), Some(model)) = (row["prompt"].as_str(), row["model"].as_str()) else { continue };
        if prompt.trim().is_empty() {
            continue;
        }
        let j = rules(prompt);
        let kind = if j.task == TaskType::Unclear && j.continues_p >= 0.99 { "follow-up".to_string() } else { j.task.to_string() };
        *kinds.entry(kind).or_default() += 1;
        let strong = crate::domain::security::security_level(prompt) == crate::domain::security::Security::Strong;
        let col = match j.task {
            _ if strong => 3,
            TaskType::Explain | TaskType::SimpleEdit => 0,
            TaskType::HardDebug | TaskType::Review => 2,
            TaskType::Unclear if j.continues_p >= 0.99 => 1,
            _ => 1,
        };
        grid[tier(model)][col] += 1;
    }
    let total: usize = grid.iter().flatten().sum();
    println!("prompts {total}; local task types {kinds:?}");
    for (c, name) in ["light", "everyday", "top", "security"].iter().enumerate() {
        let n: usize = (0..3).map(|t| grid[t][c]).sum();
        println!("local {name:9} {:5.1}% | Jev tier haiku {:4} sonnet {:4} opus {:4}", 100.0 * n as f64 / total as f64, grid[0][c], grid[1][c], grid[2][c]);
    }
}

#[test]
fn review_round_one_cases() {
    assert_ne!(task("explain the retry loop and then update it to use backoff"), TaskType::Explain);
    assert_eq!(task("how does the build pipeline work"), TaskType::Explain);
    assert_eq!(task("where is the build configured?"), TaskType::Explain);
    let j = rules("what does the token refresh change?");
    assert!(j.edit_p < 0.5, "a noun is not an edit: {j:?}");
    let long = "add error handling to the upload endpoint so a failed chunk is retried twice and the user sees a clear message";
    assert_ne!(task(long), TaskType::HardDebug);
    assert_eq!(rules("please add pagination to the orders endpoint").task_confidence, 0.75);
    assert_eq!(rules("can you add pagination to the orders endpoint").task_confidence, 0.75);
    assert_eq!(rules("can you please add pagination to the orders endpoint").task_confidence, 0.75);
    assert_ne!(task("di halaman checkout tombolnya geser ke kanan setelah reload"), TaskType::Explain);
    assert_ne!(task("bagaimana kalau kita menambahkan cache di depan api"), TaskType::Explain);
    assert_eq!(task("the upload doesn\u{2019}t work anymore after last night's deploy of the new storage adapter and only for files larger than ten megabytes"), TaskType::HardDebug);
}

#[test]
fn the_fast_judge_decides_like_the_reference() {
    let pieces = [
        "please", "can you", "pls pls", "Let's", "tolong", "add", "fix", "and then update", "to build", "build", "update it", "Where is", "how does",
        "explain", "walk me through", "review", "sanity check", "look over", "rename", "typo", "remove unused", "the login token", "session", "crash",
        "not working", "doesn't work", "doesn\u{2019}t work", "react component", "css", "the retry policy", "x", "jelaskan", "bikin", "Ünïcode ÉÉ",
        "the build is broken", "support", "move it", "a b c d e f g h i j k l m n o p q r s t u v w x y z",
    ];
    let mut cases: Vec<String> = pieces.iter().map(|p| p.to_string()).collect();
    cases.push(String::new());
    for a in &pieces {
        for b in &pieces {
            cases.push(format!("{a} {b}"));
            cases.push(format!("{a}, {b} the thing in cards.ts"));
            cases.push(format!("please {a}! {b}?"));
        }
    }
    for case in &cases {
        assert_eq!(rules(case), reference::judge(case), "{case:?}");
    }
}
