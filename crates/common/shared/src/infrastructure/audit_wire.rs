//! JSON representation of the shared audit entries.

use std::borrow::Cow;

use serde::{de, Deserialize, Deserializer, Serialize};

use crate::domain::acceptance::{Acceptance, Quality, Rejection, Rework};
use crate::domain::audit::{Entry, Event, Outcome, Surface, Verdict};
use crate::domain::route_note::{QuotaSeen, RouteNote};
use crate::domain::trial::{Arm, Judge, Override, TrialFacts};
use crate::Measurement;
use super::token_usage_wire::MeasurementWire;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum OutcomeWire {
    Answered,
    NoRoute,
    Failed,
    Cancelled,
}

impl From<Outcome> for OutcomeWire {
    fn from(value: Outcome) -> Self {
        match value {
            Outcome::Answered => Self::Answered,
            Outcome::NoRoute => Self::NoRoute,
            Outcome::Failed => Self::Failed,
            Outcome::Cancelled => Self::Cancelled,
        }
    }
}

impl From<OutcomeWire> for Outcome {
    fn from(value: OutcomeWire) -> Self {
        match value {
            OutcomeWire::Answered => Self::Answered,
            OutcomeWire::NoRoute => Self::NoRoute,
            OutcomeWire::Failed => Self::Failed,
            OutcomeWire::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Serialize, Deserialize, Default, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum SurfaceWire {
    #[default]
    Tui,
    Acp,
    Party,
}

impl SurfaceWire {
    /// The terminal agent's lines stay as they were: only another front end is written.
    fn is_tui(&self) -> bool {
        *self == Self::Tui
    }
}

impl From<Surface> for SurfaceWire {
    fn from(value: Surface) -> Self {
        match value {
            Surface::Tui => Self::Tui,
            Surface::Acp => Self::Acp,
            Surface::Party => Self::Party,
        }
    }
}

impl From<SurfaceWire> for Surface {
    fn from(value: SurfaceWire) -> Self {
        match value {
            SurfaceWire::Tui => Self::Tui,
            SurfaceWire::Acp => Self::Acp,
            SurfaceWire::Party => Self::Party,
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum VerdictWire {
    Passed,
    Failed,
}

impl From<Verdict> for VerdictWire {
    fn from(value: Verdict) -> Self {
        match value {
            Verdict::Passed => Self::Passed,
            Verdict::Failed => Self::Failed,
        }
    }
}

impl From<VerdictWire> for Verdict {
    fn from(value: VerdictWire) -> Self {
        match value {
            VerdictWire::Passed => Self::Passed,
            VerdictWire::Failed => Self::Failed,
        }
    }
}

#[derive(Serialize, Deserialize, Default, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum AcceptanceWire {
    Accepted,
    RejectedCheckFailed,
    RejectedReverted,
    RejectedCorrected,
    #[default]
    Unverified,
}

impl From<Acceptance> for AcceptanceWire {
    fn from(value: Acceptance) -> Self {
        match value {
            Acceptance::Accepted => Self::Accepted,
            Acceptance::Rejected(Rejection::VerificationFailed) => Self::RejectedCheckFailed,
            Acceptance::Rejected(Rejection::Reverted) => Self::RejectedReverted,
            Acceptance::Rejected(Rejection::Corrected) => Self::RejectedCorrected,
            Acceptance::Unverified => Self::Unverified,
        }
    }
}

impl From<AcceptanceWire> for Acceptance {
    fn from(value: AcceptanceWire) -> Self {
        match value {
            AcceptanceWire::Accepted => Self::Accepted,
            AcceptanceWire::RejectedCheckFailed => Self::Rejected(Rejection::VerificationFailed),
            AcceptanceWire::RejectedReverted => Self::Rejected(Rejection::Reverted),
            AcceptanceWire::RejectedCorrected => Self::Rejected(Rejection::Corrected),
            AcceptanceWire::Unverified => Self::Unverified,
        }
    }
}

#[derive(Serialize, Deserialize, Default, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ReworkWire {
    #[default]
    None,
    AfterFailedCheck,
    AfterRevert,
    AfterCorrection,
}

impl From<Rework> for ReworkWire {
    fn from(value: Rework) -> Self {
        match value {
            Rework::None => Self::None,
            Rework::AfterFailedCheck => Self::AfterFailedCheck,
            Rework::AfterRevert => Self::AfterRevert,
            Rework::AfterCorrection => Self::AfterCorrection,
        }
    }
}

impl From<ReworkWire> for Rework {
    fn from(value: ReworkWire) -> Self {
        match value {
            ReworkWire::None => Self::None,
            ReworkWire::AfterFailedCheck => Self::AfterFailedCheck,
            ReworkWire::AfterRevert => Self::AfterRevert,
            ReworkWire::AfterCorrection => Self::AfterCorrection,
        }
    }
}

/// The quality fields of a turn line; every one reads as its empty value when missing.
#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Eq)]
struct QualityWire {
    #[serde(default)]
    task: String,
    #[serde(default)]
    acceptance: AcceptanceWire,
    #[serde(default)]
    verify_ms: u64,
    #[serde(default)]
    retries: u32,
    #[serde(default)]
    rework: ReworkWire,
    #[serde(default)]
    spent_tokens: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    rejected_attempts: Vec<RejectedAttemptWire>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
struct RejectedAttemptWire {
    model: String,
    task: String,
    spent_tokens: u64,
}

impl QualityWire {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

impl From<Quality> for QualityWire {
    fn from(q: Quality) -> Self {
        Self { task: q.task, acceptance: q.acceptance.into(), verify_ms: q.verify_ms, retries: q.retries, rework: q.rework.into(), spent_tokens: q.spent_tokens,
            rejected_attempts: q.rejected_attempts.into_iter().map(|a| RejectedAttemptWire { model: a.model, task: a.task, spent_tokens: a.spent_tokens }).collect() }
    }
}

impl From<QualityWire> for Quality {
    fn from(q: QualityWire) -> Self {
        Self { task: q.task, acceptance: q.acceptance.into(), verify_ms: q.verify_ms, retries: q.retries, rework: q.rework.into(), spent_tokens: q.spent_tokens,
            rejected_attempts: q.rejected_attempts.into_iter().map(|a| crate::domain::acceptance::RejectedAttempt { model: a.model, task: a.task, spent_tokens: a.spent_tokens }).collect() }
    }
}

#[derive(Serialize, Deserialize, Default, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ArmWire {
    #[default]
    Off,
    Control,
    Treatment,
}

impl ArmWire {
    /// A line outside a trial says nothing about arms.
    fn is_off(&self) -> bool {
        *self == Self::Off
    }
}

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum JudgeWire {
    Jev,
    Local,
}

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum OverrideWire {
    Command,
    Message,
}

/// The trial fields of a turn line, written flat beside the others; each reads as empty
/// when missing, so older lines are lines outside a trial.
#[derive(Serialize, Deserialize, Default, Clone, Copy)]
struct TrialWire {
    #[serde(default, skip_serializing_if = "ArmWire::is_off")]
    arm: ArmWire,
    #[serde(default, skip_serializing_if = "is_zero")]
    trial_session: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    judge: Option<JudgeWire>,
    #[serde(default, skip_serializing_if = "is_false")]
    switched_provider: bool,
    #[serde(default, rename = "override", skip_serializing_if = "Option::is_none")]
    overridden: Option<OverrideWire>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    measured: Option<bool>,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl From<TrialFacts> for TrialWire {
    fn from(t: TrialFacts) -> Self {
        Self {
            arm: match t.arm {
                Arm::Off => ArmWire::Off,
                Arm::Control => ArmWire::Control,
                Arm::Treatment => ArmWire::Treatment,
            },
            trial_session: t.session,
            judge: t.judge.map(|j| match j {
                Judge::Jev => JudgeWire::Jev,
                Judge::Local => JudgeWire::Local,
            }),
            switched_provider: t.switched_provider,
            overridden: t.overridden.map(|o| match o {
                Override::Command => OverrideWire::Command,
                Override::Message => OverrideWire::Message,
            }),
            measured: t.measured,
        }
    }
}

impl From<TrialWire> for TrialFacts {
    fn from(t: TrialWire) -> Self {
        Self {
            arm: match t.arm {
                ArmWire::Off => Arm::Off,
                ArmWire::Control => Arm::Control,
                ArmWire::Treatment => Arm::Treatment,
            },
            session: t.trial_session,
            judge: t.judge.map(|j| match j {
                JudgeWire::Jev => Judge::Jev,
                JudgeWire::Local => Judge::Local,
            }),
            switched_provider: t.switched_provider,
            overridden: t.overridden.map(|o| match o {
                OverrideWire::Command => Override::Command,
                OverrideWire::Message => Override::Message,
            }),
            measured: t.measured,
        }
    }
}

/// A turn's route as written: `"route":{"rule":…,"task":…,"confidence":0.64,"quota":[…]}`, each
/// empty part left out so a line stays short.
#[derive(Serialize, Deserialize, Default)]
struct RouteWire {
    #[serde(default)]
    rule: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    by: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    task: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    confidence: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    quota: Vec<QuotaWire>,
}

/// One quota row: `{"provider":"codex","window":"five_hour","used":91,"resets_at":1766451600}`.
#[derive(Serialize, Deserialize, Default)]
struct QuotaWire {
    provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    window: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    used: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resets_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cooldown_s: Option<u64>,
}

impl From<RouteNote> for RouteWire {
    fn from(r: RouteNote) -> Self {
        Self {
            rule: r.rule,
            by: r.shaped_by,
            task: r.task,
            confidence: r.confidence.map(|c| f64::from(c) / 100.0),
            quota: r.quota.into_iter().map(|q| QuotaWire { provider: q.provider, window: q.window, used: q.used_pct, resets_at: q.resets_at_s, cooldown_s: q.cooldown_s }).collect(),
        }
    }
}

impl From<RouteWire> for RouteNote {
    fn from(r: RouteWire) -> Self {
        Self {
            rule: r.rule,
            shaped_by: r.by,
            task: r.task,
            confidence: r.confidence.map(crate::domain::route_note::hundredths),
            quota: r.quota.into_iter().map(|q| QuotaSeen { provider: q.provider, window: q.window, used_pct: q.used, resets_at_s: q.resets_at, cooldown_s: q.cooldown_s }).collect(),
        }
    }
}

/// A route record as JSON, in the same shape the audit log writes it, for logs that build their
/// lines as JSON values (kael-claude's turn log).
pub fn route_json(route: &RouteNote) -> serde_json::Value {
    serde_json::to_value(RouteWire::from(route.clone())).unwrap_or_default()
}

/// Written as an internally tagged enum flattened into [`EntryWire`]; read through the flat
/// [`LineWire`] instead (see there). Built for one line and dropped, so the turn's size beside
/// the small variants costs nothing worth a box.
#[derive(Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
#[allow(clippy::large_enum_variant)]
enum EventWire {
    Turn {
        model: String,
        outcome: OutcomeWire,
        elapsed_ms: u64,
        in_tokens: Option<u64>,
        out_tokens: Option<u64>,
        prompt: String,
        #[serde(default)]
        cached_tokens: Option<u64>,
        #[serde(default)]
        context_tokens: u64,
        #[serde(default)]
        tool_calls: u32,
        #[serde(default, skip_serializing_if = "MeasurementWire::is_reported")]
        measurement: MeasurementWire,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        verdict: Option<VerdictWire>,
        #[serde(default, skip_serializing_if = "QualityWire::is_empty")]
        quality: QualityWire,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        why: Option<String>,
        #[serde(default, skip_serializing_if = "SurfaceWire::is_tui")]
        surface: SurfaceWire,
        #[serde(flatten)]
        trial: TrialWire,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        route: Option<RouteWire>,
    },
    Export { path: String },
    Profile { name: String },
}

impl From<Event> for EventWire {
    fn from(value: Event) -> Self {
        match value {
            Event::Turn { model, outcome, measurement, elapsed_ms, in_tokens, out_tokens, prompt, cached_tokens, context_tokens, tool_calls, verdict, quality, why, surface, trial, route } => {
                let reported = measurement == Measurement::Reported;
                Self::Turn {
                    model,
                    outcome: outcome.into(),
                    elapsed_ms,
                    in_tokens: reported.then_some(in_tokens),
                    out_tokens: reported.then_some(out_tokens),
                    prompt,
                    cached_tokens: reported.then_some(cached_tokens),
                    context_tokens,
                    tool_calls,
                    measurement: measurement.into(),
                    verdict: verdict.map(Into::into),
                    quality: quality.into(),
                    why,
                    surface: surface.into(),
                    trial: trial.into(),
                    route: route.map(Into::into),
                }
            }
            Event::Export { path } => Self::Export { path },
            Event::Profile { name } => Self::Profile { name },
        }
    }
}

impl From<EventWire> for Event {
    fn from(value: EventWire) -> Self {
        match value {
            EventWire::Turn { model, outcome, measurement, elapsed_ms, in_tokens, out_tokens, prompt, cached_tokens, context_tokens, tool_calls, verdict, quality, why, surface, trial, route } =>
                Self::Turn { model, outcome: outcome.into(), measurement: measurement.into(), elapsed_ms, in_tokens: in_tokens.unwrap_or_default(), out_tokens: out_tokens.unwrap_or_default(), prompt, cached_tokens: cached_tokens.unwrap_or_default(), context_tokens, tool_calls, verdict: verdict.map(Into::into), quality: quality.into(), why, surface: surface.into(), trial: trial.into(), route: route.map(Into::into) },
            EventWire::Export { path } => Self::Export { path },
            EventWire::Profile { name } => Self::Profile { name },
        }
    }
}

#[derive(Serialize)]
pub struct EntryWire {
    ts_ms: u64,
    project: String,
    #[serde(flatten)]
    event: EventWire,
}

impl From<&Entry> for EntryWire {
    fn from(value: &Entry) -> Self {
        Self { ts_ms: value.ts_ms, project: value.project.clone(), event: value.event.clone().into() }
    }
}

impl From<EntryWire> for Entry {
    fn from(value: EntryWire) -> Self {
        Self { ts_ms: value.ts_ms, project: value.project, event: value.event.into() }
    }
}

/// One line as it is read: every field of every event side by side, strings borrowed from
/// the line when they hold no escapes.
///
/// `#[serde(flatten)]` over an internally tagged enum makes serde buffer each line into an
/// intermediate tree and walk it twice; on a long audit log that was most of Kael's
/// start-up. One flat pass reads the same lines into the same entries: a missing field a
/// variant needs, an unknown event or a value of the wrong type still rejects the line.
#[derive(Deserialize)]
struct LineWire<'a> {
    ts_ms: u64,
    #[serde(borrow)]
    project: Cow<'a, str>,
    #[serde(borrow)]
    event: Cow<'a, str>,
    #[serde(borrow, default)]
    model: Option<Cow<'a, str>>,
    #[serde(default)]
    outcome: Option<OutcomeWire>,
    #[serde(default)]
    elapsed_ms: Option<u64>,
    #[serde(default)]
    in_tokens: Option<u64>,
    #[serde(default)]
    out_tokens: Option<u64>,
    #[serde(borrow, default)]
    prompt: Option<Cow<'a, str>>,
    #[serde(default)]
    cached_tokens: Option<u64>,
    #[serde(default)]
    context_tokens: u64,
    #[serde(default)]
    tool_calls: u32,
    #[serde(default)]
    measurement: MeasurementWire,
    #[serde(default)]
    verdict: Option<VerdictWire>,
    #[serde(default)]
    quality: QualityWire,
    #[serde(borrow, default)]
    why: Option<Cow<'a, str>>,
    #[serde(default)]
    surface: SurfaceWire,
    #[serde(default)]
    arm: ArmWire,
    #[serde(default)]
    trial_session: u64,
    #[serde(default)]
    judge: Option<JudgeWire>,
    #[serde(default)]
    switched_provider: bool,
    #[serde(default, rename = "override")]
    overridden: Option<OverrideWire>,
    #[serde(default)]
    measured: Option<bool>,
    #[serde(default)]
    route: Option<RouteWire>,
    #[serde(borrow, default)]
    path: Option<Cow<'a, str>>,
    #[serde(borrow, default)]
    name: Option<Cow<'a, str>>,
}

const EVENTS: &[&str] = &["turn", "export", "profile"];

impl<'a> LineWire<'a> {
    fn into_wire<E: de::Error>(self) -> Result<EntryWire, E> {
        fn need<T, E: de::Error>(v: Option<T>, field: &'static str) -> Result<T, E> {
            v.ok_or_else(|| E::missing_field(field))
        }
        let event = match &*self.event {
            "turn" => EventWire::Turn {
                model: need(self.model, "model")?.into_owned(),
                outcome: need(self.outcome, "outcome")?,
                elapsed_ms: need(self.elapsed_ms, "elapsed_ms")?,
                in_tokens: self.in_tokens,
                out_tokens: self.out_tokens,
                prompt: need(self.prompt, "prompt")?.into_owned(),
                cached_tokens: self.cached_tokens,
                context_tokens: self.context_tokens,
                tool_calls: self.tool_calls,
                measurement: self.measurement,
                verdict: self.verdict,
                quality: self.quality,
                why: self.why.map(Cow::into_owned),
                surface: self.surface,
                trial: TrialWire {
                    arm: self.arm,
                    trial_session: self.trial_session,
                    judge: self.judge,
                    switched_provider: self.switched_provider,
                    overridden: self.overridden,
                    measured: self.measured,
                },
                route: self.route,
            },
            "export" => EventWire::Export { path: need(self.path, "path")?.into_owned() },
            "profile" => EventWire::Profile { name: need(self.name, "name")?.into_owned() },
            other => return Err(E::unknown_variant(other, EVENTS)),
        };
        Ok(EntryWire { ts_ms: self.ts_ms, project: self.project.into_owned(), event })
    }
}

impl<'de> Deserialize<'de> for EntryWire {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        LineWire::deserialize(d)?.into_wire()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::acceptance::Quality;

    fn turn(quality: Quality) -> Entry {
        Entry {
            ts_ms: 1,
            project: "/p".into(),
            event: Event::Turn { model: "m".into(), outcome: Outcome::Answered, measurement: Measurement::Reported, elapsed_ms: 5, in_tokens: 1, out_tokens: 1, prompt: "x".into(), cached_tokens: 0, context_tokens: 0, tool_calls: 0, verdict: None, quality, why: None, surface: Surface::Tui, trial: TrialFacts::default(), route: None },
        }
    }

    #[test]
    fn quality_survives_a_round_trip() {
        let q = Quality { task: "feature".into(), acceptance: Acceptance::Rejected(Rejection::Corrected), verify_ms: 1200, retries: 2, rework: Rework::AfterCorrection, spent_tokens: 4321,
            rejected_attempts: vec![crate::domain::acceptance::RejectedAttempt { model: "claude · sonnet".into(), task: "feature".into(), spent_tokens: 1000 }] };
        let line = serde_json::to_string(&EntryWire::from(&turn(q.clone()))).unwrap();
        let Event::Turn { quality, .. } = Entry::from(serde_json::from_str::<EntryWire>(&line).unwrap()).event else { panic!() };
        assert_eq!(quality, q);
    }

    #[test]
    fn a_line_without_quality_reads_as_unverified_and_an_empty_one_is_not_written() {
        let old = r#"{"ts_ms":1,"project":"/p","event":"turn","model":"m","outcome":"answered","elapsed_ms":5,"in_tokens":1,"out_tokens":1,"prompt":"x"}"#;
        let Event::Turn { quality, .. } = Entry::from(serde_json::from_str::<EntryWire>(old).unwrap()).event else { panic!() };
        assert_eq!(quality, Quality::default());
        assert_eq!(quality.acceptance, Acceptance::Unverified);
        let line = serde_json::to_string(&EntryWire::from(&turn(Quality::default()))).unwrap();
        assert!(!line.contains("quality"), "{line}");
        let partial = old.replace(r#""prompt":"x""#, r#""prompt":"x","quality":{"acceptance":"accepted"}"#);
        let Event::Turn { quality, .. } = Entry::from(serde_json::from_str::<EntryWire>(&partial).unwrap()).event else { panic!() };
        assert_eq!((quality.acceptance, quality.spent_tokens), (Acceptance::Accepted, 0));
    }

    #[test]
    fn a_line_without_a_surface_came_from_the_terminal_agent_and_the_editor_one_round_trips() {
        let old = r#"{"ts_ms":1,"project":"/p","event":"turn","model":"m","outcome":"answered","elapsed_ms":5,"in_tokens":1,"out_tokens":1,"prompt":"x"}"#;
        let Event::Turn { surface, .. } = Entry::from(serde_json::from_str::<EntryWire>(old).unwrap()).event else { panic!() };
        assert_eq!(surface, Surface::Tui);
        let Event::Turn { model, outcome, measurement, elapsed_ms, in_tokens, out_tokens, prompt, cached_tokens, context_tokens, tool_calls, verdict, quality, why, .. } = turn(Quality::default()).event else { panic!() };
        let acp = Entry { ts_ms: 1, project: "/p".into(), event: Event::Turn { model, outcome, measurement, elapsed_ms, in_tokens, out_tokens, prompt, cached_tokens, context_tokens, tool_calls, verdict, quality, why, surface: Surface::Acp, trial: TrialFacts::default(), route: None } };
        let line = serde_json::to_string(&EntryWire::from(&acp)).unwrap();
        assert!(line.contains(r#""surface":"acp""#), "{line}");
        assert_eq!(Entry::from(serde_json::from_str::<EntryWire>(&line).unwrap()), acp);
    }

    fn with_trial(trial: TrialFacts) -> Entry {
        let mut e = turn(Quality::default());
        if let Event::Turn { trial: t, .. } = &mut e.event {
            *t = trial;
        }
        e
    }

    #[test]
    fn a_line_without_trial_fields_is_outside_a_trial_and_an_empty_record_adds_nothing() {
        let old = r#"{"ts_ms":1,"project":"/p","event":"turn","model":"m","outcome":"answered","elapsed_ms":5,"in_tokens":1,"out_tokens":1,"prompt":"x"}"#;
        let Event::Turn { trial, .. } = Entry::from(serde_json::from_str::<EntryWire>(old).unwrap()).event else { panic!() };
        assert_eq!(trial, TrialFacts::default());
        let line = serde_json::to_string(&EntryWire::from(&with_trial(TrialFacts::default()))).unwrap();
        for field in ["arm", "trial_session", "judge", "switched_provider", "override", "measured"] {
            assert!(!line.contains(&format!("\"{field}\"")), "{field} in {line}");
        }
    }

    #[test]
    fn every_trial_fact_survives_a_round_trip() {
        let all = [
            TrialFacts { arm: Arm::Control, session: 77, judge: Some(Judge::Jev), switched_provider: true, overridden: Some(Override::Command), measured: Some(true) },
            TrialFacts { arm: Arm::Treatment, session: u64::MAX, judge: Some(Judge::Local), switched_provider: false, overridden: Some(Override::Message), measured: Some(false) },
            TrialFacts { arm: Arm::Off, session: 0, judge: Some(Judge::Local), switched_provider: true, overridden: None, measured: None },
        ];
        for facts in all {
            let entry = with_trial(facts);
            let line = serde_json::to_string(&EntryWire::from(&entry)).unwrap();
            assert_eq!(Entry::from(serde_json::from_str::<EntryWire>(&line).unwrap()), entry, "{line}");
        }
        let line = serde_json::to_string(&EntryWire::from(&with_trial(all[0]))).unwrap();
        for field in [r#""arm":"control""#, r#""trial_session":77"#, r#""judge":"jev""#, r#""switched_provider":true"#, r#""override":"command""#, r#""measured":true"#] {
            assert!(line.contains(field), "{field} missing from {line}");
        }
    }

    #[test]
    fn an_unknown_arm_rejects_the_line_rather_than_guessing() {
        let odd = r#"{"ts_ms":1,"project":"/p","event":"turn","model":"m","outcome":"answered","elapsed_ms":5,"prompt":"x","arm":"placebo"}"#;
        assert!(serde_json::from_str::<EntryWire>(odd).is_err());
    }
}
