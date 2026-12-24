//! `/agents` and `/orchestration` as the REPL runs them: the worker records on disk made
//! into the views' facts. (The records are what a planner can still merge or discard;
//! a live per-tool feed from running workers is not available to the REPL yet.)

use crate::views::agent_orch::flow::flow_diagram;
use crate::views::agent_workers::conflicts::{conflict_warning, file_conflicts};
use crate::views::agent_workers::panel::agents_panel;
use crate::views::agent_workers::{WorkerInfo, WorkerState};
use kael_orchestration::domain::worker_part::WorkerState as Live;
use kael_orchestration::infrastructure::worker_file::{OpenWorker, StoredWorker};
use crate::render::look::{menu_top, Look};
use crate::render::picker::{Choice, Picker};
use crate::render::sheet::Tone;
use crate::render::text::human_duration;
use crate::render::Style;
use crate::views::agent_render::clamp_width;

/// The panel facts of recorded workers: a running one is running, any other is done and
/// waiting for its merge or discard. `now_ms` dates the elapsed time.
pub fn infos(stored: &[StoredWorker], now_ms: u64) -> Vec<WorkerInfo> {
    stored
        .iter()
        .map(|s| {
            let (state, task) = if s.running { (WorkerState::Running, "working") } else { (WorkerState::Done, "finished, waiting for the planner to merge or discard") };
            let mut w = WorkerInfo::new(&s.id, &s.provider, &s.model, task, state);
            w.elapsed_ms = now_ms.saturating_sub(s.created_ms);
            w.files = s.merged.clone();
            w
        })
        .collect()
}

/// `/agents`.
pub fn agents_text(stored: &[StoredWorker], now_ms: u64, width: usize, style: Style) -> String {
    let workers = infos(stored, now_ms);
    let mut out = agents_panel(&workers, width, style);
    if let Some(w) = conflict_warning(&file_conflicts(&workers), style) {
        out.push_str(&format!("\n{w}"));
    }
    out
}

/// `/agents` on the full screen: this conversation's open workers to choose from, the one
/// waiting on a question first under the cursor, else the newest running one. Enter runs
/// `/worker <id>`, which opens it live to watch and steer.
pub fn agents_picker(open: &[OpenWorker], asking: &[String], now_ms: u64) -> Picker {
    let running = open.iter().filter(|w| w.state.live()).count();
    let cursor = open.iter().rposition(|w| asking.contains(&w.worker_id)).or_else(|| open.iter().rposition(|w| w.state.live()));
    let names = crate::render::text::worker_names(open.iter().map(|w| w.worker_id.as_str()));
    let choices = open
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let age = human_duration(now_ms.saturating_sub(w.created_ms));
            let asks = asking.contains(&w.worker_id);
            let (right, tone) = match w.state {
                _ if asks => ("asks you".to_string(), Tone::Decide),
                Live::Running => (format!("running {age}"), Tone::Plain),
                Live::Starting => ("starting".to_string(), Tone::Plain),
                Live::Done => ("done, waiting for review".to_string(), Tone::Decide),
                Live::Stopped => ("stopped".to_string(), Tone::Off),
                Live::Failed => ("failed".to_string(), Tone::Off),
            };
            let mut about = if w.model.is_empty() { w.provider.clone() } else { format!("{} {}", w.provider, w.model) };
            if !w.part.title.is_empty() {
                about = format!("{about} · {}", w.part.title);
            }
            let mut detail = Vec::new();
            if let Some(a) = w.activity.as_deref().filter(|_| w.state.live()) {
                detail.push(format!("latest: {a}"));
            }
            detail.push(if w.state.live() { "⏎ opens it live: watch it, message it, answer it, stop or restart it".to_string() } else { "⏎ opens its steps; the planner merges or discards it".to_string() });
            Choice::new(names[i].clone(), about, Some(i) == cursor).right(right).tone(tone).detail(detail).runs(format!("/worker {}", w.worker_id))
        })
        .collect();
    Picker {
        title: "agents".into(),
        right: format!("{} open · {running} running", open.len()),
        about: Some("This conversation's workers.".into()),
        choices,
        empty: "No workers in this conversation yet: a planner starts them when /orchestrate is on.".into(),
        enter: "open".into(),
        esc: "close".into(),
        printed_keys: vec![("/worker <id>".into(), "watch one".into())],
        ..Picker::default()
    }
}

