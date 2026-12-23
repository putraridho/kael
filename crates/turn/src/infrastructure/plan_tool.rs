//! Where Kael keeps the plans of its conversations, and the tool it gives the agents. The
//! program that builds the engine serves the tool itself: its `main` begins with
//! [`kael_session::interface::plan_mcp::serve_if_asked`].

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use kael_orchestration::domain::orchestration_gate::env_choice;
use kael_session::infrastructure::{plan_configs, plan_db::DbPlans};
use kael_session::interface::plan_mcp;
use kael_shared::infrastructure::env_file as envfile;
use crate::application::plan_watch::PlanTool;

/// The program that serves the tool, as it was when first asked for.
static PROGRAM: OnceLock<Option<PathBuf>> = OnceLock::new();

fn program() -> Option<PathBuf> {
    PROGRAM.get_or_init(|| std::env::current_exe().ok()).clone()
}

/// The plans in `state_dir`; `None` when `JEV_PLAN_LIST` is off. The program that serves the
/// tool is this one, as it was started: an update may put another in its place meanwhile.
pub fn plan_tool(state_dir: &Path) -> Option<PlanTool> {
    if env_choice(envfile::lookup("JEV_PLAN_LIST").as_deref()) == Some(false) {
        return None;
    }
    plan_configs::remove_stale(state_dir, std::time::SystemTime::now());
    let program = program()?;
    let state = state_dir.to_path_buf();
    Some(PlanTool {
        store: Arc::new(DbPlans::new(state.clone())),
        server: Arc::new(move |conversation| plan_mcp::attachment(&program, &state, conversation)),
    })
}
