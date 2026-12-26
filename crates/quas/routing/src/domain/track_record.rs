//! What a model's own accepted work says about it, and the one place routing lets that
//! reorder the chains the catalog ranked from measured benchmarks.
//!
//! The ranked chains are the cold-start answer and stay in charge: the user's own evidence only reorders models
//! of the same tier that sit next to each other in a chain, never moves a model past a
//! different tier, and only moves models that each have enough verified turns.
//! Hard rules (security, privacy, availability), pins, user chains and quota
//! steering are applied before this and are not seen by it.
//!
//! One rule here does cross a tier, [`stands_in`]: a model that has done a kind of work as
//! well as the stronger model of its own provider keeps that work, so the router stops
//! upgrading for it. It needs twice the evidence, on both models, and never covers security.

use std::collections::HashMap;

use kael_catalog::domain::model_table::{ModelSpec, TaskType};
use kael_shared::ProviderId;

/// Verified turns (accepted or rejected) a model needs, per task type, before its record
/// counts. One or two turns say nothing about a model.
pub const MIN_VERIFIED: u32 = 5;

/// Verified turns of one task type that each of two models needs before the lower-tier one may
/// keep work the catalog gives to the higher tier ([`stands_in`]). Twice [`MIN_VERIFIED`]:
/// crossing a tier on a thin record risks worse answers, not just a costlier equal.
pub const MIN_VERIFIED_TO_STAND_IN: u32 = 10;

/// Width of one accepted-rate band, on the lower end of the confidence interval: models in
/// the same band count as equal and the cheaper per accepted task wins.
const BAND: f64 = 0.1;

/// The 95% Wilson score interval of a share of `k` in `n`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rate {
    pub point: f64,
    pub low: f64,
    pub high: f64,
}

impl Rate {
    /// `None` without any trial.
    pub fn of(k: u32, n: u32) -> Option<Self> {
        if n == 0 {
            return None;
        }
        let (k, n) = (f64::from(k), f64::from(n));
        let z = 1.96_f64;
        let p = k / n;
        let denom = 1.0 + z * z / n;
        let centre = (p + z * z / (2.0 * n)) / denom;
        let half = z * ((p * (1.0 - p) + z * z / (4.0 * n)) / n).sqrt() / denom;
        Some(Self { point: p, low: (centre - half).max(0.0), high: (centre + half).min(1.0) })
    }
}

/// How one model did on one kind of task, over the turns whose work was checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrackRecord {
    pub verified: u32,
    pub accepted: u32,
    /// Tokens spent per accepted turn, when any were accepted and the spend was reported.
    pub tokens_per_accepted: Option<u64>,
}

impl TrackRecord {
    pub fn enough(&self) -> bool {
        self.verified >= MIN_VERIFIED
    }

    fn enough_to_stand_in(&self) -> bool {
        self.verified >= MIN_VERIFIED_TO_STAND_IN
    }

    fn band(&self) -> i64 {
        let low = Rate::of(self.accepted, self.verified).map_or(0.0, |r| r.low);
        (low / BAND).floor() as i64
    }
}

/// Records by model and task type; empty means "no evidence", which leaves every chain as is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackRecords {
    by: HashMap<(ProviderId, String, TaskType), TrackRecord>,
}

impl TrackRecords {
    pub fn insert(&mut self, provider: ProviderId, id: &str, task: TaskType, record: TrackRecord) {
        self.by.insert((provider, id.to_string(), task), record);
    }

    pub fn get(&self, spec: &ModelSpec, task: TaskType) -> Option<&TrackRecord> {
        self.by.get(&(spec.provider, spec.id.to_string(), task))
    }

    pub fn is_empty(&self) -> bool {
        self.by.is_empty()
    }
}

/// Whether `lower` has earned `task` work that the catalog gives to `higher`'s tier: they are
/// two tiers of one provider, each has at least [`MIN_VERIFIED_TO_STAND_IN`] verified turns of
/// that work, and `lower`'s accepted-rate band is not below `higher`'s. Security work is never
/// earned this way.
pub fn stands_in(lower: &ModelSpec, higher: &ModelSpec, task: TaskType, records: &TrackRecords) -> bool {
    if task == TaskType::Security || lower.provider != higher.provider || lower.tier >= higher.tier {
        return false;
    }
    let enough = |spec: &ModelSpec| records.get(spec, task).filter(|r| r.enough_to_stand_in());
    match (enough(lower), enough(higher)) {
        (Some(low), Some(high)) => {
            let low_rate = f64::from(low.accepted) / f64::from(low.verified);
            let high_rate = f64::from(high.accepted) / f64::from(high.verified);
            low_rate >= 0.8 && low_rate + 0.05 >= high_rate && low.band() >= high.band()
        }
        _ => false,
    }
}

