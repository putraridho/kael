//! What a failed attempt does to the runtime: blocks, refusals and their clearing.

use std::collections::HashSet;

use super::*;
use kael_backend::{ErrorKind, TurnError};
use crate::application::provider_registry::BlockReason;

    #[test]
    fn a_retired_cli_blocks_the_provider_for_the_whole_session() {
        let ready = |p| Availability { provider: p, state: State::Ready, plan: None, models: None, detail: String::new(), verified: true };
        let mut rt = Runtime::for_tests(vec![ready(ProviderId::Claude), ready(ProviderId::Gemini)]);
        let mut excluded = HashSet::new();
        let err = TurnError::new(ErrorKind::Unsupported, "This client is no longer supported");
        let note = rt.react(ProviderId::Gemini, "gemini-3.8-flash", &err, &mut excluded, 1_000).unwrap();
        assert!(note.contains("Antigravity") && note.contains("trying the next model"), "{note}");
        assert_eq!(rt.blocked.get(&ProviderId::Gemini), Some(&BlockReason::Unsupported));
        rt.forget_unusable_here();
        assert_eq!(rt.blocked.get(&ProviderId::Gemini), Some(&BlockReason::Unsupported), "/new does not clear it");
        assert!(rt.render(1_000).contains("antigravity blocked this session"));
    }

    #[test]
    fn a_directory_refusal_blocks_the_provider_with_a_reason_until_new_session() {
        let ready = |p| Availability { provider: p, state: State::Ready, plan: None, models: None, detail: String::new(), verified: true };
        let mut rt = Runtime::for_tests(vec![ready(ProviderId::Claude), ready(ProviderId::Codex)]);
        let mut excluded = HashSet::new();
        let err = TurnError::new(ErrorKind::UnusableHere, "Not inside a trusted directory");
        let note = rt.react(ProviderId::Codex, "gpt-6-luna", &err, &mut excluded, 1_000).unwrap();
        assert!(note.contains("codex needs a git repository here") && note.contains("trying the next model"), "{note}");
        assert_eq!(rt.blocked.get(&ProviderId::Codex), Some(&BlockReason::UnusableHere));
        assert!(rt.cooldowns.active(ProviderId::Codex, 1_000).is_none(), "not a usage limit");
        assert!(!rt.usable(1_000).contains(catalog::find(ProviderId::Codex, "gpt-6-luna").unwrap()));
        assert!(rt.usable(1_000).contains(catalog::find(ProviderId::Claude, "claude-sonnet-5-5").unwrap()));
        assert!(rt.render(1_000).contains("codex blocked this session: needs a git repository here"), "{}", rt.render(1_000));
        rt.apply_probe(vec![ready(ProviderId::Claude), ready(ProviderId::Codex)]);
        assert_eq!(rt.blocked.get(&ProviderId::Codex), Some(&BlockReason::UnusableHere));
        rt.blocked.insert(ProviderId::Claude, BlockReason::Auth);
        rt.apply_probe(vec![ready(ProviderId::Claude), ready(ProviderId::Codex)]);
        assert_eq!(rt.blocked.len(), 1);
        rt.forget_unusable_here();
        assert!(rt.blocked.is_empty());
        assert!(rt.usable(1_000).contains(catalog::find(ProviderId::Codex, "gpt-6-luna").unwrap()));
    }

    #[test]
    fn a_failed_login_holds_until_a_refresh_sees_a_login() {
        let ready = |p| Availability { provider: p, state: State::Ready, plan: None, models: None, detail: String::new(), verified: true };
        let mut rt = Runtime::for_tests(vec![ready(ProviderId::Claude), ready(ProviderId::Codex)]);
        let mut excluded = HashSet::new();
        let err = TurnError::new(ErrorKind::Auth, "401");
        let note = rt.react(ProviderId::Codex, "gpt-6-luna", &err, &mut excluded, 1_000).unwrap();
        assert!(note.contains("log in"), "{note}");
        assert!(rt.cooldowns.active(ProviderId::Codex, 1_000).is_none());
        assert!(!rt.usable(1_000).contains(catalog::find(ProviderId::Codex, "gpt-6-luna").unwrap()));
        assert!(rt.usable(1_000).contains(catalog::find(ProviderId::Claude, "claude-sonnet-5-5").unwrap()));
        let mut not_logged = ready(ProviderId::Codex);
        not_logged.state = State::NotLoggedIn;
        rt.apply_probe(vec![ready(ProviderId::Claude), not_logged]);
        assert_eq!(rt.blocked.get(&ProviderId::Codex), Some(&BlockReason::Auth));
        rt.apply_probe(vec![ready(ProviderId::Claude), ready(ProviderId::Codex)]);
        assert!(rt.blocked.is_empty());
        assert!(!rt.usable(1_000).contains(catalog::find(ProviderId::Codex, "gpt-6-luna").unwrap()), "still held");
        rt.forgive_logins(1_001);
        assert!(rt.usable(1_000).contains(catalog::find(ProviderId::Codex, "gpt-6-luna").unwrap()));
    }

    #[test]
    fn grok_key_failure_explains_how_to_use_the_saved_login() {
        use crate::domain::funding::{Funding, Fundings};

        let grok = ProviderId::Grok;
        let mut rt = Runtime::for_tests(Vec::new());
        rt.fundings = Fundings::default().with(grok, Funding::ApiKey);
        let error = TurnError::new(ErrorKind::Auth, "401");
        let note = rt.react(grok, "grok-4.6", &error, &mut HashSet::new(), 1_000).unwrap();
        assert!(note.contains("XAI_API_KEY") && note.contains("~/.kael.env") && note.contains("saved Grok login"), "{note}");
        assert!(!note.contains("jev-router"), "{note}");
        assert!(rt.render(1_000).contains("Check XAI_API_KEY"));
        assert!(rt.exclusion(grok, 1_000).unwrap().contains("Check XAI_API_KEY"));
    }

    #[test]
    fn a_second_empty_model_skips_the_whole_provider_for_the_turn() {
        let ready = |p| Availability { provider: p, state: State::Ready, plan: None, models: None, detail: String::new(), verified: true };
        let mut rt = Runtime::for_tests(vec![ready(ProviderId::Claude), ready(ProviderId::Gemini)]);
        let mut excluded = HashSet::new();
        let err = TurnError::new(ErrorKind::Empty, "empty");
        let first = rt.react(ProviderId::Gemini, "gemini-3.8-flash", &err, &mut excluded, 1_000).unwrap();
        assert!(first.contains("trying the next model"), "{first}");
        assert!(rt.usable(1_000).without(&excluded).has_provider(ProviderId::Gemini));
        let second = rt.react(ProviderId::Gemini, "gemini-4-argon", &err, &mut excluded, 1_000).unwrap();
        assert!(second.contains("skipping antigravity for this turn"), "{second}");
        assert!(!rt.usable(1_000).without(&excluded).has_provider(ProviderId::Gemini));
        assert!(rt.cooldowns.active(ProviderId::Gemini, 1_000).is_none(), "nothing lasting");
        assert!(rt.blocked.is_empty());
        assert!(rt.unusable_models.is_empty());
        assert!(rt.usable(1_000).has_provider(ProviderId::Claude), "other providers stay usable");
        assert!(rt.usable(1_000).without(&HashSet::new()).has_provider(ProviderId::Gemini), "a new turn can retry Gemini");
    }

    #[test]
    fn repeated_failures_of_one_model_do_not_skip_other_models() {
        let ready = Availability { provider: ProviderId::Gemini, state: State::Ready, plan: None, models: None, detail: String::new(), verified: true };
        let mut rt = Runtime::for_tests(vec![ready]);
        let mut excluded = HashSet::new();
        for kind in [ErrorKind::Empty, ErrorKind::Stalled] {
            let err = TurnError::new(kind, "no answer");
            let note = rt.react(ProviderId::Gemini, "gemini-3.8-flash", &err, &mut excluded, 1_000).unwrap();
            assert!(note.contains("trying the next model"), "{note}");
            assert!(rt.usable(1_000).without(&excluded).has_provider(ProviderId::Gemini));
        }
    }

    #[test]
    fn empty_and_stalled_models_share_the_per_turn_failure_limit() {
        let ready = Availability { provider: ProviderId::Gemini, state: State::Ready, plan: None, models: None, detail: String::new(), verified: true };
        let mut rt = Runtime::for_tests(vec![ready]);
        let mut excluded = HashSet::new();
        for (model, kind) in [("gemini-3.8-flash", ErrorKind::Empty), ("gemini-4-argon", ErrorKind::Stalled)] {
            let err = TurnError::new(kind, "no answer");
            rt.react(ProviderId::Gemini, model, &err, &mut excluded, 1_000);
        }
        assert!(!rt.usable(1_000).without(&excluded).has_provider(ProviderId::Gemini));
        assert!(rt.cooldowns.active(ProviderId::Gemini, 1_000).is_none());
    }

    #[test]
    fn every_failure_skips_at_least_the_failed_model_and_only_a_denied_tool_or_a_gone_folder_stops() {
        let ready = |p| Availability { provider: p, state: State::Ready, plan: None, models: None, detail: String::new(), verified: true };
        let kinds = [
            ErrorKind::Quota { resets_at: None },
            ErrorKind::NotEntitled,
            ErrorKind::Auth,
            ErrorKind::Empty,
            ErrorKind::Stalled,
            ErrorKind::UnusableHere,
            ErrorKind::Unsupported,
            ErrorKind::Network,
            ErrorKind::Denied,
            ErrorKind::ToolDenied,
            ErrorKind::FolderGone,
            ErrorKind::Other,
        ];
        for kind in kinds {
            let mut rt = Runtime::for_tests(vec![ready(ProviderId::Claude), ready(ProviderId::Codex)]);
            let mut excluded = HashSet::new();
            let note = rt.react(ProviderId::Codex, "gpt-6-luna", &TurnError::new(kind.clone(), "x"), &mut excluded, 1_000);
            assert!(excluded.contains(&(ProviderId::Codex, "gpt-6-luna".to_string())), "{kind:?}");
            assert!(excluded.iter().all(|(p, _)| *p == ProviderId::Codex), "{kind:?}: other providers untouched");
            assert_eq!(note.is_none(), matches!(kind, ErrorKind::ToolDenied | ErrorKind::FolderGone), "{kind:?}: {note:?}");
        }
    }

    #[test]
    fn failures_that_would_hit_every_model_skip_the_provider_for_the_turn() {
        let ready = |p| Availability { provider: p, state: State::Ready, plan: None, models: None, detail: String::new(), verified: true };
        for kind in [ErrorKind::Auth, ErrorKind::UnusableHere, ErrorKind::Unsupported, ErrorKind::Denied, ErrorKind::Network] {
            let mut rt = Runtime::for_tests(vec![ready(ProviderId::Claude), ready(ProviderId::Codex)]);
            let mut excluded = HashSet::new();
            rt.react(ProviderId::Codex, "gpt-6-luna", &TurnError::new(kind.clone(), "x"), &mut excluded, 1_000);
            assert!(catalog::every_model_of(ProviderId::Codex).all(|m| excluded.contains(&m)), "{kind:?}");
        }
        for kind in [ErrorKind::Quota { resets_at: None }, ErrorKind::NotEntitled, ErrorKind::Other, ErrorKind::Empty] {
            let mut rt = Runtime::for_tests(vec![ready(ProviderId::Claude), ready(ProviderId::Codex)]);
            let mut excluded = HashSet::new();
            rt.react(ProviderId::Codex, "gpt-6-luna", &TurnError::new(kind.clone(), "x"), &mut excluded, 1_000);
            assert_eq!(excluded.len(), 1, "{kind:?}: only the failed model");
        }
    }

    #[test]
    fn a_refusal_skips_the_provider_for_this_turn_only() {
        let ready = |p| Availability { provider: p, state: State::Ready, plan: None, models: None, detail: String::new(), verified: true };
        let mut rt = Runtime::for_tests(vec![ready(ProviderId::Claude), ready(ProviderId::Codex)]);
        let mut excluded = HashSet::new();
        let note = rt.react(ProviderId::Codex, "gpt-6-luna", &TurnError::new(ErrorKind::Denied, "HTTP 403"), &mut excluded, 1_000).unwrap();
        assert_eq!(note, "codex refused access on gpt-6-luna: skipping codex for this turn");
        assert!(!rt.usable(1_000).without(&excluded).has_provider(ProviderId::Codex));
        assert!(rt.blocked.is_empty() && rt.cooldowns.active(ProviderId::Codex, 1_000).is_none() && rt.unusable_models.is_empty(), "nothing lasting");
        assert!(rt.usable(1_000).has_provider(ProviderId::Codex), "a new turn can retry codex");
    }

    #[test]
    fn unrecognised_errors_retry_then_skip_the_provider_after_two() {
        let ready = Availability { provider: ProviderId::Gemini, state: State::Ready, plan: None, models: None, detail: String::new(), verified: true };
        let mut rt = Runtime::for_tests(vec![ready]);
        let mut excluded = HashSet::new();
        let first = rt.react(ProviderId::Gemini, "gemini-3.8-flash", &TurnError::new(ErrorKind::Other, "failed"), &mut excluded, 1_000).unwrap();
        assert_eq!(first, "antigravity:gemini-3.8-flash failed: trying the next model");
        assert!(rt.usable(1_000).without(&excluded).has_provider(ProviderId::Gemini));
        let second = rt.react(ProviderId::Gemini, "gemini-4-argon", &TurnError::new(ErrorKind::Other, "boom"), &mut excluded, 1_000).unwrap();
        assert_eq!(second, "antigravity failed on gemini-4-argon too: skipping antigravity for this turn");
        assert!(!rt.usable(1_000).without(&excluded).has_provider(ProviderId::Gemini));
        assert!(rt.blocked.is_empty() && rt.cooldowns.active(ProviderId::Gemini, 1_000).is_none());
    }

    #[test]
    fn an_account_without_credit_is_held_until_a_later_balance_shows_credit() {
        use crate::domain::credit::Credit;
        let ready = |p| Availability { provider: p, state: State::Ready, plan: None, models: None, detail: String::new(), verified: true };
        let mut rt = Runtime::for_tests(vec![ready(ProviderId::Claude), ready(ProviderId::DeepSeek)]);
        let flash = some_model(ProviderId::DeepSeek);
        let mut excluded = HashSet::new();
        let err = TurnError::new(ErrorKind::OutOfCredit, "Insufficient Balance");
        let note = rt.react(ProviderId::DeepSeek, flash.id, &err, &mut excluded, 1_000).unwrap();
        assert!(note.contains("deepseek has no credit left") && note.contains("trying the next model"), "{note}");
        assert!(catalog::models().iter().filter(|m| m.provider == ProviderId::DeepSeek).all(|m| excluded.contains(&(m.provider, m.id.to_string()))), "every DeepSeek model is skipped for the turn");
        assert!(!rt.usable(2_000).has_provider(ProviderId::DeepSeek), "and for later turns");
        assert!(rt.usable(2_000).has_provider(ProviderId::Claude));
        assert!(rt.cooldowns.active(ProviderId::DeepSeek, 2_000).is_none(), "not a usage limit");

        rt.note_credit(ProviderId::DeepSeek, Credit { text: "$5.00 left".into(), spendable: true }, 500);
        assert!(!rt.usable(2_000).has_provider(ProviderId::DeepSeek), "a balance read before the failure proves nothing");
        rt.note_credit(ProviderId::DeepSeek, Credit { text: "$5.00 left".into(), spendable: true }, 1_500);
        assert!(rt.usable(2_000).has_provider(ProviderId::DeepSeek), "topped up: the hold ends by itself");
    }

    #[test]
    fn a_plan_without_the_cli_keeps_the_provider_out_but_a_limit_on_one_model_does_not() {
        let ready = |p| Availability { provider: p, state: State::Ready, plan: None, models: None, detail: String::new(), verified: true };
        let mut rt = Runtime::for_tests(vec![ready(ProviderId::Claude), ready(ProviderId::Codex)]);
        let model = some_model(ProviderId::Codex);
        let mut excluded = HashSet::new();
        let limit = TurnError::new(ErrorKind::ModelQuota { resets_at: Some("5:00 PM".into()) }, "You've hit your usage limit for GPT-6 Sol. Switch to another model now");
        rt.react(ProviderId::Codex, model.id, &limit, &mut excluded, 1_000).unwrap();
        assert!(rt.usable(2_000).has_provider(ProviderId::Codex), "a limit on one model leaves Codex's other models");
        assert!(rt.cooldowns.active(ProviderId::Codex, 2_000).is_none());

        let err = TurnError::new(ErrorKind::PlanExcluded, "To use Codex with your ChatGPT plan, upgrade to Plus");
        let note = rt.react(ProviderId::Codex, model.id, &err, &mut excluded, 3_000).unwrap();
        assert!(note.contains("your plan does not include it") && note.contains("trying the next model"), "{note}");
        assert!(catalog::models().iter().filter(|m| m.provider == ProviderId::Codex).all(|m| excluded.contains(&(m.provider, m.id.to_string()))));
        assert!(!rt.usable(4_000).has_provider(ProviderId::Codex), "held for later turns");
        assert!(rt.exclusion(ProviderId::Codex, 4_000).is_some_and(|why| why.contains("plan does not include")), "{:?}", rt.exclusion(ProviderId::Codex, 4_000));
    }

    #[test]
    fn a_balance_that_cannot_pay_keeps_the_provider_out_before_any_attempt() {
        use crate::domain::credit::Credit;
        let ready = |p| Availability { provider: p, state: State::Ready, plan: None, models: None, detail: String::new(), verified: true };
        let rt = Runtime::for_tests(vec![ready(ProviderId::Claude), ready(ProviderId::DeepSeek)]);
        assert!(rt.usable(1_000).has_provider(ProviderId::DeepSeek), "no reading yet: nothing is known against it");
        rt.note_credit(ProviderId::DeepSeek, Credit { text: "$-0.12 left".into(), spendable: false }, 900);
        rt.note_credit(ProviderId::DeepSeek, Credit { text: "$3.00 left".into(), spendable: true }, 800);
        assert!(!rt.usable(1_000).has_provider(ProviderId::DeepSeek));
        assert!(rt.out_of_credit(ProviderId::DeepSeek) && !rt.out_of_credit(ProviderId::Claude));
        let why = rt.exclusion(ProviderId::DeepSeek, 1_000).unwrap();
        assert!(why.contains("no credit left") && why.contains("$-0.12 left") && why.contains("/providers refresh"), "{why}");
        assert_eq!(rt.credit_left(ProviderId::DeepSeek).as_deref(), Some("$-0.12 left"), "the balance is still shown");
        assert!(rt.render(1_000).contains("deepseek left out: no credit ($-0.12 left)"), "{}", rt.render(1_000));
        rt.note_credit(ProviderId::DeepSeek, Credit { text: "$3.00 left".into(), spendable: true }, 950);
        assert!(rt.usable(1_000).has_provider(ProviderId::DeepSeek));
    }

    #[test]
    fn an_api_account_waits_until_its_balance_is_verified() {
        use crate::domain::credit::Credit;
        use crate::domain::funding::{Funding, Fundings};
        let mut rt = Runtime::for_tests(vec![availability(ProviderId::DeepSeek, State::Ready)]);
        rt.fundings = Fundings::default().with(ProviderId::DeepSeek, Funding::ApiKey);
        assert!(!rt.usable(NOW).has_provider(ProviderId::DeepSeek));
        assert!(rt.exclusion(ProviderId::DeepSeek, NOW).unwrap().contains("balance could not be verified"));
        assert!(rt.render(NOW).contains("deepseek left out: balance could not be verified"));
        assert!(rt.render_summary(NOW).contains("no provider is ready"));
        rt.note_credit(ProviderId::DeepSeek, Credit { text: "$1.00 left".into(), spendable: true }, NOW);
        assert!(rt.usable(NOW).has_provider(ProviderId::DeepSeek));

        for provider in [ProviderId::Oathbreaker, ProviderId::NanoGpt] {
            let mut host = Runtime::for_tests(vec![availability(provider, State::Ready)]);
            host.fundings = Fundings::default().with(provider, Funding::ApiKey);
            assert!(!host.credit_unverified(provider), "uncensored hosts do not block on unverified balance");
            assert!(host.usable(NOW).has_provider(provider));
        }
    }

    #[test]
    fn deepseek_oathbreaker_and_nanogpt_keep_independent_balances() {
        use crate::domain::credit::Credit;
        let rt = Runtime::for_tests(vec![
            availability(ProviderId::DeepSeek, State::Ready),
            availability(ProviderId::Oathbreaker, State::Ready),
            availability(ProviderId::NanoGpt, State::Ready),
        ]);
        rt.note_credit(ProviderId::DeepSeek, Credit { text: "$-0.26 left (unavailable)".into(), spendable: false }, NOW);
        rt.note_credit(ProviderId::Oathbreaker, Credit { text: "$14.66 left".into(), spendable: true }, NOW);
        rt.note_credit(ProviderId::NanoGpt, Credit { text: "$129.46 left".into(), spendable: true }, NOW);
        assert_eq!(rt.credit_left(ProviderId::DeepSeek).as_deref(), Some("$-0.26 left (unavailable)"));
        assert_eq!(rt.credit_left(ProviderId::Oathbreaker).as_deref(), Some("$14.66 left"));
        assert_eq!(rt.credit_left(ProviderId::NanoGpt).as_deref(), Some("$129.46 left"));
        assert!(!rt.usable(NOW).has_provider(ProviderId::DeepSeek));
        assert!(rt.usable(NOW).has_provider(ProviderId::Oathbreaker));
        assert!(rt.usable(NOW).has_provider(ProviderId::NanoGpt));
    }

    #[test]
    fn antigravity_third_party_quota_skips_third_party_models_and_keeps_gemini_usable() {
        let mut rt = Runtime::for_tests(vec![availability(ProviderId::Gemini, State::Ready)]);
        let mut excluded = HashSet::new();
        let err = TurnError::new(
            ErrorKind::ModelQuota { resets_at: Some("40h18m44s".into()) },
            "⚠ Third-party quota reached. Please switch to Gemini models. Resets in 40h18m44s.",
        );
        let note = rt.react(ProviderId::Gemini, "claude-opus-5-5-high", &err, &mut excluded, NOW).unwrap();
        assert!(note.contains("antigravity:claude-opus-5-5-high") || note.contains("gemini:claude-opus-5-5-high"), "{note}");
        assert!(note.contains("40h18m44s"), "{note}");
        assert!(rt.cooldown_left(ProviderId::Gemini, NOW).is_none(), "Gemini models must not be cooled down");
        let usable = rt.usable(NOW);
        assert!(usable.has_provider(ProviderId::Gemini));
        assert!(rt.unusable_models.contains(&(ProviderId::Gemini, "claude-opus-5-5-high".into())));
        assert!(rt.unusable_models.contains(&(ProviderId::Gemini, "claude-sonnet-5-5-high".into())));
        assert!(!rt.unusable_models.contains(&(ProviderId::Gemini, "gemini-4-neon-high".into())));
    }

    #[test]
    fn antigravity_five_hour_third_party_usage_limit_skips_third_party_models() {
        let mut rt = Runtime::for_tests(vec![availability(ProviderId::Gemini, State::Ready)]);
        let mut excluded = HashSet::new();
        let err = TurnError::new(
            ErrorKind::ModelQuota { resets_at: Some("3h37m33s".into()) },
            "⚠ 5-hour third-party usage limit reached. Switch to Gemini models or wait for your limit to reset. Resets in 3h37m33s.",
        );
        let note = rt.react(ProviderId::Gemini, "claude-opus-5-5-high", &err, &mut excluded, NOW).unwrap();
        assert!(note.contains("3h37m33s"), "{note}");
        assert!(rt.cooldown_left(ProviderId::Gemini, NOW).is_none());
        assert!(rt.usable(NOW).has_provider(ProviderId::Gemini));
        assert!(rt.unusable_models.contains(&(ProviderId::Gemini, "claude-opus-5-5-high".into())));
        assert!(excluded.contains(&(ProviderId::Gemini, "claude-sonnet-5-5-high".into())));
        assert!(!excluded.contains(&(ProviderId::Gemini, "gemini-4-neon-high".into())));
    }

