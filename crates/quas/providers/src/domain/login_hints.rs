//! What to tell the user about installing a provider's CLI and logging in to it: the
//! one source of install hints, login commands and the "log in again" wording.

use kael_backend::ProviderId;
pub use kael_catalog::domain::opencode_go::KEY_SETTING as OPENCODE_KEY;

/// Where keys live when `$JEV_ROUTER_ENV` does not say otherwise; shown in fixes.
pub const DEFAULT_ENV_PATH: &str = "~/.kael.env";

/// How to install the CLI behind `provider`: the one source of install hints.
pub fn install_hint(provider: ProviderId) -> &'static str {
    match provider {
        ProviderId::Claude => "Install Claude Code: https://code.claude.com/docs/en/quickstart",
        ProviderId::DeepSeek => "Install the DeepSeek Harness (`dsh`): `npm i -g @deepseek-ai/dsh` (or the vendor's install page)",
        ProviderId::Codex => "npm i -g @openai/codex (or see the vendor's install page)",
        ProviderId::Gemini => "Install Antigravity (`agy`): `curl -fsSL https://antigravity.google/cli/install.sh | bash` (Gemini CLI's own login is retired)",
        ProviderId::Grok => {
            "Install the Grok CLI: see the vendor's install page (if `grok` is a lazy mise wrapper, running `grok` once installs it)"
        }
        ProviderId::OpenCodeGo => "OpenCode Go runs through the `claude` CLI: `claude update`, or install it: https://code.claude.com/docs/en/quickstart (no Claude login needed)",
        ProviderId::Oathbreaker | ProviderId::NanoGpt | ProviderId::Uncensored => "Uncensored hosts run the `claude` CLI: https://code.claude.com/docs/en/quickstart (no Claude login needed)",
    }
}

/// The command that logs in to `provider`: the one source of login commands, used by
/// `doctor`, the first-run hint and every error message. `None` for DeepSeek and
/// OpenCode Go, which have no login: they take an API key in the env file. Only `claude auth login` and `codex
/// login` were tried against the real CLIs ([`login_verified`]).
pub fn login_command(provider: ProviderId) -> Option<&'static str> {
    match provider {
        ProviderId::Claude => Some("claude auth login"),
        ProviderId::Codex => Some("codex login"),
        ProviderId::Gemini => Some("agy"),
        ProviderId::Grok => Some("grok"),
        ProviderId::DeepSeek | ProviderId::OpenCodeGo | ProviderId::Oathbreaker | ProviderId::NanoGpt | ProviderId::Uncensored => None,
    }
}

/// Whether [`login_command`] for `provider` was run against the real CLI.
pub fn login_verified(provider: ProviderId) -> bool {
    matches!(provider, ProviderId::Claude | ProviderId::Codex)
}

/// [`login_command`] as one sentence for a message: `run `codex login``.
pub fn login_instruction(provider: ProviderId) -> String {
    match (provider, login_command(provider)) {
        (ProviderId::Gemini | ProviderId::Grok, Some(cmd)) => format!("run `{cmd}` and sign in"),
        (_, Some(cmd)) => format!("run `{cmd}`"),
        (ProviderId::Oathbreaker | ProviderId::NanoGpt, None) => match host_key(provider) {
            Some(key) => format!("add `{key}` to {DEFAULT_ENV_PATH}"),
            None => format!("add {} to {DEFAULT_ENV_PATH}", uncensored_keys()),
        },
        (ProviderId::Uncensored, None) => format!("add {} to {DEFAULT_ENV_PATH}", uncensored_keys()),
        (ProviderId::OpenCodeGo, None) => format!("add `{OPENCODE_KEY}` to {DEFAULT_ENV_PATH}"),
        (_, None) => format!("add `DEEPSEEK_API_KEY` to {DEFAULT_ENV_PATH}"),
    }
}

/// What to do after a login or a key was refused: [`login_instruction`], except for OpenCode Go,
/// whose key is there and wrong. The shell's key wins over the file's.
pub fn login_again(provider: ProviderId) -> String {
    match provider {
        ProviderId::OpenCodeGo => format!("correct `{OPENCODE_KEY}` in {DEFAULT_ENV_PATH}; if your shell sets it, correct it there and start Kael again"),
        _ => login_instruction(provider),
    }
}

/// What the user can do about a provider blocked as unsupported (`BlockReason::Unsupported`) for `provider`.
pub fn unsupported_hint(provider: ProviderId) -> &'static str {
    match provider {
        ProviderId::Gemini => "is retired by Google: install Antigravity (agy) and log in there, then restart Kael",
        _ => "is no longer accepted by its service: update or replace the CLI, then restart Kael",
    }
}

/// What the user can do about a provider blocked as unusable here (`BlockReason::UnusableHere`) for `provider`.
pub fn unusable_here_hint(provider: ProviderId) -> &'static str {
    match provider {
        ProviderId::OpenCodeGo => "needs a newer `claude` here (run `claude update`; a running Kael then needs `/providers refresh`)",
        ProviderId::Codex => "needs a git repository here (git init, or work in a repo)",
        ProviderId::Gemini => "needs a trusted workspace here (run agy in this directory once to trust it)",
        _ => "refuses to run in this directory",
    }
}

/// The tool a user logs in to again for `provider`.
pub fn login_target(provider: ProviderId) -> &'static str {
    match provider {
        ProviderId::Claude => "claude",
        ProviderId::Codex => "codex",
        ProviderId::Gemini => "agy",
        ProviderId::Grok => "grok",
        ProviderId::DeepSeek => "DeepSeek: check DEEPSEEK_API_KEY",
        ProviderId::OpenCodeGo => "OpenCode Go: check OPENCODE_API_KEY",
        ProviderId::Oathbreaker => "Oathbreaker: check OATHBREAKER_API_KEY",
        ProviderId::NanoGpt => "NanoGPT: check NANOGPT_API_KEY",
        ProviderId::Uncensored => "uncensored turns: check the host's key",
    }
}

/// The setting that holds `provider`'s key when it is one of the uncensored hosts.
pub fn host_key(provider: ProviderId) -> Option<&'static str> {
    kael_catalog::domain::uncensored::HOSTS.iter().find(|h| h.provider == provider).map(|h| h.key_setting)
}

/// The keys uncensored turns' hosts take, as a message names them: `` `OATHBREAKER_API_KEY` or `NANOGPT_API_KEY` ``.
pub fn uncensored_keys() -> String {
    kael_catalog::domain::uncensored::HOSTS.iter().map(|h| format!("`{}`", h.key_setting)).collect::<Vec<_>>().join(" or ")
}

/// What to add to the key file for each of uncensored turns' hosts, one step a host.
pub fn uncensored_key_steps(env_path: &str) -> Vec<String> {
    kael_catalog::domain::uncensored::HOSTS
        .iter()
        .map(|h| format!("Add {}=<key> to {env_path} to use {} (billed per token by {})", h.key_setting, h.label, h.label))
        .collect()
}
