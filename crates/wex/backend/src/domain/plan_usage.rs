//! A plan-limit window as a CLI reported it.

/// One plan-limit window: its name, how much of it is used, and when it resets.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanWindow {
    pub window: String,
    pub utilization: f64,
    pub resets_at: Option<u64>,
}

/// What a plan-limit window looked like when the CLI last reported it. Informational.
/// Saved across restarts in the shape of `crate::infrastructure::plan_usage_file`.
///
/// The three top-level fields are the busiest window (highest utilization), which routing
/// and cooldowns watch. `other` is the second window the CLI reported alongside it (for
/// example the weekly limit next to the 5-hour one), so the UI can show both numbers at once.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanUsage {
    pub window: String,
    pub utilization: f64,
    pub resets_at: Option<u64>,
    pub other: Option<PlanWindow>,
}

impl PlanUsage {
    /// A reading with a single window: the CLI did not report a second one.
    pub fn single(window: impl Into<String>, utilization: f64, resets_at: Option<u64>) -> Self {
        Self { window: window.into(), utilization, resets_at, other: None }
    }
}
