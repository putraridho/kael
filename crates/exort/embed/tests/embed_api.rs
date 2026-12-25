use std::path::PathBuf;

#[test]
fn every_export_has_its_contract_signature() {
    let _: fn() -> Option<PathBuf> = kael_embed::state_dir;
    let _: fn(Option<String>, Option<String>) -> Option<PathBuf> = kael_embed::env_file_path;
    let _: fn(&str, &str) -> Option<String> = kael_embed::parse_env;
    let _: fn(bool, &str) -> Option<bool> = kael_embed::parse_codex_login;
    let _: fn(kael_embed::ProviderId) -> Option<&'static str> = kael_embed::login_command;
    let _: fn(&str) -> String = kael_embed::redact;
    let _ = |answer: &str| -> String { kael_embed::whole_markdown(answer) };
    let _ = |text: &str| -> Vec<std::ops::Range<usize>> { kael_embed::secrets_in(text).into_iter().map(|s| s.range).collect() };
    let _: fn(&std::path::Path) -> Vec<String> = kael_embed::no_repo_programs;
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
    let _: fn(&[PathBuf], &kael_embed::Mark) -> Result<(), String> = kael_embed::mark_chats;
    let _: fn(usize) -> kael_embed::ChatPage = kael_embed::archived_page;
    let _: fn(&str, Option<&str>, usize) -> kael_embed::ChatPage = kael_embed::search_page;
    let _: fn(&[PathBuf], &str) -> Vec<Option<kael_embed::Said>> = kael_embed::said_in;
    let _ = |s: kael_embed::Said| -> (String, Vec<std::ops::Range<usize>>, u64, usize) { (s.text, s.marks, s.asked_ms, s.from_end) };
    let _: fn(&str) -> kael_embed::Sought = kael_embed::Sought::of;
    let _: fn(&kael_embed::Sought, &str) -> Vec<std::ops::Range<usize>> = kael_embed::Sought::marks;
    let _: fn(&[PathBuf]) -> Result<usize, String> = kael_embed::delete_chats;
    let _: fn(&std::path::Path, &str) -> Result<(), String> = kael_embed::rename_chat;
    let _: fn(&std::path::Path, kael_embed::ForkEnd) -> Result<kael_embed::SavedChat, String> = kael_embed::fork_chat;
    let _ = kael_embed::ForkEnd { until_ms: Some(1), one_runs: false };
    let _: fn(&std::path::Path) -> Option<kael_embed::SavedConversation> = kael_embed::saved_conversation;
    let _ = |c: kael_embed::SavedConversation| -> (String, PathBuf, Vec<kael_embed::SavedTurn>, usize) { (c.title, c.project, c.turns, c.context_tokens) };
    let _: fn(&std::path::Path, kael_embed::Reach) -> Option<kael_embed::NewestTurns> = kael_embed::newest_turns;
    let _ = |n: kael_embed::NewestTurns| -> (kael_embed::SavedConversation, usize, u64, Option<kael_embed::OlderTurns>) { (n.conversation, n.logged, n.started_ms, n.older) };
    let _: fn(kael_embed::OlderTurns) -> (Vec<kael_embed::SavedTurn>, usize) = kael_embed::OlderTurns::read;
    let _ = kael_embed::Reach { turns: 1, bytes: 1, back_to: Some(1), before: 1 };
    let _: fn(&kael_embed::Engine, usize) -> Vec<kael_embed::SavedTurn> = kael_embed::saved_turns_from;
    let _: fn(&kael_embed::workspace::RuleRequest) -> Result<String, String> = kael_embed::workspace::compose_rule;
    let _: fn(&kael_embed::workspace::Places, &str, bool) -> Result<(), String> = kael_embed::workspace::set_skill_enabled;
}

#[test]
fn the_always_allowed_exports_keep_their_signatures() {
    use kael_embed::workspace;
    let _: fn(&std::path::Path, Option<&std::path::Path>) -> workspace::PermissionListing = workspace::permission_listing;
    let _: fn(&std::path::Path) -> bool = workspace::project_settings_trusted;
    let shared = workspace::load_settings(std::path::Path::new("/no/such/settings.json"));
    assert!(shared.is_ok_and(|file| file.list(workspace::SettingsList::Allow).is_empty()));
    assert!(!kael_embed::VERSION.is_empty());
}