/// The two records behind a [`stands_in`] verdict, in words for the route line: `9/10
/// accepted against 8/10`.
pub fn stand_in_note(lower: &ModelSpec, higher: &ModelSpec, task: TaskType, records: &TrackRecords) -> Option<String> {
    let (low, high) = (records.get(lower, task)?, records.get(higher, task)?);
    Some(format!("{}/{} accepted against {}/{}", low.accepted, low.verified, high.accepted, high.verified))
}

/// `chain` with each run of equal-tier neighbours ordered by observed record: a higher band
/// of accepted-rate first, then fewer tokens per accepted turn, then the chain's own order.
/// Only models whose record is [`TrackRecord::enough`] trade places, among the places they
/// already hold; security work is never reordered.
///
/// The models of OpenCode's Go plan are seated afterwards, so the others stand as they would
/// without them.
pub fn order_by_evidence(chain: &[&'static ModelSpec], task: TaskType, records: &TrackRecords) -> Vec<&'static ModelSpec> {
    if task == TaskType::Security {
        return chain.to_vec();
    }
    let is_go = |m: &ModelSpec| m.provider == ProviderId::OpenCodeGo;
    let others: Vec<_> = chain.iter().copied().filter(|m| !is_go(m)).collect();
    let mut out = order_runs(&others, task, records);
    for (at, go) in chain.iter().copied().enumerate().filter(|(_, m)| is_go(m)) {
        let at = by_own_record(go, at.min(out.len()), &out, task, records);
        out.insert(at, go);
    }
    out
}

/// What orders two models with enough evidence, the better one first.
fn standing(spec: &ModelSpec, task: TaskType, records: &TrackRecords) -> Option<(std::cmp::Reverse<i64>, u64)> {
    let record = records.get(spec, task).filter(|r| r.enough())?;
    Some((std::cmp::Reverse(record.band()), record.tokens_per_accepted.unwrap_or(u64::MAX)))
}

fn order_runs(chain: &[&'static ModelSpec], task: TaskType, records: &TrackRecords) -> Vec<&'static ModelSpec> {
    let mut out = Vec::with_capacity(chain.len());
    for run in chain.chunk_by(|a, b| a.tier == b.tier) {
        let mut run = run.to_vec();
        let slots: Vec<usize> = (0..run.len()).filter(|i| standing(run[*i], task, records).is_some()).collect();
        let mut known: Vec<&'static ModelSpec> = slots.iter().map(|i| run[*i]).collect();
        known.sort_by_key(|spec| standing(spec, task, records));
        for (slot, spec) in slots.into_iter().zip(known) {
            run[slot] = spec;
        }
        out.extend(run);
    }
    out
}

/// Where `spec` goes in `ordered`, whose place there is `at`: behind the models of its run that
/// did better on this work and in front of those that did worse.
fn by_own_record(spec: &ModelSpec, at: usize, ordered: &[&'static ModelSpec], task: TaskType, records: &TrackRecords) -> usize {
    let Some(mine) = standing(spec, task, records) else { return at };
    let in_run = |m: &&'static ModelSpec| m.tier == spec.tier || m.provider == ProviderId::OpenCodeGo;
    let start = at - ordered[..at].iter().rev().take_while(|m| in_run(m)).count();
    let end = at + ordered[at..].iter().take_while(|m| in_run(m)).count();
    let place = |i: &usize| Some(ordered[*i]).filter(|m| m.tier == spec.tier).and_then(|m| standing(m, task, records));
    let worse = (start..end).find(|i| place(i).is_some_and(|theirs| theirs > mine)).unwrap_or(end);
    let behind = (start..worse).rfind(|i| place(i).is_some_and(|theirs| theirs < mine)).map_or(start, |i| i + 1);
    at.clamp(behind, worse)
}

#[cfg(test)]
mod tests;
