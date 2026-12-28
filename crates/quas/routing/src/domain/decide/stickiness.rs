//! Stickiness within the chain's pick: keep the warm model, hold a downgrade, step down one tier.
//!
//! Three rules read evidence instead of the task label alone. An upgrade waits when a large
//! warm cache is at stake: the current model takes the turn at full effort ([`upgrade_waits`]).
//! A model that has done a kind of work as well as its provider's stronger model keeps that
//! work ([`earned`]). And a turn that would stay on a model whose previous work failed its
//! check, was undone or is being corrected moves up one tier ([`move_up`]).

use std::cmp::Reverse;

use super::pinned::can_serve;
use super::switch_gate::{switch_gate, CORRECTION_P};
use super::task::TaskSource;
use super::{Adjustment, Choice, RouteInput, RoutingState, Rule};
use kael_catalog::domain::model_table::{default_chain, models, ModelSpec, Pick, TaskType, Tier};
use kael_judgment::domain::thresholds::TOP_THRESHOLD;
use kael_shared::domain::wording::human_count;
use kael_shared::ProviderId;
use crate::domain::track_record::{stand_in_note, stands_in};
use crate::domain::warm_cache as cache;

/// Cached tokens from which an upgrade waits for evidence instead of happening at once.
/// Rebuilding this much on the stronger model costs more than a turn of its work, and the
/// logged model switches rebuilt about 270,000 tokens each. Below it the upgrade is immediate,
/// as it always was. A starting value: no graded comparison of "everyday model at full effort"
/// against the top model backs it yet.
pub(super) const UPGRADE_WAITS_FROM_TOKENS: u64 = 100_000;

/// Apply stickiness to the chain's best pick.
pub(super) fn sticky(
    state: &mut RoutingState,
    input: &RouteInput,
    task: TaskType,
    source: TaskSource,
    chain: &[&'static ModelSpec],
    best: Pick,
    current: Option<&'static ModelSpec>,
) -> Choice {
    let Some(cur) = current else {
        state.held = 0;
        let (rule, why) = match &state.current {
            None => (Rule::FirstTurn, "first turn".to_string()),
            Some((_, id)) => (Rule::CurrentUnavailable, format!("{id} cannot serve this turn any more")),
        };
        return match earned(best.spec, task, input) {
            Some((spec, note)) => Choice::plain(Rule::Earned, spec, format!("{why}; {note}"), false),
            None => Choice::plain(rule, best.spec, why, best.dropped_tier),
        };
    };
    let against = evidence_against(input);
    let choice = settle(state, input, task, source, chain, best, cur, against.is_some());
    match against {
        Some(why) if choice.spec == cur => move_up(state, input, task, chain, cur, why).unwrap_or(choice),
        _ => choice,
    }
}

/// What says the current model's last work did not hold up: the check failed, the person undid
/// it, or this turn is likely a correction of it.
fn evidence_against(input: &RouteInput) -> Option<&'static str> {
    if let Some(setback) = input.setback {
        return Some(setback.words());
    }
    input.signals.and_then(|s| s.correction_p).filter(|p| *p >= CORRECTION_P).map(|_| "a likely correction")
}

