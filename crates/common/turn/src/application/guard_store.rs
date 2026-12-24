//! Reading the user's prices, and keeping the failover policy between sessions.

use std::path::Path;

use kael_shared::application::host::Host;
use crate::domain::failover_policy::FailoverPolicy;
use crate::domain::spend::PriceTable;

/// The user's own prices; the built-in ones when there is no readable file.
pub fn load_prices(host: &dyn Host, state_dir: Option<&Path>) -> PriceTable {
    let text = state_dir.and_then(|d| host.read_text(&PriceTable::file_path(d)).ok()).unwrap_or_default();
    PriceTable::parse(&text).0
}

/// The failover policy kept from an earlier session, else the default. `Err`: there is one that
/// can't be read.
pub fn load_failover(host: &dyn Host, state_dir: Option<&Path>) -> std::io::Result<FailoverPolicy> {
    let Some(dir) = state_dir else { return Ok(FailoverPolicy::default()) };
    match host.read_text(&FailoverPolicy::file_path(dir)) {
        Ok(text) => Ok(FailoverPolicy::parse(&text)),
        Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory) => Ok(FailoverPolicy::default()),
        Err(e) => Err(e),
    }
}

/// When the failover policy was saved last; `None` when it never was.
pub fn failover_saved(state_dir: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(FailoverPolicy::file_path(state_dir)).and_then(|file| file.modified()).ok()
}

/// Keep the failover policy for the next session.
pub fn save_failover(host: &dyn Host, policy: &FailoverPolicy, state_dir: &Path) -> std::io::Result<()> {
    host.write_private(&FailoverPolicy::file_path(state_dir), &policy.file_text())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_shared::infrastructure::system_host::SystemHost;

    #[test]
    fn the_users_prices_are_read_and_a_missing_file_is_no_prices() {
        let d = std::env::temp_dir().join(format!("jev-prices-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert!(load_prices(&SystemHost, Some(&d)).price("m").is_none());
        std::fs::write(d.join("prices.txt"), "m 1 1 1").unwrap();
        assert!(load_prices(&SystemHost, Some(&d)).price("m").is_some());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_policy_is_kept() {
        let d = std::env::temp_dir().join(format!("jev-failover-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(load_failover(&SystemHost, Some(&d)).unwrap(), FailoverPolicy::default());
        for p in [FailoverPolicy { max_attempts: Some(2), paid_fallback: false }, FailoverPolicy { max_attempts: Some(6), paid_fallback: true }, FailoverPolicy::default()] {
            save_failover(&SystemHost, &p, &d).unwrap();
            assert_eq!(load_failover(&SystemHost, Some(&d)).unwrap(), p);
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
