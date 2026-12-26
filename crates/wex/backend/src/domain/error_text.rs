//! Reading a CLI's error text: which failures callers act on, and the reset time of a limit.

use super::error_kind::ErrorKind;
use kael_shared::domain::limit_notice::is_limit_phrase;

/// True when `needle` (a number) appears in `hay` not glued to other digits or
/// letters, so "429" matches "HTTP 429" but not "a4291b".
pub fn has_token(hay: &str, needle: &str) -> bool {
    hay.match_indices(needle).any(|(i, _)| {
        let before = hay[..i].chars().next_back();
        let after = hay[i + needle.len()..].chars().next();
        !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
    })
}

/// The "resets ..." tail of a limit message ("resets 3pm", "resets Nov 24", "resets 5pm
/// (Asia/Jakarta)"), Codex's "try again at 5:00 PM.", or the epoch in the older
/// "... limit reached|<epoch>" form. Kept as the CLI's own wording.
pub fn resets_tail(message: &str) -> Option<String> {
    let lower = message.to_ascii_lowercase();
    for marker in ["resets", "try again at"] {
        let Some(i) = lower.find(marker) else { continue };
        let tail = message[i + marker.len()..].lines().next().unwrap_or("");
        let tail = tail.trim().trim_start_matches([':', '-']).trim().trim_end_matches('.').trim();
        return (!tail.is_empty()).then(|| tail.chars().take(80).collect());
    }
    let (_, epoch) = lower.split_once("limit reached|")?;
    let digits: String = epoch.chars().take_while(char::is_ascii_digit).collect();
    (!digits.is_empty()).then_some(digits)
}

/// Why a saved conversation of a provider's CLI is not gone on with: it could still use a folder
/// that the person took back or never said yes to. Another one can be started in its place.
pub const KEEPS_OLD_FOLDERS: &str = "the saved thread can still use a folder that has no yes now";

/// Why a saved conversation of a provider's CLI is not gone on with: the CLI has it no longer, or
/// not the one it is a copy of. Another one can be started in its place.
pub const LOST_THREAD: &str = "the provider no longer has this conversation";

/// Why the provider's CLI made no copy of a conversation it was told to go on in a copy of.
pub const CANT_COPY: &str = "this CLI can't copy one of its chats";

/// True when `lower` contains any of `phrases`.
pub fn has_any(lower: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| lower.contains(p))
}

/// Matches only PHRASES a CLI uses for these failures, never a bare word: error
/// text routinely mentions "quota", "upgrade" or "expired" in other senses, and a
/// wrong match would mark a provider unusable or stop failover.
fn is_quota_text(lower: &str) -> bool {
    is_limit_phrase(lower)
        || has_any(lower, &["resource_exhausted", "too many requests"])
        || (lower.contains("rate limit")
            && (has_any(lower, &["exceed", "reached", "too many"]) || has_token(lower, "hit")))
        || (lower.contains("quota") && has_any(lower, &["exceed", "exhaust", "reached", "insufficient"]))
        || has_token(lower, "429")
}

fn is_entitlement_text(lower: &str) -> bool {
    let about_the_plan = has_any(lower, &["plan", "subscription", "tier", "account"]);
    has_any(lower, &["not supported when using", "not available on your plan"])
        || (about_the_plan && has_any(lower, &["upgrade your", "upgrade to a", "not included in your"]))
}

/// The account cannot pay: DeepSeek's "Insufficient Balance", Anthropic's "credit balance is
/// too low", an HTTP 402. "insufficient quota" stays a limit (see [`is_quota_text`]).
fn is_out_of_credit_text(lower: &str) -> bool {
    const PHRASES: [&str; 9] = [
        "insufficient balance",
        "insufficient_balance",
        "insufficient credit",
        "insufficient funds",
        "credit balance is too low",
        "out of credits",
        "no credits remaining",
        "payment required",
        "billing hard limit",
    ];
    has_any(lower, &PHRASES) || has_status(lower, &["402"])
}

/// A CLI that has no key at all says so in these words ("API key required").
const NO_KEY_PHRASES: [&str; 7] =
    ["api key required", "api key is required", "api key is missing", "api key not found", "api key not set", "missing api key", "no api key"];

