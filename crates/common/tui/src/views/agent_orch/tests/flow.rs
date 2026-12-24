use super::*;
use crate::render::display_width;
use crate::views::agent_orch::flow::*;
use crate::views::agent_workers::{WorkerInfo, WorkerState};

fn workers() -> Vec<WorkerInfo> {
    vec![WorkerInfo::new("w1", "codex", "gpt-x", "parser", WorkerState::Done), WorkerInfo::new("w2", "gemini", "flash", "lexer", WorkerState::Running)]
}

#[test]
fn flow_diagram_is_a_team_strip_with_planner_workers_and_merge() {
    let d = flow_diagram("claude opus", &workers(), 70, OFF);
    let rows: Vec<&str> = d.lines().collect();
    assert_eq!(rows[0], format!("       TEAM {} 1 of 2 merged back", "─".repeat(39)));
    assert_eq!(rows[1], "       ● planner claude opus");
    assert_eq!(rows[2], "       ✓ w1  codex gpt-x   done       parser");
    assert_eq!(rows[3], "       ▶ w2  gemini flash  running    lexer");
    assert_eq!(rows[4], "         then merge → review → report");
    for l in flow_diagram("claude opus", &workers(), 30, OFF).lines() {
        assert!(display_width(l) <= 30, "{l:?}");
    }
    assert!(flow_diagram("p", &[], 60, OFF).contains("no workers yet"));
}

#[test]
fn markdown_export_fences_the_diagram() {
    let m = flow_markdown("claude opus", &workers());
    assert!(m.starts_with("## Orchestration\n\n```text\n") && m.ends_with("```\n") && !m.contains('\x1b'));
}
