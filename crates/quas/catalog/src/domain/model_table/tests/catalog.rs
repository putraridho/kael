use super::*;

#[test]
fn model_ids_are_unique_and_chains_resolve() {
    let mut ids: Vec<_> = models().iter().map(|m| (m.provider, m.id)).collect();
    ids.sort_by_key(|(p, id)| (p.as_str(), *id));
    ids.dedup();
    assert_eq!(ids.len(), models().len());
    for t in TaskType::ALL {
        for vh in [false, true] {
            assert!(!default_chain(t, vh).is_empty(), "{t} very_hard={vh}");
        }
    }
}

#[test]
fn default_chains_put_every_measured_model_before_any_unmeasured_one() {
    use crate::domain::evidence::{measured, tiers, Basis};
    for t in TaskType::ALL {
        for vh in [false, true] {
            // Go comes last on very hard work, measured or not.
            let chain: Vec<_> = default_chain(t, vh).into_iter().filter(|s| !vh || s.provider != ProviderId::OpenCodeGo).collect();
            let first_unmeasured = chain.iter().position(|s| measured(s, Basis::Task(t)).is_none()).unwrap_or(chain.len());
            assert!(chain[first_unmeasured..].iter().all(|s| measured(s, Basis::Task(t)).is_none()), "{t} very_hard={vh}");
            assert!(chain[first_unmeasured..].windows(2).all(|w| w[0].tier >= w[1].tier), "{t}: unmeasured models go by tier");
            assert!(chain.iter().all(|s| tiers(t).contains(&s.tier) && s.routed), "{t}");
        }
    }
}

#[test]
fn the_evidence_picks_each_tasks_first_choice() {
    let first = |t, vh| default_chain(t, vh)[0].id;
    assert_eq!(first(TaskType::Feature, false), "claude-sonnet-5-5", "best Coding Agent Index and Terminal-Bench of the everyday models");
    assert_eq!(first(TaskType::Frontend, false), "claude-sonnet-5-5", "best WebDev Arena of the everyday models");
    assert_eq!(first(TaskType::Unclear, false), "claude-sonnet-5-5");
    assert_eq!(first(TaskType::HardDebug, false), "claude-opus-5-6", "Terminal-Bench 4.1 73% leads hard debugging even at the FrontierSWE floor");
    assert_eq!(first(TaskType::Security, false), "gemini-4-argon", "ties Opus on measured score (Opus lost 3 points on Terminal-Bench 4.1), cheaper per task");
    assert_eq!(first(TaskType::Review, false), "gemini-4-argon", "ties Opus on measured score, cheaper per task");
    assert_eq!(first(TaskType::Docs, false), "claude-sonnet-5-6", "Intelligence Index 59, ahead of Hydrogen and Sonnet 5.5; no Text Arena figure for any of them");
    for t in [TaskType::Explain, TaskType::CurrentInfo, TaskType::SimpleEdit] {
        assert_eq!(first(t, false), "gpt-6.1-terra", "{t}: good enough and cheapest per task");
    }
}
#[test]
fn older_claude_models_are_listed_after_the_current_ones_and_never_routed_by_default() {
    const OLDER: [&str; 9] = [
        "claude-fable-5-1",
        "claude-fable-5",
        "claude-opus-5",
        "claude-opus-4-8",
        "claude-opus-4-7",
        "claude-opus-4-6",
        "claude-sonnet-5",
        "claude-sonnet-4-6",
        "claude-haiku-4-5",
    ];
    let claude: Vec<_> = models().iter().filter(|m| m.provider == Claude).map(|m| m.id).collect();
    for family in ["opus", "sonnet", "haiku", "fable"] {
        let first = claude.iter().find(|id| id.split('-').any(|part| part == family)).unwrap();
        assert!(!OLDER.contains(first), "`{family}` must resolve to the current model, got {first}");
    }
    for t in TaskType::ALL {
        for vh in [false, true] {
            assert!(default_chain(t, vh).iter().all(|s| !OLDER.contains(&s.id)), "{t} very_hard={vh}");
        }
    }
    assert_eq!(find(Claude, "claude-haiku-4-5").map(|m| m.context_tokens), Some(200_000));
}