/// The stickiness rules proper, for a session that has a current model. `pressed` says there is
/// evidence against that model, so no upgrade waits.
#[allow(clippy::too_many_arguments)]
fn settle(
    state: &mut RoutingState,
    input: &RouteInput,
    task: TaskType,
    source: TaskSource,
    chain: &[&'static ModelSpec],
    best: Pick,
    cur: &'static ModelSpec,
    pressed: bool,
) -> Choice {
    let own: Vec<_> = chain.iter().copied().filter(|s| s.provider == cur.provider && can_serve(s, task, input)).collect();
    let gate = switch_gate(input, task, source);
    let hold_within = |state: &mut RoutingState, own: &[&'static ModelSpec], kept: Rule, note: String| {
        let waits = |target: &'static ModelSpec| (!pressed).then(|| upgrade_waits(state.warm.as_ref(), input, task, source, cur, target)).flatten();
        let waiting = own.first().filter(|target| target.tier > cur.tier).and_then(|target| waits(target));
        match waiting {
            Some(choice) => {
                state.held = 0;
                choice
            }
            None => hold_within(state, input, task, cur, own, kept, note),
        }
    };
    if cur.tier < task.needed_tier() && !best.dropped_tier
        && gate.as_ref().is_none_or(|gate| !gate.confident && !gate.forced)
    {
        if let Some(target) = own.iter().copied().find(|spec| spec.tier >= task.needed_tier()) {
            return hold_within(state, &[target], Rule::QualityFloor, "task quality floor".into());
        }
        state.held = 0;
        return stay(Rule::QualityFloor, best.spec, format!("switched from {} to meet the task quality floor", cur.provider), best.dropped_tier);
    }
    if best.spec.provider == cur.provider {
        return hold_within(state, &own, Rule::WarmSession, "same provider".into());
    }
    let Some(gate) = gate else {
        return stay(Rule::WarmSession, cur, "same task, warm session".into(), cur.tier < task.needed_tier());
    };
    let as_strong_here = own.first().is_some_and(|k| k.tier >= best.spec.tier);
    if !gate.confident && as_strong_here {
        let why = format!("not confident enough to switch from {} ({})", cur.provider, gate.why);
        return hold_within(state, &own, Rule::NotConfident, why);
    }
    if !gate.forced && as_strong_here && cache::worth_keeping(state.warm.as_ref(), cur.provider, cur.id, input.now_ms) {
        let tokens = state.warm.as_ref().map_or(0, |w| w.tokens);
        let why = format!("keeping {}: its {} token cache is warm and no stronger model is on offer", cur.provider, kael_shared::domain::wording::human_count(tokens));
        return hold_within(state, &own, Rule::WarmCache, why);
    }
    state.held = 0;
    let why = format!("switched from {} ({})", cur.provider, gate.why);
    Choice::plain(Rule::Switched, best.spec, why, best.dropped_tier)
}

pub(super) fn stay(rule: Rule, spec: &'static ModelSpec, why: String, dropped_tier: bool) -> Choice {
    Choice::plain(rule, spec, why, dropped_tier)
}

/// The user's own evidence, unless they wrote the chain for this kind of work themselves.
fn records_for<'a>(input: &RouteInput<'a>, task: TaskType) -> Option<&'a crate::domain::track_record::TrackRecords> {
    input.records.filter(|_| input.overrides.get(task).is_none() && !input.signals.is_some_and(|s| s.very_hard_p >= TOP_THRESHOLD))
}

fn earned_note(lower: &ModelSpec, higher: &ModelSpec, task: TaskType, input: &RouteInput) -> Option<String> {
    let records = records_for(input, task).filter(|r| stands_in(lower, higher, task, r))?;
    let counts = stand_in_note(lower, higher, task, records)?;
    Some(format!("{} has done {task} work as well as {} so far ({counts})", lower.id, higher.id))
}

/// A lower-tier model of `best`'s provider that has earned this kind of work on the user's own
/// accepted turns (the nearest tier below, when several have), and the words for it.
fn earned(best: &'static ModelSpec, task: TaskType, input: &RouteInput) -> Option<(&'static ModelSpec, String)> {
    models()
        .iter()
        .filter(|m| m.provider == best.provider && m.routed && m.tier < best.tier && can_serve(m, task, input))
        .filter_map(|m| earned_note(m, best, task, input).map(|note| (m, note)))
        .max_by_key(|(m, _)| m.tier)
}

/// Why the upgrade from `cur` to `target` does not happen this turn, as the choice to make
/// instead; `None` when it happens. Two reasons: `cur` has earned this work, or a large warm
/// cache is at stake and nothing says the work is beyond `cur`. The second is only taken when
/// Jev judged the turn (so a correction can be seen next turn), never for security or very
/// hard work, and never from a light model.
fn upgrade_waits(
    warm: Option<&cache::WarmCache>,
    input: &RouteInput,
    task: TaskType,
    source: TaskSource,
    cur: &'static ModelSpec,
    target: &'static ModelSpec,
) -> Option<Choice> {
    if let Some(note) = earned_note(cur, target, task, input) {
        return Some(Choice::plain(Rule::Earned, cur, note, false));
    }
    let very_hard = input.signals.is_some_and(|s| s.very_hard_p >= TOP_THRESHOLD);
    let tokens = warm.filter(|_| cache::worth_keeping(warm, cur.provider, cur.id, input.now_ms)).map_or(0, |w| w.tokens);
    let waits = input.defer_upgrades
        && source == TaskSource::Jev
        && task != TaskType::Security
        && !very_hard
        && cur.tier >= Tier::Everyday
        && tokens >= UPGRADE_WAITS_FROM_TOKENS;
    waits.then(|| Choice {
        rule: Rule::UpgradeWaits,
        shaped_by: Vec::new(),
        spec: cur,
        why: format!(
            "{} takes this at full effort: its {} token cache is warm, and it moves up if the check fails or you correct it",
            cur.id,
            human_count(tokens)
        ),
        dropped_tier: true,
        adjustment: Adjustment::UpgradeWaiting,
    })
}

