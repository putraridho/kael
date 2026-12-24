use super::*;
use std::path::Path;

mod agent_view;
mod asking;
mod desk;
mod dialogs;
mod elicitation;
mod ghost;
mod keys;
mod menu;
mod motion;
mod mouse;
mod picker;
pub(crate) mod plan_panel;
mod sheet;
mod view;
mod while_working;

pub(super) fn app() -> App {
    let mut a = App::new(Path::new("/nonexistent").into(), History::from_entries(&["older message"]), Mode::Edit, "auto".into(), Vec::new());
    a.ctx = CompleteCtx { ready_providers: vec!["claude".into()], ..CompleteCtx::default() };
    a
}

pub(super) fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

pub(super) fn with(code: KeyCode, m: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, m)
}

pub(super) fn typed(a: &mut App, text: &str) -> Vec<Action> {
    let mut out = Vec::new();
    for c in text.chars() {
        out.extend(a.on_key(key(KeyCode::Char(c)), Instant::now()));
    }
    out
}

pub(super) fn submitted(actions: &[Action]) -> Option<&str> {
    actions.iter().find_map(|a| match a {
        Action::Submit(t) => Some(t.as_str()),
        _ => None,
    })
}

#[test]
fn only_running_workers_tick_slowly_and_a_turn_or_a_blink_at_the_frame_rate() {
    let mut a = app();
    let now = Instant::now();
    assert!(!a.needs_ticks() && !a.animating(now));
    let wk = |id: &str, running: bool| WorkerChip { id: id.into(), provider: "codex".into(), model: String::new(), running, age_ms: 0, tools: 0, activity: None, ..Default::default() };
    a.set_workers(vec![wk("w1", true)], now);
    assert!(a.needs_ticks() && !a.animating(now), "a worker's clock changes once a second");
    a.set_workers(vec![wk("w1", true), wk("w2", false)], now);
    assert!(a.animating(now), "w2 just became ready: its mark blinks");
    assert!(!a.animating(now + std::time::Duration::from_secs(1)));
    a.on_front(FrontMsg::TurnStarted);
    assert!(a.animating(now + std::time::Duration::from_secs(1)));
}
