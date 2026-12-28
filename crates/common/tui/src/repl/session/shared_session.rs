//! One session open in two places: this terminal and Turnout (or another terminal). Before a
//! message goes, this terminal waits for a turn running elsewhere in the session to finish,
//! then takes in the turns that were saved there, so its own save builds on them instead of
//! splitting off. While it holds a session it says so in the state folder, so Turnout can
//! show that the session is also open here.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use kael_session::domain::session_log::SessionLog;
use kael_turn::infrastructure::{inflight, presence};

use crate::repl::session::turn_race::run_job;
use crate::repl::session::{Io, Repl};

/// How often the terminal looks whether the other turn has finished.
const LOOK_EVERY: Duration = Duration::from_millis(100);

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

    /// Before a turn: wait for one running elsewhere in this session, then show the turns that
    /// came in. False when the person kept theirs back with Esc or Ctrl-C.
    pub async fn catch_up(&mut self, io: &mut Io<'_>) -> bool {
        if let Some((dir, key, running)) = self.running_elsewhere() {
            let there = place(&running.surface);
            let style = self.console.err_style();
            self.console.err(&format!("  {}", style.dim(&format!("{there} is running a turn in this chat. Yours goes once it finishes; Esc keeps it back."))));
            let console = self.console.clone();
            let free = move |stop: &std::sync::Arc<AtomicBool>| {
                console.set_activity("waiting");
                loop {
                    if stop.load(Ordering::SeqCst) {
                        return false;
                    }
                    if inflight::running_elsewhere(&dir, &key, &inflight::marker_alive).is_none() {
                        return true;
                    }
                    std::thread::sleep(LOOK_EVERY);
                }
            };
            if !run_job(&self.console, there, io.interrupt, free).await {
                self.console.err(&format!("  {}", style.dim("Kept back. Press \u{2191} to get your message again.")));
                return false;
            }
        }
        self.take_in_followed();
        true
    }

    /// The turn another program runs in this session, with what it takes to look again.
    fn running_elsewhere(&self) -> Option<(PathBuf, PathBuf, inflight::Marker)> {
        let (dir, key) = (self.state_dir.clone()?, self.engine.session_path()?.to_path_buf());
        let running = inflight::running_elsewhere(&dir, &key, &inflight::marker_alive)?;
        Some((dir, key, running))
    }

    /// Show the turns another program saved into this session since this one last read it, and
    /// count them in, so what is saved next builds on them. With the turns comes the mode the
    /// conversation was saved in, once what was picked here while this waited is known: that is no
    /// news from elsewhere.
    pub fn take_in_followed(&mut self) {
        self.engine.hear_settings();
        let picked = self.engine.mode_left_elsewhere();
        self.show_followed();
        if let Some(mode) = picked {
            self.take_over_mode(mode);
        }
    }

    fn show_followed(&mut self) {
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
        for turn in SessionLog::resumed(&came).turns() {
            self.log.push(turn.clone());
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
