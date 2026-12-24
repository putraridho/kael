//! Timing of stream parsing over a realistic stream (`--ignored`, run with `--release`).

use super::*;

/// A turn as Claude Code streams it with `--include-partial-messages`: mostly text deltas,
/// with the occasional whole message, tool result and rate-limit event between them.
pub(super) fn realistic_stream(lines: usize) -> Vec<String> {
    let mut out = Vec::with_capacity(lines);
    for i in 0..lines {
        let line = match i % 50 {
            0 => json!({"type":"assistant","parent_tool_use_id":null,"session_id":"s","message":{"id":"m","content":[{"type":"text","text":"Here is the plan. ".repeat(20)},{"type":"tool_use","id":"t","name":"Edit","input":{"file_path":"/p/src/lib.rs","old_string":"fn a() {}\n".repeat(30),"new_string":"fn b() {}\n".repeat(30)}}]}}),
            1 => json!({"type":"user","parent_tool_use_id":null,"session_id":"s","message":{"content":[{"type":"tool_result","tool_use_id":"t","content":"line of output\n".repeat(200)}]}}),
            2 => json!({"type":"stream_event","parent_tool_use_id":"agent-1","session_id":"s","uuid":"u","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"subagent words"}}}),
            3 => json!({"type":"stream_event","parent_tool_use_id":null,"session_id":"s","uuid":"u","event":{"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"file_path\": \"/p"}}}),
            4 => json!({"type":"stream_event","parent_tool_use_id":null,"session_id":"s","uuid":"u","event":{"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":12}}}),
            5 => json!({"type":"stream_event","parent_tool_use_id":null,"session_id":"s","uuid":"u","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"a line with \"quotes\"\n and \u{e9}scapes"}}}),
            _ => json!({"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":format!("word {i} of the answer, ")}},"session_id":"03ede922-7bce-402e-b690-5271724d91f6","parent_tool_use_id":null,"uuid":"7d0e9b3c-1f7a-4a52-9a43-5b0c3e9f2d11"}),
        };
        out.push(line.to_string());
    }
    out
}

#[test]
#[ignore = "timing; run with --release -- --ignored --nocapture"]
fn time_parse_line_over_a_long_stream() {
    let lines = realistic_stream(50_000);
    let b = backend();
    let mut best = std::time::Duration::MAX;
    let mut n = 0;
    for _ in 0..7 {
        let start = std::time::Instant::now();
        n = lines.iter().map(|l| b.parse_line(l).len()).sum::<usize>();
        best = best.min(start.elapsed());
    }
    eprintln!("claude parse_line: 50k lines, {n} events, best of 7: {best:?}");
}
