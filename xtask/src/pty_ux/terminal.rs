//! The pseudo-terminal: the Pty driver over the screen emulator, and the prompt helpers.

use super::fakes::{World, ANSWER};
use super::vt::Vt;
use super::{check_deadline, Fail, R};
use regex::Regex;
use std::collections::{BTreeMap, HashMap};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

/// The program under test.
pub(crate) fn bin() -> std::path::PathBuf {
    crate::util::root().join("target").join("debug").join("code")
}

/// The status line's mode word, followed by the gap before what's happening.
const MODE_WORDS: [&str; 5] = ["EDIT   ", "ASK   ", "PLAN   ", "AUTO   ", "SHELL   "];

/// The status line's keys while a turn runs: `[enter] queue` (` enter  queue` with colour), return on a Mac.
pub(crate) static QUEUE_KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:enter|return)\]? +queue").unwrap());
/// The working row's stop keycap: `[esc] stop` with colour off, ` esc  stop` with it.
pub(crate) static STOP_KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"esc\]? +stop").unwrap());
/// The working row's dot meter and clock: `●●●○○  12s`.
pub(crate) static WORKING_METER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[●○]{5}  \d+(?:m \d+)?s").unwrap());
static KNOWN_ESCAPES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?<>=]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[78]").unwrap());

/// A card or a full-screen view drops keys pressed in its first moments (`CARD_GRACE` in
/// crates/common/tui/src/app/screen_state.rs, 250 ms): a test waits this long after it is drawn.
pub(crate) const CARD_GRACE: f64 = 0.4;

/// Whether `row` opens with the status line's mode word.
pub(crate) fn starts_with_mode_word(row: &str) -> bool {
    MODE_WORDS.iter().any(|m| row.starts_with(m))
}

/// `raw` without the escape sequences the program is known to write.
pub(crate) fn strip_known_escapes(raw: &str) -> String {
    KNOWN_ESCAPES.replace_all(raw, "").into_owned()
}

/// Decode bytes as text, replacing what is not UTF-8.
pub(crate) fn text(raw: &[u8]) -> String {
    String::from_utf8_lossy(raw).into_owned()
}

/// A program running on a pseudo-terminal, its output read into an emulated screen.
pub(crate) struct Pty {
    pub raw: Vec<u8>,
    pub counts: HashMap<String, usize>,
    pub exit: Option<i32>,
    pub vt: Vt,
    pub on_chunk: Option<fn(&Vt) -> R<()>>,
    pub eof: bool,
    child: Child,
    fd: Option<OwnedFd>,
    rows: u16,
}

fn winsize(rows: u16, cols: u16) -> libc::winsize {
    libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 }
}

impl Pty {
    /// Start the program with the world's environment, 100 columns by 30 rows, in the repo.
    pub(crate) fn new(w: &World, args: &[impl AsRef<str>], name: &str) -> R<Pty> {
        Pty::start(w, args, name, None, 100, 30)
    }

    /// Start the program on a new pseudo-terminal of the given size (`env` defaults to the world's).
    pub(crate) fn start(w: &World, args: &[impl AsRef<str>], _name: &str, env: Option<BTreeMap<String, String>>, cols: u16, rows: u16) -> R<Pty> {
        let mut command = Command::new(bin());
        command.args(args.iter().map(|a| a.as_ref())).env_clear().envs(env.unwrap_or_else(|| w.env(&[]))).current_dir(&w.repo);
        Pty::open(command, cols, rows)
    }

