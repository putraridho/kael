//! OpenCode's Go plan is added to a ranking without changing it.

use super::*;
use crate::domain::model_table::{default_chain, tier_ladder, ModelSpec, LADDER_TIERS};
use kael_shared::ProviderId::OpenCodeGo;

fn without_go(chain: Vec<&'static ModelSpec>) -> Vec<&'static ModelSpec> {
    chain.into_iter().filter(|m| m.provider != OpenCodeGo).collect()
}

#[test]
fn the_go_plan_changes_nobody_elses_order() {
    let bases = TaskType::ALL.map(|t| (Basis::Task(t), Unmeasured::ByTier));
    for (basis, unmeasured) in bases.into_iter().chain(TaskType::ALL.map(|t| (Basis::Task(t), Unmeasured::AsGiven))) {
        let pool: Vec<_> = models().iter().filter(|m| m.routed).collect();
        let alone = rank(&without_go(pool.clone()), basis, unmeasured);
        let with_go = rank(&pool, basis, unmeasured);
        assert_eq!(with_go.len(), pool.len(), "{basis:?}: nothing is lost");
        assert_eq!(without_go(with_go), alone, "{basis:?} {unmeasured:?}");
    }
    assert!(GO_FAMILIES.iter().all(|go| FAMILIES.iter().all(|f| f.name != go.name)), "Go's figures set no best and no floor");
}

#[test]
fn go_models_stand_where_their_figures_put_them() {
    let at = |chain: &[&ModelSpec], id: &str| chain.iter().position(|m| m.id == id).unwrap_or_else(|| panic!("{id}"));
    let feature = default_chain(TaskType::Feature, false);
    assert!(at(&feature, "claude-sonnet-5-5") < at(&feature, "kimi-k3.1-pro"), "Sonnet's Coding Agent Index is higher");
    assert!(at(&feature, "kimi-k3.1-pro") < at(&feature, "minimax-m4"), "Kimi K3.1 Pro has a Coding Agent Index of its own");
    let first_host = feature.iter().position(|m| m.provider.is_uncensored_host()).unwrap();
    assert!(at(&feature, "hy4") < first_host, "Go stands before the uncensored hosts");
    let hardest = default_chain(TaskType::Feature, true);
    let first_go = hardest.iter().position(|m| m.provider == OpenCodeGo).unwrap();
    assert!(hardest[first_go..].iter().all(|m| m.provider == OpenCodeGo), "very hard work reaches Go last");
    let light = tier_ladder(LADDER_TIERS[0]);
    assert!(light.iter().any(|m| m.id == "glm-5.3-flash"));
    for task in [TaskType::Security, TaskType::HardDebug, TaskType::Review] {
        assert!(default_chain(task, true).iter().all(|m| m.provider != OpenCodeGo), "{task}");
    }
}
