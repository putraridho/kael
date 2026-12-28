//! The engine's stable surface for other programs (docs/architecture/DDD.md 4.4).
//! Re-exports only; `tests/embed_api.rs` pins every name and signature.

/// Kael's version, for a program that shows it beside its own.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub use kael_approval::domain::always_plan::{Offer, Settled};
pub use kael_approval::domain::mode::Mode;
pub use kael_approval::domain::question::{
    Answer as QuestionAnswer, Question, QuestionOption, QuestionRequest,
};
pub use kael_backend::Effort;
pub use kael_turn::domain::effort::EffortSetting;
pub use kael_backend::{
    BlockedBy, Decision, ElicitationAnswer, ErrorKind, ElicitationField, ElicitationKind, ElicitationRequest, ElicitationValue, Event, FieldKind,
    Finish, PermissionRequest, PlanUsage, SubAgentKind, SubAgentStep,
};
pub use kael_providers::domain::availability::codex::parse_codex_login;
pub use kael_providers::domain::login_hints::login_command;
pub use kael_routing::domain::decide::Pin;
pub use kael_session::domain::turn_record::{ShownEdit, ShownStep, ShownTokens, TurnShown};
pub use kael_session::domain::turn_status::TurnStatus;
pub use kael_shared::infrastructure::env_file::{env_file_path, parse as parse_env};
pub use kael_shared::infrastructure::jsonl_log::state_dir;
pub use kael_shared::domain::audit::Surface;
/// Masks every secret in a text that leaves the session, as an exported chat does, and where
/// they are in it.
pub use kael_shared::domain::redact::redact;
pub use kael_shared::domain::secrets::scan as secrets_in;
/// A stopped answer for a Markdown file: a code block it leaves open is closed.
pub use kael_session::domain::plan_text::whole_markdown;
/// Goes before the subcommand of every git call a program makes by itself, so the repository's
/// own config runs no program in it.
pub use kael_shared::infrastructure::git_guard::no_repo_programs;
pub use kael_shared::ProviderId;
pub use kael_turn::application::cancel::Cancel;
pub use kael_turn::application::engine::Engine;
pub use kael_turn::application::engine::Naming;
pub use kael_turn::application::engine::Settings;
pub use kael_turn::application::ports::{Answer, ElicitationReply, QuestionReply, SteerFilter, Ui};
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
    build_desktop_engine, build_desktop_engine_asking, catalog_models, model_context_window, provider_readiness, DesktopEngine, ProviderReadiness,
};
pub use kael_turn::infrastructure::chat_fork::{fork_chat, ForkEnd};
pub use kael_turn::infrastructure::desktop_history::{
    archived_page, chat_left_in, chat_page, delete_chats, follow_session, leave_chat_in, mark_chat, mark_chats, name_session, newest_turns, rename_chat, saved_chat,
    said_in, saved_conversation, saved_turns, saved_turns_from, search_page, ChatPage, NewestTurns, OlderTurns, Reach, Said,
    SavedChat, SavedConversation, SavedTurn, Sought,
};

/// Call first thing in `main`: started by an agent as the `ask_user` tool's server, the
/// program serves it and exits; otherwise it returns, and the program's Antigravity and
/// DeepSeek turns can ask the person questions.
pub use kael_backend::infrastructure::ask_mcp::serve_if_asked as serve_question_tool_if_asked;

/// The plan beside a conversation: what a front end shows of it and how the person changes it.
pub mod plan {
    pub use kael_session::application::ports::PlanStore;
    pub use kael_session::domain::work_plan::{PersonChange, PlanDiff, PlanStep, StepState, StepWorker, WorkPlan};
    pub use kael_turn::application::ports::PlanNews;
    /// The message that starts the build of a plan.
    pub use kael_turn::domain::plan_notes::BUILD;
    /// Call first thing in `main`: started by an agent as the plan tool's server, the program
    /// serves it and exits; otherwise it returns.
    pub use kael_turn::infrastructure::plan_tool::serve_if_asked;
}

/// The prompts behind `/commit`, `/pr` and `/compact`, so Turnout's buttons ask the same.
pub mod canned {
    pub use kael_turn::infrastructure::canned::{commit_prompt, compact_note, compact_prompt, current_branch, pr_prompt};
}

pub use kael_shared::Measurement;

/// Running a `!command`: the platform's shell with stderr joined to stdout, and stopping it
/// together with everything it started.
pub use kael_shared::infrastructure::platform::{kill_tree, shell_merged};

/// The choices kael keeps between sessions (mode, model pin, effort, orchestration), in
/// the same files, so a choice made in the terminal or in the app is the other's default.
pub mod prefs {
    pub use kael_approval::application::mode_store::save as save_mode_with;
    pub use kael_shared::infrastructure::system_host::SystemHost;
    pub use kael_turn::infrastructure::preferences::{save_effort, save_flag, save_pin, save_verify, Flag, Saved};
    pub use kael_turn::domain::verify_mode::VerifyMode;
}