    /// Start `command` on a new pseudo-terminal of the given size.
    fn open(mut command: Command, cols: u16, rows: u16) -> R<Pty> {
        let (mut master, mut slave) = (0, 0);
        let mut size = winsize(rows, cols);
        // SAFETY: openpty writes two file descriptors into the integers we pass and only reads the window size (Linux declares it `*const`, macOS `*mut`).
        let rc = unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut::<libc::termios>(), std::ptr::addr_of_mut!(size)) };
        if rc != 0 {
            return Err(Fail(format!("openpty failed: {}", std::io::Error::last_os_error())));
        }
        // SAFETY: both descriptors were just opened by openpty and nothing else owns them.
        let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
        for fd in [&master, &slave] {
            // SAFETY: a plain fcntl on a descriptor we own.
            unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
        }
        command.stdin(Stdio::from(slave.try_clone()?)).stdout(Stdio::from(slave.try_clone()?)).stderr(Stdio::from(slave));
        // SAFETY: the closure only calls async-signal-safe functions (setsid, ioctl) between fork and exec.
        unsafe {
            command.pre_exec(|| {
                libc::setsid();
                libc::ioctl(0, libc::TIOCSCTTY as _, 0);
                Ok(())
            });
        }
        let child = command.spawn().map_err(|e| Fail(format!("cannot start {}: {e}", command.get_program().to_string_lossy())))?;
        drop(command);
        Ok(Pty { raw: Vec::new(), counts: HashMap::new(), exit: None, vt: Vt::new(cols as usize), on_chunk: None, eof: false, child, fd: Some(master), rows })
    }

    fn raw_fd(&self) -> i32 {
        self.fd.as_ref().map(|f| f.as_raw_fd()).unwrap_or(-1)
    }

    /// Resize the window like a user dragging its edge: the kernel tells the program with SIGWINCH.
    pub(crate) fn resize(&mut self, cols: u16) {
        let size = winsize(self.rows, cols);
        // SAFETY: TIOCSWINSZ reads a winsize from the pointer we give it.
        unsafe { libc::ioctl(self.raw_fd(), libc::TIOCSWINSZ as _, &size) };
        self.vt.resize(cols as usize);
    }

    /// Read what the program wrote, waiting up to `timeout` seconds for the first bytes.
    pub(crate) fn pump(&mut self, timeout: impl Into<f64>) -> R<()> {
        check_deadline()?;
        let timeout: f64 = timeout.into();
        if self.eof {
            std::thread::sleep(Duration::from_secs_f64(timeout.min(0.05)));
            return Ok(());
        }
        let mut pfd = libc::pollfd { fd: self.raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: poll reads and writes the one pollfd we pass.
        let ready = unsafe { libc::poll(&mut pfd, 1, (timeout * 1000.0) as i32) };
        if ready > 0 {
            let mut buf = vec![0u8; 65536];
            // SAFETY: read writes at most buf.len() bytes into the buffer.
            let n = unsafe { libc::read(self.raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
            if n > 0 {
                let chunk = &buf[..n as usize];
                self.raw.extend_from_slice(chunk);
                self.vt.feed(chunk);
                if let Some(check) = self.on_chunk {
                    check(&self.vt)?;
                }
            } else {
                self.eof = true;
            }
        }
        Ok(())
    }

    /// What the emulated terminal shows, every row since the start (it never scrolls).
    pub(crate) fn visible(&self) -> String {
        self.vt.screen().join("\n")
    }

    /// Everything written, escape sequences removed: every redraw of the live area stays in it,
    /// so a needle drawn again counts again (`visible` folds redraws together).
    pub(crate) fn printed(&self) -> String {
        strip_known_escapes(&text(&self.raw))
    }

    /// What `printed` holds past byte `mark` of the raw output (a `p.raw.len()` taken earlier).
    pub(crate) fn printed_since(&self, mark: usize) -> String {
        strip_known_escapes(&text(&self.raw[mark..]))
    }

    /// Wait for `needle` to be drawn once more than the last time it matched; returns the printed text.
    pub(crate) fn expect(&mut self, needle: &str, timeout: impl Into<f64>, what: &str) -> R<String> {
        let timeout: f64 = timeout.into();
        let deadline = Instant::now() + Duration::from_secs_f64(timeout);
        loop {
            let printed = self.printed();
            let seen = printed.matches(needle).count();
            if seen > self.counts.get(needle).copied().unwrap_or(0) {
                self.counts.insert(needle.to_string(), seen);
                return Ok(printed);
            }
            if Instant::now() >= deadline || (self.eof && self.poll().is_some()) {
                return Err(Fail(format!("{what} {needle:?} within {timeout}s, got:\n{}", self.tail())));
            }
            self.pump(0.1)?;
        }
    }

    /// Count what is drawn of `needle` so far as matched: the next [`Pty::expect`] waits for a new one.
    fn pass_over(&mut self, needle: &str) {
        let drawn = self.printed().matches(needle).count();
        self.counts.insert(needle.to_string(), drawn);
    }

    /// Keep reading for `seconds`.
    pub(crate) fn settle(&mut self, seconds: impl Into<f64>) -> R<()> {
        let end = Instant::now() + Duration::from_secs_f64(seconds.into());
        while Instant::now() < end {
            self.pump(0.05)?;
        }
        Ok(())
    }

    /// The last 1500 characters of the visible screen, quoted for a failure message.
    pub(crate) fn tail(&self) -> String {
        self.tail_of(1500)
    }

    /// The last `n` characters of the visible screen, quoted for a failure message.
    pub(crate) fn tail_of(&self, n: usize) -> String {
        let visible = self.visible();
        let chars: Vec<char> = visible.chars().collect();
        let shown: String = chars[chars.len().saturating_sub(n)..].iter().collect();
        format!("    | {}", shown.replace('\n', "\n    | "))
    }

    /// The last 40 rows as the emulated terminal shows them.
    pub(crate) fn screen_tail(&self) -> String {
        let rows = self.vt.screen();
        format!("    | {}", rows[rows.len().saturating_sub(40)..].join("\n    | "))
    }

    /// Type `text` into the terminal.
    pub(crate) fn send(&mut self, text: &str) -> R<()> {
        let mut rest = text.as_bytes();
        while !rest.is_empty() {
            // SAFETY: write reads at most rest.len() bytes from the slice.
            let n = unsafe { libc::write(self.raw_fd(), rest.as_ptr().cast(), rest.len()) };
            if n < 0 {
                return Err(Fail(format!("cannot write to the terminal: {}", std::io::Error::last_os_error())));
            }
            rest = &rest[n as usize..];
        }
        Ok(())
    }

    /// The exit code once the program has ended (a negative number for a signal), else `None`.
    pub(crate) fn poll(&mut self) -> Option<i32> {
        if self.exit.is_none() {
            if let Ok(Some(status)) = self.child.try_wait() {
                self.exit = Some(status.code().unwrap_or_else(|| -status.signal().unwrap_or(0)));
            }
        }
        self.exit
    }

    /// Wait up to `timeout` seconds for the program to end; returns its exit code.
    pub(crate) fn wait_exit(&mut self, timeout: impl Into<f64>) -> R<i32> {
        let timeout: f64 = timeout.into();
        let deadline = Instant::now() + Duration::from_secs_f64(timeout);
        while Instant::now() < deadline {
            self.pump(0.05)?;
            if let Some(code) = self.poll() {
                self.settle(0.1)?;
                return Ok(code);
            }
        }
        Err(Fail(format!("the process did not exit within {timeout}s, output:\n{}", self.tail())))
    }

    /// End the program at once, as a closed window or a crash does.
    pub(crate) fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// The program has not ended.
    pub(crate) fn still_running(&mut self) -> bool {
        self.poll().is_none()
    }

    /// The terminal's local mode flags as the program left them (read off the pty master).
    pub(crate) fn local_flags(&self) -> libc::tcflag_t {
        // SAFETY: tcgetattr fills the termios we pass; zeroed is a valid starting value.
        unsafe {
            let mut t: libc::termios = std::mem::zeroed();
            libc::tcgetattr(self.raw_fd(), &mut t);
            t.c_lflag
        }
    }
}

impl Drop for Pty {
    /// Close our end first: a killed process whose terminal output nobody reads can be held up
    /// draining it (macOS), and the wait would never end.
    fn drop(&mut self) {
        let running = self.poll().is_none();
        if running {
            let _ = self.child.kill();
        }
        self.fd = None;
        if running {
            let _ = self.child.wait();
        }
    }
}

/// Pump the terminal until `pred` holds or `timeout` passes; returns whether it held. For a
/// check that something shows: it passes as soon as the redraw lands, never on a guess of how
/// long the redraw takes.
pub(crate) fn wait_until(p: &mut Pty, mut pred: impl FnMut(&Pty) -> bool, timeout: impl Into<f64>) -> R<bool> {
    let deadline = Instant::now() + Duration::from_secs_f64(timeout.into());
    while !pred(p) {
        if Instant::now() > deadline {
            return Ok(false);
        }
        p.pump(0.05)?;
    }
    Ok(true)
}

/// The last non-blank row on screen: the status line under the input (mode word, what is
/// happening, key hints), or a card's keys while a card is up.
pub(crate) fn footer(p: &Pty) -> String {
    p.vt.screen().into_iter().rfind(|r| !r.trim().is_empty()).unwrap_or_default()
}

/// The input is up and no turn runs: the status line opens with the mode word, and neither the
/// working row's stop key nor the keys of a running turn are there.
pub(crate) fn idle_now(p: &Pty) -> bool {
    let rows: Vec<String> = p.vt.screen().into_iter().filter(|r| !r.trim().is_empty()).collect();
    let rows = &rows[rows.len().saturating_sub(12)..];
    let boxed = rows.iter().any(|r| starts_with_mode_word(r));
    let busy = rows.iter().any(|r| r.contains("esc to stop") || STOP_KEY.is_match(r)) || QUEUE_KEY.is_match(&footer(p));
    boxed && !busy
}

/// Wait for the input box to be back after something happened: new output arrived since this
/// was called (or since the last prompt), no turn is running, and the screen has been quiet for
/// a moment (a turn starts within milliseconds of Enter, so a quiet idle screen is a finished one).
pub(crate) fn wait_prompt(p: &mut Pty, timeout: impl Into<f64>, what: &str) -> R<String> {
    let timeout: f64 = timeout.into();
    let deadline = Instant::now() + Duration::from_secs_f64(timeout);
    let seen = p.counts.get("<prompt>").copied().unwrap_or(0);
    let mut quiet_since = Instant::now();
    let mut size = p.raw.len();
    loop {
        p.pump(0.05)?;
        if p.raw.len() != size {
            quiet_since = Instant::now();
            size = p.raw.len();
        }
        if size > seen && idle_now(p) && quiet_since.elapsed().as_secs_f64() >= 0.3 {
            p.counts.insert("<prompt>".into(), size);
            return Ok(p.visible());
        }
        if Instant::now() >= deadline || (p.eof && p.poll().is_some()) {
            return Err(Fail(format!("{what} (the input box, idle) within {timeout}s, got:\n{}", p.screen_tail())));
        }
    }
}

/// Wait for the first idle prompt.
pub(crate) fn prompt_ready(p: &mut Pty, timeout: impl Into<f64>) -> R<()> {
    wait_prompt(p, timeout, "the prompt").map(|_| ())
}

/// Send a message, wait for its answer and for the next prompt. The same answer drawn before does
/// not count: until the turn starts the prompt still looks idle, and a Ctrl-D sent then can reach
/// the turn, where it does nothing.
pub(crate) fn ask_for(p: &mut Pty, text: &str, answer: &str, timeout: impl Into<f64> + Copy) -> R<()> {
    p.pass_over(answer);
    p.send(&format!("{text}\r"))?;
    p.expect(answer, timeout, "the answer")?;
    wait_prompt(p, timeout, "the next prompt")?;
    Ok(())
}

/// [`ask_for`] with the default answer and a 20 s timeout.
pub(crate) fn ask(p: &mut Pty, text: &str) -> R<()> {
    ask_for(p, text, ANSWER, 20)
}

/// The input box is idle and empty: it shows its placeholder.
pub(crate) fn at_empty_prompt(p: &Pty) -> bool {
    idle_now(p) && p.vt.screen().iter().any(|r| r.contains("ask anything"))
}

/// Ctrl-D at an empty prompt; the program must exit with 0. Ctrl-D sent while the editor is not
/// reading yet (a turn just ended) is lost, so wait for the prompt.
pub(crate) fn quit_with_ctrl_d(p: &mut Pty) -> R<()> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !at_empty_prompt(p) {
        if Instant::now() > deadline {
            return Err(Fail(format!("no empty prompt to send Ctrl-D at:\n{}", p.tail())));
        }
        p.pump(0.1)?;
    }
    p.settle(0.2)?;
    p.send("\x04")?;
    let code = p.wait_exit(10)?;
    if code != 0 {
        return Err(Fail(format!("Ctrl-D should exit with 0, got {code}:\n{}", p.tail())));
    }
    Ok(())
}

/// Ctrl-D wherever the box is, expecting a clean exit (the full-screen scenarios).
pub(crate) fn ctrl_d_exits(p: &mut Pty) -> R<()> {
    p.send("\x04")?;
    let code = p.wait_exit(10)?;
    if code != 0 {
        return Err(Fail(format!("Ctrl-D should exit with 0, got {code}")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ask_waits_for_a_new_answer_when_the_program_is_slow_to_start() {
        let turn = format!("printf '{ANSWER}\\nEDIT   ask anything\\n'");
        let mut command = Command::new("sh");
        command.args(["-c", &format!("{turn}; read -r _; sleep 1; {turn}; read -r _")]);
        let mut p = Pty::open(command, 100, 30).unwrap();
        prompt_ready(&mut p, 10).unwrap();
        ask(&mut p, "hello").unwrap();
        assert_eq!(p.printed().matches(ANSWER).count(), 2, "{}", p.tail());
    }
}
