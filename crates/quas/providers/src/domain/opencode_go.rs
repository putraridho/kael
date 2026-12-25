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
    /// It did not answer, or not in a way Kael reads.
    Unknown,
}

/// Whether `error` may be a limit, whose end only the usage page knows. "No credit" is one too:
/// the plan's address spends credit only past a used-up allowance.
pub fn asks_usage(error: &TurnError) -> bool {
    matches!(error.kind, ErrorKind::Quota { .. } | ErrorKind::OutOfCredit)
}

/// `error` without `key`, should the service ever repeat it: the text reaches logs, the screen
/// and the next model's prompt.
pub fn without_key(error: TurnError, key: &str) -> TurnError {
    TurnError { message: error.message.replace(key, "[key]"), ..error }
}

/// `error` as a failure without the plan: every model fails until there is one.
pub fn without_plan(error: TurnError) -> TurnError {
    let lower = error.message.to_ascii_lowercase();
    if lower.contains("subscription") && lower.contains("required") {
        return TurnError { kind: ErrorKind::PlanExcluded, ..error };
    }
    error
}

/// The limit `error` read against `usage`:
///
/// - an allowance is used up: the whole plan waits until the last one of those starts again;
/// - none is, and the text speaks of one model: only that model waits (a budget the person set);
/// - none is, and the text names no limit of the plan or a budget: too many requests at once,
///   which passes by itself, so nothing waits for long.
pub fn settle(error: TurnError, usage: &Usage, now_s: u64) -> TurnError {
    let kind = match usage {
        Usage::NoPlan => ErrorKind::PlanExcluded,
        Usage::Unknown => return error,
        Usage::Meters(meters) if meters.iter().any(|m| m.used_up) => {
            let last = meters.iter().filter(|m| m.used_up).filter_map(|m| m.resets_at).max();
            ErrorKind::Quota { resets_at: last.map(|at| wait_words(at.saturating_sub(now_s))) }
        }
        Usage::Meters(_) if error.kind == ErrorKind::OutOfCredit => return error,
        Usage::Meters(_) => {
            let lower = error.message.to_ascii_lowercase();
            if lower.contains("for this model") {
                ErrorKind::ModelQuota { resets_at: None }
            } else if lower.contains("usage limit") || lower.contains("budget") {
                return error;
            } else {
                ErrorKind::Network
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
        assert_eq!(kind("API Error: Request rejected (429) · Too many requests"), ErrorKind::Network);
    }

    #[test]
    fn no_credit_left_is_the_limit_it_came_after() {
        let error = TurnError::new(ErrorKind::OutOfCredit, "API Error: 402 Insufficient balance");
        assert!(asks_usage(&error));
        assert_eq!(settle(error.clone(), &meters(&[(true, 3_600)]), NOW).kind, ErrorKind::Quota { resets_at: Some("in 1h".into()) });
        assert_eq!(settle(error.clone(), &meters(&[(false, 3_600)]), NOW), error);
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
        assert_eq!(without_plan(refused).kind, ErrorKind::PlanExcluded);
        let other = TurnError::new(ErrorKind::Denied, "API Error: 403 not available in your region");
        assert_eq!(without_plan(other.clone()), other);
    }
}
