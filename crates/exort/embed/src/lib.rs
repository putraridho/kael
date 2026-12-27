//! The engine's stable surface for other programs (docs/architecture/DDD.md 4.4).
//! Re-exports only; `tests/embed_api.rs` pins every name and signature.

pub use kael_approval::domain::always_plan::{Offer, Settled};
pub use kael_approval::domain::mode::Mode;
pub use kael_backend::{
    Decision, ElicitationAnswer, ElicitationField, ElicitationKind, ElicitationRequest, ElicitationValue, Event, FieldKind,
    Finish, PermissionRequest, PlanUsage, SubAgentKind, SubAgentStep,
};
pub use kael_providers::domain::availability::codex::parse_codex_login;
pub use kael_providers::domain::login_hints::login_command;
pub use kael_routing::domain::decide::Pin;
pub use kael_session::domain::turn_record::{ShownEdit, ShownStep, TurnShown};
pub use kael_session::domain::turn_status::TurnStatus;
pub use kael_shared::infrastructure::env_file::{env_file_path, parse as parse_env};
pub use kael_shared::infrastructure::jsonl_log::state_dir;
pub use kael_shared::domain::audit::Surface;
pub use kael_shared::ProviderId;
pub use kael_turn::application::cancel::Cancel;
pub use kael_turn::application::engine::Engine;
pub use kael_turn::application::engine::Naming;
pub use kael_turn::application::engine::Settings;
pub use kael_turn::application::ports::{Answer, ElicitationReply, SteerFilter, Ui};
pub use kael_turn::application::rewind::{RewindPreview, RewindRefused, RewindReport};
pub use kael_turn::application::turn_report::TurnReport;
pub use kael_turn::domain::answer_segments::PIECE_BREAK;
pub use kael_turn::infrastructure::audit::record_report as record_turn_in_audit_log;
pub use kael_turn::infrastructure::audit::record_report_in_trial as record_trial_turn_in_audit_log;
pub use kael_shared::domain::trial::{Arm, TrialFacts};
pub use kael_turn::domain::failover::{Failover, NoRouteInfo};
pub use kael_turn::domain::route_facts::RouteFacts;
pub use kael_turn::infrastructure::desktop_engine::workers_skipped;
pub use kael_turn::infrastructure::desktop_engine::{
    build_desktop_engine, catalog_models, provider_readiness, DesktopEngine, ProviderReadiness,
};
pub use kael_turn::infrastructure::desktop_history::{
    archived_page, chat_page, mark_chat, name_session, saved_chat, saved_turns, search_page,
    ChatPage, SavedChat, SavedTurn,
};
pub use kael_session::application::session_library::marks::Mark;

/// What the agents in a folder may use, as Kael's `/mcp`, `/skill` and `/permissions`
/// read and change it.
pub mod workspace {
    pub use kael_approval::application::extension_library::{
        disabled_skills, install_skill_files_in, remove_skill, set_skill_enabled, skills_dir,
        Entry as LibraryEntry, Kind as LibraryKind, Library, Origin as LibraryOrigin, SkillTarget,
    };
    pub use kael_approval::application::extensions::Places;
    pub use kael_approval::domain::listing::Listing as PermissionListing;
    pub use kael_approval::domain::rule_policy::{compose_rule, RuleRequest};
    pub use kael_approval::infrastructure::claude_settings_file::{
        add_allow_rule, add_directory, listing as permission_listing, remove_allow_rule,
        remove_directory, resolve_dir,
    };
    pub use kael_approval::infrastructure::skill_source::{self, FoundSkill};
    pub use kael_backend::infrastructure::mcp_discovery::{
        discover as mcp_discover, McpOrigin, McpRow, McpScope, McpTransport,
    };
    pub use kael_backend::infrastructure::mcp_health_check::{
        approve_project_servers_by as mcp_approve_project_servers_by,
        check_in_background_in as mcp_check_in_background, forget_checks as mcp_forget_checks,
        project_trusted_by as mcp_project_trusted_by,
    };
    pub use kael_backend::infrastructure::mcp_project_file::{
        self as mcp_project_file, parse_env as mcp_parse_env, McpSpec,
    };
    pub use kael_backend::infrastructure::mcp_project_servers;
    pub use kael_backend::infrastructure::mcp_claude_approval;
    pub use kael_backend::infrastructure::mcp_provider_cli;
    pub use kael_backend::infrastructure::mcp_server::{
        group as mcp_group, without_unlisted_connectors as mcp_without_unlisted_connectors,
        McpHealth, McpPresence, McpServer,
    };
    pub use kael_backend::infrastructure::skills_registry;
}