fn is_auth_text(lower: &str) -> bool {
    has_token(lower, "401")
        || has_token(lower, "unauthorized")
        || has_any(lower, &["not logged in", "please log in", "invalid api key", "login expired", "session expired"])
        || has_any(lower, &NO_KEY_PHRASES)
        || has_any(lower, &["authentication failed", "authentication required", "authentication error"])
        || (lower.contains("token") && lower.contains("expired"))
}

/// "I will not run here": a workspace-trust or git-repository check. Codex says
/// "Not inside a trusted directory and --skip-git-repo-check was not specified" and
/// Gemini CLI "is not running in a trusted directory ... --skip-trust".
fn is_unusable_here_text(lower: &str) -> bool {
    ["trusted directory", "trusted folder", "trusted workspace", "untrusted", "skip-git-repo-check", "skip-trust"]
        .iter()
        .any(|p| lower.contains(p))
}

/// Words that say a number in the text is an HTTP status, so "HTTP 503" and "status code: 502"
/// count but "read 500 lines" does not.
const STATUS_WORDS: [&str; 6] = ["http", "status", "api error", "error code", "response code", "statuscode"];

/// True when one of `codes` appears as a number of its own and the text says it is a status.
fn has_status(lower: &str, codes: &[&str]) -> bool {
    codes.iter().any(|code| has_token(lower, code)) && has_any(lower, &STATUS_WORDS)
}

/// The provider could not be reached or could not serve right now. Phrases only: "timeout",
/// "connection" and "overloaded" alone turn up in ordinary code and tool output.
fn is_network_text(lower: &str) -> bool {
    const PHRASES: [&str; 37] = [
        "connection refused",
        "connection reset",
        "connection closed",
        "connection aborted",
        "connection timed out",
        "connection error",
        "failed to connect",
        "econnrefused",
        "econnreset",
        "etimedout",
        "enotfound",
        "eai_again",
        "network error",
        "network is unreachable",
        "socket hang up",
        "dns error",
        "failed to lookup address",
        "could not resolve host",
        "name resolution",
        "getaddrinfo",
        "error sending request",
        "fetch failed",
        "stream disconnected",
        "request timed out",
        "operation timed out",
        "read timed out",
        "timed out waiting for",
        "deadline_exceeded",
        "tls handshake",
        "ssl handshake",
        "certificate verify failed",
        "overloaded_error",
        "service unavailable",
        "bad gateway",
        "gateway timeout",
        "internal server error",
        "temporarily unavailable",
    ];
    const OVERLOADED: [&str; 5] = ["is overloaded", "is currently overloaded", "are overloaded", "server overloaded", "model overloaded"];
    has_any(lower, &PHRASES) || has_any(lower, &OVERLOADED) || has_status(lower, &["500", "502", "503", "504", "529"])
}

/// The provider refused this account or request on purpose: a 403, a permission or an
/// organisation, region or account policy. Phrases only: "forbidden" and "denied" alone name
/// ordinary things ("forbidden characters", "denied list").
fn is_denied_text(lower: &str) -> bool {
    const PHRASES: [&str; 22] = [
        "permission denied",
        "permission_denied",
        "access denied",
        "access_denied",
        "403 forbidden",
        "forbidden:",
        "access forbidden",
        "request forbidden",
        "is forbidden",
        "do not have permission",
        "don't have permission",
        "does not have permission",
        "insufficient permissions",
        "insufficient_permissions",
        "not allowed to access",
        "blocked by your organization",
        "disabled by your organization",
        "your organization does not allow",
        "organization has been disabled",
        "account has been suspended",
        "unsupported_country_region_territory",
        "not available in your region",
    ];
    has_any(lower, &PHRASES) || has_status(lower, &["403"])
}

/// The kind of an error that no quota, plan, login or CLI-specific rule claimed: a blocked
/// request, a network failure, or [`ErrorKind::Other`]. Backends call this last.
pub fn classify_fallback(message: &str) -> ErrorKind {
    let lower = message.to_lowercase().replace('\u{2019}', "'");
    if is_denied_text(&lower) {
        ErrorKind::Denied
    } else if is_network_text(&lower) {
        ErrorKind::Network
    } else {
        ErrorKind::Other
    }
}

