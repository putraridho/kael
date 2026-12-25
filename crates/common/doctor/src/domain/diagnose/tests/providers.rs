use super::*;
use kael_providers::domain::login_hints::{login_command, login_verified};
use kael_shared::ALL_PROVIDERS;
use provider_checks::provider_id;

#[test]
fn provider_state_table_gives_severity_and_exact_first_fix() {
    use State::*;
    let table: &[(ProviderId, State, Severity, &str)] = &[
        (Claude, Ready, Severity::Ok, ""),
        (Claude, NotLoggedIn, Severity::Warn, "claude auth login"),
        (Claude, NotInstalled, Severity::Info, "Install Claude Code: https://code.claude.com/docs/en/quickstart"),
        (Claude, Unknown, Severity::Warn, "claude auth status"),
        (Codex, Ready, Severity::Ok, ""),
        (Codex, NotLoggedIn, Severity::Warn, "codex login"),
        (Codex, NotLoggedIn, Severity::Warn, "codex login --device-auth (if this machine is headless)"),
        (Codex, NotInstalled, Severity::Info, "npm i -g @openai/codex (or see the vendor's install page)"),
        (Codex, Unknown, Severity::Warn, "codex login status"),
        (Gemini, Ready, Severity::Ok, ""),
        (Gemini, NotLoggedIn, Severity::Warn, "Run `agy` once and sign in"),
        (Gemini, NotInstalled, Severity::Info, "Install Antigravity (`agy`)"),
        (Grok, Ready, Severity::Ok, ""),
        (Grok, NotLoggedIn, Severity::Warn, "grok (first run installs it, which can take minutes)"),
        (Grok, NotInstalled, Severity::Info, "Install the Grok CLI"),
        (DeepSeek, Ready, Severity::Ok, ""),
        (DeepSeek, NoKey, Severity::Warn, "Add DEEPSEEK_API_KEY=<key> to ~/.kael.env (billed per token)"),
        (DeepSeek, NotInstalled, Severity::Info, "Install the DeepSeek Harness (`dsh`)"),
    ];
    for (provider, state, severity, step) in table {
        let r = diagnose(&inputs(vec![av(*provider, *state)]));
        let c = find(&r, provider_id(*provider));
        assert_eq!(c.severity, *severity, "{provider} {state:?}");
        if step.is_empty() {
            assert!(c.fix.is_empty(), "{provider} ready needs no fix");
        } else {
            assert!(c.fix.iter().any(|s| s.starts_with(step)), "{provider} {state:?} fix {:?} lacks {step}", c.fix);
        }
    }
}

#[test]
fn every_provider_state_combination_yields_one_check_without_panicking() {
    use State::*;
    for provider in ALL_PROVIDERS {
        for state in [Ready, NotInstalled, NotLoggedIn, NoKey, Unknown] {
            let r = diagnose(&inputs(vec![av(provider, state)]));
            assert_eq!(r.checks.iter().filter(|c| c.id == provider_id(provider)).count(), 1);
        }
    }
}

#[test]
fn not_installed_gives_install_then_login_steps() {
    let r = diagnose(&inputs(vec![av(Codex, State::NotInstalled)]));
    let fix = &find(&r, "provider-codex").fix;
    assert!(fix[0].starts_with("npm i -g @openai/codex"));
    assert_eq!(fix[1], "codex login");
}

#[test]
fn gemini_fix_offers_the_agy_login_or_a_key_and_says_gemini_cli_is_retired() {
    let r = diagnose(&inputs(vec![av(Gemini, State::NotLoggedIn)]));
    let fix = find(&r, "provider-gemini").fix.join("\n");
    assert!(fix.contains("GEMINI_API_KEY=<key> in ~/.kael.env"));
    assert!(fix.contains("Run `agy` once and sign in"), "{fix}");
    assert!(fix.contains("Gemini CLI's own login is retired"), "{fix}");
}

#[test]
fn grok_fix_mentions_the_slow_first_run_and_the_plan_caveat() {
    let r = diagnose(&inputs(vec![av(Grok, State::NotLoggedIn)]));
    let fix = find(&r, "provider-grok").fix.join("\n");
    assert!(fix.contains("which can take minutes"));
    assert!(fix.contains("SuperGrok or X Premium+"));
    assert!(!fix.contains("unverified"));
}

#[test]
fn deepseek_says_per_token_and_no_subscription() {
    let r = diagnose(&inputs(vec![av(DeepSeek, State::NoKey)]));
    let c = find(&r, "provider-deepseek");
    assert!(c.detail.contains("billed per token"));
    assert!(c.detail.contains("no subscription"));
}

#[test]
fn doctor_details_omit_internal_unverified_notes() {
    for p in ALL_PROVIDERS {
        let r = diagnose(&inputs(vec![av(p, State::Ready)]));
        assert!(!find(&r, provider_id(p)).detail.contains("unverified"), "{p}");
    }
}

