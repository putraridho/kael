//! The engine's one stable surface for other programs (docs/architecture/DDD.md 4.4,
//! docs/dashboard/DESIGN.md 5.1). Re-exports only; `tests/embed_api.rs` pins every name
//! and signature, so a change that breaks Flashboard fails an engine test.

pub use jev_approval::domain::always_plan::{Offer, Settled};
pub use jev_approval::domain::mode::Mode;
pub use jev_backend::{
    Decision, ElicitationAnswer, ElicitationField, ElicitationKind, ElicitationRequest, ElicitationValue, Event, FieldKind,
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
pub use jev_turn::application::ports::{Answer, ElicitationReply, SteerFilter, Ui};
pub use jev_turn::application::rewind::{RewindPreview, RewindRefused, RewindReport};
pub use jev_turn::application::turn_report::TurnReport;
pub use jev_turn::domain::answer_segments::PIECE_BREAK;
pub use jev_turn::infrastructure::audit::record_report as record_turn_in_audit_log;
pub use jev_turn::domain::failover::{Failover, NoRouteInfo};
pub use jev_turn::domain::route_facts::RouteFacts;
pub use jev_turn::infrastructure::desktop_engine::{
    build_desktop_engine, catalog_models, model_context_window, provider_readiness, DesktopEngine, ProviderReadiness,
};
pub use jev_turn::infrastructure::desktop_history::{
    archived_page, chat_page, mark_chat, name_session, saved_chat, saved_turns, search_page,
    ChatPage, SavedChat, SavedTurn,
};
pub use jev_session::application::session_library::marks::Mark;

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