/// What one failed Go turn leaves behind: the runtime, and the note that the person reads.
fn after_go_failure(kind: ErrorKind, message: &str) -> (Runtime, String) {
    let mut rt = Runtime::for_tests(vec![Availability { plan: Some("go".into()), ..availability(OpenCodeGo, State::Ready) }]);
    let note = rt.react(OpenCodeGo, "glm-5.4", &TurnError::new(kind, message), &mut HashSet::new(), NOW).unwrap();
    (rt, note)
}

#[test]
fn a_go_key_without_the_plan_is_no_longer_ready() {
    let (rt, note) = after_go_failure(ErrorKind::PlanExcluded, "403 OpenCode Go subscription required.");
    assert!(note.contains("this OpenCode key has no Go plan"), "{note}");
    assert_eq!((rt.avail[0].state, rt.avail[0].plan.as_deref()), (State::NoPlan, None));
    let why = rt.exclusion(OpenCodeGo, NOW + 1).unwrap();
    assert!(why.contains("this OpenCode key has no Go plan") && why.contains("OpenCode workspace that has the Go plan, then `/providers refresh`"), "{why}");
}

#[test]
fn a_go_plan_that_opencode_confirms_again_is_used_again() {
    let (mut rt, _) = after_go_failure(ErrorKind::PlanExcluded, "403 OpenCode Go subscription required.");
    assert!(!rt.usable(NOW + MINUTE_MS).has_provider(OpenCodeGo));
    rt.avail = vec![Availability { plan: Some("go".into()), ..availability(OpenCodeGo, State::Ready) }];
    assert!(rt.usable(NOW + MINUTE_MS).has_provider(OpenCodeGo), "{:?}", rt.exclusion(OpenCodeGo, NOW + MINUTE_MS));
}

