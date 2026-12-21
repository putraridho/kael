use std::path::PathBuf;

#[test]
fn every_export_has_its_contract_signature() {
    let _: fn() -> Option<PathBuf> = kael_embed::state_dir;
    let _: fn(Option<String>, Option<String>) -> Option<PathBuf> = kael_embed::env_file_path;
    let _: fn(&str, &str) -> Option<String> = kael_embed::parse_env;
    let _: fn(bool, &str) -> Option<bool> = kael_embed::parse_codex_login;
    let _: fn(kael_embed::ProviderId) -> Option<&'static str> = kael_embed::login_command;
}

#[test]
fn the_audit_log_export_keeps_its_signature() {
    let _: fn(&std::path::Path, u64, &str, kael_embed::Surface, &str, &kael_embed::TurnReport, u64) = kael_embed::record_turn_in_audit_log;
    let _: fn(&std::path::Path, u64, &str, kael_embed::Surface, &str, &kael_embed::TurnReport, u64, kael_embed::TrialFacts) = kael_embed::record_trial_turn_in_audit_log;
    let _: kael_embed::Arm = kael_embed::Arm::Off;
}

#[test]
fn the_session_marks_and_workspace_exports_keep_their_signatures() {
    let _: fn(&std::path::Path, &kael_embed::Mark) -> Result<(), String> = kael_embed::mark_chat;
    let _: fn(usize) -> kael_embed::ChatPage = kael_embed::archived_page;
    let _: fn(&kael_embed::workspace::RuleRequest) -> Result<String, String> = kael_embed::workspace::compose_rule;
    let _: fn(&kael_embed::workspace::Places, &str, bool) -> Result<(), String> = kael_embed::workspace::set_skill_enabled;
}

#[test]
fn an_mcp_question_can_be_read_and_answered_from_outside() {
    let field = kael_embed::ElicitationField {
        name: "n".into(), title: "N".into(), description: String::new(), required: true,
        kind: kael_embed::FieldKind::Integer, default: String::new(), min: None, max: None, min_length: None, max_length: None,
    };
    let _: fn(&kael_embed::ElicitationField, &str) -> Result<Option<kael_embed::ElicitationValue>, String> = kael_embed::ElicitationField::parse;
    assert_eq!(field.parse("7"), Ok(Some(kael_embed::ElicitationValue::Integer(7))));
    let kind = kael_embed::ElicitationKind::Form(vec![field]);
    let _ = kael_embed::ElicitationRequest { id: "1".into(), server: "s".into(), message: "m".into(), kind };
    let _ = kael_embed::ElicitationAnswer::Accept(vec![("n".into(), kael_embed::ElicitationValue::Integer(7))]);
}

/// The engine's answer to a rewind, a restore, a redo or a fork.
type Rewound<T> = Result<T, kael_embed::RewindRefused>;

#[test]
fn rewind_redo_and_fork_keep_their_signatures() {
    let _: fn(&kael_embed::Engine, usize) -> Result<kael_embed::RewindPreview, kael_embed::RewindRefused> = kael_embed::Engine::rewind_preview;
    let _: fn(&mut kael_embed::Engine, usize) -> Result<kael_embed::RewindReport, kael_embed::RewindRefused> = kael_embed::Engine::rewind;
    let _: fn(&mut kael_embed::Engine) -> Result<(), kael_embed::RewindRefused> = kael_embed::Engine::restore_rewound;
    let _: fn(&mut kael_embed::Engine, Option<usize>, Option<&str>) -> Rewound<()> = kael_embed::Engine::fork;
    let _: fn(&mut kael_embed::Engine, Option<&str>) -> Rewound<()> = kael_embed::Engine::fork_rewound;
    let _ = |eng: &mut kael_embed::Engine| -> Rewound<Vec<String>> { eng.redo_last().map(|report| report.restored) };
    let _: fn(&kael_embed::Engine) -> bool = kael_embed::Engine::can_redo;
}

#[test]
fn the_ai_can_ask_through_a_desktop_window() {
    let _ = kael_embed::build_desktop_engine_asking;
    let option = kael_embed::QuestionOption { value: "Yes".into(), label: "Yes".into(), description: String::new() };
    let question = kael_embed::Question { id: "q1".into(), header: "h".into(), text: "t".into(), options: vec![option], multi_select: false, allow_other: true };
    let _: fn(&kael_embed::QuestionRequest) -> &[kael_embed::Question] = |request| &request.questions;
    assert_eq!(question.options.len(), 1);
    let answer = kael_embed::QuestionAnswer::Picked { labels: vec!["Yes".into()], other: None };
    let _: kael_embed::QuestionReply = Box::pin(async move { vec![answer] });
}
