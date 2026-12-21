//! Property-based TUI fuzzer: drives the real `code` binary over a hermetic PTY with
//! randomized keystrokes, slash commands, prompts, bursts, and terminal resizes, asserting
//! that the process never panics, crashes, or hangs on exit.
//!
//! Run (after `cargo build --bin code`):
//!   `cargo xtask pty-fuzz [--seed N] [--runs N] [--steps N] [--cols-min N] [--cols-max N] [--quiet]`

mod actions;
mod rng;

use crate::pty_ux::fakes::{start_jev, World};
use crate::pty_ux::terminal::{bin, prompt_ready, Pty};
use crate::pty_ux::{fail, Fail, R};
use actions::{generate_sequence, Action};
use rng::Rng;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const USAGE: &str = "usage: pty-fuzz [--seed N] [--runs N] [--steps N] [--cols-min N] [--cols-max N] [--quiet]";

struct Options {
    seed: u64,
    runs: usize,
    steps: usize,
    cols_min: u16,
    cols_max: u16,
    quiet: bool,
}

enum Parsed {
    Run(Options),
    Help,
    Error(String),
}

fn default_seed() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0x5eed_cafe)
}

fn parse_u64(flag: &str, val: Option<String>) -> Result<u64, String> {
    let raw = val.ok_or_else(|| format!("argument {flag}: expected a value"))?;
    raw.parse::<u64>().map_err(|_| format!("argument {flag}: invalid integer '{raw}'"))
}

fn parse(args: &[String]) -> Parsed {
    let mut opts = Options { seed: default_seed(), runs: 3, steps: 40, cols_min: 40, cols_max: 160, quiet: false };
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (arg.as_str(), None),
        };
        let mut next_val = || inline.clone().or_else(|| iter.next().cloned());
        let res = match flag {
            "-h" | "--help" => return Parsed::Help,
            "--quiet" => {
                opts.quiet = true;
                Ok(())
            }
            "--seed" => parse_u64(flag, next_val()).map(|v| opts.seed = v),
            "--runs" => parse_u64(flag, next_val()).map(|v| opts.runs = (v as usize).max(1)),
            "--steps" => parse_u64(flag, next_val()).map(|v| opts.steps = (v as usize).max(1)),
            "--cols-min" => parse_u64(flag, next_val()).map(|v| opts.cols_min = (v as u16).max(20)),
            "--cols-max" => parse_u64(flag, next_val()).map(|v| opts.cols_max = (v as u16).max(20)),
            _ => Err(format!("unknown argument: {arg}")),
        };
        if let Err(e) = res {
            return Parsed::Error(e);
        }
    }
    if opts.cols_min > opts.cols_max {
        std::mem::swap(&mut opts.cols_min, &mut opts.cols_max);
    }
    Parsed::Run(opts)
}

fn check_invariants(p: &mut Pty, mark: usize) -> R<()> {
    if let Some(code) = p.poll() {
        fail!("process exited unexpectedly with code {code}");
    }
    let chunk = p.printed_since(mark);
    if chunk.contains("panicked at") || chunk.contains("RUST_BACKTRACE") {
        fail!("panic detected in terminal output:\n{chunk}");
    }
    Ok(())
}

fn apply_action(p: &mut Pty, action: &Action) -> R<()> {
    match action {
        Action::TypeText(text) => p.send(text)?,
        Action::Key(key) => p.send(key.bytes())?,
        Action::Burst(keys) => {
            for key in keys {
                p.send(key.bytes())?;
            }
        }
        Action::SlashCommand(cmd) => p.send(&format!("{cmd}\r"))?,
        Action::SubmitPrompt(prompt) => p.send(&format!("{prompt}\r"))?,
        Action::Resize(cols) => p.resize(*cols),
        Action::Settle(ms) => {
            p.settle((*ms as f64) / 1000.0)?;
            return Ok(());
        }
    }
    p.pump(0.05)?;
    Ok(())
}

