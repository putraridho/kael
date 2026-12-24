//! The ranking rule: independent figures first, vendor figures discounted, ties settled by cost,
//! missing evidence never helping.

use super::*;
use crate::domain::evidence::rank::floor;

#[test]
fn an_independent_figure_counts_over_a_vendors_and_the_newest_over_an_older_one() {
    let opus = counted(families_name("claude-opus-5-5"), Benchmark::TerminalBench).unwrap();
    assert_eq!((opus.value, opus.source.origin), (62.12, Origin::Independent), "Vals' 4.1 run, not its 4.0 65.15% or Anthropic's 66.4%");
    let argon = counted(families_name("gemini-4-argon"), Benchmark::TerminalBench).unwrap();
    assert_eq!((argon.value, argon.source.edition), (57.58, Some("4.0")), "no 4.1 run yet, so the 4.0 one stands in");
    let carbon = counted(families_name("gemini-4-carbon"), Benchmark::Hallucination).unwrap();
    assert_eq!(carbon.value, 4.0, "December's figure, not October's 11%");
}

fn families_name(id: &str) -> &'static str {
    family_of(id).unwrap().0.name
}

#[test]
fn a_vendor_figure_is_used_only_when_no_independent_one_exists_and_is_discounted() {
    let fable = counted(families_name("claude-fable-5-2"), Benchmark::FrontierSwe).unwrap();
    assert_eq!(fable.source.origin, Origin::Vendor);
    let expected = 0.7 * Benchmark::TerminalBench.normalized(66.16, 73.0) + 0.3 * 100.0 * VENDOR_DISCOUNT;
    assert!(close(score("claude-fable-5-2", Basis::Task(TaskType::HardDebug)), expected));
}

#[test]
fn a_missing_continuous_benchmark_uses_the_observed_floor_so_missing_evidence_never_helps() {
    let neon = score("gemini-4-neon", Basis::Task(TaskType::Security));
    let tb = Benchmark::TerminalBench.normalized(63.64, 73.0);
    let cyber_floor = floor(Benchmark::CyberBench);
    assert!(close(neon, 0.35 * 100.0 + 0.35 * tb + 0.30 * cyber_floor), "{neon}: Neon has no CyberBench figure");
    assert!(neon < score("claude-opus-5-5", Basis::Task(TaskType::Security)), "missing CyberBench never beats a proven security model");
    assert!(
        score("gemini-4-hydrogen", Basis::Task(TaskType::Explain)) < score("gpt-6.1-sol", Basis::Task(TaskType::Explain)),
        "missing hallucination rate never beats a higher Intelligence Index model that was measured on it"
    );
    assert_eq!(floor(Benchmark::VideoInput), 0.0, "binary capabilities stay 0 when unverified");
    assert!(
        score("gemini-4-hydrogen", Basis::Situation(Situation::Video)) > score("gpt-6.2-sol", Basis::Situation(Situation::Video)),
        "a model with verified native video input beats one without it"
    );
}

#[test]
fn tie_group_falls_back_to_blended_price_when_any_tied_model_lacks_per_task_cost() {
    let hard = Basis::Task(TaskType::HardDebug);
    let pool = [spec("claude-fable-5-2"), spec("gpt-6.3-astra"), spec("claude-opus-5-6")];
    let ranked = rank(&pool, hard, Unmeasured::ByTier);
    assert_eq!(ranked[0].id, "claude-opus-5-6", "$4/$20 beats $8/$40 models when per-task cost is missing for one");
    let st = standing(spec("claude-opus-5-6"), &pool, hard).unwrap();
    assert!(matches!(st, Standing::Tied { cheaper: Some(Cheaper::PerToken), .. }), "{st:?}");
}

#[test]
fn elo_scores_are_shares_of_votes_against_the_best() {
    assert!(close(Benchmark::WebDevArena.normalized(1822.0, 1822.0), 100.0));
    assert!(close(Benchmark::WebDevArena.normalized(1422.0, 1822.0), 200.0 / 11.0));
    assert!(close(Benchmark::Hallucination.normalized(52.0, 4.0), 50.0), "48 of the best 96 points");
}

#[test]
fn models_within_the_tie_band_go_cheapest_per_task_first() {
    let review = Basis::Task(TaskType::Review);
    let (argon, opus) = (score("gemini-4-argon", review), score("claude-opus-5-5", review));
    assert!(opus > argon && opus - argon <= predictors(review).tie_band, "{opus} vs {argon}");
    let ranked = rank(&[spec("claude-opus-5-5"), spec("gemini-4-argon")], review, Unmeasured::ByTier);
    assert_eq!(ids(&ranked), ["gemini-4-argon", "claude-opus-5-5"], "Argon costs $7.06 a task, Opus $10.04");
}

#[test]
fn outside_the_tie_band_the_higher_score_wins_whatever_it_costs() {
    let security = Basis::Task(TaskType::Security);
    assert!(score("claude-opus-5-5", security) - score("gpt-6.1-sol", security) > predictors(security).tie_band);
    let ranked = rank(&[spec("gpt-6.1-sol"), spec("claude-opus-5-5")], security, Unmeasured::ByTier);
    assert_eq!(ids(&ranked), ["claude-opus-5-5", "gpt-6.1-sol"], "GPT-6.1 Sol costs $1.27 a task, Opus $10.04");
}