/// The shared rules alone: [`classify_common`], then [`classify_fallback`]. For a backend with
/// no wording of its own.
pub fn classify(message: &str) -> ErrorKind {
    classify_common(message).unwrap_or_else(|| classify_fallback(message))
}

/// Whether a provider rejected the requested model identifier.
pub fn is_unknown_model(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    has_any(&lower, &["unknown model", "unknown_model", "model not found", "model_not_found", "invalid model id", "invalid model identifier", "no such model"])
}

/// Phrases every CLI uses for the errors callers act on. Backends call this first
/// so quota, plan, login and "cannot run here" failures read the same whichever
/// CLI said them.
pub fn classify_common(message: &str) -> Option<ErrorKind> {
    let lower = message.to_lowercase().replace('\u{2019}', "'");
    if is_out_of_credit_text(&lower) {
        Some(ErrorKind::OutOfCredit)
    } else if is_quota_text(&lower) {
        Some(ErrorKind::Quota { resets_at: resets_tail(message) })
    } else if is_unknown_model(message) || is_entitlement_text(&lower) {
        Some(ErrorKind::NotEntitled)
    } else if is_auth_text(&lower) {
        Some(ErrorKind::Auth)
    } else if is_unusable_here_text(&lower) {
        Some(ErrorKind::UnusableHere)
    } else if lower.contains(EMPTY_ANSWER) {
        Some(ErrorKind::Empty)
    } else {
        None
    }
}

