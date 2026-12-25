//! Provider identities and their stable names; this module performs no IO.

use std::str::FromStr;

/// Which service answers a turn. Several ids can share one CLI (DeepSeek runs `dsh`, or the
/// `claude` CLI pointed at another API when `dsh` is not installed), so this is not the same
/// as the binary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ProviderId {
    Claude,
    DeepSeek,
    Codex,
    Gemini,
    Grok,
    /// Oathbreaker (https://oathbreaker.ai): the `claude` CLI pointed at its address with its key
    /// (see `kael_catalog::domain::uncensored`). Routed like any provider once it has its key.
    Oathbreaker,
    /// NanoGPT (https://nano-gpt.com), reached the same way as [`Self::Oathbreaker`].
    NanoGpt,
    /// OpenCode's Go plan (https://opencode.ai/docs/go/): a flat-price plan for open coding models,
    /// run by the `claude` CLI pointed at its address with its key (see
    /// `kael_catalog::domain::opencode_go`). OpenCode's pay-as-you-go credit is not this provider.
    OpenCodeGo,
    /// The word "uncensored", not a service: it stands for whichever of the hosts above is ready
    /// (`/model uncensored`, "uncensored: ..." in a message, `/providers uncensored off`). It owns
    /// no model and is never listed as a provider; see [`Self::is_uncensored_host`].
    Uncensored,
}

impl ProviderId {
    /// Stable lowercase name used in logs, env vars and config.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::DeepSeek => "deepseek",
            Self::Codex => "codex",
            Self::Gemini => "antigravity",
            Self::Grok => "grok",
            Self::Oathbreaker => "oathbreaker",
            Self::NanoGpt => "nanogpt",
            Self::OpenCodeGo => "opencode-go",
            Self::Uncensored => "uncensored",
        }
    }

    /// Whether this is one of the third-party hosts uncensored turns run on, each a provider of
    /// its own that the word [`Self::Uncensored`] stands for.
    pub fn is_uncensored_host(self) -> bool {
        matches!(self, Self::Oathbreaker | Self::NanoGpt)
    }

    /// Whether `self` is `other`, or is a host of the uncensored mode `other` names.
    pub fn is_or_hosts(self, other: ProviderId) -> bool {
        self == other || (other == Self::Uncensored && self.is_uncensored_host())
    }

    /// Whether this provider's CLI asks the host about tool requests in a `kael` session:
    /// the Claude Code CLIs about each one, Antigravity (over `agy acp`) and Grok (over
    /// `grok agent stdio`) through `session/request_permission`, and Codex (over `app-server`)
    /// about whatever its sandbox and approval policy reserve for a person.
    pub fn asks_host_approvals(self) -> bool {
        matches!(self, Self::Claude | Self::Gemini | Self::DeepSeek | Self::Codex | Self::Grok | Self::Oathbreaker | Self::NanoGpt | Self::OpenCodeGo | Self::Uncensored)
    }
}

/// Every provider, in the order `/providers` lists them. A display order only: no provider is
/// preferred over another; routing ranks models, never providers. [`ProviderId::Uncensored`] is
/// a word for the last two, not a provider, so it is not here.
pub const ALL_PROVIDERS: [ProviderId; 8] = [
    ProviderId::Claude,
    ProviderId::DeepSeek,
    ProviderId::Codex,
    ProviderId::Gemini,
    ProviderId::Grok,
    ProviderId::OpenCodeGo,
    ProviderId::Oathbreaker,
    ProviderId::NanoGpt,
];

impl std::fmt::Display for ProviderId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ProviderId {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "claude" => Ok(Self::Claude),
            "deepseek" => Ok(Self::DeepSeek),
            "codex" => Ok(Self::Codex),
            "antigravity" | "agy" | "gemini" => Ok(Self::Gemini),
            "grok" => Ok(Self::Grok),
            "oathbreaker" => Ok(Self::Oathbreaker),
            "nanogpt" => Ok(Self::NanoGpt),
            "opencode-go" => Ok(Self::OpenCodeGo),
            "uncensored" => Ok(Self::Uncensored),
            other => Err(format!("unknown provider `{other}` (claude, deepseek, codex, antigravity, grok, opencode-go, oathbreaker, nanogpt)")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_provider_asks_the_host_about_tool_requests() {
        let asking: Vec<ProviderId> = ALL_PROVIDERS.into_iter().filter(|p| p.asks_host_approvals()).collect();
        assert_eq!(asking, ALL_PROVIDERS);
    }

    #[test]
    fn the_hosts_are_providers_and_uncensored_is_only_the_word_for_them() {
        assert_eq!("oathbreaker".parse::<ProviderId>(), Ok(ProviderId::Oathbreaker));
        assert_eq!("nanogpt".parse::<ProviderId>(), Ok(ProviderId::NanoGpt));
        assert_eq!("uncensored".parse::<ProviderId>(), Ok(ProviderId::Uncensored));
        assert_eq!(ProviderId::Uncensored.to_string(), "uncensored");
        assert!(ALL_PROVIDERS.contains(&ProviderId::Oathbreaker) && ALL_PROVIDERS.contains(&ProviderId::NanoGpt));
        assert!(!ALL_PROVIDERS.contains(&ProviderId::Uncensored), "a word, not a provider to list");
        assert!(ProviderId::NanoGpt.is_or_hosts(ProviderId::Uncensored) && !ProviderId::Claude.is_or_hosts(ProviderId::Uncensored));
        assert!(ProviderId::NanoGpt.is_or_hosts(ProviderId::NanoGpt) && !ProviderId::NanoGpt.is_or_hosts(ProviderId::Oathbreaker));
    }
}
