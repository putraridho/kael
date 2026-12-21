//! The DeepSeek probe: the DeepSeek Harness (`dsh`) plus a key, or the `claude` CLI plus a key.

use super::{avail, Availability, State};
use kael_backend::ProviderId;

/// DeepSeek is served by `dsh` when it is installed, and falls back to the `claude` CLI pointed
/// at another API. Both need the API key.
pub fn decide_deepseek(dsh_installed: bool, claude_installed: bool, key_present: bool) -> Availability {
    let id = ProviderId::DeepSeek;
    if !dsh_installed && !claude_installed {
        return avail(id, State::NotInstalled, "needs `dsh` (DeepSeek Harness) or the `claude` CLI, neither found on PATH");
    }
    if !key_present {
        return avail(id, State::NoKey, "set DEEPSEEK_API_KEY (environment or ~/.kael.env)");
    }
    if dsh_installed {
        Availability { plan: Some("pay-per-token".into()), ..avail(id, State::Ready, "dsh (DeepSeek Harness) with DEEPSEEK_API_KEY") }
    } else {
        Availability { plan: Some("pay-per-token".into()), ..avail(id, State::Ready, "DEEPSEEK_API_KEY set (via the `claude` CLI)") }
    }
}
