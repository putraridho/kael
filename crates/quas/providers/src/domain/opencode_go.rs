//! What a failed turn on OpenCode's Go plan means. The plan's error text names no reset time and
//! its usage page does, so a limit is read from both. Pure: the page is asked in
//! `infrastructure/opencode_go/usage`.

use kael_backend::{ErrorKind, TurnError};

/// One of the plan's allowances (5 hours, a week, a month).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Meter {
    pub used_up: bool,
    /// When it starts again (epoch seconds).
    pub resets_at: Option<u64>,
}

/// What the plan's usage page answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Usage {
    Meters(Vec<Meter>),
    /// The key's workspace has no Go plan.
    NoPlan,
    /// OpenCode does not take the key.
    BadKey,
    /// It did not answer, or not in a way Kael reads.
    Unknown,
}

/// Whether the usage page can say more of `error`. It may be a limit, whose end only that page knows.
/// "No credit" is one too: the plan's address spends credit only past a used-up allowance. And
/// OpenCode answers with the status of a refused key for more than that.
pub fn asks_usage(error: &TurnError) -> bool {
    matches!(error.kind, ErrorKind::Quota { .. } | ErrorKind::OutOfCredit | ErrorKind::Auth)
}

/// `error` without `key`, should the service ever repeat it: the text reaches logs, the screen
/// and the next model's prompt.
pub fn without_key(error: TurnError, key: &str) -> TurnError {
    TurnError { message: error.message.replace(key, "[key]"), ..error }
}

/// Whether `text` says that the key has no Go plan ("OpenCode Go subscription required."). A 403
/// alone does not: a proxy or a region rule answers with one too.
pub fn says_no_plan(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("subscription") && lower.contains("required")
}

/// Whether `text` says that the plan no longer has the model: OpenCode's "Model glm-5 is not
/// supported", which it sends as a 401 like a refused key, or Claude Code's words for a 404.
fn says_no_such_model(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let words: Vec<&str> = lower.split_whitespace().collect();
    let named = |end: &[&str]| words.windows(2 + end.len()).any(|w| w[0].trim_end_matches(':').ends_with("model") && w[2..].iter().zip(end).all(|(word, want)| word.starts_with(want)));
    lower.contains("issue with the selected model") || named(&["is", "not", "supported"]) || named(&["not", "found"])
}

/// `error` as what its text says of the plan: there is none, so every model fails, or it lacks the
/// turn's model, so only that one does.
pub fn as_the_plan_says(error: TurnError) -> TurnError {
    let kind = match &error.kind {
        _ if says_no_plan(&error.message) => ErrorKind::PlanExcluded,
        ErrorKind::Auth | ErrorKind::Denied | ErrorKind::Other if says_no_such_model(&error.message) => ErrorKind::NotEntitled,
        kind => kind.clone(),
    };
    TurnError { kind, ..error }
}

/// Whether OpenCode refused `error`'s turn for where it came from. That stays so for a while.
pub fn refused_region(error: &TurnError) -> bool {
    let lower = error.message.to_ascii_lowercase();
    error.kind == ErrorKind::Denied && ["region", "country", "countries", "territory"].iter().any(|word| lower.contains(word))
}

