//! Model pins, routing, orchestration and thinking toggles.

use super::*;
use kael_backend::ProviderId;

#[test]
fn model_pins() {
    assert_eq!(parse("/model"), Command::ShowModel);
    assert_eq!(parse("/model auto"), Command::SetPin(Pin::Auto));
    assert_eq!(parse("/model opencode go"), Command::SetPin(Pin::Provider(ProviderId::OpenCodeGo)));
    assert_eq!(parse("/model opencode go:glm-5.4"), Command::SetPin(Pin::Model(ProviderId::OpenCodeGo, "glm-5.4".into())));
    assert_eq!(parse("/model codex"), Command::SetPin(Pin::Provider(ProviderId::Codex)));
    assert_eq!(
        parse("/model sonnet"),
        Command::SetPin(Pin::Model(ProviderId::Claude, "claude-sonnet-5-6".into()))
    );
    assert_eq!(
        parse("/model codex:gpt-6.1-sol"),
        Command::SetPin(Pin::Model(ProviderId::Codex, "gpt-6.1-sol".into()))
    );
    assert!(matches!(parse("/model nonsense"), Command::Invalid(m) if m.contains("unknown provider")));
    assert!(matches!(parse("/model codex:nope"), Command::Invalid(m) if m.contains("unknown model")));
    assert!(matches!(parse("/model a b"), Command::Invalid(_)));
    assert_eq!(parse("/model asks"), Command::ModelAsks { clear: false });
    assert_eq!(parse("/model asks clear"), Command::ModelAsks { clear: true });
    assert!(matches!(parse("/model asks everything"), Command::Invalid(m) if m.contains("/model asks [clear]")));
    assert_eq!(
        parse("/model codex:gpt-6.1-sol off"),
        Command::SwitchModel { provider: ProviderId::Codex, model: "gpt-6.1-sol".into(), on: false }
    );
    assert_eq!(
        parse("/model codex:gpt-6.1-sol ON"),
        Command::SwitchModel { provider: ProviderId::Codex, model: "gpt-6.1-sol".into(), on: true }
    );
    assert_eq!(
        parse("/model haiku off"),
        Command::SwitchModel { provider: ProviderId::Claude, model: "claude-haiku-5-5".into(), on: false }
    );
    assert!(matches!(parse("/model codex off"), Command::Invalid(m) if m.contains("/providers codex off")));
}

#[test]
fn pins_print_the_way_they_are_typed() {
    for arg in ["auto", "codex", "claude:claude-opus-5-5"] {
        assert_eq!(Pin::parse(arg).unwrap().to_string(), arg);
    }
}

#[test]
fn routing_toggle() {
    assert_eq!(parse("/provider auto"), Command::SetRouting(true));
    assert_eq!(parse("/provider off"), Command::SetRouting(false));
    assert!(matches!(parse("/provider"), Command::Invalid(_)));
    assert!(matches!(parse("/provider maybe"), Command::Invalid(_)));
}

#[test]
fn verify_takes_off_auto_or_a_command() {
    use kael_turn::domain::verify_mode::VerifyMode;
    assert_eq!(parse("/verify"), Command::Verify(None));
    assert_eq!(parse("/verify off"), Command::Verify(Some(VerifyMode::Off)));
    assert_eq!(parse("/verify auto"), Command::Verify(Some(VerifyMode::Auto)));
    assert_eq!(parse("/verify make lint"), Command::Verify(Some(VerifyMode::Command("make lint".into()))));
}

#[test]
fn the_workers_switch_and_modes() {
    assert_eq!(parse("/agents on"), Command::SetOrchestrate(true));
    assert_eq!(parse("/agents OFF"), Command::SetOrchestrate(false));
    assert_eq!(parse("/mode"), Command::ShowMode);
    assert_eq!(parse("/mode auto"), Command::SetMode(Mode::Auto));
    assert_eq!(parse("/mode acceptEdits"), Command::SetMode(Mode::Edit));
    assert!(matches!(parse("/mode yolo"), Command::Invalid(m) if m.contains("ask, edit, plan or auto")));
    assert!(matches!(parse("/mode auto plan"), Command::Invalid(_)));
    assert!(matches!(parse("/agents on now"), Command::Invalid(m) if m.contains("on|off")));
}

#[test]
fn the_uncensored_model_is_picked_under_settings() {
    assert_eq!(parse("/settings uncensored"), Command::UncensoredModel(None));
    assert_eq!(parse("/settings uncensored nanogpt/z-ai/glm-5.3-uncensored"), Command::UncensoredModel(Some("nanogpt/z-ai/glm-5.3-uncensored".into())));
    assert!(matches!(parse("/settings uncensored a b"), Command::Invalid(m) if m.contains("/settings uncensored")));
    assert!(matches!(parse("/settings files"), Command::Ext(_)), "other /settings words stay as they were");
    assert!(matches!(parse("/uncensored on"), Command::Unknown { .. }), "there is no /uncensored command");
}

#[test]
fn panel_takes_one_name() {
    assert_eq!(parse("/panel"), Command::Panel(None));
    assert_eq!(parse("/panel team"), Command::Panel(Some("team".into())));
    assert_eq!(parse("/panel default"), Command::Panel(Some("default".into())));
    assert!(matches!(parse("/panel team extra"), Command::Invalid(m) if m.contains("/panel")));
}

#[test]
fn thinking_toggle() {
    assert_eq!(parse("/thinking on"), Command::SetThinking(true));
    assert_eq!(parse("/thinking off"), Command::SetThinking(false));
    assert_eq!(parse("/thinking"), Command::ShowThinking);
    assert!(matches!(parse("/thinking maybe"), Command::Invalid(m) if m.contains("on|off")));
    assert!(matches!(parse("/thinking on now"), Command::Invalid(_)));
}

#[test]
fn tools_toggle() {
    assert_eq!(parse("/tools detail"), Command::SetTools(true));
    assert_eq!(parse("/tools DETAIL"), Command::SetTools(true));
    assert_eq!(parse("/tools all"), Command::SetTools(true));
    assert_eq!(parse("/tools on"), Command::SetTools(true));
    assert_eq!(parse("/tools minimal"), Command::SetTools(false));
    assert_eq!(parse("/tools fold"), Command::SetTools(false));
    assert_eq!(parse("/tools off"), Command::SetTools(false));
    assert_eq!(parse("/tools show"), Command::ShowToolsLog);
    assert_eq!(parse("/tools last"), Command::ShowToolsLog);
    assert_eq!(parse("/tools"), Command::ShowTools);
    assert!(matches!(parse("/tools maybe"), Command::Invalid(m) if m.contains("minimal|detail|show")));
    assert!(matches!(parse("/tools detail now"), Command::Invalid(_)));
}