#[test]
fn ids_of_one_measured_model_tie_and_keep_its_default_effort_first() {
    let ranked = rank(&[spec("gemini-4-neon-xhigh"), spec("gemini-4-neon-high"), spec("gemini-4-neon")], Basis::Task(TaskType::Review), Unmeasured::ByTier);
    assert_eq!(ids(&ranked), ["gemini-4-neon", "gemini-4-neon-high", "gemini-4-neon-xhigh"]);
}

#[test]
fn unmeasured_models_rank_after_every_measured_one_by_tier() {
    let pool = [spec("gemini-4-neon-low"), spec("claude-sonnet-5-5-low"), spec("grok-4.5"), spec("gemini-4-hydrogen")];
    let ranked = rank(&pool, Basis::Task(TaskType::Feature), Unmeasured::ByTier);
    assert_eq!(ids(&ranked), ["gemini-4-hydrogen", "grok-4.5", "gemini-4-neon-low", "claude-sonnet-5-5-low"], "Grok 4.5's 8.59% still counts as measured");
    let kept = rank(&pool, Basis::Situation(Situation::Video), Unmeasured::AsGiven);
    assert_eq!(ids(&kept), ["gemini-4-hydrogen", "gemini-4-neon-low", "claude-sonnet-5-5-low", "grok-4.5"], "a situation keeps the chain's order for the rest");
}

#[test]
fn video_and_long_context_follow_the_measured_models_not_a_provider() {
    let routed: Vec<_> = models().iter().filter(|m| m.routed).collect();
    let video = rank(&routed, Basis::Situation(Situation::Video), Unmeasured::ByTier);
    assert_eq!(video[0].id, "gemini-4-neon", "native video input (independently confirmed) and LVBench 89");
    let opus_at = video.iter().position(|s| s.id == "claude-opus-5-5").unwrap();
    let gpt_at = video.iter().position(|s| s.id == "gpt-6.2-sol").unwrap();
    assert!(gpt_at < opus_at, "GPT-6.2 Sol's LVBench 87.6 beats Opus 5.5, which takes no video");
    let long = rank(&routed, Basis::Situation(Situation::LongContext), Unmeasured::ByTier);
    assert_eq!(ids(&long[..2]), ["gemini-4-neon", "gemini-4-neon-high"], "tied with Carbon on GraphWalks, cheaper per task");
    assert!(long.iter().position(|s| s.provider == Codex) < long.iter().position(|s| s.provider == Claude));
}

#[test]
fn quick_work_treats_good_enough_models_as_tied_and_picks_the_cheapest() {
    let chain = default_chain(TaskType::SimpleEdit, false);
    assert_eq!(chain[0].id, "gpt-6.1-terra");
    let edit = Basis::Task(TaskType::SimpleEdit);
    assert!(score("claude-sonnet-5-5", edit) - score("gpt-6.1-terra", edit) <= predictors(edit).tie_band);
    assert!(score("claude-sonnet-5-5", edit) - score("claude-haiku-5-5", edit) > predictors(edit).tie_band, "Haiku is not good enough");
}

#[test]
fn quick_questions_and_simple_edits_may_use_light_models_and_frontier_work_only_top_ones() {
    assert!(tiers(TaskType::SimpleEdit).contains(&Tier::Light));
    assert!(default_chain(TaskType::Explain, false).iter().any(|s| s.tier == Tier::Light));
    for t in [TaskType::Security, TaskType::HardDebug, TaskType::Review] {
        assert!(default_chain(t, true).iter().all(|s| s.tier == Tier::Top), "{t}");
    }
    assert!(default_chain(TaskType::Security, true).iter().all(|s| s.provider != Grok), "the security rule still holds");
}

#[test]
fn gpt_6_3_astra_outranks_6_2_astra_everywhere_both_are_measured() {
    let tb = counted(families_name("gpt-6.3-astra"), Benchmark::TerminalBench).unwrap();
    assert_eq!((tb.value, tb.source.edition), (71.72, Some("4.1")));
    assert_eq!(best_terminal_bench(), 73.0, "Claude Opus 5.6's run is the best Terminal-Bench figure in the table");
    for task in [TaskType::Feature, TaskType::HardDebug, TaskType::Security, TaskType::Review, TaskType::Unclear] {
        let b = Basis::Task(task);
        assert!(score("gpt-6.3-astra", b) > score("gpt-6.2-astra", b), "{task}");
    }
    let routed: Vec<_> = models().iter().filter(|m| m.routed).collect();
    let video = rank(&routed, Basis::Situation(Situation::Video), Unmeasured::ByTier);
    let first_codex = video.iter().find(|s| s.provider == Codex).unwrap();
    assert_eq!(first_codex.id, "gpt-6.3-astra", "the only Codex model with native video input");
}

fn best_terminal_bench() -> f64 {
    FAMILIES.iter().filter_map(|f| counted(f.name, Benchmark::TerminalBench)).map(|f| f.value).fold(0.0, f64::max)
}

#[test]
fn the_route_line_names_the_terminal_bench_version_that_counted() {
    let opus = counted(families_name("claude-opus-5-5"), Benchmark::TerminalBench).unwrap();
    assert_eq!(opus.shown(), "Terminal-Bench 4.1 62% (Vals AI, Dec 2026)");
    let luna = counted(families_name("gpt-6-luna"), Benchmark::TerminalBench).unwrap();
    assert_eq!(luna.shown(), "Terminal-Bench 4.0 14% (Vals AI, Dec 2026)");
}
