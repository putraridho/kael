//! `/model` pins: honored exactly or reported, never swapped.

use super::*;

#[test]
fn pin_is_honored_or_an_error_never_swapped() {
    let cases: Vec<(Pin, Vec<ProviderId>, TaskType, Option<&str>)> = vec![
        (Pin::Model(DeepSeek, "deepseek-flash".into()), vec![Claude, DeepSeek], TaskType::HardDebug, Some("deepseek-flash")),
        (Pin::Model(DeepSeek, "deepseek-flash".into()), vec![Claude], TaskType::Explain, None),
        (Pin::Model(Claude, "nope".into()), vec![Claude], TaskType::Explain, None),
        (Pin::Provider(Codex), vec![Claude, Codex], TaskType::Feature, Some("gpt-6.1-terra")),
        (Pin::Provider(Codex), vec![Claude], TaskType::Feature, None),
        (Pin::Provider(Grok), vec![Claude, Grok], TaskType::Security, None),
    ];
    for (pin, provs, task, want) in cases {
        let mut f = Fixture::new(&provs);
        f.pin = pin.clone();
        let got = f.run(&mut RoutingState::default(), Some(&sig(task)), NEW_TASK_WORDS);
        match want {
            Some(id) => assert_eq!(got.unwrap().spec.id, id, "{pin:?}"),
            None => assert!(matches!(got, Err(NoRoute::PinUnusable { .. })), "{pin:?}: {got:?}"),
        }
    }
}

#[test]
fn pin_respects_billing_and_context() {
    let mut f = Fixture::new(&[Claude]);
    f.pin = Pin::Model(Claude, "claude-fable-5-2".into());
    f.allow.credits = false;
    let err = f.run(&mut RoutingState::default(), Some(&sig(TaskType::Feature)), 5).unwrap_err();
    assert!(err.to_string().contains("billing"), "{err}");
    f.allow.credits = true;
    assert!(f.run(&mut RoutingState::default(), None, 5).is_ok());
    let mut f = Fixture::new(&[Codex]);
    f.pin = Pin::Model(Codex, "gpt-6.1-sol".into());
    f.context_tokens = 600_000;
    assert!(matches!(f.run(&mut RoutingState::default(), None, 5), Err(NoRoute::PinUnusable { .. })));
}

#[test]
fn listed_only_gemini_models_stay_out_of_auto_routing_but_allow_explicit_pins_when_unlisted() {
    let auto_f = Fixture::new(&[Gemini]);
    let auto_decision = auto_f.run(&mut RoutingState::default(), Some(&sig(TaskType::Review)), NEW_TASK_WORDS).unwrap();
    assert_ne!(auto_decision.spec.id, "gemini-4-argon", "auto routing excludes listed_only when models is None");
    assert_ne!(auto_decision.spec.id, "gemini-3.8-flash");

    for id in ["gemini-4-argon", "gemini-3.8-flash"] {
        let mut pin_f = Fixture::new(&[Gemini]);
        pin_f.pin = Pin::Model(Gemini, id.into());
        let picked = pin_f.run(&mut RoutingState::default(), Some(&sig(TaskType::Review)), NEW_TASK_WORDS).unwrap();
        assert_eq!(picked.spec.id, id, "explicit pin succeeds when models is None");

        let mut omitted = Fixture::new(&[Gemini]);
        omitted.usable = Usable::new([(Gemini, "gemini-4-neon")]);
        omitted.pin = Pin::Model(Gemini, id.into());
        assert!(
            matches!(omitted.run(&mut RoutingState::default(), Some(&sig(TaskType::Review)), NEW_TASK_WORDS), Err(NoRoute::PinUnusable { .. })),
            "explicit pin rejects when avail.models explicitly omits {id}"
        );

        let mut listed = Fixture::new(&[Gemini]);
        listed.usable = Usable::new([(Gemini, "gemini-4-neon"), (Gemini, id)]);
        listed.pin = Pin::Model(Gemini, id.into());
        assert_eq!(listed.run(&mut RoutingState::default(), Some(&sig(TaskType::Review)), NEW_TASK_WORDS).unwrap().spec.id, id);
    }
}

#[test]
fn a_pinned_go_model_that_opencode_dropped_is_not_called_a_missing_login() {
    let mut f = Fixture::new(&[ProviderId::OpenCodeGo]);
    f.usable = f.usable.filter(|_, model| model != "glm-5.4");
    f.pin = Pin::Model(ProviderId::OpenCodeGo, "glm-5.4".into());
    let refused = f.run(&mut RoutingState::default(), Some(&sig(TaskType::Feature)), NEW_TASK_WORDS).unwrap_err().to_string();
    assert!(refused.contains("no longer offers this model") && !refused.contains("logged in"), "{refused}");
}