#[tokio::test]
async fn a_go_region_refusal_holds_that_model_until_a_refresh() {
    let refused = TurnError::new(ErrorKind::Denied, "API Error: 403 This model is\nnot available in your region.");
    let (mut rt, note) = after_go_failure(ErrorKind::Denied, &refused.message);
    assert!(note.contains("glm-5.4 is not offered in your region"), "{note}");
    let glm = catalog::find(OpenCodeGo, "glm-5.4").unwrap();
    assert!(!rt.usable(NOW).contains(glm) && rt.usable(NOW).has_provider(OpenCodeGo) && rt.exclusion(OpenCodeGo, NOW).is_none());
    for model in catalog::models().iter().filter(|m| m.provider == OpenCodeGo) {
        rt.react(OpenCodeGo, model.id, &refused, &mut HashSet::new(), NOW);
    }
    let why = rt.exclusion(OpenCodeGo, NOW).unwrap();
    assert!(why.contains("refused each of its models") && why.contains("`/providers refresh`"), "{why}");
    let avail = rt.avail.clone();
    rt.refresh().await;
    rt.avail = avail;
    assert!(rt.usable(NOW).contains(glm));

    let (rt, _) = after_go_failure(ErrorKind::Denied, "API Error: 403 Forbidden");
    assert!(rt.usable(NOW + MINUTE_MS).contains(glm), "another refusal skips one turn, as elsewhere");
}

