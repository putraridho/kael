//! The engine's one stable surface for other programs (docs/architecture/DDD.md 4.4,
//! docs/dashboard/DESIGN.md 5.1). Re-exports only; `tests/embed_api.rs` pins every name
//! and signature, so a change that breaks Flashboard fails an engine test.

pub use jev_approval::domain::always_plan::{Offer, Settled};
pub use jev_approval::domain::mode::Mode;
pub use jev_approval::domain::question::{
    Answer as QuestionAnswer, Question, QuestionOption, QuestionRequest,
};
pub use jev_backend::Effort;
pub use jev_turn::domain::effort::EffortSetting;
pub use jev_backend::{
    BlockedBy, Decision, ElicitationAnswer, ErrorKind, ElicitationField, ElicitationKind, ElicitationRequest, ElicitationValue, Event, FieldKind,
    Finish, PermissionRequest, PlanUsage,
};
pub use jev_providers::domain::availability::codex::parse_codex_login;
pub use jev_providers::domain::login_hints::login_command;
pub use jev_routing::domain::decide::Pin;
pub use jev_session::domain::turn_record::{ShownEdit, ShownStep, TurnShown};
pub use jev_session::domain::turn_status::TurnStatus;
pub use jev_shared::infrastructure::env_file::{env_file_path, parse as parse_env};
pub use jev_shared::infrastructure::jsonl_log::state_dir;
pub use jev_shared::domain::audit::Surface;
pub use jev_shared::ProviderId;
pub use jev_turn::application::cancel::Cancel;
pub use jev_turn::application::engine::Engine;
pub use jev_turn::application::engine::Naming;
pub use jev_turn::application::ports::{Answer, ElicitationReply, QuestionReply, SteerFilter, Ui};
pub use jev_turn::application::rewind::{RewindPreview, RewindRefused, RewindReport};
pub use jev_turn::application::turn_report::TurnReport;
pub use jev_turn::domain::answer_segments::PIECE_BREAK;
pub use jev_turn::infrastructure::audit::record_report as record_turn_in_audit_log;
pub use jev_turn::domain::failover::{Failover, NoRouteInfo};
pub use jev_turn::domain::route_facts::RouteFacts;
pub use jev_turn::infrastructure::desktop_engine::{
    build_desktop_engine, build_desktop_engine_asking, catalog_models, model_context_window, provider_readiness, DesktopEngine, ProviderReadiness,
};
pub use jev_turn::infrastructure::desktop_history::{
    archived_page, chat_page, follow_session, mark_chat, name_session, saved_chat, saved_turns, search_page,
    ChatPage, SavedChat, SavedTurn,
};

/// One session open in jev-code and Turnout at once: which program holds which session,
/// and the turn running in it, with the step it is on.
/// Call first thing in `main`: started by an agent as the `ask_user` tool's server, the
/// program serves it and exits; otherwise it returns, and the program's Antigravity and
/// DeepSeek turns can ask the person questions.
pub use jev_backend::infrastructure::ask_mcp::serve_if_asked as serve_question_tool_if_asked;

/// The choices jev-code keeps between sessions (mode, model pin, effort, orchestration), in
/// the same files, so a choice made in the terminal or in the app is the other's default.
/// The prompts behind `/commit`, `/pr` and `/compact`, so Turnout's buttons ask the same.
pub mod canned {
    pub use jev_turn::infrastructure::canned::{commit_prompt, compact_note, compact_prompt, current_branch, pr_prompt};
}

pub use jev_shared::Measurement;

pub mod prefs {
    pub use jev_approval::application::mode_store::save as save_mode_with;
    pub use jev_shared::infrastructure::system_host::SystemHost;
    pub use jev_turn::infrastructure::preferences::{save_effort, save_flag, save_pin, save_verify, Flag, Saved};
    pub use jev_turn::domain::verify_mode::VerifyMode;
}

pub mod live {
    pub use jev_turn::infrastructure::inflight::{
        begin_in, doing, end, marker_alive, process_alive, routed, running_elsewhere, Marker, DESKTOP, TERMINAL,
    };
    pub use jev_turn::infrastructure::presence::{announce, leave, open_alive, open_elsewhere, others, Open};
    pub use jev_turn::infrastructure::ask_files::{give, posted};
    pub use jev_turn::domain::open_ask::{AskId, AskKind, AskedQuestion, OpenAsk, RemoteAnswer};
}
pub use jev_session::application::session_library::marks::Mark;
pub use jev_session::domain::session_meta::clean_tag;

/// The workers a conversation's planner started, as jev-code's workers panel reads them:
/// the open ones from the registry and every attempt from the orchestration log.
pub mod team {
    pub use jev_orchestration::domain::worker_part::{Part, TakeOver, WorkerState};
    pub use jev_orchestration::infrastructure::delegation_log::{recent_delegations, Delegation};
    pub use jev_orchestration::infrastructure::worker_file::{open_workers, OpenWorker};
    pub use jev_shared::infrastructure::jsonl_log::path_from_env;
}

/// What the agents in a folder may use, as jev-code's `/mcp`, `/skill` and `/permissions`
/// read and change it: Flashboard's Settings › Workspace calls the same code.
pub mod workspace {
    pub use jev_approval::application::extension_library::{
        disabled_skills, install_skill_files_in, remove_skill, set_skill_enabled, skills_dir,
        Entry as LibraryEntry, Kind as LibraryKind, Library, Origin as LibraryOrigin, SkillTarget,
    };
    pub use jev_approval::application::extensions::Places;
    pub use jev_approval::domain::listing::Listing as PermissionListing;
    pub use jev_approval::domain::rule_policy::{compose_rule, RuleRequest};
    pub use jev_approval::infrastructure::claude_settings_file::{
        add_allow_rule, add_directory, listing as permission_listing, remove_allow_rule,
        remove_directory, resolve_dir,
    };
    pub use jev_approval::infrastructure::skill_source::{self, FoundSkill};
    pub use jev_backend::infrastructure::mcp_discovery::{
        discover as mcp_discover, McpOrigin, McpRow, McpScope, McpTransport,
    };
    pub use jev_backend::infrastructure::mcp_health_check::{
        approve_project_servers_by as mcp_approve_project_servers_by,
        check_in_background_in as mcp_check_in_background, forget_checks as mcp_forget_checks,
        project_trusted_by as mcp_project_trusted_by,
    };
    pub use jev_backend::infrastructure::mcp_project_file::{
        self as mcp_project_file, parse_env as mcp_parse_env, McpSpec,
    };
    pub use jev_backend::infrastructure::mcp_claude_approval;
    pub use jev_backend::infrastructure::mcp_provider_cli;
    pub use jev_backend::infrastructure::mcp_server::{
        group as mcp_group, without_unlisted_connectors as mcp_without_unlisted_connectors,
        McpHealth, McpPresence, McpServer,
    };
    pub use jev_backend::infrastructure::skills_registry;
}
