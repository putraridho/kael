//! `!command`: run a shell command in the session's folder, streaming what it prints, and keep
//! a bounded tail of it. The same shell, merged output and kill-the-whole-tree stop as the
//! terminal's `!command`.

use std::io::Read;
use std::path::Path;
use std::process::Stdio;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

use kael_embed as engine;

/// Lines of output kept.
pub const KEEP_LINES: usize = 200;

/// Bytes of output kept.
pub const KEEP_BYTES: usize = 20_000;

/// How often what it printed so far is passed on, at most.
const EVERY: Duration = Duration::from_millis(100);

/// How long output still arriving after the command ended is waited for: something it started
/// may hold the pipe open for good.
const GRACE: Duration = Duration::from_millis(300);

/// What a command printed and how it ended.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ran {
    /// The kept tail of what it printed, stdout and stderr together.
    pub output: String,
    /// Whether earlier output was left out.
    pub truncated: bool,
    /// The exit code; `None` when it was killed or could not start.
    pub code: Option<i32>,
    /// Why it could not start.
    pub failed: Option<String>,
    /// The person stopped it.
    pub stopped: bool,
}

impl Ran {
    /// Whether it ran and exited with 0.
    #[must_use]
    pub fn ok(&self) -> bool {
        self.code == Some(0) && self.failed.is_none() && !self.stopped
    }
}

/// Runs `command` in `dir` with stdin closed. `on_output` gets everything kept so far, at most
/// every 100 ms; `stopped` is asked every 50 ms and, once true, kills the command with
/// everything it started.
pub fn run(
    command: &str,
    dir: &Path,
    stopped: &dyn Fn() -> bool,
    on_output: &mut dyn FnMut(&str),
) -> Ran {
    let mut shell = engine::shell_merged(command);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut shell, 0);
    let mut child = match shell
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => {
            return Ran {
                failed: Some(error.to_string()),
                ..Ran::default()
            }
        }
    };
    let (pieces, received) = channel::<Vec<u8>>();
    if let Some(mut out) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = out.read(&mut buf) {
                if n == 0 || pieces.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
    }
    let mut kept: Vec<u8> = Vec::new();
    let mut dropped = false;
    let mut shown = Instant::now() - EVERY;
    let mut changed = false;
    let mut was_stopped = false;
    let mut exited = None;
    let mut give_up: Option<Instant> = None;
    loop {
        if !was_stopped && stopped() {
            was_stopped = true;
            engine::kill_tree(child.id());
        }
        match received.recv_timeout(Duration::from_millis(50)) {
            Ok(piece) => {
                kept.extend_from_slice(&piece);
                if kept.len() > KEEP_BYTES * 2 {
                    kept.drain(..kept.len() - KEEP_BYTES);
                    dropped = true;
                }
                changed = true;
            }
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        if changed && shown.elapsed() >= EVERY {
            on_output(&tidy(&kept, &mut dropped.clone()));
            shown = Instant::now();
            changed = false;
        }
        if exited.is_none() {
            exited = child.try_wait().ok().flatten();
        }
        if exited.is_some() {
            let deadline = *give_up.get_or_insert_with(|| Instant::now() + GRACE);
            if Instant::now() >= deadline {
                break;
            }
        }
    }
    let status = exited.or_else(|| child.wait().ok());
    let output = tidy(&kept, &mut dropped);
    on_output(&output);
    Ran {
        output,
        truncated: dropped,
        code: status.and_then(|s| s.code()),
        failed: None,
        stopped: was_stopped,
    }
}

/// `bytes` as text: line ends made plain, a progress line that rewrites itself with `\r` reduced
/// to its last state, and only the last [`KEEP_LINES`] lines and [`KEEP_BYTES`] bytes. `cut`
/// is set when something was left out.
fn tidy(bytes: &[u8], cut: &mut bool) -> String {
    let text = String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    let lines: Vec<&str> = text
        .trim_end_matches('\n')
        .split('\n')
        .map(|line| line.rsplit('\r').next().unwrap_or(line))
        .collect();
    let first = lines.len().saturating_sub(KEEP_LINES);
    if first > 0 {
        *cut = true;
    }
    let mut out = lines[first..].join("\n");
    if out.len() > KEEP_BYTES {
        let mut at = out.len() - KEEP_BYTES;
        while !out.is_char_boundary(at) {
            at += 1;
        }
        out = out[at..].to_owned();
        *cut = true;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn go(command: &str) -> Ran {
        run(command, Path::new("."), &|| false, &mut |_| {})
    }

    #[cfg(unix)]
    #[test]
    fn output_and_exit_code_come_back_with_stderr_joined() {
        let ran = go("echo out; echo err >&2; exit 3");
        assert_eq!(ran.output, "out\nerr");
        assert_eq!(ran.code, Some(3));
        assert!(!ran.ok() && !ran.stopped && ran.failed.is_none());
        assert!(go("true").ok());
    }

    #[cfg(unix)]
    #[test]
    fn output_streams_while_it_runs_and_a_stop_ends_it() {
        use std::cell::Cell;
        let seen = Cell::new(false);
        let started = Instant::now();
        let ran = run(
            "echo hello; sleep 30",
            Path::new("."),
            &|| seen.get(),
            &mut |out| {
                if out.contains("hello") {
                    seen.set(true);
                }
            },
        );
        assert!(ran.stopped && !ran.ok());
        assert!(ran.output.contains("hello"));
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn only_the_last_lines_are_kept_and_a_progress_line_shows_its_last_state() {
        let many: String = (0..300).map(|n| format!("line {n}\n")).collect();
        let mut cut = false;
        let kept = tidy(many.as_bytes(), &mut cut);
        assert!(cut && kept.lines().count() == KEEP_LINES && kept.ends_with("line 299"));
        let mut cut = false;
        assert_eq!(tidy(b"10%\r50%\r100%\ndone\r\n", &mut cut), "100%\ndone");
        assert!(!cut);
    }

    #[test]
    fn a_command_that_cannot_start_says_why() {
        let ran = run("x", Path::new("/no/such/folder"), &|| false, &mut |_| {});
        assert!(ran.failed.is_some() && !ran.ok());
    }
}