#[test]
fn a_refused_go_key_says_to_correct_it_not_to_add_it() {
    let (rt, note) = after_go_failure(ErrorKind::Auth, "401 Invalid API key");
    let probed = Runtime::for_tests(vec![Availability { detail: "OpenCode refused OPENCODE_API_KEY".into(), ..availability(OpenCodeGo, State::NotLoggedIn) }]);
    for text in [note, rt.pin_exclusion(OpenCodeGo, NOW + 1).unwrap(), probed.pin_exclusion(OpenCodeGo, NOW + 1).unwrap()] {
        assert!(text.contains("correct `OPENCODE_API_KEY`") && !text.contains("add `"), "{text}");
    }
}

#[test]
fn a_go_limit_ends_when_opencode_says_later_that_nothing_is_used_up() {
    use crate::application::provider_registry::{LateMerge, LateProbes};
    let free = || Availability { plan: Some("go".into()), verified: true, ..availability(OpenCodeGo, State::Ready) };
    let now_ms = kael_shared::infrastructure::jsonl_log::now_ms();
    for (answer, asked_later, ends) in [
        (free(), true, true),
        (free(), false, false),
        (Availability { verified: false, ..free() }, true, false),
        (Availability { plan: Some("go, at a limit".into()), ..free() }, true, false),
    ] {
        let mut rt = Runtime::for_tests(vec![free()]);
        let limit = TurnError::new(ErrorKind::Quota { resets_at: Some("in 5h".into()) }, "Go usage limit exceeded");
        rt.react(OpenCodeGo, "glm-5.4", &limit, &mut HashSet::new(), now_ms);
        rt.probed_ms = if asked_later { now_ms + 1 } else { now_ms - 1 };
        let (tx, answers) = tokio::sync::mpsc::unbounded_channel();
        tx.send(answer.clone()).unwrap();
        rt.late = Some(LateProbes { answers, merge: LateMerge::Refresh, on_ready: Box::new(|_| {}) });
        rt.absorb_late();
        assert_eq!(rt.cooldown_left(OpenCodeGo, now_ms).is_none(), ends, "{answer:?} asked later {asked_later}");
        let why = rt.pin_exclusion(OpenCodeGo, now_ms);
        assert_eq!(why.is_some_and(|why| why.contains("`/providers refresh` tries it again now")), !ends);
        let mut copy = rt.copy();
        copy.probed_ms = rt.probed_ms + 1;
        copy.forgive_go();
        rt.take_probe(&copy);
        assert!(rt.usable(now_ms).has_provider(OpenCodeGo), "a refresh beside a running turn counts for it too");
    }
}

#[test]
fn a_go_model_refused_once_is_tried_again_in_the_next_session() {
    let dir = kael_testkit::scratch_dir::scratch_dir("go", "refused");
    let path = dir.join("provider-readiness.json");
    for (provider, model, saved) in [(OpenCodeGo, "glm-5.4", false), (Codex, "gpt-6.1-sol", true)] {
        let mut rt = Runtime::for_tests(vec![availability(provider, State::Ready)]);
        (rt.readiness_path, rt.project_dir) = (Some(path.clone()), Some(dir.clone()));
        let refused = TurnError::new(ErrorKind::NotEntitled, format!("401 Model {model} is not supported"));
        rt.react(provider, model, &refused, &mut HashSet::new(), NOW);
        assert!(!rt.usable(NOW).contains(catalog::find(provider, model).unwrap()));
        let (project, key) = rt.scope(provider);
        let read = rt.host.load_readiness(&path);
        assert_eq!(read.record(provider, &project, &key).is_some_and(|record| !record.refused.is_empty()), saved, "{provider}");
    }
}
