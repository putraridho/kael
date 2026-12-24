//! Usage logging for kael-gateway, as JSON lines for later analysis.
//!
//! - [`UsageTap`] watches one /v1/messages response as it streams to the client
//!   (it only reads; the client gets the bytes unchanged) and writes a request
//!   record: tokens, latency, status, tools the model called, rate-limit headers.
//! - [`Turns`] rolls requests up into one record per user turn and records how the
//!   user reacted to the previous turn (gap, rephrase, model switch), the outcome
//!   signal for judging routing later.


use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Instant;

use serde_json::{json, Map, Value};

use super::turns::{ReqEnd, Turns};

/// Cap on the text a tap keeps while parsing; usage fields are tiny, content is not.
const TAP_BUF_MAX: usize = 8 * 1024 * 1024;

/// How Anthropic starts the `content_block_delta` events that make up nearly all of
/// a stream; they carry nothing the tap records.
const DELTA_PREFIX: &[u8] = br#"{"type":"content_block_delta""#;

/// Whether an SSE `data:` payload is a content delta, judged from its first bytes so
/// the thousands of them in an answer are skipped without being parsed.
fn is_text_delta(data: &[u8]) -> bool {
    data.starts_with(DELTA_PREFIX)
}

/// One usage record per /v1/messages request. Writes a line when the response ends
/// or is dropped, so aborted requests are logged too, with `complete: false`.
pub struct UsageTap {
    path: String,
    record: Map<String, Value>,
    turns: Arc<Turns>,
    session: String,
    prompt_id: Option<String>,
    class: String,
    started: Instant,
    ttfb_ms: Option<u64>,
    sse: bool,
    encoded: Option<String>,
    status: Option<u16>,
    request_id: Option<String>,
    ratelimit: Map<String, Value>,
    /// Unparsed tail of an SSE stream, or the whole body of a JSON response (capped).
    buf: Vec<u8>,
    bytes: u64,
    usage: Map<String, Value>,
    message_id: Option<String>,
    model: Option<String>,
    stop_reason: Option<String>,
    blocks: BTreeMap<String, u32>,
    tools_called: Vec<String>,
    stopped: bool,
    /// Set by the caller when the upstream request itself failed.
    pub error: Option<Value>,
}

impl UsageTap {
    pub fn new(
        path: String,
        started: Instant,
        record: Value,
        turns: Arc<Turns>,
        session: String,
        prompt_id: Option<String>,
        class: String,
    ) -> Self {
        Self {
            path,
            record: record.as_object().cloned().unwrap_or_default(),
            turns,
            session,
            prompt_id,
            class,
            started,
            ttfb_ms: None,
            sse: false,
            encoded: None,
            status: None,
            request_id: None,
            ratelimit: Map::new(),
            buf: Vec::new(),
            bytes: 0,
            usage: Map::new(),
            message_id: None,
            model: None,
            stop_reason: None,
            blocks: BTreeMap::new(),
            tools_called: Vec::new(),
            stopped: false,
            error: None,
        }
    }

    /// Add or replace a field of the request record (e.g. after a fallback retry).
    pub fn set(&mut self, key: &str, value: Value) {
        self.record.insert(key.into(), value);
    }

    pub fn start_response(&mut self, status: u16, headers: &reqwest::header::HeaderMap) {
        let get = |n: &str| headers.get(n).and_then(|v| v.to_str().ok());
        self.status = Some(status);
        self.sse = get("content-type").is_some_and(|t| t.contains("event-stream"));
        self.encoded = get("content-encoding").filter(|e| *e != "identity").map(str::to_string);
        self.request_id = get("request-id").map(str::to_string);
        for (k, v) in headers {
            let name = k.as_str();
            if name.starts_with("anthropic-ratelimit-") || name == "retry-after" {
                if let Ok(v) = v.to_str() {
                    self.ratelimit.insert(name.to_string(), json!(v));
                }
            }
        }
        let headers = self.ratelimit.iter().filter_map(|(k, v)| Some((k.as_str(), v.as_str()?)));
        self.turns.quota.note(crate::domain::quota_headers::claude_quota(headers));
    }

    pub fn feed(&mut self, chunk: &[u8]) {
        self.ttfb_ms.get_or_insert_with(|| self.started.elapsed().as_millis() as u64);
        self.bytes += chunk.len() as u64;
        if self.encoded.is_some() {
            return; // compressed: can't be read here
        }
        if !self.sse {
            if self.buf.len() + chunk.len() <= TAP_BUF_MAX {
                self.buf.extend_from_slice(chunk);
            }
            return;
        }
        let mut buf = std::mem::take(&mut self.buf);
        let carried = !buf.is_empty();
        if carried {
            buf.extend_from_slice(chunk);
        }
        let text: &[u8] = if carried { &buf } else { chunk };
        let mut start = 0;
        while let Some(n) = text[start..].iter().position(|&b| b == b'\n') {
            let line = &text[start..start + n];
            start += n + 1;
            if let Some(data) = line.strip_prefix(b"data:") {
                let data = data.trim_ascii();
                if is_text_delta(data) {
                    continue;
                }
                if let Ok(ev) = serde_json::from_slice::<Value>(data) {
                    self.event(&ev);
                }
            }
        }
        if carried {
            buf.drain(..start);
        } else {
            buf.extend_from_slice(&chunk[start..]);
        }
        if buf.len() > TAP_BUF_MAX {
            buf.clear();
        }
        self.buf = buf;
    }

