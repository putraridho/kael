//! Drive Kael's TUI over a real PTY and print the screen.
//!
//! A one-off command to show a UI change works without writing a PTY scenario first. It runs the
//! real binary against the hermetic fakes (no quota, no network), sends keystrokes, waits for
//! expected text, and prints the final screen.
//!
//! Each argument is one step, in order:
//!
//! - `key:<text>`: send keystrokes; `\r` = Enter, `\x1b` = Esc, `\x04` = Ctrl-D
//! - `expect:<text>`: wait for `<text>` on the screen, else fail
//! - `screen:`: print the screen now (for a mid-sequence snapshot)
//! - anything else: send it as a message followed by Enter (a command or a prompt)
//!
//! Needs `cargo build --bin code`. Run: `cargo xtask drive key:/help screen: key:\x1b key:\x04`

use crate::pty_ux::fakes::{start_jev, World};
use crate::pty_ux::harness::screen_text;
use crate::pty_ux::terminal::{bin, prompt_ready, Pty};
use crate::pty_ux::R;

/// The escapes a `key:` step may carry, turned into the bytes they stand for.
fn decode_key(text: &str) -> String {
    text.replace("\\r", "\r").replace("\\n", "\n").replace("\\t", "\t").replace("\\x1b", "\x1b").replace("\\x04", "\x04").replace("\\\\", "\\")
}

/// Run the steps against a fresh world; the screen is printed at the end.
fn run_steps(p: &mut Pty, steps: &[String]) -> R {
    prompt_ready(p, 15)?;
    for step in steps {
        if step == "screen:" {
            p.settle(0.3)?;
            println!("{}", screen_text(&p.vt));
        } else if let Some(keys) = step.strip_prefix("key:") {
            p.send(&decode_key(keys))?;
        } else if let Some(needle) = step.strip_prefix("expect:") {
            p.expect(needle, 15, &format!("waiting for {needle:?}"))?;
        } else {
            p.send(&format!("{step}\r"))?;
        }
    }
    p.settle(0.5)?;
    println!("{}", screen_text(&p.vt));
    Ok(())
}

/// `cargo xtask drive <step>...`: see the module documentation.
pub fn main(args: &[String]) -> anyhow::Result<i32> {
    if !bin().exists() {
        eprintln!("missing {}: run `cargo build --bin code` first", bin().display());
        return Ok(2);
    }
    if args.is_empty() {
        eprintln!("no steps: give `key:...` and/or `expect:...` arguments");
        return Ok(2);
    }
    let jev = start_jev()?;
    let world = World::new(&jev.url(), "drive")?;
    let mut p = Pty::new(&world, &[&world.repo], "drive")?;
    match run_steps(&mut p, args) {
        Ok(()) => Ok(0),
        Err(e) => {
            eprintln!("drive: {}", e.0);
            println!("{}", screen_text(&p.vt));
            Ok(1)
        }
    }
}