#[test]
fn the_keys_spending_and_connections_exports_keep_their_signatures() {
    use kael_embed::{keys, prefs::SystemHost, spending, workspace};
    use std::path::Path;
    let names: Vec<(String, &str)> = keys::KEY_SETTINGS.iter().map(|(provider, setting)| (provider.to_string(), *setting)).collect();
    assert_eq!(names, [("deepseek".to_string(), "DEEPSEEK_API_KEY"), ("oathbreaker".to_string(), "OATHBREAKER_API_KEY"), ("nanogpt".to_string(), "NANOGPT_API_KEY")]);
    let _: fn(&str) -> Option<String> = keys::from_env;
    let _: fn() -> Option<PathBuf> = keys::key_file;
    let _: fn() -> Vec<PathBuf> = keys::key_files;
    let _: fn(&str, &str, &str) -> String = keys::set_line;
    let _: fn(&str, &[&str]) -> String = keys::remove_settings;
    let _ = |path: &Path| -> std::io::Result<bool> { keys::update_settings(path, |text| text.to_string()) };
    let _ = |state: &Path| -> std::io::Result<spending::FailoverPolicy> { spending::load_failover(&SystemHost, Some(state)) };
    let _ = |state: &Path, policy: &spending::FailoverPolicy| -> std::io::Result<()> { spending::save_failover(&SystemHost, policy, state) };
    assert!(spending::FailoverPolicy::default().paid_fallback);
    let _: fn(workspace::McpProvider) -> &'static [kael_embed::ProviderId] = workspace::mcp_readers;
    let listed = workspace::mcp_read(Path::new("/no/such/folder"), None, &Default::default(), true).servers;
    assert!(listed.iter().any(|server| server.place == workspace::McpPlace::Kael));
    let _: fn(&dyn kael_shared::application::host::Host, &Path) -> Vec<workspace::NewSettings> = workspace::new_settings;
    let _: fn(&workspace::Places, &[&str]) -> workspace::Library = workspace::Library::found;
    let _: fn(&Path, &Path) -> Result<bool, _> = workspace::add_directory;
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

#[test]
fn the_desktop_live_session_exports_keep_their_signatures() {
    use kael_embed::live;
    use std::path::Path;
    let _: fn(&Path, &Path, Option<&Path>, &str, &str, u64) = live::begin_in;
    let _: fn(&Path, &str) = live::doing;
    let _: fn(&Path, &str) = live::routed;
    let _: fn(&Path) = live::end;
    let _ = |state: &Path, session: &Path| -> Option<live::Marker> { live::running_elsewhere(state, session, &live::marker_alive) };
    let _ = |state: &Path| -> Vec<live::Marker> { live::others_running(state, &live::marker_alive) };
    let _: fn(&live::Marker) -> bool = live::marker_alive;
    let _: fn(u32) -> bool = live::process_alive;
    let _: fn(u32, u64) -> bool = live::written_by_live;
    let _: (&str, &str) = (live::TERMINAL, live::DESKTOP);
    let _: fn(&Path, &str, Option<&Path>, u64) = live::announce;
    let _: fn(&Path) = live::leave;
    let _: fn(&Path, &Path, Option<&Path>, &str, &str, u64) -> live::RunningTurn = live::RunningTurn::begin;
    let _: fn(&mut live::RunningTurn, &str) = live::RunningTurn::doing;
    let _: fn(&mut live::RunningTurn, &str) = live::RunningTurn::routed;
    let _: fn(live::RunningTurn) = live::RunningTurn::end;
    let _: fn(&Path, &str) -> live::Held = live::Held::new;
    let _: fn(&mut live::Held, Option<&Path>, u64) = live::Held::hold;
    let _ = |state: &Path| -> Vec<live::Open> { live::others(state, &live::open_alive) };
    let _ = |state: &Path, session: &Path| -> Vec<live::Open> { live::open_elsewhere(state, session, &live::open_alive) };
    let _: fn(&live::Open) -> bool = live::open_alive;
    let _: fn(&Path, u32, u64) -> Vec<live::OpenAsk> = live::posted;
    let _: fn(&Path, &live::AskId, &live::RemoteAnswer) -> bool = live::give;
    let ask = live::AskId { pid: 1, n: 2 };
    let _: fn(&live::AskId) -> String = live::AskId::stem;
    let _ = |open: live::OpenAsk| -> (live::AskId, live::AskKind, u64) { (open.id, open.kind, open.asked_ms) };
    let _ = |q: live::AskedQuestion| -> (String, Vec<String>, bool) { (q.text, q.choices, q.multi) };
    assert_eq!(ask.stem(), "1-2");
}

#[test]
fn the_desktop_team_prefs_and_canned_exports_keep_their_signatures() {
    use kael_embed::{canned, plan, prefs, team};
    use std::path::Path;
    let _: fn(&Path, &Path, &str, u64) -> team::Team = team::conversation_team;
    let _ = |t: team::Team| -> (Vec<team::TeamWorker>, Vec<team::TeamAttempt>) { (t.open, t.attempts) };
    let _ = |w: team::TeamWorker| {
        let team::TeamWorker { worker_id, provider, model, part, state, activity, merged, created_ms, took_over } = w;
        let _: [String; 4] = [worker_id, provider, model, part];
        let _: (team::WorkerState, Option<String>, usize, u64, Option<team::TookOver>) = (state, activity, merged, created_ms, took_over);
    };
    let _ = |a: team::TeamAttempt| {
        let team::TeamAttempt { worker_id, provider, model, part, ok, error, wall_ms, started_ms, files_changed } = a;
        let _: [Option<String>; 3] = [worker_id, part, error];
        let _: (String, String, bool, u64, u64, Vec<String>) = (provider, model, ok, wall_ms, started_ms, files_changed);
    };
    let _ = |t: team::TookOver| -> (String, String) { (t.worker_id, t.provider) };
    let _: [team::WorkerState; 5] = [team::WorkerState::Starting, team::WorkerState::Running, team::WorkerState::Done, team::WorkerState::Failed, team::WorkerState::Stopped];
    let _ = |state: &Path| -> std::io::Result<()> { prefs::save_mode_with(&prefs::SystemHost, state, kael_embed::Mode::Edit) };
    let _: fn(&Path, prefs::Flag, bool) -> std::io::Result<()> = prefs::save_flag;
    let _: fn(&Path, &kael_embed::Pin) -> std::io::Result<()> = prefs::save_pin;
    let _: fn(&Path, kael_embed::EffortSetting) -> std::io::Result<()> = prefs::save_effort;
    let _: fn(&Path, &prefs::VerifyMode) -> std::io::Result<()> = prefs::save_verify;
    let _: fn(Option<&str>) -> String = canned::commit_prompt;
    let _: fn(Option<&str>, Option<&str>, Option<&str>) -> String = canned::pr_prompt;
    let _: fn(&str) -> String = canned::compact_note;
    let _: fn(&Path) -> Option<String> = canned::current_branch;
    let _: fn() = kael_embed::serve_question_tool_if_asked;
    let _: fn() = plan::serve_if_asked;
    let _: &str = plan::BUILD;
    let _: fn(&kael_embed::Engine) -> Option<std::sync::Arc<dyn plan::PlanStore>> = kael_embed::Engine::plan_store;
    let _: fn(&plan::WorkPlan, Option<&plan::WorkPlan>) -> plan::PlanDiff = plan::WorkPlan::changes_since;
    let _: fn(&mut plan::WorkPlan, &plan::PersonChange) -> Result<(), String> = plan::WorkPlan::change_by_person;
    let _ = |n: plan::PlanNews<'_>| matches!(n, plan::PlanNews::Begins(_) | plan::PlanNews::Is(_));
    let _ = |s: plan::PlanStep| {
        let plan::PlanStep { id, text, state, note, worker, text_by_person: _, state_by_person: _ } = s;
        let _: (u32, String, plan::StepState, Option<String>, Option<plan::StepWorker>) = (id, text, state, note, worker);
    };
    let _: fn(&mut kael_embed::Engine) -> Option<Vec<kael_embed::SavedTurn>> = kael_embed::follow_session;
    let _: fn(kael_embed::ProviderId, &str) -> Option<u64> = kael_embed::model_context_window;
    let _: fn(&str) -> Option<String> = kael_embed::clean_tag;
}

#[test]
fn a_window_can_hold_a_mode_and_show_what_an_ask_would_do() {
    use kael_embed::{limit, review};
    let _: fn(&std::path::Path, kael_embed::Mode) -> bool = kael_embed::leave_chat_in;
    let _: fn(&std::path::Path) -> Option<kael_embed::Mode> = kael_embed::chat_left_in;
    let _: fn(&std::path::Path) -> PathBuf = limit::path_in;
    let _ = |team: limit::Team| -> Option<limit::Profile> { team.max_profile };
    let _ = |e: limit::TeamError| -> String { e.to_string() };
    let _ = |req: &kael_embed::PermissionRequest, dir: &std::path::Path| -> (Vec<String>, Vec<String>) {
        let (review, _same): (review::Review, review::StillTheSame) = review::review_of(req, dir, 1000);
        (review.notes, review.lines)
    };
    let _ = |eng: &mut kael_embed::Engine| {
        let before: kael_embed::Settings = eng.settings();
        eng.follow_settings(None);
        eng.take_settings(&before, before.clone());
        eng.leave_saved_mode();
    };
}

#[test]
fn a_program_can_start_with_the_persons_settings_files() {
    let _: fn() = kael_embed::start::ensure_home;
    let _: fn() = kael_embed::start::apply_kael_names;
    let _: fn(&std::path::Path) -> kael_embed::start::Applied = kael_embed::start::apply_files;
}

/// In a program of its own, as the environment is the whole process's.
#[test]
fn local_only_in_config_env_reaches_a_program_that_starts_as_told_and_the_environment_wins() {
    const ROLE: &str = "KAEL_EMBED_TEST_START";
    if std::env::var_os(ROLE).is_some() {
        kael_embed::start::ensure_home();
        kael_embed::start::apply_kael_names();
        let applied = kael_embed::start::apply_files(std::path::Path::new("/"));
        let var = |name: &str| std::env::var(name).unwrap_or_default();
        println!("local={} bell={} names={}", var("JEV_LOCAL_ONLY"), var("JEV_BELL"), applied.names.join(","));
        return;
    }
    let base = std::env::temp_dir().join(format!("kael-embed-start-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("kael/profiles")).unwrap();
    std::fs::write(base.join("kael/config.env"), "KAEL_PROFILE=private\nKAEL_BELL=off\n").unwrap();
    std::fs::write(base.join("kael/profiles/private.env"), "KAEL_LOCAL_ONLY=1\n").unwrap();
    let run = |bell: Option<&str>| {
        let mut program = std::process::Command::new(std::env::current_exe().unwrap());
        program.args(["--exact", "--nocapture", "local_only_in_config_env_reaches_a_program_that_starts_as_told_and_the_environment_wins"]);
        for name in ["KAEL_PROFILE", "JEV_PROFILE", "KAEL_LOCAL_ONLY", "JEV_LOCAL_ONLY", "KAEL_CONFIG_DIR", "JEV_CODE_CONFIG_DIR", "KAEL_BELL", "JEV_BELL"] {
            program.env_remove(name);
        }
        program.env(ROLE, "1").env("HOME", &base).env("XDG_CONFIG_HOME", &base).envs(bell.map(|bell| ("KAEL_BELL", bell)));
        String::from_utf8(program.output().unwrap().stdout).unwrap()
    };
    let said = run(None);
    assert!(said.contains("local=1 bell=off") && said.contains("KAEL_LOCAL_ONLY"), "{said}");
    assert!(run(Some("on")).contains("local=1 bell=on"), "the environment wins");
    let _ = std::fs::remove_dir_all(&base);
}
