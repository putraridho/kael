//! One automatic quality retry, through the same eligibility and policy checks as any route.

use std::collections::HashSet;

use kael_approval::domain::mode::Mode;
use kael_backend::ProviderId;
use kael_catalog::domain::model_table::Tier;
use kael_changes::domain::snapshot::Snapshot;
use kael_routing::domain::decide::{self, Pin, Signals};
use kael_session::domain::turn_status::TurnStatus;
use crate::application::cancel::Cancel;
use crate::application::judged::Judged;
use crate::application::ports::Ui;
use crate::application::turn_report::TurnReport;
use super::attempt::{Attempt, Chosen};
use super::choose_model::ChooseInput;
use super::Engine;

impl Engine {
    /// Check the attempt before accepting its answer, preserving the original turn snapshot.
    pub(super) async fn check_answer(&mut self, attempt: &Attempt, before: &Option<Snapshot>, ui: &mut dyn Ui, cancel: &Cancel) -> TurnReport {
        self.quality.steps = attempt.steps.clone();
        self.quality.tool_errors = attempt.tool_errors;
        let mut report = TurnReport {
            provider: Some(attempt.chosen.spec.provider),
            model: Some(attempt.chosen.spec.id.to_string()),
            changes: self.changes_since(before.clone(), self.turn_activity.clone(), cancel, true).await,
            ..TurnReport::ended(TurnStatus::Answered, String::new(), 0)
        };
        self.quality.verify_ms += self.verify_report(&mut report, ui, cancel).await;
        self.quality.answer_checked = true;
        report
    }

    /// Raise exactly one tier when possible. Pins, plan mode, cancellation, and the user's
    /// failover cap also bound a quality retry. Every target still passes normal routing.
    pub(super) fn quality_retry(&mut self, current: &Chosen, judged: &Judged, signals: Option<&Signals>, prompt: &str, excluded: &HashSet<(ProviderId, String)>, attempts: u32) -> Option<Chosen> {
        if self.quality.retry_floor.is_some() || self.mode == Mode::Plan || !self.enabled
            || !matches!(self.effective_pin().0, Pin::Auto) || !self.guards.failover.allows_another(attempts)
        {
            return None;
        }
        let floor = match current.spec.tier {
            Tier::Light => Tier::Everyday,
            Tier::Everyday => Tier::Top,
            Tier::Top => return None,
        };
        self.quality.retry_floor = Some(floor);
        let mut base = current.state.clone();
        decide::record_turn(&mut base, current.spec);
        let chosen = self.choose(ChooseInput {
            judged, signals, prompt, base: &base, excluded, attempts,
            pin_released: false, failed: None, now: (self.now)(),
        }).ok();
        if chosen.is_none() {
            self.quality.retry_floor = None;
        }
        chosen.map(|mut chosen| {
            chosen.effort.lift = chosen.effort.lift.max(1);
            chosen
        })
    }
}
