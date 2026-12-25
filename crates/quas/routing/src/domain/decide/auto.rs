//! Automatic routing: the chain's best pick, steered off any nearly spent plan or a
//! provider whose backend served the wrong model last turn, reordered by the user's own
//! accepted work, and led by the best measured model for a situation the turn is in (a video,
//! a long context; see [`super::situation`]). The route line says what the evidence was.

use super::pinned::can_serve;
use super::situation::situation;
use super::stickiness::{stay, sticky};
use super::task::TaskSource;
use super::{Choice, NoRoute, RouteInput, RoutingState, Rule, Shaping};
use kael_catalog::domain::evidence::{rank, standing, Basis, Situation, Standing, Unmeasured};
use kael_catalog::domain::model_table::{ModelSpec, TaskType, Tier, pick};
use kael_judgment::domain::thresholds::TOP_THRESHOLD;
use crate::domain::track_record::order_by_evidence;
use kael_shared::{ProviderId, ALL_PROVIDERS};

/// Plan utilisation from which work is steered to other providers, whichever provider the plan
/// belongs to, leaving the last of its quota for when it is the only option.
const PLAN_STEER_AT: f64 = 0.90;

pub(super) fn auto_choice(
    state: &mut RoutingState,
    input: &RouteInput,
    task: TaskType,
    source: TaskSource,
    chain: &[&'static ModelSpec],
) -> Result<Choice, NoRoute> {
    let own_chain = input.overrides.get(task).is_some();
    let current = state.current_spec().filter(|c| can_serve(c, task, input));
    let steer = steered(chain, task, input, state.steered_off);
    let steering_current = steer.excluded.iter().any(|p| current.is_some_and(|c| c.provider == *p));
    if let (TaskSource::NoSignals, Some(cur), false) = (source, current, steering_current) {
        return Ok(stay(Rule::NoJudgment, cur, "Jev unavailable, keeping the current model".into(), false));
    }
    let chain = steer.chain.as_deref().unwrap_or(chain);
    let static_best = pick(chain, task, input.usable, input.allow, input.context_tokens).ok_or(NoRoute::NothingUsable { task })?;
    let servable = |chain: &[&'static ModelSpec]| chain.iter().copied().filter(|s| can_serve(s, task, input)).collect::<Vec<_>>();
    let learned = input.records.filter(|_| !own_chain).map(|r| order_by_evidence(chain, task, r));
    let steered_chain = chain;
    let chain = learned.as_deref().unwrap_or(chain);
    let favoured = situation(task, input.context_tokens, input.video).filter(|_| !own_chain);
    let led = favoured.map(|s| rank(chain, Basis::Situation(s), Unmeasured::AsGiven));
    let chain = led.as_deref().unwrap_or(chain);
    let best = pick(chain, task, input.usable, input.allow, input.context_tokens).ok_or(NoRoute::NothingUsable { task })?;
    let situation_standing = favoured.and_then(|s| standing(best.spec, &servable(chain), Basis::Situation(s)).map(|st| (s, st)));
    let situation_led = situation_standing.is_some_and(|(_, st)| st != Standing::Unmeasured);
    let situation_note = situation_standing.map(|(s, st)| st.note(Basis::Situation(s)));
    let learned_note = (best.spec != static_best.spec && !situation_led).then(|| "preferred on accepted work so far".to_string());
    let task_note = (!own_chain && !situation_led && best.spec == static_best.spec)
        .then(|| standing(best.spec, &servable(steered_chain), Basis::Task(task)))
        .flatten()
        .map(|st| st.note(Basis::Task(task)));
    let mut choice = if steering_current {
        state.held = 0;
        let who = steer.excluded.iter().map(|p| p.as_str()).collect::<Vec<_>>().join(", ");
        stay(Rule::SteeredOff, best.spec, format!("leaving {who} for an eligible alternative"), best.dropped_tier)
    } else if favoured == Some(Situation::Video) && situation_led {
        state.held = 0;
        stay(Rule::Situation, best.spec, "best placed for this turn".into(), best.dropped_tier)
    } else {
        sticky(state, input, task, source, chain, best, current)
    };
    if !own_chain && input.minimum_tier.is_none() && task.needed_tier() >= kael_catalog::domain::model_table::Tier::Everyday
        && task != TaskType::Unclear && choice.spec.tier == kael_catalog::domain::model_table::Tier::Everyday
        && input.signals.is_some_and(|s| s.task_confidence >= 0.7)
        && (input.expiring_headroom)(choice.spec.provider)
    {
        if let Some(up) = kael_catalog::domain::model_table::models().iter().find(|m| {
            m.provider == choice.spec.provider && m.routed && !m.very_hard_only && m.tier > choice.spec.tier
                && m.billing == kael_catalog::domain::model_table::Billing::Subscription && can_serve(m, task, input)
        }) {
            choice = Choice::plain(Rule::SpareAllowance, up, format!("using spare {} plan allowance before its window resets", up.provider), false);
            state.held = 0;
        }
    }
    if let Some(note) = steer.note.filter(|_| !steer.excluded.contains(&choice.spec.provider)) {
        choice.why = format!("{}; {note}", choice.why);
        choice.shaped_by.push(Shaping::SteeredOff);
    }
    if choice.spec.provider == ProviderId::OpenCodeGo && choice.spec.tier < task.needed_tier() {
        choice.why = format!("{}; no top model can take it now", choice.why);
    }
    if choice.spec == best.spec {
        let learned = learned_note.is_some().then_some(Shaping::Learned);
        let situation = situation_led.then_some(Shaping::Situation);
        choice.shaped_by.extend(learned.into_iter().chain(situation));
    }
    for note in [situation_note, learned_note, task_note].into_iter().flatten() {
        if choice.spec == best.spec {
            choice.why = format!("{}; {note}", choice.why);
        }
    }
    Ok(choice)
}

/// The chain minus the providers the session is steering away from, and why. Two reasons
/// steer: a provider's plan nearly used up, and a provider whose backend just served a different
/// model than asked. If nothing else can serve, `chain` is `None` and the steering is dropped,
/// so it never leaves the user without an answer. Nor is a turn steered to OpenCode's Go plan
/// when it needs a top model, which that plan has none of.
struct Steer {
    chain: Option<Vec<&'static ModelSpec>>,
    excluded: Vec<ProviderId>,
    note: Option<String>,
}

fn steered(chain: &[&'static ModelSpec], task: TaskType, input: &RouteInput, steered_off: Option<ProviderId>) -> Steer {
    let mut excluded: Vec<ProviderId> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for provider in ALL_PROVIDERS {
        if let Some(used) = (input.plan_utilization)(provider).filter(|u| *u >= PLAN_STEER_AT) {
            excluded.push(provider);
            notes.push(format!("steered off {provider} (plan {:.0}% used)", used * 100.0));
        }
    }
    if let Some(p) = steered_off {
        excluded.push(p);
        notes.push(format!("steered off {p} (served the wrong model last turn)"));
    }
    if excluded.is_empty() {
        return Steer { chain: None, excluded: vec![], note: None };
    }
    let others: Vec<_> = chain.iter().copied().filter(|s| !excluded.contains(&s.provider)).collect();
    let hardest = task.needed_tier() == Tier::Top || input.signals.is_some_and(|s| s.very_hard_p >= TOP_THRESHOLD);
    let as_good: Vec<_> = others.iter().copied().filter(|s| !hardest || s.provider != ProviderId::OpenCodeGo).collect();
    if pick(&as_good, task, input.usable, input.allow, input.context_tokens).is_none() {
        return Steer { chain: None, excluded: vec![], note: None };
    }
    Steer { chain: Some(others), excluded, note: Some(notes.join("; ")) }
}
