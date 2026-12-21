use super::*;

#[test]
fn missing_jev_key_is_not_a_problem_and_skips_reachability() {
    let mut i = inputs(vec![av(Claude, State::Ready)]);
    i.jev_key_present = false;
    i.jev_reachable = None;
    let r = diagnose(&i);
    let c = find(&r, "jev-key");
    assert_eq!(c.severity, Severity::Info, "no key is a valid mode: routing uses local rules");
    assert_eq!(c.fix, vec!["Run `kael key` to add one (it checks the key with Jev first), or add JEV_API_KEY=... to ~/.kael.env".to_string()]);
    assert!(!has_check(&r, "jev-reachable"));
}

#[test]
fn jev_reachability_table() {
    for (reachable, expect) in [(Some(true), Some(Severity::Ok)), (Some(false), Some(Severity::Warn)), (None, None)] {
        let mut i = inputs(vec![av(Claude, State::Ready)]);
        i.jev_reachable = reachable;
        let r = diagnose(&i);
        assert_eq!(r.checks.iter().find(|c| c.id == "jev-reachable").map(|c| c.severity), expect);
    }
}

#[test]
fn a_reachable_jev_names_the_model_routing_asks_for() {
    let mut i = inputs(vec![av(Claude, State::Ready)]);
    i.jev_model = Some("jev-1.16.0".into());
    assert!(find(&diagnose(&i), "jev-reachable").detail.contains("jev-1.16.0"));
    i.jev_model = None;
    assert_eq!(find(&diagnose(&i), "jev-reachable").detail, "A test request was answered.");
}
