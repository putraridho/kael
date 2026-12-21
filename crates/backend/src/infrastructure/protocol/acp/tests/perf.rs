//! Timing harness for the per-line ACP hot paths (`#[ignore]`d; run with `--release -- --ignored --nocapture`).

use std::time::{Duration, Instant};

use super::*;
use super::super::tool_row::tool_row_diff;

fn best_of(n: usize, mut f: impl FnMut()) -> Duration {
    (0..n).map(|_| { let t = Instant::now(); f(); t.elapsed() }).min().unwrap()
}

fn chunk_lines(n: usize) -> Vec<String> {
    (0..n).map(|i| update(json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":format!("word {i} with \"quotes\" and more text ")}})).to_string()).collect()
}

fn big_file(lines: usize, salt: &str) -> String {
    (0..lines).map(|i| if i % 10 == 0 { format!("    let x{i} = {salt}({i});\n") } else { format!("    line number {i} of the file\n") }).collect()
}

#[test]
#[ignore]
fn time_acp_hot_paths() {
    let lines = chunk_lines(50_000);
    let stream = |parse: &dyn Fn(&mut Acp, &str) -> Vec<Event>| best_of(5, || {
        let mut acp = Acp::default();
        setup(&mut acp, Mode::Auto, None);
        let mut n = 0;
        for l in &lines {
            n += parse(&mut acp, l).len();
        }
        assert_eq!(n, 50_000);
    });
    let by_value = stream(&|acp, l| serde_json::from_str::<Value>(l).map(|ev| acp.parse(&ev)).unwrap_or_default());
    let by_line = stream(&|acp, l| acp.parse_line(l));
    println!("50k agent_message_chunk lines: as Value {by_value:?}, borrowed {by_line:?}");

    let old = big_file(5_000, "old");
    let new = big_file(5_000, "new");
    let call = json!({"content":[{"type":"diff","path":"/w/a.rs","oldText":old,"newText":new}]});
    let diff = best_of(5, || { let d = tool_row_diff(&call).unwrap(); assert_eq!(d.1.len(), 500); });
    let scan = best_of(5, || {
        let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
        let removed: Vec<String> = old.iter().filter(|l| !new.contains(l)).map(|l| (*l).to_string()).collect();
        assert_eq!(removed.len(), 500);
    });
    println!("diff of a 5k-line file: set {diff:?}, line-by-line scan of one side {scan:?}");

    let updates: Vec<String> = std::iter::once(update(json!({"sessionUpdate":"tool_call","toolCallId":"e","title":"Edit","kind":"edit","status":"pending",
        "locations":[{"path":"/w/a.rs"}],"content":[{"type":"diff","path":"/w/a.rs","oldText":old,"newText":new}]})).to_string())
        .chain((0..200).map(|_| update(json!({"sessionUpdate":"tool_call_update","toolCallId":"e","status":"in_progress"})).to_string()))
        .chain(std::iter::once(update(json!({"sessionUpdate":"tool_call_update","toolCallId":"e","status":"completed"})).to_string()))
        .collect();
    let calls = best_of(5, || {
        let mut acp = Acp::default();
        setup(&mut acp, Mode::Auto, None);
        let mut n = 0;
        for l in &updates {
            n += acp.parse_line(l).len();
        }
        assert_eq!(n, 3);
    });
    println!("edit call + 201 updates (5k-line diff): {calls:?}");
}
