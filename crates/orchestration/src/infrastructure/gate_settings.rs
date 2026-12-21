//! Reads the orchestration gate's two settings, `JEV_ORCH_TRIGGER_P` and
//! `JEV_ORCH_REQUIRE_TOP`, from the environment or the env file: the one place that names them.

use crate::domain::orchestration_gate::GateSettings;
use kael_shared::infrastructure::env_file as envfile;

/// The gate settings as the environment and `~/.kael.env` give them now.
pub fn from_env() -> GateSettings {
    GateSettings::from_settings(envfile::lookup("JEV_ORCH_TRIGGER_P").as_deref(), envfile::lookup("JEV_ORCH_REQUIRE_TOP").as_deref())
}
