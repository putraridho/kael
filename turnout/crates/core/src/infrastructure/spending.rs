//! Whether a turn may cost money once the plans run out, kept in the file of the terminal's
//! `/failover`.

use std::path::PathBuf;

use engine::prefs::SystemHost;
use engine::spending::{load_failover, save_failover, FailoverPolicy};
use kael_embed as engine;

use crate::application::SpendingPort;

/// The file in this folder, where Kael keeps what it knows between sessions.
pub struct SpendingFile {
    pub state: Option<PathBuf>,
}

impl SpendingFile {
    /// The file of who runs Turnout.
    pub fn of_this_person() -> Self {
        Self { state: engine::state_dir() }
    }

    fn kept(&self) -> Result<FailoverPolicy, String> {
        load_failover(&SystemHost, self.state.as_deref()).map_err(|why| format!("the file that keeps this can't be read: {why}"))
    }
}

/// Everything else in the file is as it says at that moment: the terminal may have changed it.
impl SpendingPort for SpendingFile {
    fn paid(&self) -> Result<bool, String> {
        self.kept().map(|kept| kept.paid_fallback)
    }

    fn set_paid(&self, on: bool) -> Result<(), String> {
        let state = self.state.as_ref().ok_or("there is no home folder to keep this in")?;
        let kept = self.kept()?;
        if kept.paid_fallback == on {
            return Ok(());
        }
        save_failover(&SystemHost, &FailoverPolicy { paid_fallback: on, ..kept }, state).map_err(|why| format!("this couldn't be kept: {why}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> std::io::Result<PathBuf> {
        let at = std::env::temp_dir().join(format!("turnout-spending-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir_all(&at)?;
        Ok(at)
    }

    #[test]
    fn the_choice_is_kept_and_the_rest_of_the_file_stays() -> std::io::Result<()> {
        let state = folder("kept")?;
        let file = SpendingFile { state: Some(state.clone()) };
        assert_eq!(file.paid(), Ok(true), "as Kael does when nobody chose");
        assert_eq!(file.set_paid(true), Ok(()));
        assert!(!state.join("failover").exists(), "nothing changed, so nothing is written");
        std::fs::write(state.join("failover"), "failover-policy 2\nmax-attempts 2\npaid-fallback on\n")?;
        assert_eq!(file.set_paid(false), Ok(()));
        assert_eq!(file.paid(), Ok(false));
        assert!(std::fs::read_to_string(state.join("failover"))?.contains("max-attempts 2"));
        std::fs::write(state.join("failover"), "failover-policy 2\nmax-attempts 3\npaid-fallback off\n")?;
        assert_eq!(file.set_paid(true), Ok(()));
        assert!(std::fs::read_to_string(state.join("failover"))?.contains("max-attempts 3"), "changed elsewhere meanwhile");
        std::fs::remove_dir_all(state)
    }

    #[test]
    fn a_file_that_cannot_be_read_is_left_as_it_is() -> std::io::Result<()> {
        let state = folder("broken")?;
        let file = SpendingFile { state: Some(state.clone()) };
        std::fs::write(state.join("failover"), b"paid-fallback off\n\xff\xfe")?;
        assert!(file.paid().is_err());
        assert!(file.set_paid(true).is_err() && file.set_paid(false).is_err());
        assert_eq!(std::fs::read(state.join("failover"))?, b"paid-fallback off\n\xff\xfe");
        std::fs::remove_dir_all(state)
    }

    #[test]
    fn without_a_home_folder_nothing_is_kept() {
        let file = SpendingFile { state: None };
        assert_eq!(file.paid(), Ok(true));
        assert!(file.set_paid(false).is_err());
    }
}