fn clean_exit(p: &mut Pty) -> R<()> {
    for _ in 0..3 {
        if p.poll().is_some() {
            break;
        }
        p.send("\x1b")?;
        p.settle(0.15)?;
    }
    if p.poll().is_none() {
        p.send("\x15/quit\r")?;
    }
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        p.pump(0.05)?;
        if let Some(code) = p.poll() {
            if code != 0 {
                fail!("clean exit failed with code {code}");
            }
            return Ok(());
        }
    }
    p.send("\x04")?;
    let code = p.wait_exit(6)?;
    if code != 0 {
        fail!("Ctrl-D fallback exit failed with code {code}");
    }
    Ok(())
}

fn run_one(jev_url: &str, run_idx: usize, seed: u64, opts: &Options) -> R<()> {
    let world = World::new(jev_url, &format!("fuzz_{run_idx}"))?;
    let mut p = Pty::new(&world, &[&world.repo], &format!("fuzz_{run_idx}"))?;
    prompt_ready(&mut p, 15)?;

    let mut rng = Rng::new(seed);
    let actions = generate_sequence(&mut rng, opts.steps, opts.cols_min, opts.cols_max);
    let mut history: Vec<String> = Vec::new();

    for (step, action) in actions.iter().enumerate() {
        let mark = p.raw.len();
        history.push(format!("{step}: {action}"));
        if let Err(err) = apply_action(&mut p, action).and_then(|()| check_invariants(&mut p, mark)) {
            let recent: Vec<&str> = history.iter().rev().take(12).rev().map(String::as_str).collect();
            return Err(Fail(format!(
                "run {run_idx} (seed {seed}) failed at step {step} ({action}): {}\nrecent actions:\n  {}\nscreen:\n{}",
                err.0,
                recent.join("\n  "),
                p.screen_tail()
            )));
        }
    }
    let mark = p.raw.len();
    if let Err(err) = clean_exit(&mut p) {
        return Err(Fail(format!(
            "run {run_idx} (seed {seed}) failed during clean exit: {}\nlast output:\n{}\nscreen:\n{}",
            err.0,
            p.printed_since(mark),
            p.screen_tail()
        )));
    }
    Ok(())
}

/// `cargo xtask pty-fuzz`: run randomized TUI fuzzing against the real binary.
pub fn main(args: &[String]) -> anyhow::Result<i32> {
    let opts = match parse(args) {
        Parsed::Run(o) => o,
        Parsed::Help => {
            println!("{USAGE}");
            return Ok(0);
        }
        Parsed::Error(e) => {
            eprintln!("{USAGE}\npty-fuzz: {e}");
            return Ok(2);
        }
    };
    if !bin().exists() {
        eprintln!("missing {}: run `cargo build --bin code` first", bin().display());
        return Ok(2);
    }
    let jev = start_jev().map_err(|e| anyhow::anyhow!(e.0))?;
    if !opts.quiet {
        println!("pty-fuzz: seed={} runs={} steps={} cols={}..={}", opts.seed, opts.runs, opts.steps, opts.cols_min, opts.cols_max);
    }
    for run_idx in 0..opts.runs {
        let run_seed = opts.seed.wrapping_add(run_idx as u64);
        if let Err(e) = run_one(&jev.url(), run_idx, run_seed, &opts) {
            eprintln!("FAIL pty-fuzz: {}", e.0);
            eprintln!("replay: cargo xtask pty-fuzz --seed {run_seed} --runs 1 --steps {} --cols-min {} --cols-max {}", opts.steps, opts.cols_min, opts.cols_max);
            return Ok(1);
        }
        if !opts.quiet {
            println!("  ok run {run_idx} (seed={run_seed}, {} steps)", opts.steps);
        }
    }
    println!("pty-fuzz passed ({} runs, {} steps each, base seed={}).", opts.runs, opts.steps, opts.seed);
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_flags_and_normalizes_cols() {
        let args: Vec<String> = ["--seed", "77", "--runs=2", "--steps", "15", "--cols-min", "120", "--cols-max", "50", "--quiet"]
            .into_iter()
            .map(String::from)
            .collect();
        let Parsed::Run(opts) = parse(&args) else { panic!("expected Run") };
        assert_eq!(opts.seed, 77);
        assert_eq!(opts.runs, 2);
        assert_eq!(opts.steps, 15);
        assert_eq!(opts.cols_min, 50);
        assert_eq!(opts.cols_max, 120);
        assert!(opts.quiet);
    }
}