    /// Merge `usage` into the record. `message_delta` repeats and updates the counts.
    fn take_usage(&mut self, u: Option<&Value>) {
        for (k, v) in u.and_then(Value::as_object).into_iter().flatten() {
            if !v.is_null() {
                self.usage.insert(k.clone(), v.clone());
            }
        }
    }

    /// Count a content block by type; remember the names of tools the model called.
    fn take_block(&mut self, b: &Value) {
        let Some(ty) = b["type"].as_str() else { return };
        *self.blocks.entry(ty.to_string()).or_default() += 1;
        if ty.ends_with("tool_use") {
            if let Some(n) = b["name"].as_str() {
                self.tools_called.push(n.to_string());
            }
        }
    }

    fn event(&mut self, ev: &Value) {
        match ev["type"].as_str() {
            Some("message_start") => {
                let m = &ev["message"];
                self.message_id = m["id"].as_str().map(str::to_string);
                self.model = m["model"].as_str().map(str::to_string);
                self.take_usage(m.get("usage"));
            }
            Some("content_block_start") => self.take_block(&ev["content_block"]),
            Some("message_delta") => {
                self.take_usage(ev.get("usage"));
                if let Some(r) = ev["delta"]["stop_reason"].as_str() {
                    self.stop_reason = Some(r.to_string());
                }
            }
            Some("message_stop") => self.stopped = true,
            Some("error") => {
                self.error = Some(ev["error"].clone());
                self.stopped = true;
            }
            _ => {}
        }
    }
}