#[test]
fn task_type_round_trips() {
    for t in TaskType::ALL {
        assert_eq!(t.as_str().parse::<TaskType>().unwrap(), t);
    }
    assert!("nope".parse::<TaskType>().is_err());
}

#[test]
fn very_hard_only_models_need_very_hard() {
    for t in TaskType::ALL {
        assert!(default_chain(t, false).iter().all(|s| !s.very_hard_only));
    }
    let hard = default_chain(TaskType::HardDebug, true);
    assert!(hard.iter().any(|s| s.id == "claude-fable-5-2"));
    assert!(hard.iter().any(|s| s.id == "gpt-6-astra"));
    assert!(default_chain(TaskType::HardDebug, false).iter().all(|s| s.id != "gpt-6-astra" && s.id != "claude-fable-5-2"));
}

#[test]
fn allowed_for_blocks_security_on_deepseek_grok_go_and_uncensored_hosts_for_every_task() {
    for spec in models() {
        for t in TaskType::ALL {
            let blocked = t == TaskType::Security && matches!(spec.provider, DeepSeek | Grok | ProviderId::OpenCodeGo | ProviderId::Oathbreaker | ProviderId::NanoGpt);
            assert_eq!(allowed_for(t, spec), !blocked, "{t} {}", spec.id);
        }
    }
    for t in TaskType::ALL {
        for vh in [false, true] {
            for s in default_chain(t, vh) {
                assert!(allowed_for(t, s));
            }
        }
    }
}

#[test]
fn every_provider_is_reachable_in_default_chains() {
    for (p, id) in [
        (Claude, "claude-opus-5-5"),
        (Codex, "gpt-6.2-sol"),
        (DeepSeek, "deepseek-v4-pro"),
        (Gemini, "gemini-4-neon-high"),
        (Gemini, "gemini-4-hydrogen-low"),
        (Gemini, "gemini-pro-orchestrator"),
        (Gemini, "claude-opus-5-5-high"),
        (Grok, "grok-4.7"),
        (Grok, "grok-4.6"),
        (Grok, "grok-4.5"),
        (ProviderId::OpenCodeGo, "kimi-k3.1-pro"),
        (ProviderId::OpenCodeGo, "glm-5.3-flash"),
    ] {
        assert!(find(p, id).is_some(), "missing {p}:{id}");
        assert!(
            TaskType::ALL.iter().any(|&t| default_chain(t, false).iter().any(|s| s.provider == p && s.id == id)),
            "{p}:{id} is not reachable in any default chain"
        );
    }
}

#[test]
fn each_routing_off_rung_holds_its_tier_from_every_provider_that_has_one() {
    for tier in LADDER_TIERS {
        let ladder = tier_ladder(tier);
        assert!(ladder.iter().all(|s| s.tier == tier && s.routed && !s.very_hard_only), "{tier:?}");
        let providers: std::collections::HashSet<_> = ladder.iter().map(|s| s.provider).collect();
        let expected: std::collections::HashSet<_> =
            models().iter().filter(|s| s.tier == tier && s.routed && !s.very_hard_only).map(|s| s.provider).collect();
        let expected: std::collections::HashSet<_> = match tier {
            Tier::Top => expected.into_iter().filter(|p| !matches!(p, ProviderId::DeepSeek | ProviderId::Grok | ProviderId::Oathbreaker | ProviderId::NanoGpt)).collect(),
            _ => expected,
        };
        assert_eq!(providers, expected, "{tier:?}");
    }
}

#[test]
fn only_deepseek_v4_pro_and_glm_5_3_are_blind_to_attached_images() {
    let blind: Vec<&str> = models().iter().filter(|m| !sees_images(m)).map(|m| m.id).collect();
    assert_eq!(blind, ["deepseek-v4-pro", "glm-5.3"]);
}