/// What Kael itself says of an ACP agent or the Gemini CLI that ended without a word.
pub(crate) const EMPTY_ANSWER: &str = "the cli returned an empty response";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_quota_phrases() {
        let quota = |m: &str| matches!(classify_common(m), Some(ErrorKind::Quota { .. }));
        assert!(quota("You've hit your weekly limit"));
        assert!(quota("Usage limit reached"));
        assert!(quota("rate limit exceeded"));
        assert!(quota("Quota exceeded for this project"));
        assert!(quota("HTTP 429 Too Many Requests"));
        assert_eq!(
            classify_common("You've hit your session limit · resets 5pm (Asia/Jakarta)"),
            Some(ErrorKind::Quota { resets_at: Some("5pm (Asia/Jakarta)".into()) })
        );
        assert_eq!(
            classify_common("Claude AI usage limit reached|1794853451"),
            Some(ErrorKind::Quota { resets_at: Some("1794853451".into()) })
        );
        assert_eq!(classify_common("quota exceeded"), Some(ErrorKind::Quota { resets_at: None }));
    }

    #[test]
    fn real_claude_limit_notices_are_quota_with_their_reset_time() {
        let quota = |resets: Option<&str>| Some(ErrorKind::Quota { resets_at: resets.map(String::from) });
        for (text, resets) in [
            ("5-hour limit reached \u{2219} resets 3pm", Some("3pm")),
            ("Weekly limit reached \u{2219} resets Nov 24", Some("Nov 24")),
            ("Opus weekly limit reached", None),
            ("You've hit your session limit \u{b7} resets 5pm (Asia/Jakarta)", Some("5pm (Asia/Jakarta)")),
            ("You\u{2019}ve hit your session limit \u{b7} resets 5pm (Asia/Jakarta)", Some("5pm (Asia/Jakarta)")),
            ("Claude AI usage limit reached|1794853451", Some("1794853451")),
            ("5-hour limit reached|1794853451", Some("1794853451")),
            ("Approaching usage limit", None),
            ("limit reached", None),
            ("You have reached your weekly limit", None),
            ("You've reached your usage limit \u{b7} resets 9am", Some("9am")),
            ("monthly limit \u{2219} resets Dec 1", Some("Dec 1")),
        ] {
            assert_eq!(classify_common(text), quota(resets), "{text:?}");
        }
    }

    #[test]
    fn common_entitlement_and_auth_phrases() {
        assert_eq!(classify_common("model is not supported when using ChatGPT"), Some(ErrorKind::NotEntitled));
        assert_eq!(classify_common("Not available on your plan"), Some(ErrorKind::NotEntitled));
        assert_eq!(classify_common("Please upgrade your plan to continue"), Some(ErrorKind::NotEntitled));
        assert_eq!(classify_common("401 Unauthorized"), Some(ErrorKind::Auth));
        assert_eq!(classify_common("Not logged in"), Some(ErrorKind::Auth));
        assert_eq!(classify_common("token expired"), Some(ErrorKind::Auth));
        assert_eq!(classify_common("Please log in again"), Some(ErrorKind::Auth));
    }

    #[test]
    fn an_account_without_credit_is_out_of_credit_and_a_missing_key_is_a_login_failure() {
        for text in [
            "dsh ACP: Internal error: turn failed: Insufficient Balance (request_id: 4ac931a4)",
            "Your credit balance is too low to access the Anthropic API",
            "HTTP 402 Payment Required",
            "API error: status 402",
        ] {
            assert_eq!(classify_common(text), Some(ErrorKind::OutOfCredit), "{text:?}");
            assert!(ErrorKind::OutOfCredit.unavailable());
        }
        for text in ["API key required", "Error: API key is required to continue", "No API key found"] {
            assert_eq!(classify_common(text), Some(ErrorKind::Auth), "{text:?}");
        }
        assert_eq!(classify_common("insufficient quota"), Some(ErrorKind::Quota { resets_at: None }), "a quota is a limit, not a balance");
        assert_eq!(classify_common("read 402 lines of the balance sheet"), None);
    }

    #[test]
    fn only_failures_that_never_served_the_request_are_unavailable() {
        for kind in [ErrorKind::Quota { resets_at: None }, ErrorKind::NotEntitled, ErrorKind::Auth, ErrorKind::OutOfCredit, ErrorKind::UnusableHere, ErrorKind::Unsupported] {
            assert!(kind.unavailable(), "{kind:?}");
        }
        for kind in [ErrorKind::Empty, ErrorKind::Stalled, ErrorKind::Network, ErrorKind::Denied, ErrorKind::ToolDenied, ErrorKind::FolderGone, ErrorKind::Other] {
            assert!(!kind.unavailable(), "{kind:?}");
        }
    }

    #[test]
    fn cannot_run_here_wording_is_unusable_here() {
        let here = |m: &str| classify_common(m) == Some(ErrorKind::UnusableHere);
        assert!(here("Not inside a trusted directory and --skip-git-repo-check was not specified."));
        assert!(here(
            "Gemini CLI is not running in a trusted directory. To proceed, either use `--skip-trust`, set the \
             `GEMINI_CLI_TRUST_WORKSPACE=true` environment variable, or trust this directory in interactive mode."
        ));
        assert!(here("this is an untrusted workspace"));
        assert!(matches!(classify_common("usage limit, resets 5pm"), Some(ErrorKind::Quota { .. })));
        assert_eq!(classify_common("please log in"), Some(ErrorKind::Auth));
    }

    #[test]
    fn network_and_server_failures_are_network() {
        for text in [
            "error sending request for url (https://api.openai.com/v1/responses): connection refused",
            "Connection reset by peer (os error 104)",
            "connect ECONNREFUSED 127.0.0.1:443",
            "Error: read ECONNRESET",
            "getaddrinfo ENOTFOUND api.anthropic.com",
            "dns error: failed to lookup address information: Name or service not known",
            "curl: (6) Could not resolve host: api.x.ai",
            "Request timed out.",
            "operation timed out after 30000 ms",
            "TLS handshake eof",
            "SSL certificate verify failed",
            "stream disconnected before completion: Transport error",
            "TypeError: fetch failed",
            "API Error: 529 {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}",
            "The model is overloaded. Please try again later.",
            "That model is currently overloaded with other requests.",
            "API Error: 500 {\"type\":\"api_error\",\"message\":\"Internal server error\"}",
            "HTTP 502",
            "unexpected status 503",
            "status code: 504",
            "503 Service Unavailable",
            "502 Bad Gateway",
            "socket hang up",
            "DEADLINE_EXCEEDED: the request took too long",
        ] {
            assert_eq!(classify(text), ErrorKind::Network, "{text:?}");
        }
    }

    #[test]
    fn refusals_of_the_account_or_request_are_denied() {
        for text in [
            "HTTP 403",
            "status 403: you cannot use this model",
            "403 Forbidden",
            "Forbidden: this key cannot call this endpoint",
            "Permission denied",
            "PERMISSION_DENIED: Gemini API has not been used in project",
            "Access denied for this organization",
            "You do not have permission to use this model",
            "The caller does not have permission",
            "insufficient permissions for this operation",
            "This request is blocked by your organization's policy",
            "Your organization has been disabled.",
            "Your account has been suspended",
            "unsupported_country_region_territory",
            "Claude is not available in your region",
        ] {
            assert_eq!(classify(text), ErrorKind::Denied, "{text:?}");
        }
    }

    #[test]
    fn network_and_denied_never_match_ordinary_words() {
        for text in [
            "segmentation fault",
            "read 500 lines from src/main.rs",
            "the test timed out",
            "timeout setting is 30s",
            "overloaded function `run` has no matching signature",
            "connection pool size is 10",
            "the server module was refactored",
            "forbidden characters in file name",
            "the denied list is empty",
            "permissions were updated in the README",
            "port 5030 is in use",
            "request id 4031",
            "error 403x in the parser",
        ] {
            assert_eq!(classify(text), ErrorKind::Other, "{text:?}");
        }
    }

    #[test]
    fn the_older_rules_win_over_network_and_denied() {
        assert!(matches!(classify("429 Too Many Requests: server overloaded"), ErrorKind::Quota { .. }));
        assert_eq!(classify("401 Unauthorized: permission denied"), ErrorKind::Auth);
        assert_eq!(classify("model not available on your plan (403)"), ErrorKind::NotEntitled);
        assert_eq!(classify("authentication failed or timed out"), ErrorKind::Auth);
        assert_eq!(classify_fallback("Not logged in"), ErrorKind::Other, "the fallback alone knows only its own kinds");
    }

    #[test]
    fn common_ignores_unrelated_text() {
        assert_eq!(classify_common("segmentation fault"), None);
        assert_eq!(classify_common("read 14291 bytes"), None);
        assert_eq!(classify_common(""), None);
    }

    #[test]
    fn common_matches_phrases_and_never_bare_words() {
        use ErrorKind::{Auth, NotEntitled};
        let kind = |m: &str| classify_common(m).map(|k| match k {
            ErrorKind::Quota { .. } => "quota",
            NotEntitled => "entitled",
            Auth => "auth",
            ErrorKind::UnusableHere => "here",
            _ => "other",
        });
        let should_match = [
            ("quota", "You have hit your usage limit"),
            ("quota", "You've hit your session limit"),
            ("quota", "rate limit exceeded"),
            ("quota", "Rate limit reached for requests"),
            ("quota", "we hit the rate limit"),
            ("quota", "quota exceeded"),
            ("quota", "you have exhausted your quota"),
            ("quota", "insufficient quota"),
            ("quota", "RESOURCE_EXHAUSTED: try later"),
            ("quota", "Too Many Requests"),
            ("quota", "status 429"),
            ("entitled", "model is not supported when using ChatGPT"),
            ("entitled", "Not available on your plan"),
            ("entitled", "Upgrade your subscription to use this model"),
            ("entitled", "upgrade to a paid tier"),
            ("entitled", "Grok Build is not included in your X Premium plan"),
            ("auth", "HTTP 401"),
            ("auth", "Unauthorized"),
            ("auth", "Not logged in"),
            ("auth", "Please log in again"),
            ("auth", "Invalid API key"),
            ("auth", "authentication failed or timed out"),
            ("auth", "Authentication required"),
            ("auth", "the OAuth token has expired"),
            ("auth", "login expired"),
            ("auth", "Your session expired"),
        ];
        for (want, text) in should_match {
            assert_eq!(kind(text), Some(want), "{text:?}");
        }
        let must_not_match = [
            "the upgrade guide is in docs/upgrading.md",
            "upgrade the dependency to 2.0",
            "expired cache entries were removed",
            "quota calculation function",
            "authenticate the user in the handler",
            "authentication module not found",
            "the rate limit middleware is missing",
            "rate limit handling for the client",
            "when the timer resets the counter goes to zero",
            "resets the state of the form",
            "the resets handler",
            "limit the query to 10 rows",
            "reached your destination in 10 minutes",
            "file not included in the build",
            "error 4010 in module",
            "request id 14290",
        ];
        for text in must_not_match {
            assert_eq!(kind(text), None, "{text:?}");
        }
    }
}
