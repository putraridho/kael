//! The evidence table is well formed: every figure names a known model and source, and every
//! routed model is either measured or a variant nothing measured.

use super::*;

#[test]
fn every_figure_names_a_measured_model_and_a_listed_source() {
    for f in FIGURES {
        assert!(FAMILIES.iter().chain(GO_FAMILIES).any(|fam| fam.name == f.family), "{} names unknown model {}", f.benchmark.name(), f.family);
        assert!(ALL_SOURCES.iter().any(|s| std::ptr::eq(*s, f.source)), "{} {}: unlisted source", f.family, f.benchmark.name());
    }
}

#[test]
fn every_listed_source_is_cited_once_listed_and_well_formed() {
    let cited = |s: &Source| {
        FIGURES.iter().any(|f| std::ptr::eq(f.source, s))
            || FAMILIES.iter().chain(GO_FAMILIES).any(|f| {
                f.cost_per_task.as_ref().is_some_and(|c| std::ptr::eq(c.source, s)) || f.price.as_ref().is_some_and(|p| std::ptr::eq(p.source, s))
            })
    };
    for (i, s) in ALL_SOURCES.iter().enumerate() {
        assert!(cited(s), "{} is listed but cites nothing", s.url);
        assert!(s.url.starts_with("https://"), "{}", s.url);
        assert!(s.date <= Day::new(2026, 12, 25) && s.date >= Day::new(2026, 1, 1), "{}", s.url);
        assert!(ALL_SOURCES[..i].iter().all(|o| !std::ptr::eq(*o, *s)), "{} listed twice", s.url);
    }
}

#[test]
fn the_go_plans_models_share_one_reading_of_the_index() {
    for fam in GO_FAMILIES {
        let index = FIGURES.iter().find(|f| f.family == fam.name && f.benchmark == Benchmark::IntelligenceIndex).unwrap();
        assert!([index.source, fam.cost_per_task.as_ref().unwrap().source].iter().all(|s| std::ptr::eq(*s, &sources::AA_OPEN_MODELS)), "{}", fam.name);
    }
}

#[test]
fn figures_are_in_range_for_their_scale() {
    for f in FIGURES {
        let ok = match f.benchmark {
            Benchmark::WebDevArena | Benchmark::TextArena => (1000.0..2500.0).contains(&f.value),
            Benchmark::VideoInput => f.value == 0.0 || f.value == 1.0,
            _ => (0.0..=100.0).contains(&f.value),
        };
        assert!(ok, "{} {} {}", f.family, f.benchmark.name(), f.value);
    }
}

#[test]
fn each_catalog_id_is_credited_to_at_most_one_measured_model_and_every_credited_id_exists() {
    for fam in FAMILIES.iter().chain(GO_FAMILIES) {
        for id in fam.ids {
            let m = models().iter().find(|m| m.id == *id).unwrap_or_else(|| panic!("{} credits unknown id {id}", fam.name));
            assert!(m.routed, "{id} is superseded and should not be credited");
            assert_eq!(FAMILIES.iter().chain(GO_FAMILIES).filter(|f| f.ids.contains(id)).count(), 1, "{id}");
        }
    }
}

#[test]
fn routed_models_without_figures_are_only_the_low_and_medium_variants_and_orchestrators() {
    let publishes_figures = |m: &&ModelSpec| !m.provider.is_uncensored_host();
    for m in models().iter().filter(|m| m.routed && !m.only_when_listed && family_of(m.id).is_none()).filter(publishes_figures) {
        assert!(
            m.id.ends_with("-low") || m.id.ends_with("-medium") || m.id.contains("orchestrator"),
            "{} is routed but has no measured model: add its figures or say why it has none",
            m.id
        );
    }
}

#[test]
fn neon_holds_antigravitys_512k_and_its_rivals_keep_1m() {
    for id in ["gemini-4-neon", "gemini-4-neon-high", "gemini-4-neon-xhigh", "gemini-pro-orchestrator-neon"] {
        assert_eq!(find(Gemini, id).map(|m| m.context_tokens), Some(512_000), "{id}");
    }
    assert_eq!(find(Gemini, "gemini-4-carbon").map(|m| m.context_tokens), Some(1_000_000));
}
