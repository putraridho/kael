//! `!command`: run it in a shell, keep a bounded tail of its output for the next message.

pub mod full_output;
pub mod view;

use std::collections::VecDeque;
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};

/// Lines of `!command` output kept for the next message.
pub const SHELL_KEEP_LINES: usize = 200;

/// Bytes of `!command` output kept for the next message.
pub const SHELL_KEEP_BYTES: usize = 20_000;

/// What a `!command` printed and how it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellRun {
    pub command: String,
    /// The retained tail of stdout and stderr, with line endings normalized.
    pub output: String,
    /// Whether earlier output was omitted.
    pub truncated: bool,
    /// The exit code; `None` when killed by a signal or it could not start.
    pub code: Option<i32>,
    /// It could not be started at all; the reason.
    pub failed: Option<String>,
    /// The person stopped it (Esc or Ctrl-C) before it finished.
    pub stopped: bool,
    /// A long output, kept whole in a file, with its digest ([`full_output`]).
    pub full: Option<full_output::FullOutput>,
    /// How long it ran.
    pub took: std::time::Duration,
}

/// Run `command` with the platform's shell (`sh -c`, `cmd /C` on Windows) in `dir`, stdin closed, stderr joined to stdout; each line
/// goes to `on_line` as it is printed, and a bounded tail comes back in the result.
pub fn run_shell(command: &str, dir: &Path, on_line: &mut dyn FnMut(&str)) -> ShellRun {
    run_shell_with(command, dir, None, &AtomicBool::new(false), on_line)
}

/// Where a long output is kept whole: the project folder, unless `JEV_DIGEST=off`.
pub fn keep_dir(project: &Path) -> Option<&Path> {
    let off = kael_shared::infrastructure::env_file::lookup("JEV_DIGEST").is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "off" | "0" | "false" | "no"));
    (!off).then_some(project)
}

/// [`run_shell`] that also keeps a long output whole under `<keep>/.jev/outputs` when `keep`
/// is given (the project folder), for the next message to point at, and that stops the
/// command, with everything it started, once `stop` is set (Esc or Ctrl-C).
pub fn run_shell_with(command: &str, dir: &Path, keep: Option<&Path>, stop: &AtomicBool, on_line: &mut dyn FnMut(&str)) -> ShellRun {
    let started = std::time::Instant::now();
    let mut shell = kael_shared::infrastructure::platform::shell_merged(command);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut shell, 0);
    let child = shell.current_dir(dir).stdin(Stdio::null()).stdout(Stdio::piped()).spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return ShellRun { command: command.to_string(), output: String::new(), truncated: false, code: None, failed: Some(e.to_string()), stopped: false, full: None, took: started.elapsed() },
    };
    let (lines, received) = std::sync::mpsc::sync_channel::<String>(SHELL_IN_FLIGHT);
    let reader = std::sync::Arc::new(ReaderState::default());
    if let Some(stdout) = child.stdout.take() {
        let state = reader.clone();
        std::thread::spawn(move || {
            let mut stdout = Watched { inner: stdout, state };
            let mut pending = Vec::new();
            while let Some(piece) = next_piece(&mut stdout, &mut pending, SHELL_KEEP_BYTES) {
                if lines.send(String::from_utf8_lossy(&piece).into_owned()).is_err() {
                    return;
                }
            }
        });
    }
    let mut output = ShellTail::default();
    let mut keeper = keep.map(full_output::Keeper::new);
    let mut unfinished = false;
    let mut take = |line: String, output: &mut ShellTail| {
        let text = line.trim_end_matches(['\n', '\r']);
        if !(unfinished && text.is_empty()) {
            on_line(text);
        }
        unfinished = !line.ends_with('\n');
        if let Some(k) = keeper.as_mut() {
            k.push(&line, command);
        }
        output.push(&line);
    };
    let mut open = true;
    let mut stopped = false;
    let mut checked = std::time::Instant::now();
    let status = loop {
        if stop.load(Ordering::SeqCst) {
            kael_shared::infrastructure::platform::kill_tree(child.id());
            stopped = true;
            let status = child.wait();
            if open {
                drain(&received, &reader, &AtomicBool::new(false), &mut |line| take(line, &mut output));
            }
            break status;
        }
        if open {
            match received.recv_timeout(SHELL_POLL) {
                Ok(line) => take(line, &mut output),
                Err(RecvTimeoutError::Disconnected) => open = false,
                Err(RecvTimeoutError::Timeout) => {}
            }
        } else {
            std::thread::sleep(SHELL_POLL);
        }
        if open && checked.elapsed() < SHELL_POLL {
            continue;
        }
        checked = std::time::Instant::now();
        match child.try_wait() {
            Ok(Some(status)) => {
                if open {
                    drain(&received, &reader, stop, &mut |line| take(line, &mut output));
                }
                break Ok(status);
            }
            Ok(None) => {}
            Err(e) => break Err(e),
        }
    };
    let truncated = output.cut;
    let output = output.into_text();
    let full = if truncated { keeper.and_then(full_output::Keeper::finish) } else { None };
    let took = started.elapsed();
    match status {
        Ok(status) => ShellRun { command: command.to_string(), output, truncated, code: if stopped { None } else { status.code() }, failed: None, stopped, full, took },
        Err(e) => ShellRun { command: command.to_string(), output, truncated, code: None, failed: Some(e.to_string()), stopped, full, took },
    }
}

