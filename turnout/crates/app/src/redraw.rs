//! A count of the work each redraw does, for checking that drawing stays cheap. Off unless
//! `TURNOUT_DEBUG_REDRAW` is set; then once a second it writes to stderr how many frames were
//! drawn, the time spent building the conversation, and how much answer text was read as
//! Markdown.

use std::cell::Cell;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Whether the count is on.
pub fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("TURNOUT_DEBUG_REDRAW").is_some())
}

/// The counts since the last line was written.
#[derive(Default, Clone, Copy)]
struct Window {
    frames: u64,
    build: Duration,
    slowest: Duration,
    bytes: u64,
}

thread_local! {
    static NOW: Cell<Window> = Cell::new(Window::default());
    static SINCE: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Notes one frame: how long building the conversation took, and how many bytes of answer
/// text were read as Markdown for it. Writes a line once a second.
pub fn frame(build: Duration, bytes: u64) {
    if !on() {
        return;
    }
    let mut w = NOW.get();
    w.frames += 1;
    w.build += build;
    w.slowest = w.slowest.max(build);
    w.bytes += bytes;
    let since = SINCE.get().unwrap_or_else(Instant::now);
    if since.elapsed() >= Duration::from_secs(1) {
        let per = |d: Duration| d.as_secs_f64() * 1000.0 / w.frames.max(1) as f64;
        eprintln!(
            "redraw: {} frames, build {:.2} ms avg {:.2} ms max, {} KB read as Markdown ({} B/frame)",
            w.frames,
            per(w.build),
            w.slowest.as_secs_f64() * 1000.0,
            w.bytes / 1024,
            w.bytes / w.frames.max(1),
        );
        NOW.set(Window::default());
        SINCE.set(Some(Instant::now()));
    } else {
        NOW.set(w);
        SINCE.set(Some(since));
    }
}