/// The failure `error` read against `usage`:
///
/// - the key is refused when the page refuses it too or doesn't answer; with a key that works,
///   OpenCode turned this turn down;
/// - an allowance is used up: the whole plan waits until the last one of those starts again;
/// - the text speaks of one model: only that model waits (a budget the person set);
/// - the text only says too many requests at once: that passes by itself, so nothing waits for long;
/// - anything else is a limit whose end nobody told, since the page may be behind the error.
pub fn settle(error: TurnError, usage: &Usage, now_s: u64) -> TurnError {
    let untold = match &error.kind {
        ErrorKind::Quota { .. } => error.kind.clone(),
        _ => ErrorKind::Quota { resets_at: None },
    };
    let kind = match usage {
        Usage::NoPlan => ErrorKind::PlanExcluded,
        Usage::Meters(meters) if meters.iter().any(|m| m.used_up) => {
            let last = meters.iter().filter(|m| m.used_up).filter_map(|m| m.resets_at).max();
            ErrorKind::Quota { resets_at: last.map(|at| wait_words(at.saturating_sub(now_s))) }
        }
        Usage::Unknown | Usage::BadKey if error.kind == ErrorKind::Auth => ErrorKind::Auth,
        Usage::Meters(_) if error.kind == ErrorKind::Auth => ErrorKind::Denied,
        _ if error.kind == ErrorKind::OutOfCredit => untold,
        Usage::Unknown | Usage::BadKey => untold,
        Usage::Meters(_) => {
            let lower = error.message.to_ascii_lowercase();
            let says = |words: &[&str]| words.iter().any(|w| lower.contains(w));
            if says(&["for this model"]) {
                ErrorKind::ModelQuota { resets_at: None }
            } else if says(&["too many requests", "rate limit"]) && !says(&["usage limit", "budget", "quota", "hour", "week", "month"]) {
                ErrorKind::Network
            } else {
                untold
            }
        }
    };
    TurnError { kind, ..error }
}

