//! The ranking rule: measured models first, by their weighted score, with statistical ties
//! settled by cost; unmeasured models after them.

use std::cmp::{Ordering, Reverse};
use std::collections::HashMap;
use std::sync::{LazyLock, OnceLock};

use super::benchmark::Benchmark;
use super::families::{family_of, Family, FAMILIES, GO_FAMILIES};
use super::figures::{Figure, FIGURES};
use super::predictors::{predictors, Basis, Situation};
use super::source::Origin;
use super::seating::seat;
use crate::domain::model_table::{ModelSpec, TaskType};
use kael_shared::ProviderId;

/// The share of its value a vendor-reported figure keeps. Vendors' own numbers sit at the top
/// of the independent range: Anthropic reports 66.4% for Opus 5.5 on Terminal-Bench 4.0, where
/// Vals AI measured 65.15% and Artificial Analysis 59.6%.
pub const VENDOR_DISCOUNT: f64 = 0.95;

/// The figure that counts for a measured model on a benchmark: an independent one when there
/// is one, else a vendor's; the newest first; the table's order when two share a day.
pub fn counted(family: &str, benchmark: Benchmark) -> Option<&'static Figure> {
    FIGURES
        .iter()
        .filter(|f| f.family == family && f.benchmark == benchmark)
        .min_by_key(|f| (f.source.origin != Origin::Independent, Reverse(f.source.date)))
}

/// The best counted figure on a benchmark across [`FAMILIES`]: what scores 100.
fn best(benchmark: Benchmark) -> Option<f64> {
    FAMILIES
        .iter()
        .filter_map(|f| counted(f.name, benchmark))
        .map(|f| f.value)
        .reduce(|a, b| if benchmark.better(b, a) { b } else { a })
}

/// The worst (lowest) counted normalized score on `benchmark` across the table, used as the
/// conservative floor for a model that is measured on other benchmarks of a task but lacks
/// this one. Returns `0.0` for yes/no capability benchmarks (never assume an unverified
/// capability) or when fewer than two models have a figure (no observed spread).
pub(super) fn floor(benchmark: Benchmark) -> f64 {
    if !benchmark.has_observed_floor() {
        return 0.0;
    }
    let Some(top) = best(benchmark) else { return 0.0 };
    let mut count = 0usize;
    let mut min = f64::INFINITY;
    for family in FAMILIES {
        let Some(figure) = counted(family.name, benchmark) else { continue };
        let kept = if figure.source.origin == Origin::Vendor { VENDOR_DISCOUNT } else { 1.0 };
        let value = benchmark.normalized(figure.value, top) * kept;
        min = min.min(value);
        count += 1;
    }
    if count >= 2 { min } else { 0.0 }
}

/// How a model scores on one kind of work.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measured {
    /// 0 to 100: the weighted mean of its normalized figures, a missing continuous benchmark
    /// floored at the worst observed score on that benchmark (`0` for yes/no capabilities), so
    /// missing evidence never helps while sparse benchmarks never zero out newer models.
    pub score: f64,
    /// The figure of the heaviest benchmark it has, to show on the route line.
    pub lead: &'static Figure,
}

/// The score of each measured model for each kind of work, worked out when it is first asked for.
type Scores = HashMap<&'static str, Vec<(Basis, OnceLock<Option<Measured>>)>>;
static SCORES: LazyLock<Scores> = LazyLock::new(|| {
    let bases = || TaskType::ALL.into_iter().map(Basis::Task).chain([Situation::Video, Situation::LongContext].map(Basis::Situation));
    FAMILIES.iter().chain(GO_FAMILIES).map(|f| (f.name, bases().map(|b| (b, OnceLock::new())).collect())).collect()
});

/// `spec`'s score for `basis`, or `None` when no figure measures it for that work.
pub fn measured(spec: &ModelSpec, basis: Basis) -> Option<Measured> {
    let (family, _) = family_of(spec.id)?;
    let (_, score) = SCORES.get(family.name)?.iter().find(|(b, _)| *b == basis)?;
    *score.get_or_init(|| scored(family, basis))
}

fn scored(family: &Family, basis: Basis) -> Option<Measured> {
    let weights = predictors(basis).weights;
    let total: f64 = weights.iter().map(|(_, w)| w).sum();
    let mut sum = 0.0;
    let mut lead: Option<(&'static Figure, f64)> = None;
    for (benchmark, weight) in weights {
        if let Some(figure) = counted(family.name, *benchmark) {
            let top = best(*benchmark).unwrap_or(figure.value);
            let kept = if figure.source.origin == Origin::Vendor { VENDOR_DISCOUNT } else { 1.0 };
            sum += weight * benchmark.normalized(figure.value, top) * kept;
            if lead.is_none_or(|(_, w)| *weight > w) {
                lead = Some((figure, *weight));
            }
        } else {
            sum += weight * floor(*benchmark);
        }
    }
    lead.map(|(lead, _)| Measured { score: if total > 0.0 { sum / total } else { 0.0 }, lead })
}

/// Where unmeasured models go, after every measured one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unmeasured {
    /// Higher tier first, then the given order (a task's default chain).
    ByTier,
    /// The given order (re-ranking a chain that is already ordered).
    AsGiven,
}

/// One model's place in a ranking.
pub(super) struct Entry {
    pub spec: &'static ModelSpec,
    pub measured: Option<Measured>,
    /// Measured models of the same group are a statistical tie.
    pub group: usize,
}

