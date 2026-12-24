//! The request-body side of the cache-break diagnostics: fingerprint an Anthropic request
//! body for [`PrefixWatch`] and write what it finds as the usage log's `prefix` JSON.
//!
//! `cache_control` markers are ignored: the client moves them every request and they
//! are not part of the cached content.
//!
//! This runs on every proxied request (megabytes of JSON), so fingerprinting is one pass
//! over the body that borrows it: each block is hashed once and its hash feeds the
//! message's hash. Only the one block that differs is described (size and snippet).
//! Hashes only need to agree within one process.

use std::hash::{Hash, Hasher};
use std::io;

use serde_json::{json, Value};

use crate::domain::prefix_fingerprint::{Divergence, MessageFp, PrefixDiff, PrefixWatch, RequestFp};

/// Characters of text shown for a differing block.
const SNIPPET: usize = 80;

/// A fast non-cryptographic hasher (folded multiply, eight bytes a step).
#[derive(Default)]
struct FpHasher(u64);

impl FpHasher {
    const K: u64 = 0x9e37_79b9_7f4a_7c15;

    fn mix(&mut self, x: u64) {
        let m = u128::from(self.0 ^ x) * u128::from(Self::K);
        self.0 = (m as u64) ^ ((m >> 64) as u64);
    }
}