/// One tier up from `cur` on its own provider, after `why` counted against it: the lowest
/// stronger model that can take the turn (one the chain offers first; only those when the
/// user wrote the chain). OpenCode's Go plan has no top model, so from there the
/// best top model takes over, whoever has it. `None` when `cur` is already the strongest that can.
fn move_up(
    state: &mut RoutingState,
    input: &RouteInput,
    task: TaskType,
    chain: &[&'static ModelSpec],
    cur: &'static ModelSpec,
    why: &str,
) -> Option<Choice> {
    let own_chain = input.overrides.get(task).is_some();
    let on_chain = |m: &ModelSpec| chain.contains(&m);
    let up = models()
        .iter()
        .filter(|m| m.provider == cur.provider && m.routed && !m.very_hard_only && m.tier > cur.tier)
        .filter(|m| can_serve(m, task, input) && (!own_chain || on_chain(m)))
        .min_by_key(|m| (m.tier, !on_chain(m)))
        .or_else(|| {
            let stronger = |m: &&'static ModelSpec| cur.provider == ProviderId::OpenCodeGo && m.tier > cur.tier && !own_chain && can_serve(m, task, input);
            default_chain(TaskType::HardDebug, false).into_iter().find(stronger)
        })?;
    state.held = 0;
    Some(Choice {
        rule: Rule::MovedUp,
        shaped_by: Vec::new(),
        spec: up,
        why: format!("moved up from {} after {why}", cur.id),
        dropped_tier: up.tier < task.needed_tier(),
        adjustment: Adjustment::MovedUp,
    })
}

/// Staying on a provider, the chain wants `own[0]` there (`own` is the chain's
/// servable entries of that provider, best first, never empty here). An upgrade is
/// immediate (quality matters now). A downgrade is held for up to `MAX_HOLD - 1`
/// consecutive turns, because dropping a tier rebuilds the cache and short dips in
/// difficulty are common; then it steps down ONE tier, not all the way.
fn hold_within(
    state: &mut RoutingState,
    input: &RouteInput,
    task: TaskType,
    cur: &'static ModelSpec,
    own: &[&'static ModelSpec],
    kept: Rule,
    note: String,
) -> Choice {
    let target = own[0];
    let dropped = |spec: &'static ModelSpec| spec.tier < task.needed_tier();
    if target.tier >= cur.tier {
        let upgrade = target.tier > cur.tier;
        state.held = 0;
        let (rule, spec, why) = if upgrade {
            (Rule::Upgrade, target, format!("upgrade within {}", cur.provider))
        } else {
            (kept, cur, format!("same task, warm session ({note})"))
        };
        return Choice::plain(rule, spec, why, dropped(spec));
    }
    state.held += 1;
    let max_hold = crate::domain::switch_cost::downgrade_after(state.warm.as_ref(), cur, target, input.now_ms);
    if state.held < max_hold {
        let why = format!("holding {} for the cache, easier turn {}/{} (rebuild versus holding premium)", cur.id, state.held, max_hold - 1);
        return Choice::plain(Rule::HeldForCache, cur, why, dropped(cur));
    }
    state.held = 0;
    let spec = one_step_down(cur, target, own);
    let why = format!("stepped down after {} easier turns", max_hold - 1);
    Choice::plain(Rule::SteppedDown, spec, why, dropped(spec))
}

/// The highest-tier entry of `own` that is still below `cur`: one step down, never
/// below `target` (which is `own[0]`, so the search always finds something) and never
/// a model the chain does not offer or the user cannot use.
fn one_step_down(cur: &'static ModelSpec, target: &'static ModelSpec, own: &[&'static ModelSpec]) -> &'static ModelSpec {
    own.iter().copied().filter(|m| m.tier < cur.tier).min_by_key(|m| Reverse(m.tier)).unwrap_or(target)
}
