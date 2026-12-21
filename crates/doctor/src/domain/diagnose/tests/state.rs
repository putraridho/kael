use super::*;

#[test]
fn credits_note_appears_only_for_ready_non_max_claude_without_opt_in() {
    let with = |plan: Option<&str>, state, allow| {
        let mut i = inputs(vec![Availability { plan: plan.map(String::from), ..av(Claude, state) }]);
        i.allow_credits = allow;
        has_check(&diagnose(&i), "credits")
    };
    assert!(with(Some("pro"), State::Ready, false));
    assert!(with(None, State::Ready, false));
    assert!(!with(Some("max_5x"), State::Ready, false));
    assert!(!with(Some("max_20x"), State::Ready, false));
    assert!(!with(Some("Ultra"), State::Ready, false), "same plans as routing allows, so the note never contradicts it");
    assert!(!with(Some("pro"), State::Ready, true));
    assert!(!with(Some("pro"), State::NotLoggedIn, false));
    let mut i = inputs(vec![Availability { plan: Some("pro".into()), ..av(Claude, State::Ready) }]);
    i.allow_credits = false;
    let r = diagnose(&i);
    let c = find(&r, "credits");
    assert_eq!(c.severity, Severity::Info);
    assert!(c.fix.is_empty(), "nothing turns them on outside a Max or Ultra plan");
}

#[test]
fn cooldowns_become_one_info_check_with_the_durations() {
    let mut i = inputs(vec![]);
    i.cooldown_lines = vec!["claude cooling for 12m".into(), "codex cooling for 3h 5m".into()];
    let r = diagnose(&i);
    let c = find(&r, "cooldowns");
    assert_eq!(c.severity, Severity::Info);
    assert!(c.detail.contains("claude cooling for 12m") && c.detail.contains("codex cooling for 3h 5m"));
    assert!(!has_check(&diagnose(&inputs(vec![])), "cooldowns"));
}

#[test]
fn a_retired_setting_still_set_is_named_with_what_replaces_it() {
    assert!(!has_check(&diagnose(&inputs(vec![])), "retired"));
    let mut i = inputs(vec![]);
    i.retired = kael_shared::domain::retired_settings::still_set(|name| matches!(name, "JEV_PROVIDERS" | "JEV_ALLOW_CREDITS"));
    let r = diagnose(&i);
    let c = find(&r, "retired");
    assert_eq!(c.severity, Severity::Warn);
    assert_eq!(c.title, "No longer read: JEV_PROVIDERS, JEV_ALLOW_CREDITS");
    assert!(c.detail.contains("JEV_PROVIDERS: /provider on|off") && c.detail.contains("Max or Ultra"), "{}", c.detail);
    assert_eq!(c.fix, vec!["Remove them from ~/.kael.env or your shell".to_string()]);
}