#[test]
fn gemini_helium_is_routed_beside_hydrogen_and_ranks_by_its_own_evidence() {
    use crate::domain::evidence::{measured, Basis};
    let helium = find(Gemini, "gemini-helium").expect("Helium is in the catalog");
    assert_eq!((helium.tier, helium.routed, helium.only_when_listed), (Tier::Everyday, true, false));
    for t in [TaskType::Unclear, TaskType::Docs, TaskType::Explain, TaskType::Feature, TaskType::Frontend, TaskType::SimpleEdit] {
        assert!(measured(helium, Basis::Task(t)).is_some(), "Helium has measured figures for {t}");
    }
    for t in [TaskType::Feature, TaskType::Unclear, TaskType::Docs, TaskType::Explain] {
        let chain = default_chain(t, false);
        let at = |id: &str| chain.iter().position(|s| s.id == id).unwrap_or_else(|| panic!("{id} not in the {t} chain"));
        assert!(at("gemini-4-hydrogen") < at("gemini-helium"), "Hydrogen comes first for {t} while both are listed");
    }
}

#[test]
fn claude_5_6_is_routed_beside_5_5_and_ranks_by_its_own_evidence() {
    use crate::domain::evidence::{measured, Basis};
    let opus = find(Claude, "claude-opus-5-6").expect("Opus 5.6 is in the catalog");
    let sonnet = find(Claude, "claude-sonnet-5-6").expect("Sonnet 5.6 is in the catalog");
    assert_eq!((opus.tier, opus.routed), (Tier::Top, true));
    assert_eq!((sonnet.tier, sonnet.routed), (Tier::Everyday, true));
    assert!(measured(opus, Basis::Task(TaskType::Explain)).is_some() && measured(sonnet, Basis::Task(TaskType::Explain)).is_some());
    assert!(measured(opus, Basis::Task(TaskType::HardDebug)).is_some(), "Terminal-Bench 4.1 counts for hard debugging");
    let hard_debug = default_chain(TaskType::HardDebug, false);
    let at = |id: &str| hard_debug.iter().position(|s| s.id == id).unwrap_or_else(|| panic!("{id} not in the hard debug chain"));
    assert!(at("claude-opus-5-6") < at("claude-opus-5-5"), "Opus 5.6 leads on Terminal-Bench 4.1 and is no longer zeroed out for lacking FrontierSWE");
    let docs = default_chain(TaskType::Docs, false);
    assert_eq!(docs[0].id, "claude-sonnet-5-6", "its Intelligence Index of 59 leads the everyday models");
    assert!(find(Claude, "claude-opus-5-5").is_some_and(|m| m.routed) && find(Claude, "claude-sonnet-5-5").is_some_and(|m| m.routed));
    assert_eq!((MODEL_MID, MODEL_STRONG), (sonnet.id, opus.id), "kael-claude switches between the 5.6 models");
    let first = |tier: Tier| models().iter().find(|m| m.provider == Claude && m.tier == tier).unwrap().id;
    assert_eq!((first(Tier::Everyday), first(Tier::Top)), ("claude-sonnet-5-6", "claude-opus-5-6"), "automatic picks by tier prefer the 5.6 models");
}

#[test]
fn gpt_5_6_sol_and_terra_are_gone_and_luna_stays_superseded() {
    assert!(find(Codex, "gpt-5.6-sol").is_none() && find(Codex, "gpt-5.6-terra").is_none(), "retired from Codex on 2026-12-23");
    assert!(find(Codex, "gpt-5.6-luna").is_some_and(|m| !m.routed));
}

#[test]
fn enterprise_only_gemini_models_are_routed_only_when_listed() {
    for id in ["gemini-4-argon", "gemini-3.8-flash"] {
        let spec = find(Gemini, id).unwrap_or_else(|| panic!("{id} missing from catalog"));
        assert!(spec.only_when_listed, "{id} must be listed_only");
    }
    let default_usable = Usable::all_of([Gemini]);
    assert!(!default_usable.contains(find(Gemini, "gemini-4-argon").unwrap()));
    assert!(!default_usable.contains(find(Gemini, "gemini-3.8-flash").unwrap()));
    let listed_usable = Usable::new([(Gemini, "gemini-4-argon"), (Gemini, "gemini-3.8-flash")]);
    assert!(listed_usable.contains(find(Gemini, "gemini-4-argon").unwrap()));
    assert!(listed_usable.contains(find(Gemini, "gemini-3.8-flash").unwrap()));
}