/// `/orchestration`: a sheet whose top rule says whether it is on, then the team strip.
pub fn orchestration_text(on: bool, stored: &[StoredWorker], now_ms: u64, width: usize, style: Style) -> String {
    let top = menu_top("orchestration", if on { "on" } else { "off" }, clamp_width(width), &Look::new(style));
    let diagram = flow_diagram("chosen per turn (Opus or Fable class)", &infos(stored, now_ms), width, style);
    format!("{top}\n{diagram}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(id: &str, running: bool) -> StoredWorker {
        StoredWorker { id: id.into(), provider: "codex".into(), model: "gpt-x".into(), running, created_ms: 1_000, merged: vec![] }
    }

    #[test]
    fn records_become_running_or_done_workers_with_elapsed_time() {
        let w = infos(&[rec("a", true), rec("b", false)], 61_000);
        assert_eq!(w[0].state, WorkerState::Running);
        assert_eq!(w[1].state, WorkerState::Done);
        assert_eq!(w[0].elapsed_ms, 60_000);
    }

    #[test]
    fn agents_text_lists_records_or_explains_the_empty_case() {
        let t = agents_text(&[rec("a", true), rec("b", false)], 5_000, 100, Style::off());
        assert!(t.contains("running") && t.contains("codex gpt-x"), "{t}");
        assert!(agents_text(&[], 0, 100, Style::off()).contains("No workers yet"));
    }

    fn open(id: &str, state: Live, part: &str) -> OpenWorker {
        OpenWorker {
            worker_id: id.into(),
            repo: "/repo".into(),
            provider: "codex".into(),
            model: "gpt-6".into(),
            created_ms: 1_000,
            running: state.live(),
            grilling: false,
            shown: 0,
            merged: 0,
            tools: 2,
            activity: Some("Bash cargo test".into()),
            part: kael_orchestration::domain::worker_part::Part { title: part.into(), attempt: 1, took_over: None, asked: Vec::new() },
            state,
            last_step_ms: None,
        }
    }

    #[test]
    fn the_agents_picker_lists_this_conversations_workers_and_enter_opens_one() {
        let workers = [open("w1-1", Live::Done, "docs"), open("w1-2", Live::Running, "tests"), open("w1-3", Live::Running, ""), open("w1-4", Live::Stopped, "")];
        let p = agents_picker(&workers, &[], 61_000);
        assert_eq!(p.right, "4 open · 2 running");
        let names: Vec<&str> = p.choices.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["w1", "w2", "w3", "w4"], "short ids, as the side panel and /worker name them");
        assert!(p.choices[2].current, "the cursor starts on the newest running one");
        assert_eq!(p.choices[1].about, "codex gpt-6 · tests");
        assert_eq!(p.choices[1].right, "running 1m00s");
        assert_eq!(p.choices[0].right, "done, waiting for review");
        assert_eq!(p.choices[3].tone, Tone::Off);
        assert_eq!(p.choices[1].action(crate::render::picker::PickKey::Enter), Some(&crate::render::picker::PickAction::Run("/worker w1-2".into())));
        assert!(p.choices[1].detail.iter().any(|d| d.contains("latest: Bash cargo test")) && p.choices[1].detail.iter().any(|d| d.contains("message it")));
        assert!(!p.choices[0].detail.iter().any(|d| d.contains("latest")), "a finished one shows no latest step");

        let asking = agents_picker(&workers, &["w1-2".to_string()], 61_000);
        assert!(asking.choices[1].current && !asking.choices[2].current, "one that asks the person comes first");
        assert_eq!((asking.choices[1].right.as_str(), asking.choices[1].tone), ("asks you", Tone::Decide));

        let clash = agents_picker(&[open("wa_1-1", Live::Done, ""), open("wb_2-1", Live::Running, ""), open("wb_2-2", Live::Running, "")], &[], 61_000);
        let names: Vec<&str> = clash.choices.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["wa_1-1", "wb_2-1", "w2"], "two named w1 by different servers go by their whole ids");

        let none = agents_picker(&[], &[], 0);
        assert!(none.choices.is_empty() && none.empty.contains("No workers in this conversation"));
    }

    #[test]
    fn orchestration_text_shows_state_and_diagram() {
        let t = orchestration_text(true, &[rec("a", false)], 5_000, 100, Style::off());
        let top = t.lines().next().unwrap_or_default();
        assert!(top.starts_with("━━ ORCHESTRATION ─") && top.ends_with(" on"), "{t}");
        assert!(t.contains("● planner chosen per turn") && t.contains("merge → review → report"), "{t}");
        assert!(orchestration_text(false, &[], 0, 80, Style::off()).lines().next().unwrap_or_default().ends_with(" off"));
    }
}
