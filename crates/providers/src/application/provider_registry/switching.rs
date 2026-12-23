//! The person's on/off switch per provider (see [`crate::domain::switches`]): kept in the state
//! folder, so the next `kael`, the background workers and `delegate_mcp` follow it too, and read
//! again whenever another process changed it.

use std::path::PathBuf;
use std::sync::PoisonError;
use std::time::SystemTime;

use kael_backend::ProviderId;
use crate::application::ports::ProviderHost;
use crate::domain::switches::{leaves_none, Switches};

use super::Runtime;

/// `<state_dir>/providers-off`.
const FILE: &str = "providers-off";

pub(super) fn switches_path(host: &dyn ProviderHost) -> Option<PathBuf> {
    Some(host.state_dir()?.join(FILE))
}

/// The last copy of the saved switches, re-read only when the file changed.
#[derive(Debug, Clone, Default)]
pub(super) struct SwitchWatch {
    stamp: Option<(SystemTime, u64)>,
    switches: Switches,
}

/// What turning a provider on or off did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switched {
    /// It changed. `none_left`: no provider that can run now is on any more.
    Changed { none_left: bool },
    /// It already was so.
    Already,
}

impl Runtime {
    /// The switches in force: what this process set, or what another process saved since.
    pub fn switches(&self) -> Switches {
        let mut watch = self.switch_watch.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(path) = &self.switches_path {
            let stamp = self.host.file_stamp(path);
            if stamp != watch.stamp {
                watch.switches = self.host.load_switches(path);
                watch.stamp = stamp;
            }
        }
        watch.switches.clone()
    }

    /// Whether the person turned `p` off.
    pub fn switched_off(&self, p: ProviderId) -> bool {
        let switches = self.switches();
        switches.is_off(p) || (p.is_uncensored_host() && switches.is_off(ProviderId::Uncensored))
    }

    /// Turn `p` on or off and keep it for the next session. The saved list is read first, so a
    /// switch another process changed meanwhile is kept. A failed save still changes this
    /// session and is returned as the error.
    pub fn switch(&mut self, p: ProviderId, on: bool, now_ms: u64) -> std::io::Result<Switched> {
        let mut switches = self.switches();
        let ready = self.runnable_before_switches(now_ms);
        let none_left = !on && leaves_none(&switches, &ready, p);
        if !switches.set(p, on) {
            return Ok(Switched::Already);
        }
        let saved = match &self.switches_path {
            Some(path) => self.host.save_switches(path, &switches).map(|()| self.host.file_stamp(path)),
            None => Ok(None),
        };
        let mut watch = self.switch_watch.lock().unwrap_or_else(PoisonError::into_inner);
        watch.switches = switches;
        match saved {
            Ok(stamp) => {
                watch.stamp = stamp;
                Ok(Switched::Changed { none_left })
            }
            Err(e) => Err(e),
        }
    }

    /// Providers that routing could use now if every switch were on.
    fn runnable_before_switches(&self, now_ms: u64) -> Vec<ProviderId> {
        let usable = self.usable_ignoring_switches(now_ms);
        self.avail.iter().map(|a| a.provider).filter(|p| usable.has_provider(*p)).collect()
    }

    pub(super) fn attach_switches(&mut self) {
        self.switches_path = switches_path(&*self.host);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::availability::{Availability, State};

    fn ready(p: ProviderId) -> Availability {
        Availability { provider: p, state: State::Ready, plan: None, models: None, detail: String::new(), verified: true }
    }

    #[test]
    fn a_provider_turned_off_is_left_out_of_routing_until_turned_on() {
        let mut rt = Runtime::for_tests(vec![ready(ProviderId::Claude), ready(ProviderId::Codex)]);
        assert!(rt.usable(0).has_provider(ProviderId::Codex));
        assert_eq!(rt.switch(ProviderId::Codex, false, 0).unwrap(), Switched::Changed { none_left: false });
        assert!(rt.switched_off(ProviderId::Codex));
        assert!(!rt.usable(0).has_provider(ProviderId::Codex));
        assert!(rt.usable(0).has_provider(ProviderId::Claude));
        assert!(rt.exclusion(ProviderId::Codex, 0).is_some_and(|why| why.contains("/providers codex on")));
        assert_eq!(rt.switch(ProviderId::Codex, false, 0).unwrap(), Switched::Already);
        assert_eq!(rt.switch(ProviderId::Codex, true, 0).unwrap(), Switched::Changed { none_left: false });
        assert!(rt.usable(0).has_provider(ProviderId::Codex));
    }

    #[test]
    fn turning_off_the_last_provider_that_can_run_says_so() {
        let mut rt = Runtime::for_tests(vec![ready(ProviderId::Claude), Availability { state: State::NotLoggedIn, ..ready(ProviderId::Codex) }]);
        assert_eq!(rt.switch(ProviderId::Claude, false, 0).unwrap(), Switched::Changed { none_left: true });
        assert!(rt.usable(0).is_empty());
    }
}