/// `models` ranked for `basis`. Measured models come first, by score; a run of models within
/// the tie band of the run's best is ordered by cost per task, then blended price per token,
/// then the measured model's own id order, then the given order. Unmeasured models follow,
/// never above a measured one.
///
/// The models of OpenCode's Go plan are seated last ([`seat`]), so the order of the others is the
/// same with and without them.
pub fn rank(models: &[&'static ModelSpec], basis: Basis, unmeasured: Unmeasured) -> Vec<&'static ModelSpec> {
    ranked(models, basis, unmeasured).into_iter().map(|e| e.spec).collect()
}

pub(super) fn ranked(models: &[&'static ModelSpec], basis: Basis, unmeasured: Unmeasured) -> Vec<Entry> {
    let (go, others): (Vec<_>, Vec<_>) = models.iter().copied().partition(|m| m.provider == ProviderId::OpenCodeGo);
    let others = ranked_together(&others, basis, unmeasured);
    if go.is_empty() {
        return others;
    }
    if others.is_empty() {
        return ranked_together(&go, basis, unmeasured);
    }
    seat(ranked_together(&go, basis, unmeasured), others, predictors(basis).tie_band)
}

fn ranked_together(models: &[&'static ModelSpec], basis: Basis, unmeasured: Unmeasured) -> Vec<Entry> {
    let band = predictors(basis).tie_band;
    let (mut known, mut unknown): (Vec<_>, Vec<_>) = models
        .iter()
        .copied()
        .enumerate()
        .map(|(at, spec)| (at, spec, measured(spec, basis)))
        .partition(|(_, _, m)| m.is_some());
    let score = |m: &Option<Measured>| m.map_or(0.0, |m| m.score);
    known.sort_by(|a, b| score(&b.2).total_cmp(&score(&a.2)).then(a.0.cmp(&b.0)));
    let mut out = Vec::with_capacity(models.len());
    let mut start = 0;
    while start < known.len() {
        let floor = score(&known[start].2) - band;
        let end = start + known[start..].iter().take_while(|k| score(&k.2) >= floor).count();
        let mut tie = known[start..end].to_vec();
        sort_tie_group(&mut tie);
        out.extend(tie.into_iter().map(|(_, spec, measured)| Entry { spec, measured, group: start }));
        start = end;
    }
    match unmeasured {
        Unmeasured::ByTier => unknown.sort_by_key(|(at, spec, _)| (Reverse(spec.tier), *at)),
        Unmeasured::AsGiven => unknown.sort_by_key(|(at, _, _)| *at),
    }
    out.extend(unknown.into_iter().map(|(_, spec, _)| Entry { spec, measured: None, group: usize::MAX }));
    out
}

/// Sorts a statistical-tie group cheapest first using a transitive key:
/// - when every model in the group has a measured `cost_per_task`, sort by `(cost_per_task, token_price)`
/// - otherwise sort by `token_price`, and within any equal-`token_price` run where every model
///   has `cost_per_task`, break ties by `cost_per_task`.
fn sort_tie_group(tie: &mut [(usize, &'static ModelSpec, Option<Measured>)]) {
    let all_have_task_cost = |slice: &[(usize, &'static ModelSpec, Option<Measured>)]| {
        slice.iter().all(|(_, spec, _)| task_cost(family_of(spec.id).map(|f| f.0)).is_some())
    };
    if all_have_task_cost(tie) {
        tie.sort_by(|a, b| {
            let (fa, fb) = (family_of(a.1.id), family_of(b.1.id));
            known_first(task_cost(fa.map(|f| f.0)), task_cost(fb.map(|f| f.0)))
                .then_with(|| known_first(token_price(fa.map(|f| f.0)), token_price(fb.map(|f| f.0))))
                .then(fa.map(|f| f.1).cmp(&fb.map(|f| f.1)))
                .then(a.0.cmp(&b.0))
        });
        return;
    }
    tie.sort_by(|a, b| {
        let (fa, fb) = (family_of(a.1.id), family_of(b.1.id));
        known_first(token_price(fa.map(|f| f.0)), token_price(fb.map(|f| f.0)))
            .then(fa.map(|f| f.1).cmp(&fb.map(|f| f.1)))
            .then(a.0.cmp(&b.0))
    });
    let mut i = 0;
    while i < tie.len() {
        let price = token_price(family_of(tie[i].1.id).map(|f| f.0));
        let mut j = i + 1;
        while j < tie.len() && token_price(family_of(tie[j].1.id).map(|f| f.0)) == price {
            j += 1;
        }
        if j - i > 1 && all_have_task_cost(&tie[i..j]) {
            tie[i..j].sort_by(|a, b| {
                let (fa, fb) = (family_of(a.1.id), family_of(b.1.id));
                known_first(task_cost(fa.map(|f| f.0)), task_cost(fb.map(|f| f.0)))
                    .then(fa.map(|f| f.1).cmp(&fb.map(|f| f.1)))
                    .then(a.0.cmp(&b.0))
            });
        }
        i = j;
    }
}

pub(super) fn task_cost(f: Option<&Family>) -> Option<f64> {
    f.and_then(|f| f.cost_per_task.as_ref()).map(|c| c.usd)
}

pub(super) fn token_price(f: Option<&Family>) -> Option<f64> {
    f.and_then(|f| f.price.as_ref()).map(|p| p.blended())
}

fn known_first(a: Option<f64>, b: Option<f64>) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => a.total_cmp(&b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}
