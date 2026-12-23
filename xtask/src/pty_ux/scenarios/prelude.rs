//! What every scenario file uses.

pub(crate) use crate::pty_ux::fakes::{alive, kill, wait_dead, World, ANSWER};
pub(crate) use crate::pty_ux::harness::*;
pub(crate) use crate::pty_ux::terminal::*;
pub(crate) use crate::pty_ux::{fail, scenario, Scenario, R};
pub(crate) use regex::Regex;
pub(crate) use std::time::{Duration, Instant};

/// Sleep for `seconds`.
pub(crate) fn sleep(seconds: f64) {
    std::thread::sleep(Duration::from_secs_f64(seconds));
}

/// Seconds since `t`.
pub(crate) fn since(t: Instant) -> f64 {
    t.elapsed().as_secs_f64()
}

/// A regex built from a pattern known to be valid.
pub(crate) fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}
