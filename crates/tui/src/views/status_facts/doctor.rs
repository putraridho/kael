//! Owns the mapping from the doctor's report to its screen. Must not run any check.

use kael_doctor::domain::diagnose as doctor;
use crate::render as uifmt;
use crate::render::{DoctorItem, Style};

fn doctor_item(c: &doctor::Check) -> DoctorItem {
    DoctorItem {
        severity: match c.severity {
            doctor::Severity::Ok => uifmt::Severity::Ok,
            doctor::Severity::Info => uifmt::Severity::Info,
            doctor::Severity::Warn => uifmt::Severity::Warn,
            doctor::Severity::Problem => uifmt::Severity::Fail,
        },
        title: c.title.clone(),
        detail: c.detail.clone(),
        fix: c.fix.clone(),
    }
}

/// Whether the report has a Problem: the `kael doctor` exit code is 1 then.
pub fn has_problem(report: &doctor::Report) -> bool {
    report.checks.iter().any(|c| c.severity == doctor::Severity::Problem)
}

/// The doctor's screen: a `DOCTOR ──── 7 CHECKS · 1 TO FIX` title, the findings with the
/// worst first, what routing can do now, faint, and last the verdict (`✓ All good`).
pub fn doctor_text(report: &doctor::Report, style: Style, width: usize) -> String {
    let items: Vec<DoctorItem> = report.checks.iter().map(doctor_item).collect();
    let lk = uifmt::look::Look::new(style);
    let note = uifmt::wrap_to_width(report.routing_note.trim_end(), width.max(uifmt::MIN_WIDTH)).iter().map(|l| lk.faint(l)).collect::<Vec<_>>().join("\n");
    let mut out = vec![uifmt::screens::doctor_title(&items, style, width), String::new(), uifmt::doctor_report(&items, style, width)];
    if !note.is_empty() {
        out.extend([String::new(), note]);
    }
    out.extend([String::new(), uifmt::screens::doctor_verdict(&items, style)]);
    out.join("\n")
}
