#[cfg(test)]
#[macro_use]
extern crate kael_testkit;

pub mod application;
pub mod domain;
pub mod infrastructure;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

pub use kael_approval::domain::auto_skip;
pub use kael_approval::domain::mode::Mode;
pub use kael_approval::domain::permission_request::{Decision, PermissionRequest};
pub use kael_shared::{Measurement, ProviderId, Usage};
pub use application::ports::*;
pub use domain::capabilities::{Capabilities, Capability, Evidence, Support};
pub use domain::blocked_answer::BlockedBy;
pub use domain::effort::Effort;
pub use domain::elicitation::*;
pub use domain::error_kind::ErrorKind;
pub use domain::error_text::*;
pub use domain::event::{Event, Finish, ModelSwap, SubAgentKind, SubAgentStep, Todo, TodoState};
pub use domain::mcp_attachment::McpAttachment;
pub use domain::persistent::{longest_silence, PERSISTENT_TURN_BUDGET};
pub use domain::plan_usage::{PlanUsage, PlanWindow};
pub use domain::prompt_arg::*;
pub use domain::turn_error::TurnError;
pub use domain::turn_outcome::TurnOutcome;
pub use domain::turn_request::*;
pub use infrastructure::process::child::{run_turn, run_turn_steered, run_turn_with};
pub use infrastructure::process::idle_watchdog::{idle_timeout, idle_timeout_from_env};
pub use infrastructure::process::process_group::{end_all, stops_ended, wait_until_stops_ended};
pub use infrastructure::process::prompt_files::{prompt_arg, prompt_arg_in, PromptFiles};
pub use infrastructure::process::left_running::{is_in_a_turn, MARK_VAR as TURN_MARK_VAR};
pub use infrastructure::process::process_group::process_group_alive;
#[cfg(all(any(test, feature = "testing"), unix))]
pub use infrastructure::process::process_group::process_alive;