impl Drop for UsageTap {
    fn drop(&mut self) {
        if !self.sse && self.encoded.is_none() && !self.buf.is_empty() {
            if let Ok(v) = serde_json::from_slice::<Value>(&self.buf) {
                if v["type"] == "error" {
                    self.error = Some(v["error"].clone());
                } else {
                    self.message_id = v["id"].as_str().map(str::to_string);
                    self.model = v["model"].as_str().map(str::to_string);
                    self.stop_reason = v["stop_reason"].as_str().map(str::to_string);
                    self.take_usage(v.get("usage"));
                    for b in v["content"].as_array().into_iter().flatten() {
                        self.take_block(b);
                    }
                }
                self.stopped = true;
            }
        }
        let end_ms = self.turns.host.now_ms();
        if self.status.is_some_and(|s| s >= 400) || self.error.is_some() {
            let model = self.record.get("model").and_then(Value::as_str).unwrap_or("?");
            let msg = self.error.as_ref().and_then(|e| e["message"].as_str()).unwrap_or("");
            eprintln!("[warn] {} {model} {}: {msg}", self.class, self.status.map_or("no response".into(), |s| s.to_string()));
        }
        self.turns.finish_request(ReqEnd {
            session: &self.session,
            prompt_id: self.prompt_id.as_deref(),
            class: &self.class,
            model: self.model.as_deref().or_else(|| self.record.get("model").and_then(Value::as_str)).unwrap_or(""),
            usage: &self.usage,
            tools: &self.tools_called,
            failed: self.error.is_some() || self.status.is_none_or(|s| s >= 400),
            stop_reason: self.stop_reason.as_deref(),
            complete: self.stopped,
            end_ms,
        });
        let mut r = std::mem::take(&mut self.record);
        r.insert("status".into(), json!(self.status));
        r.insert("request_id".into(), json!(self.request_id));
        r.insert("message_id".into(), json!(self.message_id));
        r.insert("response_model".into(), json!(self.model));
        r.insert("stop_reason".into(), json!(self.stop_reason));
        r.insert("usage".into(), Value::Object(std::mem::take(&mut self.usage)));
        r.insert("blocks".into(), json!(self.blocks));
        r.insert("tools_called".into(), json!(self.tools_called));
        r.insert("ratelimit".into(), Value::Object(std::mem::take(&mut self.ratelimit)));
        r.insert("content_encoding".into(), json!(self.encoded));
        r.insert("ttfb_ms".into(), json!(self.ttfb_ms));
        r.insert("latency_ms".into(), json!(self.started.elapsed().as_millis() as u64));
        r.insert("resp_bytes".into(), json!(self.bytes));
        r.insert("complete".into(), json!(self.stopped));
        r.insert("error".into(), self.error.take().unwrap_or(Value::Null));
        self.turns.host.append_line(&self.path, &Value::Object(r).to_string());
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn tap() -> UsageTap {
        UsageTap::new("/dev/null".into(), Instant::now(), json!({}), Turns::new(None, Arc::new(kael_shared::infrastructure::system_host::SystemHost)), "s".into(), None, "main".into())
    }

    #[test]
    fn sse_lines_split_across_chunks_still_parse() {
        let mut t = tap();
        t.sse = true;
        let stream = concat!(
            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"m1\",\"model\":\"x\",\"usage\":{\"input_tokens\":5,\"output_tokens\":1}}}\n\n",
            "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"content_block\":{\"type\":\"tool_use\",\"name\":\"Read\"}}\n\n",
            "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":9}}\n\n",
            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
        );
        for chunk in stream.as_bytes().chunks(7) {
            t.feed(chunk);
        }
        assert_eq!(t.usage["input_tokens"], 5);
        assert_eq!(t.usage["output_tokens"], 9);
        assert_eq!(t.tools_called, ["Read"]);
        assert_eq!(t.stop_reason.as_deref(), Some("tool_use"));
        assert!(t.stopped);
    }

    #[test]
    fn compressed_bodies_are_marked_not_parsed() {
        let mut t = tap();
        t.encoded = Some("gzip".into());
        t.feed(b"\x1f\x8b garbage");
        assert!(t.usage.is_empty() && t.buf.is_empty());
    }

    /// A realistic Anthropic SSE answer of about `size` bytes: mostly text deltas.
    fn sse_stream(size: usize) -> String {
        let mut s = String::from("event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_01\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-sonnet-4-5\",\"content\":[],\"stop_reason\":null,\"usage\":{\"input_tokens\":1200,\"cache_creation_input_tokens\":0,\"cache_read_input_tokens\":9000,\"output_tokens\":1}}}\n\n");
        s.push_str("event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n");
        s.push_str("event: ping\ndata: {\"type\": \"ping\"}\n\n");
        let mut i = 0;
        while s.len() < size {
            s.push_str(&format!("event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"word {i} and \\\"quoted\\\" more text\"}}}}\n\n"));
            i += 1;
        }
        s.push_str("event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n");
        s.push_str("event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"t1\",\"name\":\"Read\",\"input\":{}}}\n\n");
        s.push_str("event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"path\\\": \\\"a\\\"}\"}}\n\n");
        s.push_str("event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":4321}}\n\n");
        s.push_str("event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n");
        s
    }

    /// The tap's SSE parsing before line cursors and delta skipping: every `data:` line
    /// parsed as a `Value`, each line drained into its own `Vec`.
    fn feed_before(t: &mut UsageTap, chunk: &[u8]) {
        t.buf.extend_from_slice(chunk);
        while let Some(i) = t.buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = t.buf.drain(..=i).collect();
            if let Some(data) = line.strip_prefix(b"data:") {
                if let Ok(ev) = serde_json::from_slice::<Value>(data.trim_ascii()) {
                    t.event(&ev);
                }
            }
        }
        if t.buf.len() > TAP_BUF_MAX {
            t.buf.clear();
        }
    }

    fn summary(t: &UsageTap) -> String {
        format!("{:?} {:?} {:?} {:?} {:?} {:?} {:?} {} {:?}", t.usage, t.message_id, t.model, t.stop_reason, t.blocks, t.tools_called, t.error, t.stopped, t.buf)
    }

    #[test]
    fn feed_reads_what_full_parsing_read() {
        let mut streams = vec![sse_stream(4 * 1024)];
        streams.push(format!("{}data: {{\"type\": \"content_block_delta\",\"index\":0}}\r\ndata: {{\"type\":\"error\",\"error\":{{\"type\":\"overloaded_error\",\"message\":\"busy\"}}}}\r\ndata: {{\"type\":\"message_st", sse_stream(1024)));
        for stream in &streams {
            for size in [1, 7, 64, 300, 16 * 1024] {
                let (mut before, mut after) = (tap(), tap());
                before.sse = true;
                after.sse = true;
                for chunk in stream.as_bytes().chunks(size) {
                    feed_before(&mut before, chunk);
                    after.feed(chunk);
                }
                assert_eq!(summary(&before), summary(&after), "chunk size {size}");
            }
        }
    }

    /// `cargo test --release -p kael-gateway feed_timing -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn feed_timing() {
        let stream = sse_stream(200 * 1024);
        let events: Vec<&[u8]> = stream.as_bytes().split_inclusive(|&b| b == b'\n').collect();
        let batched: Vec<&[u8]> = stream.as_bytes().chunks(16 * 1024).collect();
        for (name, chunks) in [("one event per chunk", &events), ("16 KB chunks", &batched)] {
            for (label, before) in [("before", true), ("after", false)] {
                let mut best = std::time::Duration::MAX;
                for _ in 0..50 {
                    let mut t = tap();
                    t.sse = true;
                    let start = Instant::now();
                    for chunk in chunks {
                        if before { feed_before(&mut t, chunk) } else { t.feed(chunk) }
                    }
                    best = best.min(start.elapsed());
                    assert!(t.stopped && t.tools_called == ["Read"]);
                }
                eprintln!("feed 200 KB SSE, {name}, {label}: best {best:?}");
            }
        }
    }
}