#[test]
fn ready_detail_carries_plan_and_models() {
    let a = Availability { plan: Some("plus".into()), models: Some(vec!["m1".into(), "m2".into()]), ..av(Codex, State::Ready) };
    let r = diagnose(&inputs(vec![a]));
    let d = &find(&r, "provider-codex").detail;
    assert!(d.contains("plan: plus") && d.contains("models: m1, m2"), "{d}");
}

#[test]
fn env_path_override_shows_up_in_key_fixes() {
    let mut i = inputs(vec![av(DeepSeek, State::NoKey)]);
    i.env_file = Some(EnvFileFacts { path: "/x/keys.env".into(), mode_bits: Some(0o600), has_keys: true });
    let r = diagnose(&i);
    assert!(find(&r, "provider-deepseek").fix[0].contains("/x/keys.env"));
}

#[test]
fn login_commands_have_one_source_and_the_verified_ones_are_named() {
    assert_eq!(login_command(Claude), Some("claude auth login"));
    assert_eq!(login_command(Codex), Some("codex login"));
    assert_eq!(login_command(Gemini), Some("agy"));
    assert_eq!(login_command(Grok), Some("grok"));
    assert_eq!(login_command(DeepSeek), None);
    for p in ALL_PROVIDERS {
        assert_eq!(login_verified(p), matches!(p, Claude | Codex), "{p}");
    }
}

#[test]
fn a_ready_provider_shows_how_it_is_funded_and_is_not_called_a_plan_when_it_is_not() {
    use kael_providers::domain::funding::{Funding, Fundings};
    let mut i = inputs(vec![av(Claude, State::Ready), av(Codex, State::Ready)]);
    i.fundings = Fundings::default().with(Claude, Funding::Login).with(Codex, Funding::Custom);
    let r = diagnose(&i);
    let claude = find(&r, provider_id(Claude));
    assert_eq!(claude.severity, Severity::Ok);
    assert!(claude.detail.contains("billing: Claude login"), "{}", claude.detail);
    let codex = find(&r, provider_id(Codex));
    assert_eq!(codex.severity, Severity::Info);
    assert!(codex.detail.contains("billing: custom endpoint (billing unknown); counts as paid use"), "{}", codex.detail);
    assert!(!find(&diagnose(&inputs(vec![av(Codex, State::Ready)])), provider_id(Codex)).detail.contains("billing:"), "not inspected, not claimed");
}

#[test]
fn opencode_go_says_what_is_missing_and_warns_only_whose_key_is_meant_for_it() {
    use State::*;
    let go = |state, detail: &str| find(&diagnose(&inputs(vec![Availability { detail: detail.into(), ..av(ProviderId::OpenCodeGo, state) }])), "provider-opencode-go").clone();

    let ready = go(Ready, "OPENCODE_API_KEY set");
    assert!(ready.severity == Severity::Ok && ready.fix.is_empty() && ready.detail.contains("\"Use balance\" is off"), "{ready:?}");

    let no_key = go(NoKey, "set OPENCODE_API_KEY");
    assert_eq!((no_key.severity, no_key.fix.len()), (Severity::Info, 0), "one line for a plan nobody bought");
    assert!(no_key.detail.contains("OPENCODE_API_KEY=<key>") && !no_key.detail.contains("Use balance"), "{}", no_key.detail);

    let no_plan = go(NoPlan, "this OpenCode key has no Go plan");
    assert_eq!(no_plan.severity, Severity::Info, "a key for OpenCode's other service is no fault");
    assert_eq!(no_plan.fix, ["Use a key from the OpenCode workspace that has the Go plan"]);

    let refused = go(NotLoggedIn, "OpenCode refused OPENCODE_API_KEY");
    assert_eq!(refused.severity, Severity::Warn);
    assert!(refused.fix.join(" ").contains("correct `OPENCODE_API_KEY`"), "{:?}", refused.fix);

    let old = go(NotInstalled, "needs `claude` 2.1.260 or newer; run `claude update`");
    assert!(!old.title.contains("not installed") && old.detail.contains("2.1.260"), "{old:?}");
    assert!(old.fix.join(" ").contains("claude update") && !old.fix.join(" ").contains("OPENCODE_API_KEY"), "the key is there: {:?}", old.fix);
}

#[test]
fn a_service_that_lists_none_of_kaels_models_is_not_said_to_have_all() {
    let a = Availability { models: Some(Vec::new()), ..av(ProviderId::OpenCodeGo, State::Ready) };
    let detail = find(&diagnose(&inputs(vec![a])), "provider-opencode-go").detail.clone();
    assert!(detail.contains("lists no model that Kael can use now") && !detail.contains("all the router knows"), "{detail}");
}
