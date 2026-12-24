use super::*;

/// Opt-in real CLI initialization benchmark. Sends only initialize, never a session or prompt.
/// Set JEV_INIT_BENCH_PROGRAM and JEV_INIT_BENCH_AGENT (codex, agy, grok, dsh).
#[tokio::test]
#[ignore]
async fn provider_initialization() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use std::process::Stdio;
    let program = std::env::var("JEV_INIT_BENCH_PROGRAM").expect("explicit benchmark program required");
    let agent = std::env::var("JEV_INIT_BENCH_AGENT").expect("explicit benchmark agent required");
    let args: &[&str] = match agent.as_str() {
        "codex" => &["app-server"], "agy" => &["acp"],
        "grok" => &["agent", "stdio"], "dsh" => &["--profile", "acp"],
        _ => panic!("unknown benchmark agent"),
    };
    let initialize = if agent == "codex" {
        crate::infrastructure::codex::codex_cli::app_server::initialize_request()
    } else { crate::infrastructure::protocol::acp::initialize_request() };
    let mut times = Vec::new();
    for _ in 0..10 {
        let start = std::time::Instant::now();
        let mut child = tokio::process::Command::new(&program).args(args)
            .current_dir(std::env::temp_dir()).stdin(Stdio::piped()).stdout(Stdio::piped())
            .stderr(Stdio::null()).kill_on_drop(true).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(initialize.as_bytes()).await.unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let response = tokio::time::timeout(Duration::from_secs(10), async {
            while let Some(line) = lines.next_line().await.unwrap() {
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) {
                    if value["id"] == 1 { return value.get("result").is_some(); }
                }
            }
            false
        }).await;
        let elapsed = start.elapsed().as_secs_f64() * 1000.0;
        drop(stdin);
        let _ = child.kill().await;
        let _ = child.wait().await;
        assert!(matches!(response, Ok(true)), "{agent} initialization failed (no model request sent)");
        times.push(elapsed);
    }
    times.sort_by(f64::total_cmp);
    println!("{agent}: n=10 initialize latency ms min={:.1} median={:.1} max={:.1}", times[0], (times[4]+times[5])/2.0, times[9]);
}

/// Times 100k stdout lines (~20 MB) through the runner's reader, best of 5.
/// `cargo test --release -p kael-backend process::child::tests::perf -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore]
async fn reading_a_large_stdout() {
    let dir = scratch_dir("perf");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("out.txt");
    let mut body = String::with_capacity(21 << 20);
    let pad = "x".repeat(195);
    for i in 0..100_000 {
        body.push_str(&format!("TEXT:{i:06}{pad}\n"));
    }
    std::fs::write(&file, &body).unwrap();
    let script: &'static str = Box::leak(format!("cat '{}'; echo FIN:done", file.display()).into_boxed_str());
    let mut best = Duration::MAX;
    for _ in 0..5 {
        let mut n = 0usize;
        let start = std::time::Instant::now();
        let r = run_turn(&fake_cli(script), &req(), Duration::from_secs(30), &mut |_| n += 1).await;
        best = best.min(start.elapsed());
        assert_eq!(r.unwrap().text, "done");
        assert_eq!(n, 100_000);
    }
    println!("100k lines, {} bytes: best {best:?}", body.len());
    let _ = std::fs::remove_dir_all(&dir);
}
