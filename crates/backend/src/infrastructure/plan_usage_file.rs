//! The file form of a plan reading (`kael_providers::infrastructure::plan_store`).

use serde::{Deserialize, Serialize};

use crate::domain::plan_usage::{PlanUsage, PlanWindow};

#[derive(Serialize, Deserialize)]
pub struct PlanUsageFile {
    pub window: String,
    pub utilization: f64,
    pub resets_at: Option<u64>,
    #[serde(default)]
    pub other: Option<PlanWindowFile>,
}

#[derive(Serialize, Deserialize)]
pub struct PlanWindowFile {
    pub window: String,
    pub utilization: f64,
    pub resets_at: Option<u64>,
}

impl From<PlanWindowFile> for PlanWindow {
    fn from(f: PlanWindowFile) -> Self {
        PlanWindow { window: f.window, utilization: f.utilization, resets_at: f.resets_at }
    }
}

impl From<&PlanWindow> for PlanWindowFile {
    fn from(p: &PlanWindow) -> Self {
        PlanWindowFile { window: p.window.clone(), utilization: p.utilization, resets_at: p.resets_at }
    }
}

impl From<PlanUsageFile> for PlanUsage {
    fn from(f: PlanUsageFile) -> Self {
        PlanUsage { window: f.window, utilization: f.utilization, resets_at: f.resets_at, other: f.other.map(PlanWindow::from) }
    }
}

impl From<&PlanUsage> for PlanUsageFile {
    fn from(p: &PlanUsage) -> Self {
        PlanUsageFile { window: p.window.clone(), utilization: p.utilization, resets_at: p.resets_at, other: p.other.as_ref().map(PlanWindowFile::from) }
    }
}