/// A name from a file, with what could hide or fake a part of it made visible.
pub use kael_approval::domain::visible_text::visible;

/// A path of Windows as other programs know it, without the mark its longest form starts with.
pub use kael_shared::infrastructure::project_folders::plain as plain_path;

/// The keys of the AIs that are paid by the token, in the file Kael reads them from.
pub mod keys {
    /// Each AI that needs a key, with the setting that holds it.
    pub use kael_providers::application::provider_registry::CREDIT_PROVIDERS as KEY_SETTINGS;
    pub use kael_shared::infrastructure::env_file::{from_env, key_file, key_files, remove_settings, set_line, update_settings};
}

/// How a turn goes on when an AI fails, as `/failover` keeps it: whether with one that costs money.
pub mod spending {
    pub use kael_turn::application::guard_store::{load_failover, save_failover};
    pub use kael_turn::domain::failover_policy::FailoverPolicy;
}

/// Call these three first thing in `main`, in this order and before any thread starts, as kael
/// does: a setting then counts under either of its names, and whether it is in the environment, in
/// `config.env` or in a profile. Without them a person's local-only mode goes unheard.
pub mod start {
    pub use kael_approval::infrastructure::layered_settings::{apply_files, Applied};
    pub use kael_shared::infrastructure::env_file::{apply_kael_names, lookup};
    pub use kael_turn::infrastructure::local_only::why as why_local_only;
    pub use kael_shared::infrastructure::platform::ensure_home;
}

/// How much a project's shared file lets anyone do in it unasked.
pub mod limit {
    pub use kael_approval::domain::profile::Profile;
    pub use kael_turn::application::team_rules::{path_in, Team, TeamError};
}

/// All of what a tool call asks a yes for, a worker's changes among it.
pub mod review {
    pub use kael_approval::domain::review::Review;
    pub use kael_turn::infrastructure::ask_review::{review_of, StillTheSame};
}

/// One session open in kael and Turnout at once: which program holds which session,
/// and the turn running in it, with the step it is on.
pub mod live {
    pub use kael_turn::infrastructure::inflight::{
        begin_in, doing, end, marker_alive, others as others_running, process_alive, routed, running_elsewhere, written_by_live, Marker, RunningTurn, DESKTOP, TERMINAL,
    };
    pub use kael_turn::infrastructure::presence::{announce, leave, open_alive, open_elsewhere, others, Held, Open};
    pub use kael_turn::infrastructure::ask_files::{give, posted};
    pub use kael_turn::domain::open_ask::{AskId, AskKind, AskedQuestion, OpenAsk, RemoteAnswer};
}
pub use kael_session::application::session_library::marks::Mark;
pub use kael_session::domain::session_meta::clean_tag;

/// The workers a conversation's planner started, as kael's workers panel reads them:
/// the open ones from the registry and every attempt from the orchestration log.
pub mod team {
    pub use kael_turn::infrastructure::desktop_team::{
        conversation_team, Team, TeamAttempt, TeamWorker, TookOver, WorkerState,
    };
}

/// What the agents in a folder may use, as Kael's `/mcp`, `/skill` and `/permissions`
/// read and change it.
pub mod workspace {
    pub use kael_approval::application::extension_library::{
        disabled_skills, install_skill_files_in, remove_skill, set_skill_enabled, skills_dir,
        Entry as LibraryEntry, Kind as LibraryKind, Library, Origin as LibraryOrigin, SkillTarget,
    };
    pub use kael_approval::application::extensions::Places;
    pub use kael_approval::application::extension_hooks::trust::project_settings_trusted;
    pub use kael_approval::domain::listing::{Listing as PermissionListing, NewSettings, WaitingFolder, WhyNew};
    pub use kael_approval::domain::permission_rule::split_rules;
    pub use kael_approval::domain::rule_policy::{compose_rule, RuleRequest};
    pub use kael_approval::domain::settings_document::List as SettingsList;
    pub use kael_approval::infrastructure::claude_settings_file::{
        add_allow_rule, add_directory, listing as permission_listing, load as load_settings,
        local_settings_are_the_persons, local_settings_trusted, new_settings, remove_allow_rule, remove_directory, resolve_dir,
        trust_settings,
    };

    /// Marks the project's pre-existing local settings files as trusted by the person.
    pub fn trust_project_settings(project: &std::path::Path) {
        let new = new_settings(&kael_shared::infrastructure::system_host::SystemHost, project);
        let _ = trust_settings(&new);
    }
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
    /// The AIs that get the servers in the settings of each program.
    pub use kael_backend::infrastructure::mcp_list::Provider as McpProvider;
    /// Every server in those settings, as `/mcp` lists them.
    pub use kael_backend::infrastructure::mcp_list::{is_off as mcp_is_off, read as mcp_read, Held as McpHeld, Listed as McpListed, Place as McpPlace};
    pub use kael_turn::infrastructure::mcp_access::readers as mcp_readers;
}
