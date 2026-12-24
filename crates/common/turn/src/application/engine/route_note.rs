//! The record of why an attempt went to its model: the rule, what shaped the chain, the task
//! and the judgment's confidence, and every provider's quota as read when the route was decided.
//! The turn's report carries its last attempt's, and the audit log keeps it beside the turn.

use kael_catalog::domain::model_table::TaskType;
use kael_routing::domain::decide::{SignalSource, Signals};
use kael_shared::domain::route_note::{hundredths, quota_rows, QuotaSeen, RouteNote};
use kael_shared::ALL_PROVIDERS;
use super::Engine;

/// The rule name of a turn routed with routing off (the tier rule over every ready provider).
pub(super) const LEGACY_RULE: &str = "routing_off";

/// The rule name of an uncensored turn, which goes only to an uncensored model.
pub(super) const UNCENSORED_RULE: &str = "uncensored";

/// The judgment's confidence in `task`, when Jev judged the turn and the task is its own (the
/// security rule can override Jev's label, and then there is no confidence in the result).
pub(super) fn confidence_in(task: TaskType, signals: Option<&Signals>) -> Option<u8> {
    signals.filter(|s| s.source == SignalSource::Jev && s.task == task).map(|s| hundredths(s.task_confidence))
}

impl Engine {
    /// The record of a route decided at `now`.
    pub(super) fn route_note(&self, rule: &str, shaped_by: &[&str], task: &str, confidence: Option<u8>, now: u64) -> RouteNote {
        RouteNote {
            rule: rule.to_string(),
            shaped_by: shaped_by.iter().map(|s| (*s).to_string()).collect(),
            task: task.to_string(),
            confidence,
            quota: self.quota_seen(now),
        }
    }

    /// Every provider's plan windows and cooldown as the router reads them at `now`.
    fn quota_seen(&self, now: u64) -> Vec<QuotaSeen> {
        ALL_PROVIDERS
            .into_iter()
            .flat_map(|p| {
                let plan = self.runtime.plan_usage(p);
                let windows: Vec<(&str, f64, Option<u64>)> = plan
                    .iter()
                    .flat_map(|u| std::iter::once((u.window.as_str(), u.utilization, u.resets_at)).chain(u.other.iter().map(|o| (o.window.as_str(), o.utilization, o.resets_at))))
                    .collect();
                quota_rows(p.as_str(), &windows, self.runtime.cooldown_left(p, now))
            })
            .collect()
    }
}
