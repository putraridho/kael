use super::*;
use startup_hint::first_run_hint;

#[test]
fn hint_is_absent_when_two_are_ready_and_nothing_is_half_configured() {
    use State::*;
    for states in [
        [Ready, NotInstalled, Ready, NotInstalled, NotInstalled],
        [Ready, NoKey, Ready, NotInstalled, NotInstalled],
        [Ready, Ready, Unknown, NotInstalled, NotInstalled],
        [Ready; 5],
    ] {
        assert_eq!(first_run_hint(&all(states)), None, "{states:?}");
    }
}

#[test]
fn hint_names_a_half_configured_provider_even_with_two_ready() {
    use State::*;
    let hint = first_run_hint(&all([Ready, NotInstalled, Ready, NotLoggedIn, NotInstalled])).unwrap();
    assert!(hint.contains("antigravity is installed but not signed in"), "{hint}");
    assert!(!hint.contains("nothing to switch between"));
}

#[test]
fn hint_with_one_ready_says_so_and_never_nags_about_uninstalled_providers() {
    use State::*;
    let hint = first_run_hint(&all([Ready, NotInstalled, NotInstalled, NotInstalled, NotInstalled])).unwrap();
    assert!(hint.contains("nothing to switch between"));
    for name in ["codex", "gemini", "grok", "deepseek"] {
        assert!(!hint.contains(name), "{hint}");
    }
}

#[test]
fn hint_gives_the_exact_fix_for_each_login() {
    use State::*;
    let hint = first_run_hint(&all([NotLoggedIn, NoKey, NotLoggedIn, NotInstalled, NotInstalled])).unwrap();
    assert!(hint.contains("claude is installed but not signed in: claude auth login"), "{hint}");
    assert!(hint.contains("codex is installed but not signed in: codex login"), "{hint}");
    assert!(hint.contains("deepseek needs an API key: Add DEEPSEEK_API_KEY=<key> to ~/.kael.env"), "{hint}");
    assert!(hint.starts_with("No AI account is connected yet"));
}

#[test]
fn hint_with_nothing_installed_points_at_doctor() {
    let hint = first_run_hint(&all([State::NotInstalled; 5])).unwrap();
    assert!(hint.contains("No AI account is connected") && hint.contains("doctor"), "{hint}");
}

#[test]
fn deepseek_without_a_key_is_not_nagged_when_two_others_are_ready() {
    let hint = first_run_hint(&all([State::Ready, State::NoKey, State::Ready, State::NotInstalled, State::NotInstalled]));
    assert_eq!(hint, None);
}

#[test]
fn opencode_go_is_in_the_hint_only_for_who_has_the_plan_or_a_refused_key() {
    let hint = |state, plan: Option<&str>, detail: &str| {
        let go = Availability { plan: plan.map(String::from), detail: detail.into(), ..av(ProviderId::OpenCodeGo, state) };
        first_run_hint(&[av(Claude, State::Ready), av(Codex, State::Ready), go])
    };
    assert_eq!(hint(State::NoKey, None, ""), None);
    assert_eq!(hint(State::NoPlan, None, "this OpenCode key has no Go plan"), None, "a key for OpenCode's other service");
    assert_eq!(hint(State::NotInstalled, None, "needs the `claude` CLI on PATH"), None);
    assert_eq!(hint(State::NotInstalled, Some("go"), "needs a newer `claude`").as_deref(), Some("opencode-go: needs a newer `claude`"));
    let refused = hint(State::NotLoggedIn, None, "OpenCode refused OPENCODE_API_KEY").unwrap();
    assert!(refused.starts_with("opencode-go: OpenCode refused OPENCODE_API_KEY: correct `OPENCODE_API_KEY`"), "{refused}");

    let alone = first_run_hint(&[av(Claude, State::Ready), av(ProviderId::OpenCodeGo, State::NoKey)]).unwrap();
    assert!(!alone.contains("opencode"), "{alone}");
}
