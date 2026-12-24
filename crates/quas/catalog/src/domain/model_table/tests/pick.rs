use super::*;
use crate::domain::model_table::models::by_id;

#[test]
fn pick_only_ever_returns_a_usable_provider() {
    for mask in 0..32u32 {
        let provs = providers_in(mask);
        let usable = Usable::all_of(provs.clone());
        for t in TaskType::ALL {
            for vh in [false, true] {
                let chain = default_chain(t, vh);
                if let Some(p) = pick(&chain, t, &usable, &open(), 0) {
                    assert!(provs.contains(&p.spec.provider), "{t} mask {mask}");
                    assert!(allowed_for(t, p.spec));
                }
            }
        }
    }
}

#[test]
fn nothing_usable_gives_none() {
    let usable = Usable::all_of([]);
    for t in TaskType::ALL {
        assert!(pick(&default_chain(t, true), t, &usable, &open(), 0).is_none());
    }
}

#[test]
fn security_never_picks_deepseek_or_grok() {
    let usable = Usable::all_of([DeepSeek, Grok]);
    for vh in [false, true] {
        let chain = default_chain(TaskType::Security, vh);
        assert!(pick(&chain, TaskType::Security, &usable, &open(), 0).is_none());
    }
    let sneaky = [by_id("deepseek-v4-pro"), by_id("grok-4.7")];
    assert!(pick(&sneaky, TaskType::Security, &usable, &open(), 0).is_none());
}

#[test]
fn credits_models_are_skipped_unless_allowed() {
    let usable = Usable::all_of([Claude]);
    let chain = [by_id("claude-fable-5-2"), by_id("claude-opus-5-6")];
    let no = Allowances { credits: false, per_token: true };
    assert_eq!(pick(&chain, TaskType::HardDebug, &usable, &no, 0).unwrap().spec.id, "claude-opus-5-6");
    let yes = Allowances { credits: true, per_token: false };
    assert_eq!(pick(&chain, TaskType::HardDebug, &usable, &yes, 0).unwrap().spec.id, "claude-fable-5-2");
}

#[test]
fn per_token_models_are_skipped_unless_allowed() {
    let usable = Usable::all_of([DeepSeek]);
    let chain = default_chain(TaskType::SimpleEdit, false);
    let no = Allowances { credits: true, per_token: false };
    assert!(pick(&chain, TaskType::SimpleEdit, &usable, &no, 0).is_none());
    let yes = Allowances { credits: false, per_token: true };
    assert_eq!(pick(&chain, TaskType::SimpleEdit, &usable, &yes, 0).unwrap().spec.id, "deepseek-flash");
}

/// A 500K model ahead of a 1M one, for the window rules.
fn sol_then_opus() -> Vec<&'static ModelSpec> {
    vec![by_id("gpt-6.1-sol"), by_id("claude-opus-5-5")]
}

#[test]
fn a_session_bigger_than_the_window_skips_the_model() {
    let usable = Usable::all_of([Codex, Claude]);
    let chain = sol_then_opus();
    assert_eq!(pick(&chain, TaskType::Review, &usable, &open(), 400_000).unwrap().spec.id, "gpt-6.1-sol");
    let p = pick(&chain, TaskType::Review, &usable, &open(), 600_000).unwrap();
    assert_eq!(p.spec.id, "claude-opus-5-5");
    assert_eq!(p.rank, 1);
    assert!(pick(&chain, TaskType::Review, &usable, &open(), 2_000_000).is_none());
}

#[test]
fn a_window_the_backend_reported_replaces_the_catalogs_and_survives_filtering() {
    let chain = sol_then_opus();
    let reported = |tokens| std::collections::HashMap::from([((Codex, "gpt-6.1-sol".to_string()), tokens)]);
    let wide = Usable::all_of([Codex, Claude]).with_windows(reported(900_000));
    assert_eq!(pick(&chain, TaskType::Review, &wide, &open(), 600_000).unwrap().spec.id, "gpt-6.1-sol", "catalog says 500k, the backend says 900k");
    let narrow = Usable::all_of([Codex, Claude]).with_windows(reported(100_000));
    assert_eq!(pick(&chain, TaskType::Review, &Usable::all_of([Codex, Claude]), &open(), 200_000).unwrap().spec.id, "gpt-6.1-sol");
    assert_ne!(pick(&chain, TaskType::Review, &narrow, &open(), 200_000).unwrap().spec.id, "gpt-6.1-sol", "a smaller reported window also counts");
    let kept = wide.filter(|_, _| true).only_providers(&[Codex]).without(&Default::default());
    assert_eq!(pick(&chain, TaskType::Review, &kept, &open(), 600_000).unwrap().spec.id, "gpt-6.1-sol", "filtering keeps the reported windows");
}

#[test]
fn only_claude_hard_debug_picks_opus() {
    let usable = Usable::all_of([Claude]);
    let no_credits = Allowances { credits: false, per_token: false };
    let chain = default_chain(TaskType::HardDebug, false);
    let p = pick(&chain, TaskType::HardDebug, &usable, &no_credits, 0).unwrap();
    assert_eq!(p.spec.id, "claude-opus-5-6");
    assert!(!p.dropped_tier);
    let chain = default_chain(TaskType::HardDebug, true);
    let p = pick(&chain, TaskType::HardDebug, &usable, &open(), 0).unwrap();
    assert_eq!(p.spec.id, "claude-opus-5-6");
}

#[test]
fn dropped_tier_means_below_what_the_task_needs_not_below_the_chain_head() {
    let chain = default_chain(TaskType::Explain, false);
    let p = pick(&chain, TaskType::Explain, &Usable::all_of([Claude]), &open(), 0).unwrap();
    assert_eq!(p.spec.id, "claude-sonnet-5-6");
    assert!(!p.dropped_tier);
    let chain = default_chain(TaskType::SimpleEdit, false);
    let p = pick(&chain, TaskType::SimpleEdit, &Usable::all_of([Codex]), &open(), 0).unwrap();
    assert!(!p.dropped_tier, "{}", p.spec.id);
    let chain = default_chain(TaskType::Explain, false);
    let p = pick(&chain, TaskType::Explain, &Usable::new([(Gemini, "gemini-3.8-flash")]), &open(), 0).unwrap();
    assert_eq!(p.spec.id, "gemini-3.8-flash");
    assert!(p.dropped_tier);
}

#[test]
fn what_a_providers_request_adds_counts_against_its_window_only() {
    let chain = sol_then_opus();
    let usable = Usable::all_of([Codex, Claude]).with_reserves(
        std::collections::HashMap::from([(Codex, 40_000)])
    );
    assert_eq!(
        pick(
            &chain,
            TaskType::Review,
            &Usable::all_of([Codex, Claude]),
            &open(),
            450_000
        ).unwrap().spec.id,
        "gpt-6.1-sol"
    );
    assert_ne!(
        pick(&chain, TaskType::Review, &usable, &open(), 470_000).unwrap().spec.id,
        "gpt-6.1-sol"
    );
    assert_eq!(
        pick(&chain, TaskType::Review, &usable, &open(), 400_000).unwrap().spec.id,
        "gpt-6.1-sol"
    );
    let kept = usable
        .filter(|_, _| true)
        .only_providers(&[Codex, Claude])
        .without(&Default::default());
    assert!(!kept.fits(by_id("gpt-6.1-sol"), 470_000), "filtering keeps the reserves");
}
