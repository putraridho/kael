use super::*;
use crate::views::agent_view::{Layout, Row};
use kael_orchestration::domain::worker_pilot::{PilotMessage, PilotQuestion};

fn wk(id: &str, running: bool, asks: bool) -> WorkerChip {
    WorkerChip { id: id.into(), provider: "codex".into(), model: "gpt".into(), running, asks: asks.then(|| crate::app::screen_state::Asked { tool: "Bash".into(), detail: "rm -rf target".into(), answers_in_ms: None }), ..Default::default() }
}

fn open(a: &mut App) {
    a.fullscreen = true;
    a.workers = vec![wk("w7-1", true, true), wk("w7-2", true, false), wk("w7-3", false, false)];
    typed(a, "/agentview");
    a.on_key(key(KeyCode::Enter), Instant::now());
}

fn press(a: &mut App, code: KeyCode) -> Vec<Action> {
    a.on_key(key(code), Instant::now())
}

fn alt_key(c: char) -> KeyEvent {
    with(KeyCode::Char(c), KeyModifiers::ALT)
}

#[test]
fn slash_agentview_opens_the_list_on_the_first_row_and_needs_the_full_screen() {
    let mut a = app();
    a.workers = vec![wk("w7-1", true, true)];
    typed(&mut a, "/agentview");
    let out = a.on_key(key(KeyCode::Enter), Instant::now());
    assert!(a.agent_view.is_none(), "outside the full screen it is left to the session: {out:?}");
    open(&mut a);
    let view = a.agent_view.as_ref().expect("open");
    assert_eq!(view.layout, Layout::List);
    assert_eq!(view.selected.as_deref(), Some("w7-1"), "the one that needs you comes first");
}

#[test]
fn arrows_move_between_rows_and_enter_opens_the_worker_beside_the_list() {
    let mut a = app();
    open(&mut a);
    press(&mut a, KeyCode::Down);
    assert_eq!(a.agent_view.as_ref().unwrap().selected.as_deref(), Some("w7-2"));
    press(&mut a, KeyCode::Enter);
    assert_eq!(a.worker_view.as_ref().map(|v| v.id.as_str()), Some("w7-2"));
    assert_eq!(a.agent_view.as_ref().unwrap().layout, Layout::SplitChat);
    press(&mut a, KeyCode::Esc);
    assert!(a.worker_view.is_none(), "the first Esc leaves the worker");
    press(&mut a, KeyCode::Esc);
    assert_eq!(a.agent_view.as_ref().unwrap().layout, Layout::SplitList, "the second gives the list its keys back");
    press(&mut a, KeyCode::Esc);
    assert!(a.agent_view.is_none(), "and the third closes Agent View");
}

#[test]
fn alt_brackets_walk_the_layouts() {
    let mut a = app();
    open(&mut a);
    a.on_key(alt_key(']'), Instant::now());
    assert_eq!(a.agent_view.as_ref().unwrap().layout, Layout::SplitList);
    a.on_key(alt_key(']'), Instant::now());
    assert_eq!(a.agent_view.as_ref().unwrap().layout, Layout::SplitChat);
    a.on_key(alt_key('['), Instant::now());
    assert_eq!(a.agent_view.as_ref().unwrap().layout, Layout::SplitList);
}

#[test]
fn one_and_two_answer_the_selected_workers_question_once() {
    let mut a = app();
    open(&mut a);
    assert!(press(&mut a, KeyCode::Char('1')).is_empty(), "nothing has been read for it yet");
    assert!(a.notice.as_ref().is_some_and(|(n, _)| n.contains("nothing waits")), "{:?}", a.notice);
    a.agent_questions.insert("w7-1".into(), PilotQuestion { number: 4, tool: "Bash".into(), detail: "rm -rf target".into() });
    let out = press(&mut a, KeyCode::Char('2'));
    assert!(matches!(out.as_slice(), [Action::Pilot { worker, message: PilotMessage::Answer { question: 4, allow: false } }] if worker == "w7-1"), "{out:?}");
    assert_eq!(a.agent_answered.get("w7-1"), Some(&4), "the same question is not offered again");
    assert!(press(&mut a, KeyCode::Char('1')).is_empty(), "and cannot be answered twice");
}

#[test]
fn slash_searches_live_and_enter_keeps_the_filter_and_esc_clears_it() {
    let mut a = app();
    open(&mut a);
    press(&mut a, KeyCode::Char('/'));
    typed(&mut a, "s:needs");
    let rows = a.agent_rows();
    let shown = a.agent_view.as_ref().unwrap().lines(&rows).len();
    assert_eq!(shown, 2, "one header and one row while typing");
    press(&mut a, KeyCode::Enter);
    let view = a.agent_view.as_ref().unwrap();
    assert!(view.search.is_none() && !view.filter.is_empty());
    press(&mut a, KeyCode::Esc);
    assert!(a.agent_view.as_ref().is_some_and(|v| v.filter.is_empty()), "Esc drops the filter before it closes the view");
}

#[test]
fn space_previews_and_left_folds_the_group_and_text_in_the_box_is_not_taken() {
    let mut a = app();
    open(&mut a);
    press(&mut a, KeyCode::Char(' '));
    assert!(a.agent_view.as_ref().unwrap().preview);
    press(&mut a, KeyCode::Left);
    assert!(!a.agent_view.as_ref().unwrap().collapsed.is_empty());
    a.editor.set("hello");
    press(&mut a, KeyCode::Char('j'));
    assert_eq!(a.editor.text(), "helloj", "with text in the box, letters are typing");
}

#[test]
fn a_saved_row_resumes_by_its_title_and_the_footer_counts_who_needs_you() {
    let mut a = app();
    open(&mut a);
    assert_eq!(a.agents_needing_you(), 1);
    a.agent_saved = Some(vec![Row::saved("/s/a.json", "fix flaky test", 1000, false, "api", 3)]);
    for _ in 0..4 {
        press(&mut a, KeyCode::Down);
    }
    let out = press(&mut a, KeyCode::Enter);
    assert_eq!(submitted(&out), Some("/resume fix flaky test"), "{out:?}");
    assert!(a.agent_view.is_none());
}
