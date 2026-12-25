//! Why an attempt failed over, or why nothing could be started, as the UI is told.

use kael_backend::{ErrorKind, ProviderId};

use kael_shared::domain::text::one_line;

use crate::domain::scoreboard::failure_label;

/// A failed attempt, as the UI is told about it.
#[derive(Debug, Clone, Copy)]
pub struct Failover<'a> {
    pub provider: ProviderId,
    pub model: &'a str,
    pub kind: &'a ErrorKind,
    /// What the CLI said.
    pub message: &'a str,
    /// The failed attempt had already produced text, which was dropped.
    pub discarded: bool,
    /// True: another model is tried next. False: the turn ends here with this error.
    pub will_retry: bool,
    /// The engine's own one-line wording, for UIs that only print text.
    pub text: &'a str,
}

/// Why nothing could be started, as the UI is told about it.
#[derive(Debug, Clone, Copy)]
pub enum NoRouteInfo<'a> {
    /// A `/model` pin names a model that cannot run now.
    Pin { what: &'a str },
    /// No usable model fits this kind of task; `tried` are the models that failed this turn
    /// before nothing was left (empty when nothing was tried). `task` is empty with routing off.
    /// `why`: sentences on what keeps a provider that is ready out of it, or empty.
    Nothing { task: &'a str, tried: &'a [Tried], why: &'a str },
    /// Your privacy policy, failover policy or routing rules left no model.
    Refused { why: &'a str },
    /// What you ruled out in a message leaves no model.
    Asked { why: &'a str },
}

/// The most characters of a CLI's own message kept in a [`Tried`] entry.
const TRIED_DETAIL_CHARS: usize = 60;

/// A model a turn tried that failed, and why in a word or two, for the message that ends a
/// turn nothing could finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tried {
    pub provider: ProviderId,
    pub model: String,
    /// The failure in the words of the scoreboard (`network`, `limit`, `login`); for an error no
    /// rule recognised, `error: ` and the start of the CLI's own message, the only clue there is.
    pub why: String,
}

impl Tried {
    pub fn new(provider: ProviderId, model: &str, kind: &ErrorKind, message: &str) -> Self {
        let label = failure_label(kind);
        let said = one_line(message);
        let why = if *kind == ErrorKind::Other && !said.is_empty() {
            let mut short: String = said.chars().take(TRIED_DETAIL_CHARS).collect();
            if said.chars().count() > TRIED_DETAIL_CHARS {
                short.push('…');
            }
            format!("{label}: {short}")
        } else {
            label.to_string()
        };
        Self { provider, model: model.to_string(), why }
    }
}

impl std::fmt::Display for Tried {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {} ({})", self.provider, self.model, self.why)
    }
}

/// `claude claude-opus-5-5 (network), codex gpt-6.1-sol (limit)`.
pub fn tried_list(tried: &[Tried]) -> String {
    tried.iter().map(Tried::to_string).collect::<Vec<_>>().join(", ")
}

/// The hint every message about a turn nothing could take ends with.
pub const PROVIDERS_HINT: &str =
    "/providers shows what can run and why the others cannot (not installed, not logged in, cooling down after a limit, refused); fix that, /providers refresh, and send it again.";

/// The error of a turn whose attempts all failed until nothing usable was left: why nothing is
/// left, which models were tried and why each failed, and where to look.
pub fn exhausted_message(reason: &str, tried: &[Tried]) -> String {
    format!("[error] No model could finish this turn: {reason}. Tried: {}. {PROVIDERS_HINT}", tried_list(tried))
}

/// The tail of the error of a turn stopped by the `/failover max-attempts` cap.
pub fn capped_tail(attempts: u32, tried: &[Tried]) -> String {
    let plural = if attempts == 1 { "" } else { "s" };
    format!(" (stopped after {attempts} attempt{plural}, the /failover max-attempts cap; tried: {}; try again or see /providers)", tried_list(tried))
}

/// The note for a pinned model or provider that failed: the rest of the turn is routed
/// automatically, and the pin stays for the next turn.
pub fn pin_released_note(pin: &str, kind: &ErrorKind) -> String {
    format!("pinned {pin} failed ({}): routing automatically for this turn", failure_label(kind))
}

/// The same for the model or provider a message asked for (`codex`), which is no pin.
pub fn asked_released_note(target: &str, kind: &ErrorKind) -> String {
    format!("{target}, which you asked for, failed ({}): routing automatically for this turn", failure_label(kind))
}

/// How an attempt failed, for the route line of the next one: `codex failed (network)`.
pub fn failed_words(provider: ProviderId, kind: &ErrorKind) -> String {
    format!("{provider} failed ({})", failure_label(kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tried_models_read_as_a_short_list() {
        let tried = [
            Tried::new(ProviderId::Claude, "claude-opus-5-5", &ErrorKind::Network, "connection refused"),
            Tried::new(ProviderId::Codex, "gpt-6.1-sol", &ErrorKind::Quota { resets_at: None }, "usage limit reached"),
            Tried::new(ProviderId::Grok, "grok-4.7", &ErrorKind::Denied, "HTTP 403"),
        ];
        assert_eq!(tried_list(&tried), "claude claude-opus-5-5 (network), codex gpt-6.1-sol (limit), grok grok-4.7 (denied)");
        assert_eq!(tried_list(&[]), "");
        let long = Tried::new(ProviderId::Codex, "gpt-6.1-sol", &ErrorKind::Other, &"x".repeat(100));
        assert_eq!(long.why, format!("error: {}…", "x".repeat(60)));
        assert_eq!(Tried::new(ProviderId::Codex, "gpt-6.1-sol", &ErrorKind::Other, "  ").why, "error");
    }

    #[test]
    fn the_closing_messages_name_every_model_tried_and_the_providers_hint() {
        let tried = [Tried::new(ProviderId::Claude, "claude-opus-5-5", &ErrorKind::Network, "connection refused"), Tried::new(ProviderId::Codex, "gpt-6.1-sol", &ErrorKind::Other, "segmentation\nfault")];
        let all = exhausted_message("every usable model failed or was skipped", &tried);
        assert!(all.starts_with("[error] No model could finish this turn: every usable model failed or was skipped. Tried: claude claude-opus-5-5 (network), codex gpt-6.1-sol (error: segmentation fault). /providers shows"), "{all}");
        assert!(all.ends_with("send it again."));
        assert!(capped_tail(1, &tried[..1]).starts_with(" (stopped after 1 attempt, the"));
        assert_eq!(capped_tail(2, &tried), " (stopped after 2 attempts, the /failover max-attempts cap; tried: claude claude-opus-5-5 (network), codex gpt-6.1-sol (error: segmentation fault); try again or see /providers)");
    }

    #[test]
    fn a_released_pin_says_why_and_for_how_long() {
        assert_eq!(pin_released_note("claude:opus", &ErrorKind::Network), "pinned claude:opus failed (network): routing automatically for this turn");
        assert_eq!(pin_released_note("codex", &ErrorKind::Other), "pinned codex failed (error): routing automatically for this turn");
        assert_eq!(asked_released_note("codex", &ErrorKind::Network), "codex, which you asked for, failed (network): routing automatically for this turn");
        assert_eq!(failed_words(ProviderId::Codex, &ErrorKind::Network), "codex failed (network)");
    }
}