/// After `sh` exited: take what is left in the pipe, to its end. A job the command left in
/// the background may hold the pipe open for good, so the reading ends too once the reader has
/// sat waiting on an empty pipe for [`SHELL_DRAIN`] (time it spends handing lines over never
/// counts, however slow the machine), or when `stop` is set.
fn drain(received: &Receiver<String>, reader: &ReaderState, stop: &AtomicBool, take: &mut dyn FnMut(String)) {
    let mut idle: Option<(u64, std::time::Instant)> = None;
    loop {
        match received.recv_timeout(SHELL_POLL) {
            Ok(line) => {
                take(line);
                idle = None;
            }
            Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let ticks = reader.ticks.load(Ordering::SeqCst);
        if ticks & 1 == 0 {
            idle = None;
            continue;
        }
        match idle {
            Some((seen, since)) if seen == ticks => {
                if since.elapsed() >= SHELL_DRAIN {
                    return;
                }
            }
            _ => idle = Some((ticks, std::time::Instant::now())),
        }
    }
}

/// What the pipe's reader is doing: `ticks` is odd while it waits inside `read`, even while it
/// works on what it read, and grows with every read.
#[derive(Default)]
struct ReaderState {
    ticks: AtomicU64,
}

/// The pipe, telling [`ReaderState`] when its reader waits.
struct Watched<R> {
    inner: R,
    state: std::sync::Arc<ReaderState>,
}

impl<R: std::io::Read> std::io::Read for Watched<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.state.ticks.fetch_add(1, Ordering::SeqCst);
        let read = self.inner.read(buf);
        self.state.ticks.fetch_add(1, Ordering::SeqCst);
        read
    }
}

/// The next line `reader` gives (with its `\n`), or, of a line longer than `cap` bytes (a
/// progress bar redrawn with `\r`, binary output), the next piece of at most `cap` bytes, cut
/// before a UTF-8 character that would not fit whole. `pending` holds what was read but not
/// yet given, so memory stays near `cap` however long a line is. `None` at the end.
fn next_piece(reader: &mut impl std::io::Read, pending: &mut Vec<u8>, cap: usize) -> Option<Vec<u8>> {
    let mut buf = [0u8; 8192];
    loop {
        if let Some(end) = pending.iter().take(cap).position(|&b| b == b'\n') {
            return Some(pending.drain(..=end).collect());
        }
        if pending.len() > cap {
            let mut cut = cap;
            while cut > 0 && pending[cut] & 0xC0 == 0x80 {
                cut -= 1;
            }
            if cut > 1 && pending[cut] == b'\n' && pending[cut - 1] == b'\r' {
                cut -= 1;
            }
            return Some(pending.drain(..if cut == 0 { cap } else { cut }).collect());
        }
        match reader.read(&mut buf) {
            Ok(0) => return (!pending.is_empty()).then(|| std::mem::take(pending)),
            Ok(n) => pending.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return (!pending.is_empty()).then(|| std::mem::take(pending)),
        }
    }
}