/// "in 3d 4h 10m", rounded up to the minute: a form the cooldowns read back.
fn wait_words(secs: u64) -> String {
    let minutes = secs.div_ceil(60).max(1);
    let parts = [(minutes / 1440, "d"), (minutes / 60 % 24, "h"), (minutes % 60, "m")];
    let shown: Vec<String> = parts.iter().filter(|(n, _)| *n > 0).map(|(n, unit)| format!("{n}{unit}")).collect();
    format!("in {}", shown.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::reset_time::parsed_cooldown_ms_in;

    const NOW: u64 = 1_800_000_000;

    fn limit(message: &str) -> TurnError {
        TurnError::new(ErrorKind::Quota { resets_at: None }, message)
    }

    fn meters(list: &[(bool, u64)]) -> Usage {
        Usage::Meters(list.iter().map(|(used_up, left)| Meter { used_up: *used_up, resets_at: Some(NOW + left) }).collect())
    }

    #[test]
    fn a_used_up_allowance_pauses_the_plan_until_the_last_of_them_starts_again() {
        let error = limit("API Error: Request rejected (429) · Go usage limit exceeded");
        assert!(asks_usage(&error));
        let settled = settle(error, &meters(&[(true, 7_990), (true, 200_000), (false, 900_000)]), NOW);
        assert_eq!(settled.kind, ErrorKind::Quota { resets_at: Some("in 2d 7h 34m".into()) });
        assert!(settled.message.contains("Go usage limit exceeded"), "people still read the service's words");
        let wait = |text: &str| parsed_cooldown_ms_in(Some(text), NOW * 1000, &|_, _| None, &|_| false);
        assert_eq!(wait("in 2d 7h 34m"), Some((((2 * 24 + 7) * 60) + 34) * 60_000), "the cooldowns read these words");
        assert_eq!(wait_words(1), "in 1m");
        assert_eq!(wait_words(3_600), "in 1h");
    }

    #[test]
    fn with_allowance_left_a_limit_is_a_models_budget_or_a_passing_throttle() {
        let free = meters(&[(false, 60), (false, 60)]);
        let kind = |message: &str| settle(limit(message), &free, NOW).kind;
        assert_eq!(kind("429 A budget policy for this model has been reached."), ErrorKind::ModelQuota { resets_at: None });
        assert_eq!(kind("429 Policy budget exceeded"), ErrorKind::Quota { resets_at: None });
        assert_eq!(kind("429 Go usage limit exceeded"), ErrorKind::Quota { resets_at: None }, "the page may be behind the error");
        for named in ["Weekly limit reached", "Monthly limit reached", "5-hour limit reached", "quota exceeded", "Limit reached", "Too Many Requests: weekly limit reached"] {
            assert_eq!(kind(&format!("429 {named}")), ErrorKind::Quota { resets_at: None }, "{named}");
        }
        assert_eq!(kind("API Error: Request rejected (429) · Too many requests"), ErrorKind::Network);
        assert_eq!(kind("429 Rate limit exceeded, slow down"), ErrorKind::Network);
    }

    #[test]
    fn a_key_that_the_page_takes_is_not_refused() {
        let error = TurnError::new(ErrorKind::Auth, "Failed to authenticate. API Error: 401 Your workspace has reached its monthly spending limit");
        assert!(asks_usage(&error));
        for (usage, want) in [
            (Usage::BadKey, ErrorKind::Auth),
            (Usage::Unknown, ErrorKind::Auth),
            (Usage::NoPlan, ErrorKind::PlanExcluded),
            (meters(&[(false, 60)]), ErrorKind::Denied),
            (meters(&[(true, 3_600)]), ErrorKind::Quota { resets_at: Some("in 1h".into()) }),
        ] {
            assert_eq!(settle(error.clone(), &usage, NOW).kind, want, "{usage:?}");
        }
    }

    #[test]
    fn no_credit_left_is_the_limit_it_came_after() {
        let error = TurnError::new(ErrorKind::OutOfCredit, "API Error: 402 Insufficient balance");
        assert!(asks_usage(&error));
        assert_eq!(settle(error.clone(), &meters(&[(true, 3_600)]), NOW).kind, ErrorKind::Quota { resets_at: Some("in 1h".into()) });
        for untold in [meters(&[(false, 3_600)]), Usage::Unknown, Usage::BadKey] {
            assert_eq!(settle(error.clone(), &untold, NOW).kind, ErrorKind::Quota { resets_at: None }, "{untold:?}");
        }
    }

    #[test]
    fn a_key_the_service_repeats_is_taken_out() {
        let error = TurnError::new(ErrorKind::Auth, "401 Invalid API key: oc_sk_secret (oc_sk_secret)");
        assert_eq!(without_key(error, "oc_sk_secret").message, "401 Invalid API key: [key] ([key])");
    }

    #[test]
    fn an_unknown_usage_changes_nothing_and_no_plan_holds_the_provider() {
        let error = limit("429 Go usage limit exceeded");
        assert_eq!(settle(error.clone(), &Usage::Unknown, NOW), error);
        assert_eq!(settle(error, &Usage::NoPlan, NOW).kind, ErrorKind::PlanExcluded);
        let refused = TurnError::new(ErrorKind::Denied, "API Error: 403 An active OpenCode Go subscription is required to use OpenCode Go models.");
        assert!(!asks_usage(&refused));
        assert_eq!(as_the_plan_says(refused).kind, ErrorKind::PlanExcluded);
        let other = TurnError::new(ErrorKind::Denied, "API Error: 403 not available in your region");
        assert_eq!(as_the_plan_says(other.clone()), other);
    }

    #[test]
    fn a_model_that_left_the_plan_is_no_refused_key() {
        let kind = |kind, text: &str| as_the_plan_says(TurnError::new(kind, text)).kind;
        for text in [
            r#"Failed to authenticate. API Error: 401 {"type":"error","error":{"type":"ModelError","message":"Model glm-5 is not supported"}}"#,
            "API Error: 401 Model glm-5 is not supported",
            "There's an issue with the selected model (glm-5). It may not exist or you may not have access to it.",
            "API Error: 404 model: glm-5 not found",
        ] {
            assert_eq!(kind(ErrorKind::Auth, text), ErrorKind::NotEntitled, "{text}");
            assert_eq!(kind(ErrorKind::Other, text), ErrorKind::NotEntitled, "{text}");
            assert_eq!(kind(ErrorKind::Network, text), ErrorKind::Network);
        }
        for text in ["API Error: 401 Invalid API key.", "API Error: 400 this model does not take images: input is not supported", "file not found"] {
            assert_eq!(kind(ErrorKind::Auth, text), ErrorKind::Auth, "{text}");
        }
    }

    #[test]
    fn a_refusal_that_names_a_place_is_told_from_the_others() {
        let denied = |message: &str| TurnError::new(ErrorKind::Denied, message);
        assert!(refused_region(&denied("API Error: 403 This model is not available in your region.")));
        assert!(refused_region(&denied("403 unsupported_country_region_territory")));
        assert!(!refused_region(&denied("API Error: 403 Forbidden")));
        assert!(!refused_region(&limit("429 limit reached in this region")));
    }
}
