//! Timing harness: one turn over a long transcript with a busy stream (run with `--ignored`).

use super::*;
use kael_session::domain::turn_record::TurnRecord;

/// 10k streamed events: text pieces with a tool call every fifth line, then the answer.
const BUSY: &str = "awk 'BEGIN{for(i=0;i<10000;i++){ if(i%5==4) print \"TOOL:Read src/file\" i \".rs\"; else print \"TEXT:piece \" i \" of the answer, written as it goes\" } print \"FIN:final\"}'";
/// The same turn with nothing streamed: what the process alone costs.
const QUIET: &str = "printf 'FIN:final\\n'";

fn seeded(script: &'static str) -> Rig {
    let mut r = rig_with(&states_for(&[Codex]), script);
    for i in 0..500 {
        r.engine.sessions.record(TurnRecord {
            prompt: format!("request {i}: please change the error handling in module {i} so callers see the cause"),
            provider: Claude,
            model: MODEL_STRONG.into(),
            reply: format!("reply {i}: ").repeat(40),
            tools: vec![format!("Edit src/m{i}.rs"), format!("Bash cargo test m{i}")],
            ok: true,
            shown: Default::default(),
        });
    }
    r
}

async fn best_of(script: &'static str, stream: bool, n: usize) -> Duration {
    let mut best = Duration::MAX;
    for _ in 0..n {
        let mut r = seeded(script);
        r.engine.stream_text = stream;
        let t = Instant::now();
        let report = r.turn(LONG, new_task(TaskType::Feature)).await;
        best = best.min(t.elapsed());
        assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    }
    best
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn time_a_turn_over_500_messages_and_10k_events() {
    let quiet = best_of(QUIET, false, 15).await;
    let busy_held = best_of(BUSY, false, 15).await;
    let busy_streamed = best_of(BUSY, true, 15).await;
    eprintln!("turn over 500 messages: quiet {quiet:?}, 10k events held {busy_held:?}, 10k events streamed {busy_streamed:?}");
}

fn best(n: usize, mut f: impl FnMut()) -> Duration {
    (0..n).map(|_| { let t = Instant::now(); f(); t.elapsed() }).min().unwrap()
}

#[test]
#[ignore]
fn time_the_parts_of_a_turn_over_500_messages() {
    let mut r = seeded(QUIET);
    let model = catalog::models().iter().find(|m| m.provider == Codex).unwrap().id;
    let e = &mut r.engine;
    let git = " M src/a.rs\n".to_string();
    let sent = e.prompt_for(Codex, model, LONG);
    eprintln!("catch-up prompt {} chars", sent.len());
    eprintln!("prompt_for        {:?}", best(20, || { std::hint::black_box(e.prompt_for(Codex, model, LONG)); }));
    eprintln!("catch_up_for      {:?}", best(20, || { std::hint::black_box(e.sessions.catch_up_for(Codex, model, &git, super::super::CATCH_UP_TOKENS)); }));
    eprintln!("missed_transcript {:?}", best(20, || { std::hint::black_box(e.sessions.missed_transcript(Codex)); }));
    let full = e.sessions.missed_transcript(Codex).unwrap();
    eprintln!("full transcript {} chars", full.len());
    eprintln!("blank_secrets     {:?}", best(20, || { std::hint::black_box(e.guards.blank_secrets(&full)); }));
    eprintln!("text_permitted    {:?}", best(20, || { std::hint::black_box(e.guards.text_permitted(&e.dir, &full, Codex)); }));
    eprintln!("outgoing          {:?}", best(20, || { std::hint::black_box(e.guards.outgoing(&sent, Codex, model, NOW)); }));
    eprintln!("context_chars     {:?}", best(20, || { std::hint::black_box(e.sessions.context_chars()); }));
    eprintln!("recent_context    {:?}", best(20, || { std::hint::black_box(e.sessions.recent_context(3, 300)); }));
    eprintln!("sessions.clone    {:?}", best(20, || { std::hint::black_box(e.sessions.clone()); }));
}
