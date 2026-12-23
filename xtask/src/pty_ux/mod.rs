//! The terminal UX suite: `kael` driven over a real pseudo-terminal, hermetically.
//!
//! Run (after `cargo build --bin code --bin delegate_mcp`): `cargo xtask pty [scenario-substring ...]`.
//!
//! Nothing real is touched and no quota is spent:
//!   * the model CLI is a FAKE `claude` shell script speaking Claude's stream-json,
//!   * Jev is a FAKE local HTTP server (`JEV_TYPESAFE_URL`) that answers every question,
//!   * HOME and XDG_STATE_HOME are temp directories, PATH holds only the fake `claude` and the
//!     few system tools the program needs (git, sh, sleep, ...), so no real provider CLI can
//!     ever be started.
//!
//! Each scenario is independent, has its own timeout, and says what it expected when it fails.

pub(crate) mod fakes;
pub(crate) mod harness;
mod runner;
mod scenarios;
pub(crate) mod terminal;
pub(crate) mod vt;

use std::cell::Cell;
use std::time::{Duration, Instant};

/// A failed expectation: what was expected, with the screen at that moment.
#[derive(Debug)]
pub(crate) struct Fail(pub String);

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Fail {}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Fail {
        Fail(format!("I/O error: {e}"))
    }
}

/// A step of a scenario: it either goes on or says what failed.
pub(crate) type R<T = ()> = Result<T, Fail>;

/// Return a [`Fail`] with a formatted message.
macro_rules! fail {
    ($($arg:tt)*) => {
        return Err($crate::pty_ux::Fail(format!($($arg)*)))
    };
}
pub(crate) use fail;

#[derive(Clone)]
/// One scenario: its function's name (spaces are written as underscores) and what it does.
pub(crate) struct Scenario {
    pub name: &'static str,
    pub run: fn(&fakes::World) -> R,
}

/// A [`Scenario`] named after its function.
macro_rules! scenario {
    ($f:ident) => {
        $crate::pty_ux::Scenario { name: stringify!($f), run: $f }
    };
}
pub(crate) use scenario;

thread_local! {
    static DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Give the scenario running on this thread `seconds` to finish; every wait checks it.
pub(crate) fn set_deadline(seconds: Option<u64>) {
    DEADLINE.with(|d| d.set(seconds.map(|s| Instant::now() + Duration::from_secs(s))));
}

/// Fail once the scenario has run past its deadline.
pub(crate) fn check_deadline() -> R {
    if DEADLINE.with(|d| d.get()).is_some_and(|d| Instant::now() > d) {
        fail!("timed out after {}s", fakes::SCENARIO_TIMEOUT);
    }
    Ok(())
}

/// `cargo xtask pty [scenario-substring ...]`: run the scenarios whose name contains a word
/// (`=name` runs exactly one); the exit code is 0 when every one passed.
pub fn main(args: &[String]) -> anyhow::Result<i32> {
    runner::main(args)
}