impl Hasher for FpHasher {
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for c in &mut chunks {
            self.mix(u64::from_le_bytes(c.try_into().unwrap()));
        }
        let rest = chunks.remainder();
        let mut tail = [0u8; 8];
        tail[..rest.len()].copy_from_slice(rest);
        self.mix(u64::from_le_bytes(tail) ^ ((bytes.len() as u64) << 56));
    }
    fn write_u8(&mut self, x: u8) {
        self.mix(u64::from(x));
    }
    fn write_u64(&mut self, x: u64) {
        self.mix(x);
    }
    fn write_usize(&mut self, x: usize) {
        self.mix(x as u64);
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

/// Type tags, so that values of different JSON types never hash alike.
const NULL: u8 = 0;
const BOOL: u8 = 1;
const UINT: u8 = 2;
const INT: u8 = 3;
const FLOAT: u8 = 4;
const STRING: u8 = 5;
const ARRAY: u8 = 6;
const OBJECT: u8 = 7;
/// A message's content array, hashed as the hashes of its blocks.
const BLOCKS: u8 = 8;

fn kept(o: &serde_json::Map<String, Value>) -> impl Iterator<Item = (&String, &Value)> {
    o.iter().filter(|(k, _)| k.as_str() != "cache_control")
}

fn hash_value(v: &Value, h: &mut FpHasher) {
    match v {
        Value::Null => h.write_u8(NULL),
        Value::Bool(b) => {
            h.write_u8(BOOL);
            b.hash(h);
        }
        Value::Number(n) => match (n.as_u64(), n.as_i64()) {
            (Some(u), _) => {
                h.write_u8(UINT);
                h.write_u64(u);
            }
            (None, Some(i)) => {
                h.write_u8(INT);
                h.write_u64(i as u64);
            }
            (None, None) => {
                h.write_u8(FLOAT);
                h.write_u64(n.as_f64().unwrap_or_default().to_bits());
            }
        },
        Value::String(s) => {
            h.write_u8(STRING);
            s.hash(h);
        }
        Value::Array(a) => {
            h.write_u8(ARRAY);
            h.write_usize(a.len());
            a.iter().for_each(|x| hash_value(x, h));
        }
        Value::Object(o) => {
            h.write_u8(OBJECT);
            for (k, x) in kept(o) {
                k.hash(h);
                hash_value(x, h);
            }
        }
    }
}

fn hash_of(v: Option<&Value>) -> u64 {
    let mut h = FpHasher::default();
    if let Some(v) = v {
        hash_value(v, &mut h);
    }
    h.finish()
}

/// The block a plain-string content counts as.
fn text_block(s: &str) -> Value {
    json!({ "type": "text", "text": s })
}

/// The hash of [`text_block`]`(s)` without building it: its keys in map order.
fn text_block_hash(s: &str) -> u64 {
    let mut h = FpHasher::default();
    h.write_u8(OBJECT);
    "text".hash(&mut h);
    h.write_u8(STRING);
    s.hash(&mut h);
    "type".hash(&mut h);
    h.write_u8(STRING);
    "text".hash(&mut h);
    h.finish()
}

/// A message's hash and its blocks' hashes, in one pass: a content array is hashed into
/// the message as its block hashes (a plain string counts as one text block).
fn message_fp(m: &Value) -> MessageFp {
    let Value::Object(o) = m else {
        return MessageFp { hash: hash_of(Some(m)), blocks: Vec::new() };
    };
    let mut h = FpHasher::default();
    let mut blocks = Vec::new();
    h.write_u8(OBJECT);
    for (k, x) in kept(o) {
        k.hash(&mut h);
        if k != "content" {
            hash_value(x, &mut h);
            continue;
        }
        match x {
            Value::Array(a) => blocks = a.iter().map(|b| hash_of(Some(b))).collect(),
            Value::String(s) => blocks = vec![text_block_hash(s)],
            _ => {
                hash_value(x, &mut h);
                continue;
            }
        }
        h.write_u8(BLOCKS);
        h.write_u8(x.is_string() as u8);
        h.write_usize(blocks.len());
        blocks.iter().for_each(|&b| h.write_u64(b));
    }
    MessageFp { hash: h.finish(), blocks }
}

fn fingerprint(req: &Value) -> RequestFp {
    let messages: &[Value] = req.get("messages").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    RequestFp { system: hash_of(req.get("system")), tools: hash_of(req.get("tools")), msgs: messages.iter().map(message_fp).collect() }
}

/// Counts the bytes written to it.
struct ByteCount(usize);

impl io::Write for ByteCount {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0 += buf.len();
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The length of `v`'s compact JSON, without building it.
fn json_len(v: &Value) -> usize {
    let mut n = ByteCount(0);
    serde_json::to_writer(&mut n, v).expect("counting cannot fail");
    n.0
}

fn block_json(b: &Value) -> Value {
    let kind = b.get("type").and_then(Value::as_str).unwrap_or("?");
    let text = match kind {
        "text" => b.get("text").and_then(Value::as_str),
        "thinking" => b.get("thinking").and_then(Value::as_str),
        _ => None,
    };
    json!({ "type": kind, "bytes": json_len(b), "text": text.map(|t| t.chars().take(SNIPPET).collect::<String>()) })
}

/// The block at `index` of a message's content (a plain string counts as one text block).
fn block_at(msg: &Value, index: usize) -> Option<Value> {
    match msg.get("content") {
        Some(Value::Array(a)) => a.get(index).map(block_json),
        Some(Value::String(s)) if index == 0 => Some(block_json(&text_block(s))),
        _ => None,
    }
}

fn divergence_json(d: &Divergence, messages: &[Value]) -> Value {
    let msg = &messages[d.message];
    json!({
        "role": msg.get("role").and_then(Value::as_str),
        "blocks": d.blocks,
        "prev_blocks": d.prev_blocks,
        "block_index": d.block_index,
        "block": d.block_index.and_then(|j| block_at(msg, j)),
    })
}

fn diff_json(d: &PrefixDiff, req: &Value) -> Value {
    let messages: &[Value] = req.get("messages").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    json!({
        "intact": d.intact,
        "tail_only": d.tail_only,
        "system_changed": d.system_changed,
        "tools_changed": d.tools_changed,
        "prev_messages": d.prev_messages,
        "shared_messages": d.shared_messages,
        "first_diff": d.first_diff.as_ref().map(|f| divergence_json(f, messages)),
    })
}

/// Compare `req` with the earlier request of this session and class that shares the most
/// prefix, remember it, and describe the difference. Returns `Null` for a request with no
/// comparable predecessor.
pub fn observe_request(watch: &PrefixWatch, session: &str, class: &str, req: &Value) -> Value {
    watch.observe(session, class, fingerprint(req)).map(|d| diff_json(&d, req)).unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The previous implementation: `DefaultHasher`, blocks cloned, every block measured
    /// and described up front. Kept to check the new one against it and to time both.
    mod legacy {
        use std::hash::{DefaultHasher, Hash, Hasher};

        use serde_json::{json, Value};

        use crate::domain::prefix_fingerprint::{MessageFp, PrefixWatch, RequestFp};

        fn hash_value(v: &Value, h: &mut DefaultHasher) {
            match v {
                Value::Null => 0u8.hash(h),
                Value::Bool(b) => b.hash(h),
                Value::Number(n) => n.to_string().hash(h),
                Value::String(s) => s.hash(h),
                Value::Array(a) => {
                    a.len().hash(h);
                    a.iter().for_each(|x| hash_value(x, h));
                }
                Value::Object(o) => {
                    for (k, x) in o.iter().filter(|(k, _)| k.as_str() != "cache_control") {
                        k.hash(h);
                        hash_value(x, h);
                    }
                }
            }
        }
        fn hash_of(v: Option<&Value>) -> u64 {
            let mut h = DefaultHasher::new();
            if let Some(v) = v {
                hash_value(v, &mut h);
            }
            h.finish()
        }
        fn blocks(msg: &Value) -> Vec<Value> {
            match msg.get("content") {
                Some(Value::Array(a)) => a.clone(),
                Some(Value::String(s)) => vec![json!({ "type": "text", "text": s })],
                _ => Vec::new(),
            }
        }
        /// Per block: hash and the old eager description.
        fn block_fp(b: &Value) -> (u64, Value) {
            let kind = b.get("type").and_then(Value::as_str).unwrap_or("?");
            let text = match kind {
                "text" => b.get("text").and_then(Value::as_str),
                "thinking" => b.get("thinking").and_then(Value::as_str),
                _ => None,
            };
            let text = text.map(|t| t.chars().take(super::SNIPPET).collect::<String>());
            (hash_of(Some(b)), json!({ "type": kind.to_string(), "bytes": b.to_string().len(), "text": text }))
        }
        /// Per message: its role and each block's hash and description.
        type Described = (Option<String>, Vec<(u64, Value)>);

        pub fn observe(watch: &PrefixWatch, session: &str, class: &str, req: &Value) -> Value {
            let messages: &[Value] = req.get("messages").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
            let described: Vec<Described> = messages.iter().map(|m| (m.get("role").and_then(Value::as_str).map(str::to_string), blocks(m).iter().map(block_fp).collect())).collect();
            let fp = RequestFp {
                system: hash_of(req.get("system")),
                tools: hash_of(req.get("tools")),
                msgs: messages.iter().zip(&described).map(|(m, (_, b))| MessageFp { hash: hash_of(Some(m)), blocks: b.iter().map(|(h, _)| *h).collect() }).collect(),
            };
            let Some(d) = watch.observe(session, class, fp) else { return Value::Null };
            json!({
                "intact": d.intact,
                "tail_only": d.tail_only,
                "system_changed": d.system_changed,
                "tools_changed": d.tools_changed,
                "prev_messages": d.prev_messages,
                "shared_messages": d.shared_messages,
                "first_diff": d.first_diff.as_ref().map(|f| json!({
                    "role": described[f.message].0,
                    "blocks": f.blocks,
                    "prev_blocks": f.prev_blocks,
                    "block_index": f.block_index,
                    "block": f.block_index.map(|j| described[f.message].1[j].1.clone()),
                })),
            })
        }
    }

    fn req(system: &str, msgs: Vec<Value>) -> Value {
        json!({ "system": system, "tools": [{ "name": "Bash" }], "messages": msgs })
    }
    fn user(text: &str) -> Value {
        json!({ "role": "user", "content": [{ "type": "text", "text": text }] })
    }
    fn marked(text: &str) -> Value {
        json!({ "role": "user", "content": [{ "type": "text", "text": text, "cache_control": { "type": "ephemeral" } }] })
    }

    /// The usage log's `prefix` field is what `observe_request` returns, written as `to_string`.
    #[test]
    fn golden_usage_prefix() {
        const MASKED: &str = "# masked: nothing";
        const GOLDEN: &str = golden!("gateway/usage_prefix.txt");
        let parse = |s: &str| serde_json::from_str::<Value>(s).unwrap();
        let watch = PrefixWatch::new();
        let mut out = String::new();
        let mut step = |name: &str, session: &str, class: &str, text: &str| {
            out.push_str(&format!("=== {name}\n{}\n", observe_request(&watch, session, class, &parse(text))));
        };
        step("first_has_no_predecessor", "s1", "main", r#"{"system":"sys","tools":[{"name":"Bash","description":"d"}],"messages":[{"role":"user","content":[{"type":"text","text":"a","cache_control":{"type":"ephemeral"}}]}]}"#);
        step("cache_control_moved_and_keys_reordered", "s1", "main", r#"{"messages":[{"content":[{"text":"a","type":"text"}],"role":"user"},{"role":"user","content":[{"type":"text","text":"b","cache_control":{"type":"ephemeral"}}]}],"tools":[{"description":"d","name":"Bash"}],"system":"sys"}"#);
        let long = "x".repeat(100);
        let before = format!(r#"{{"system":"sys","tools":[],"messages":[{{"role":"user","content":[{{"type":"text","text":"{long}"}}]}},{{"role":"assistant","content":[{{"type":"tool_use","id":"t","name":"Bash","input":{{}}}}]}},{{"role":"user","content":"tail"}}]}}"#);
        let after = format!(r#"{{"system":"sys","tools":[],"messages":[{{"role":"user","content":[{{"type":"text","text":"{long}!"}}]}},{{"role":"assistant","content":[{{"type":"tool_use","id":"t","name":"Bash","input":{{}}}}]}},{{"role":"user","content":"tail"}},{{"role":"user","content":"new"}}]}}"#);
        step("edited_early_message_first", "s2", "subagent", &before);
        step("edited_early_message", "s2", "subagent", &after);
        step("system_and_tools_changed", "s2", "subagent", r#"{"system":"sys2","tools":[{"name":"T"}],"messages":[]}"#);
        step("other_class_has_no_predecessor", "s2", "main", r#"{"system":"sys","messages":[]}"#);
        let actual = out;
        let (head, body) = GOLDEN.split_once('\n').unwrap();
        assert_eq!(head, MASKED);
        assert_eq!(body, actual);
    }

    /// A Claude Code-sized request: ~300 messages of text, tool_use and tool_result blocks.
    fn big_request(n: usize, edit_at: Option<usize>) -> Value {
        let msgs: Vec<Value> = (0..n)
            .map(|i| {
                let body = format!("line {i} \"quoted\" \\ tab\t ünïcödé\n").repeat(150);
                if i % 2 == 0 {
                    let text = if edit_at == Some(i) { format!("{body}!") } else { body };
                    json!({ "role": "user", "content": [
                        { "type": "tool_result", "tool_use_id": format!("toolu_{i}"), "content": [{ "type": "text", "text": text }], "is_error": false },
                        { "type": "text", "text": format!("<system-reminder>{i}</system-reminder>"), "cache_control": { "type": "ephemeral" } },
                    ] })
                } else {
                    json!({ "role": "assistant", "content": [
                        { "type": "thinking", "thinking": "hmm ".repeat(200), "signature": "sig" },
                        { "type": "text", "text": body },
                        { "type": "tool_use", "id": format!("toolu_{i}"), "name": "Bash", "input": { "command": "ls -la", "timeout": 120000, "ratio": 0.5 } },
                    ] })
                }
            })
            .collect();
        json!({ "model": "claude", "system": [{ "type": "text", "text": "sys ".repeat(5000) }], "tools": (0..30).map(|i| json!({ "name": format!("T{i}"), "input_schema": { "type": "object" } })).collect::<Vec<_>>(), "messages": msgs })
    }

    fn best_of(runs: usize, a: &Value, b: &Value, observe: impl Fn(&PrefixWatch, &Value) -> Value) -> (std::time::Duration, Value) {
        let mut best = std::time::Duration::MAX;
        let mut out = Value::Null;
        for _ in 0..runs {
            let w = PrefixWatch::new();
            observe(&w, a);
            let t = std::time::Instant::now();
            out = observe(&w, b);
            best = best.min(t.elapsed());
        }
        (best, out)
    }

    #[test]
    #[ignore]
    fn bench_observe_request() {
        let a = big_request(300, None);
        let b = big_request(302, Some(40));
        println!("request bytes: {}", b.to_string().len());
        let (old, old_out) = best_of(30, &a, &b, |w, r| legacy::observe(w, "s", "main", r));
        let (new, new_out) = best_of(30, &a, &b, |w, r| observe_request(w, "s", "main", r));
        println!("observe_request best of 30: before {old:?}, after {new:?}\n{new_out}");
        assert_eq!(old_out, new_out);
    }

    /// The same sequence of varied requests gives the same log output as the old code.
    #[test]
    fn matches_the_previous_implementation() {
        let mut texts: Vec<Value> = vec![
            json!({ "system": "s", "messages": [{ "role": "user", "content": "plain" }] }),
            json!({ "system": "s", "messages": [{ "role": "user", "content": [{ "type": "text", "text": "plain" }] }, { "role": "user", "content": "x" }] }),
            json!({ "system": "s", "messages": [{ "role": "user", "content": "plain" }, { "role": "user", "content": "y" }, { "content": 3 }] }),
            json!({ "system": "s", "messages": [{ "role": "user", "content": "plain2" }, { "role": "user", "content": "y" }, { "content": 3 }, 7] }),
            json!({ "system": "s", "messages": [{ "role": "user", "content": [{ "type": "tool_use", "input": { "n": 1, "f": 1.0, "neg": -1, "z": -0.0, "big": u64::MAX } }] }] }),
            json!({ "system": "s", "messages": [{ "role": "user", "content": [{ "type": "tool_use", "input": { "n": 1.0, "f": 1, "neg": -1, "z": 0.0, "big": u64::MAX } }] }, {}] }),
            json!({ "system": "s", "messages": [{ "role": "user", "content": [{ "type": "thinking", "thinking": "é\u{1}\"".repeat(40) }, null, true] }] }),
            json!({ "system": "s", "messages": [{ "role": "user", "content": [{ "type": "thinking", "thinking": "é\u{1}\"".repeat(41) }, null, false] }, { "role": "assistant" }] }),
            json!({ "system": "s", "messages": [{ "role": "user", "content": [] }, { "role": "assistant", "content": null }] }),
            json!({ "system": "s", "messages": [{ "role": "user", "content": [{}] }, { "role": "assistant", "content": null }, { "role": "user", "content": [[1, 2]] }] }),
            json!({ "messages": "not a list" }),
        ];
        texts.push(big_request(30, None));
        texts.push(big_request(32, Some(10)));
        texts.push(big_request(33, Some(31)));
        let (old, new) = (PrefixWatch::new(), PrefixWatch::new());
        for r in &texts {
            assert_eq!(legacy::observe(&old, "s", "c", r), observe_request(&new, "s", "c", r), "{r}");
        }
    }

    #[test]
    fn a_string_content_hashes_as_its_text_block() {
        for s in ["", "a", "a longer text with ünïcödé"] {
            assert_eq!(text_block_hash(s), hash_of(Some(&text_block(s))));
        }
    }

    #[test]
    fn first_request_has_no_predecessor() {
        let w = PrefixWatch::new();
        assert!(observe_request(&w, "s", "main", &req("sys", vec![user("a")])).is_null());
    }

    #[test]
    fn appending_messages_keeps_the_prefix_even_if_cache_control_moves() {
        let w = PrefixWatch::new();
        observe_request(&w, "s", "main", &req("sys", vec![marked("a")]));
        let d = observe_request(&w, "s", "main", &req("sys", vec![user("a"), marked("b")]));
        assert_eq!(d["intact"], true);
        assert_eq!(d["shared_messages"], 1);
    }

    #[test]
    fn an_edited_early_message_is_reported_with_its_position() {
        let w = PrefixWatch::new();
        observe_request(&w, "s", "main", &req("sys", vec![user("<system-reminder> tools: A"), user("b")]));
        let d = observe_request(&w, "s", "main", &req("sys", vec![user("<system-reminder> tools: A, B"), user("b"), user("c")]));
        assert_eq!(d["intact"], false);
        assert_eq!(d["shared_messages"], 0);
        assert_eq!(d["first_diff"]["block"]["type"], "text");
        assert!(d["first_diff"]["block"]["text"].as_str().unwrap().contains("tools: A, B"));
    }

    #[test]
    fn a_rewritten_last_message_is_a_tail_change_not_a_break() {
        let w = PrefixWatch::new();
        observe_request(&w, "s", "main", &req("sys", vec![user("a"), user("b <reminder>")]));
        let d = observe_request(&w, "s", "main", &req("sys", vec![user("a"), user("b"), user("c")]));
        assert_eq!(d["intact"], false);
        assert_eq!(d["tail_only"], true);
        let w = PrefixWatch::new();
        observe_request(&w, "s", "main", &req("sys", vec![user("a"), user("b"), user("c")]));
        let d = observe_request(&w, "s", "main", &req("sys", vec![user("a2"), user("b"), user("c"), user("d")]));
        assert_eq!(d["tail_only"], false);
    }

    #[test]
    fn system_and_tool_changes_are_flagged_separately() {
        let w = PrefixWatch::new();
        observe_request(&w, "s", "main", &req("sys", vec![user("a")]));
        let d = observe_request(&w, "s", "main", &req("sys2", vec![user("a"), user("b")]));
        assert_eq!(d["system_changed"], true);
        assert_eq!(d["tools_changed"], false);
    }

    #[test]
    fn parallel_chains_match_their_own_predecessor() {
        let w = PrefixWatch::new();
        observe_request(&w, "s", "subagent", &req("sys", vec![user("x1")]));
        observe_request(&w, "s", "subagent", &req("sys", vec![user("y1")]));
        let d = observe_request(&w, "s", "subagent", &req("sys", vec![user("x1"), user("x2")]));
        assert_eq!(d["intact"], true);
    }

    #[test]
    fn sessions_do_not_mix() {
        let w = PrefixWatch::new();
        observe_request(&w, "s1", "main", &req("sys", vec![user("a")]));
        assert!(observe_request(&w, "s2", "main", &req("sys", vec![user("a")])).is_null());
    }
}
