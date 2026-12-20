//! Why a turn failed.

use super::blocked_answer::BlockedBy;

/// Why a turn failed, as far as the caller needs to react differently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorKind {
    /// Usage limit or rate limit; `resets_at` is the CLI's own wording, if any.
    Quota { resets_at: Option<String> },
    /// Usage limit for one model (or third-party model family on a host like Antigravity);
    /// the provider's other models can still serve. `resets_at` is the CLI's own wording, if any.
    ModelQuota { resets_at: Option<Box<str>> },
    /// The model or feature is not part of the user's plan.
    NotEntitled,
    /// Not logged in, or the login or key expired.
    Auth,
    /// The account has no credit left to pay for the request (DeepSeek's "Insufficient
    /// Balance", an HTTP 402). Every model of that provider fails the same way until the
    /// account is topped up, so a turn fails over and the provider is held.
    OutOfCredit,
    /// The account's plan does not include this CLI at all, so every model fails the same way
    /// until the plan or the login changes (Codex on a ChatGPT plan without Codex in the CLI:
    /// "To use Codex with your ChatGPT plan, upgrade to Plus"). The provider is held.
    PlanExcluded,
    /// The CLI finished with an empty answer.
    Empty,
    /// No output for the whole idle timeout.
    Stalled,
    /// The CLI refuses to run in this directory (Codex outside a git repo, Gemini CLI
    /// in an untrusted workspace). Another provider would work, so a turn fails over.
    UnusableHere,
    /// The CLI itself is retired or too old for the service (Gemini CLI: "This client is no
    /// longer supported ... migrate to Antigravity"). Every model of that provider fails the
    /// same way, so a turn fails over and the provider is skipped for the session.
    Unsupported,
    /// The provider could not be reached or could not serve the request right now: a refused,
    /// reset or timed-out connection, a DNS or TLS failure, an overloaded service or an HTTP 5xx.
    /// Likely passing, so only that model is skipped for the turn.
    Network,
    /// The provider refused this account or request: HTTP 403, "permission denied", "forbidden",
    /// an organisation or region policy. Every model of that provider would likely be refused
    /// too, so the provider is skipped for the turn.
    Denied,
    /// The run stopped empty after a tool was denied because nobody could be asked (your own
    /// tool rules in a non-interactive run). Another model would hit the same rule, so the
    /// turn ends and says how to allow the tool.
    ToolDenied,
    /// The turn's working folder no longer exists (it was moved or deleted), so no CLI could
    /// start there. Every provider would fail the same way, so the turn ends and says so.
    FolderGone,
    /// The model answered that it could not do the work because of its own environment (its
    /// sandbox, permissions, a cancelled tool call, no network, a missing tool). Another
    /// provider's environment usually allows it, so the turn moves to another provider.
    Blocked(BlockedBy),
    /// Anything no rule recognises. A turn still moves on to another model.
    Other,
}

impl ErrorKind {
    /// Whether the failure says the provider could not serve the request at all (no login,
    /// no credit, a limit, a model the plan lacks, a retired CLI, a refused folder) rather
    /// than that the work went wrong. Such a failure costs no retry: the provider or model
    /// is left out and the next one is tried.
    pub fn unavailable(&self) -> bool {
        matches!(self, Self::Quota { .. } | Self::ModelQuota { .. } | Self::NotEntitled | Self::Auth | Self::OutOfCredit | Self::PlanExcluded | Self::UnusableHere | Self::Unsupported)
    }
}