/// How often a running `!command` is checked for having exited.
const SHELL_POLL: std::time::Duration = std::time::Duration::from_millis(50);

/// After the command exited, how long its reader may wait on an empty pipe before a job left in
/// the background is taken to hold it open.
const SHELL_DRAIN: std::time::Duration = std::time::Duration::from_millis(200);

/// Pieces read but not yet taken: each is at most [`SHELL_KEEP_BYTES`], so memory stays bounded
/// while the reader stays ahead of a slow screen.
const SHELL_IN_FLIGHT: usize = 64;

#[derive(Default)]
struct ShellTail {
    lines: VecDeque<String>,
    bytes: usize,
    cut: bool,
    unfinished: bool,
}

impl ShellTail {
    fn push(&mut self, raw: &str) {
        let continuation = self.unfinished;
        self.unfinished = !raw.ends_with('\n');
        let line = match raw.strip_suffix('\n') {
            Some(line) => line.strip_suffix('\r').unwrap_or(line),
            None => raw,
        };
        if line.len() > SHELL_KEEP_BYTES {
            let mut start = line.len() - SHELL_KEEP_BYTES;
            while !line.is_char_boundary(start) {
                start += 1;
            }
            self.lines.clear();
            self.bytes = 0;
            self.cut = true;
            self.lines.push_back(line[start..].to_string());
            self.bytes = line.len() - start;
            return;
        }
        if continuation && !self.lines.is_empty() {
            if let Some(last) = self.lines.back_mut() {
                last.push_str(line);
                self.bytes += line.len();
            }
        } else {
            self.bytes += line.len() + usize::from(!self.lines.is_empty());
            self.lines.push_back(line.to_string());
        }
        while self.lines.len() > SHELL_KEEP_LINES {
            if let Some(first) = self.lines.pop_front() {
                self.bytes -= first.len() + 1;
                self.cut = true;
            }
        }
        while self.bytes > SHELL_KEEP_BYTES {
            let excess = self.bytes - SHELL_KEEP_BYTES;
            let Some(first) = self.lines.front_mut() else { break };
            if excess > first.len() {
                self.bytes -= first.len() + 1;
                self.lines.pop_front();
            } else {
                let mut start = excess;
                while !first.is_char_boundary(start) {
                    start += 1;
                }
                *first = first[start..].to_string();
                self.bytes -= start;
            }
            self.cut = true;
        }
    }

    fn into_text(self) -> String {
        self.lines.into_iter().collect::<Vec<_>>().join("\n")
    }
}

/// `text` cut to the last [`SHELL_KEEP_LINES`] lines and [`SHELL_KEEP_BYTES`] bytes (the
/// end of a long output is usually what matters), and whether anything was cut.
pub fn keep_tail(text: &str) -> (String, bool) {
    let lines: Vec<&str> = text.lines().collect();
    let mut cut = lines.len() > SHELL_KEEP_LINES;
    let mut kept = lines[lines.len().saturating_sub(SHELL_KEEP_LINES)..].join("\n");
    if kept.len() > SHELL_KEEP_BYTES {
        let mut start = kept.len() - SHELL_KEEP_BYTES;
        while !kept.is_char_boundary(start) {
            start += 1;
        }
        kept = kept[start..].to_string();
        cut = true;
    }
    (kept, cut)
}

/// The note the next message carries about a `!command`, so the model sees what the
/// person saw.
pub fn shell_note(run: &ShellRun) -> String {
    if let Some(why) = &run.failed {
        return format!("I tried to run `{}` in the shell, but it could not start: {why}", run.command);
    }
    let status = match run.code {
        _ if run.stopped => "I stopped it before it finished".to_string(),
        Some(0) => "it exited 0".to_string(),
        Some(code) => format!("it exited {code}"),
        None => "it was stopped by a signal".to_string(),
    };
    if let Some(full) = &run.full {
        return format!("I ran `{}` in the shell; {status}. {}\nThe end of its output:\n```\n{}\n```", run.command, full_output::digest(full), run.output.trim_end());
    }
    let cut_note = if run.truncated { " (only the end is shown)" } else { "" };
    format!("I ran `{}` in the shell; {status}. Its output{cut_note}:\n```\n{}\n```", run.command, run.output.trim_end())
}

#[cfg(test)]
mod tests;
