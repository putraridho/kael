//! Session-state checks: extra-credit models, cooldowns, blocked providers.

use kael_providers::domain::availability::State;
use kael_providers::domain::usability::plan_includes_extra_credits;
use kael_shared::ProviderId;

use super::{check, steps, Check, Inputs, Severity};

/// Claude is ready, extra-credit models are off, and the plan is not Max or Ultra (they
/// include them), so say why Fable-class models are skipped.
pub(super) fn credits_check(inputs: &Inputs) -> Option<Check> {
    if inputs.allow_credits {
        return None;
    }
    let claude = inputs.avail.iter().find(|a| a.provider == ProviderId::Claude && a.state == State::Ready)?;
    if claude.plan.as_deref().is_some_and(plan_includes_extra_credits) {
        return None;
    }
    Some(check(
        "credits",
        "Extra-credit models are skipped",
        Severity::Info,
        "Models billed as extra credits (such as Fable) are picked only on a Claude Max or Ultra plan, which include them.",
        Vec::new(),
    ))
}

/// Settings Kael no longer reads, still set: they do nothing, so say what replaces each.
pub(super) fn retired_check(retired: &[(&str, &str)], env_path: &str) -> Option<Check> {
    (!retired.is_empty()).then(|| {
        let names = retired.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", ");
        let detail = retired.iter().map(|(name, instead)| format!("{name}: {instead}")).collect::<Vec<_>>().join("\n");
        check(
            "retired",
            format!("No longer read: {names}"),
            Severity::Warn,
            format!("Kael ignores these now and starts with its defaults.\n{detail}"),
            vec![format!("Remove them from {env_path} or your shell")],
        )
    })
}

pub(super) fn cooldown_check(lines: &[String]) -> Option<Check> {
    (!lines.is_empty()).then(|| {
        check("cooldowns", "Providers are cooling down", Severity::Info, lines.join("\n"), steps(&["Nothing to do: they come back on their own when the limit resets"]))
    })
}

pub(super) fn blocked_check(blocked: &[(ProviderId, String)]) -> Option<Check> {
    (!blocked.is_empty()).then(|| {
        let detail = blocked.iter().map(|(p, why)| format!("{p}: {why}")).collect::<Vec<_>>().join("\n");
        check("blocked", "Providers are skipped for this session", Severity::Info, detail, Vec::new())
    })
}
