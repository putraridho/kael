//! One session open in two places: this terminal and Turnout (or another terminal). Before a
//! message goes, this terminal waits for a turn running elsewhere in the session to finish,
//! then takes in the turns that were saved there, so its own save builds on them instead of
//! splitting off. While it holds a session it says so in the state folder, so Turnout can
//! show that the session is also open here.

use std::path::Path;
use std::time::Duration;

use kael_turn::infrastructure::{inflight, presence};

use crate::repl::session::{Io, Repl};

/// How often the terminal looks whether the other turn has finished.
const LOOK_EVERY: Duration = Duration::from_millis(500);

/// Where a turn running elsewhere was sent from, as the terminal names it.
pub fn place(surface: &str) -> &'static str {
    if surface == inflight::DESKTOP {
        "Turnout"
    } else {
        "another terminal"
    }
}

impl Repl {
    /// Say in the state folder which session this terminal holds (none after `/new`).
    pub fn announce(&self) {
        if let Some(dir) = &self.state_dir {
            presence::announce(dir, inflight::TERMINAL, self.engine.session_path(), self.now());
        }
    }

    /// This terminal is closing: it holds no session.
    pub fn leave(&self) {
        if let Some(dir) = &self.state_dir {
            presence::leave(dir);
        }
    }

    /// Before a message goes: wait for a turn running elsewhere in this session, then show
    /// the turns that came in. False when the person kept the message back with Ctrl-C.
    pub async fn catch_up(&mut self, io: &mut Io<'_>) -> bool {
        let Some(dir) = self.state_dir.clone() else { return true };
        if let Some(key) = self.engine.session_path().map(Path::to_path_buf) {
            if let Some(running) = inflight::running_elsewhere(&dir, &key, &inflight::marker_alive) {
                let style = self.console.err_style();
                self.console.err(&format!(
                    "  {}",
                    style.dim(&format!("{} is running a turn in this session. Yours goes once it finishes; Ctrl-C keeps it back.", place(&running.surface)))
                ));
                io.interrupt.drain();
                loop {
                    tokio::select! {
                        () = tokio::time::sleep(LOOK_EVERY) => {
                            if inflight::running_elsewhere(&dir, &key, &inflight::marker_alive).is_none() {
                                break;
                            }
                        }
                        () = io.interrupt.wait() => {
                            self.console.err(&format!("  {}", style.dim("Kept back. Send it again when you're ready.")));
                            return false;
                        }
                    }
                }
            }
        }
        self.take_in_followed();
        true
    }

    /// Show the turns another program saved into this session since this one last read it.
    pub fn take_in_followed(&mut self) {
        let Some(came) = self.engine.follow() else { return };
        if came.is_empty() {
            return;
        }
        let style = self.console.out_style();
        let n = came.len();
        self.console.out(&format!("  {}", style.dim(&format!("{n} turn{} came in from elsewhere:", if n == 1 { "" } else { "s" }))));
        let history = crate::views::resumed_history::history_block(&came, style, self.console.width());
        if !history.is_empty() {
            self.console.out(&history);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::place;

    #[test]
    fn turns_elsewhere_are_named_by_where_they_ran() {
        assert_eq!(place("desktop"), "Turnout");
        assert_eq!(place("terminal"), "another terminal");
        assert_eq!(place(""), "another terminal");
    }
}
