use std::path::PathBuf;

#[test]
fn every_export_has_its_contract_signature() {
    let _: fn() -> Option<PathBuf> = jev_embed::state_dir;
    let _: fn(Option<String>, Option<String>) -> Option<PathBuf> = jev_embed::env_file_path;
    let _: fn(&str, &str) -> Option<String> = jev_embed::parse_env;
    let _: fn(bool, &str) -> Option<bool> = jev_embed::parse_codex_login;
    let _: fn(jev_embed::ProviderId) -> Option<&'static str> = jev_embed::login_command;
}

#[test]
fn the_audit_log_export_keeps_its_signature() {
    let _: fn(&std::path::Path, u64, &str, jev_embed::Surface, &str, &jev_embed::TurnReport, u64) = jev_embed::record_turn_in_audit_log;
}

#[test]
fn the_session_marks_and_workspace_exports_keep_their_signatures() {
    let _: fn(&std::path::Path, &jev_embed::Mark) -> Result<(), String> = jev_embed::mark_chat;
    let _: fn(usize) -> jev_embed::ChatPage = jev_embed::archived_page;
    let _: fn(&jev_embed::workspace::RuleRequest) -> Result<String, String> = jev_embed::workspace::compose_rule;
    let _: fn(&jev_embed::workspace::Places, &str, bool) -> Result<(), String> = jev_embed::workspace::set_skill_enabled;
}

#[test]
fn an_mcp_question_can_be_read_and_answered_from_outside() {
    let field = jev_embed::ElicitationField {
        name: "n".into(), title: "N".into(), description: String::new(), required: true,
        kind: jev_embed::FieldKind::Integer, default: String::new(), min: None, max: None, min_length: None, max_length: None,
    };
    let _: fn(&jev_embed::ElicitationField, &str) -> Result<Option<jev_embed::ElicitationValue>, String> = jev_embed::ElicitationField::parse;
    assert_eq!(field.parse("7"), Ok(Some(jev_embed::ElicitationValue::Integer(7))));
    let kind = jev_embed::ElicitationKind::Form(vec![field]);
    let _ = jev_embed::ElicitationRequest { id: "1".into(), server: "s".into(), message: "m".into(), kind };
    let _ = jev_embed::ElicitationAnswer::Accept(vec![("n".into(), jev_embed::ElicitationValue::Integer(7))]);
}

/// The engine's answer to a rewind, a restore, a redo or a fork.
type Rewound<T> = Result<T, jev_embed::RewindRefused>;

#[test]
fn rewind_redo_and_fork_keep_their_signatures() {
    let _: fn(&jev_embed::Engine, usize) -> Result<jev_embed::RewindPreview, jev_embed::RewindRefused> = jev_embed::Engine::rewind_preview;
    let _: fn(&mut jev_embed::Engine, usize) -> Result<jev_embed::RewindReport, jev_embed::RewindRefused> = jev_embed::Engine::rewind;
    let _: fn(&mut jev_embed::Engine) -> Result<(), jev_embed::RewindRefused> = jev_embed::Engine::restore_rewound;
    let _: fn(&mut jev_embed::Engine, Option<usize>, Option<&str>) -> Rewound<()> = jev_embed::Engine::fork;
    let _: fn(&mut jev_embed::Engine, Option<&str>) -> Rewound<()> = jev_embed::Engine::fork_rewound;
    let _ = |eng: &mut jev_embed::Engine| -> Rewound<Vec<String>> { eng.redo_last().map(|report| report.restored) };
    let _: fn(&jev_embed::Engine) -> bool = jev_embed::Engine::can_redo;
}

#[test]
fn the_ai_can_ask_through_a_desktop_window() {
    let _ = jev_embed::build_desktop_engine_asking;
    let option = jev_embed::QuestionOption { label: "Yes".into(), description: String::new() };
    let question = jev_embed::Question { header: "h".into(), text: "t".into(), options: vec![option], multi_select: false };
    let _: fn(&jev_embed::QuestionRequest) -> &[jev_embed::Question] = |request| &request.questions;
    assert_eq!(question.options.len(), 1);
    let answer = jev_embed::QuestionAnswer::Picked { labels: vec!["Yes".into()], other: None };
    let _: jev_embed::QuestionReply = Box::pin(async move { vec![answer] });
}
