//! Which CLI and environment run a provider: the DeepSeek wiring of the `claude` CLI and the
//! choice between Gemini CLI and Antigravity. Must not read the machine itself: callers pass facts.

use crate::infrastructure::gemini::gemini_cli::Flavor;

const DEEPSEEK_BASE_URL: &str = "https://api.deepseek.com/anthropic";

/// Environment that points the `claude` CLI at DeepSeek's Anthropic-compatible API.
///
/// The key goes in both `ANTHROPIC_AUTH_TOKEN` and `ANTHROPIC_API_KEY` because some
/// Claude Code versions read one and some the other.
///
/// UNVERIFIED: that `claude -p` with these variables bypasses the user's Claude
/// login and really talks to DeepSeek. The availability probe only checks that the
/// key exists, not that this wiring works.
pub fn deepseek_env(key: &str) -> Vec<(String, String)> {
    vec![
        ("ANTHROPIC_BASE_URL".to_string(), DEEPSEEK_BASE_URL.to_string()),
        ("ANTHROPIC_AUTH_TOKEN".to_string(), key.to_string()),
        ("ANTHROPIC_API_KEY".to_string(), key.to_string()),
    ]
}

/// Which CLI serves DeepSeek: the DeepSeek Harness (`dsh`) when installed, else the `claude`
/// CLI pointed at DeepSeek's Anthropic-compatible API. Like Gemini, the newer harness wins and
/// the older wiring is only a fallback on a machine without it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeepSeekFlavor {
    Dsh,
    Claude,
}

/// `dsh` whenever it is installed; `claude` otherwise. The `claude` wiring needs no extra
/// check here: its availability probe already verifies both the binary and the key.
pub fn choose_deepseek_flavor(dsh_installed: bool) -> DeepSeekFlavor {
    if dsh_installed {
        DeepSeekFlavor::Dsh
    } else {
        DeepSeekFlavor::Claude
    }
}

/// Antigravity (`agy`) whenever it is installed: Google retired the Gemini CLI's own login, so
/// `gemini` is only the fallback on a machine without `agy`, and only when it has auth (without
/// auth it exits at once). With neither, Antigravity, so the error names the CLI to install.
/// `KAEL_GEMINI_CLI` or `GEMINI_FLAVOR` (`gemini` | `agy`) overrides automatic selection.
pub fn choose_gemini_flavor(agy_on_path: bool, gemini_on_path: bool, gemini_configured: bool) -> Flavor {
    let override_value = kael_shared::infrastructure::env_file::lookup("KAEL_GEMINI_CLI")
        .or_else(|| kael_shared::infrastructure::env_file::lookup("GEMINI_FLAVOR"));
    choose_gemini_flavor_with(agy_on_path, gemini_on_path, gemini_configured, override_value.as_deref())
}

/// Pure flavor choice with an explicit optional override (`gemini` | `agy`).
pub fn choose_gemini_flavor_with(
    agy_on_path: bool,
    gemini_on_path: bool,
    gemini_configured: bool,
    override_value: Option<&str>,
) -> Flavor {
    if let Some(raw) = override_value.map(str::trim).filter(|v| !v.is_empty()) {
        match raw.to_ascii_lowercase().as_str() {
            "gemini" | "gemini-cli" | "gemini_cli" => return Flavor::GeminiCli,
            "agy" | "antigravity" => return Flavor::Antigravity,
            _ => {}
        }
    }
    if !agy_on_path && gemini_on_path && gemini_configured {
        Flavor::GeminiCli
    } else {
        Flavor::Antigravity
    }
}

/// Gathers the two facts [`choose_gemini_flavor`] needs from the real machine.
/// The Gemini auth variables that are set in the environment OR in `~/.kael.env`,
/// so a key kept only in that file still reaches the CLI (and the probe agrees).
pub fn gemini_env(lookup: &dyn Fn(&str) -> Option<String>) -> Vec<(String, String)> {
    crate::infrastructure::gemini::gemini_cli::auth::AUTH_ENV_VARS
        .iter()
        .filter_map(|n| lookup(n).map(|v| (n.to_string(), v)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_gemini_flavor_override_wins_over_path_detection() {
        assert_eq!(choose_gemini_flavor_with(true, true, true, Some("gemini")), Flavor::GeminiCli);
        assert_eq!(choose_gemini_flavor_with(true, false, false, Some("GEMINI")), Flavor::GeminiCli);
        assert_eq!(choose_gemini_flavor_with(false, true, true, Some("agy")), Flavor::Antigravity);
        assert_eq!(choose_gemini_flavor_with(false, true, true, Some("antigravity")), Flavor::Antigravity);
        assert_eq!(choose_gemini_flavor_with(false, true, true, Some("")), Flavor::GeminiCli);
        assert_eq!(choose_gemini_flavor_with(true, true, true, None), Flavor::Antigravity);
    }
}
