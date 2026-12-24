//! Kael's own questions about grilling: when their card is up, and what each answer is.

use super::*;
use crate::app::screen_state::desk::{DeskAnswer, GrillChoice};
use kael_orchestration::domain::grilling::{GrillMode, Stuck, StuckAnswer};
use kael_orchestration::domain::open_tasks::OpenTasks;
use kael_orchestration::domain::worker::Owner;
use kael_turn::domain::team_choice::GrillQuestion;

fn question(key: &str) -> GrillQuestion {
    GrillQuestion { conversation: "c".into(), key: key.into(), parts: vec!["login".into(), "payments".into()] }
}

fn stuck() -> Stuck {
    Stuck { worker_id: "wab-1".into(), builder: "w1".into(), part: "login".into(), reviewer: "w2".into(), rounds: 3, wrong: vec!["src/a.rs:4 - an empty list panics".into()] }
}

fn tasks(running: usize) -> OpenTasks {
    OpenTasks { running, ended: 0, planner: String::new(), asked: Vec::new(), grill: GrillMode::Off, noted_ms: 1, server: Owner { pid: 1, start: None }, cut_off: false }
}

/// A turn runs in conversation `c`, and a worker of it has risky work.
fn asked() -> (App, Instant) {
    let mut a = app();
    a.conversation = Some("c".into());
    a.desk.of = a.conversation.clone();
    a.on_front(FrontMsg::TurnStarted);
    a.desk.grills = vec![question("g1")];
    a.drop_withdrawn_cards();
    (a, Instant::now() + CARD_GRACE)
}

fn drawn(a: &App) -> String {
    let (frame, _) = crate::views::frontend_view::render_full(a, 100, 40, Instant::now(), crate::render::Style::off());
    frame.rows.join("\n")
}

fn answer(actions: Vec<Action>) -> DeskAnswer {
    match actions.into_iter().next() {
        Some(Action::Desk(answer)) => answer,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_card_asks_in_plain_words_with_three_choices() {
    let (a, _) = asked();
    let text = drawn(&a);
    for part in ["This job looks risky: login, payments.", "Should another worker grill the code before it merges?", "Only the merge waits", "1 Grill it this time", "2 Always grill risky work", "3 Skip it", "[1-3 ↑↓] move", "[a-z] write a message"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!text.contains("plans are nearly used up"));
    let mut a = app();
    a.conversation = Some("c".into());
    a.desk.of = a.conversation.clone();
    a.on_front(FrontMsg::TurnStarted);
    a.desk.grills = vec![question("g1-low")];
    a.drop_withdrawn_cards();
    assert!(drawn(&a).contains("Your plans are nearly used up, and grilling uses more of them."));
}

#[test]
fn each_choice_is_its_answer_and_the_card_goes() {
    for (moves, choice) in [(Some(KeyCode::Char('1')), GrillChoice::Once), (None, GrillChoice::Once), (Some(KeyCode::Char('2')), GrillChoice::Always), (Some(KeyCode::Down), GrillChoice::Always), (Some(KeyCode::Char('3')), GrillChoice::Skip)] {
        let (mut a, now) = asked();
        if let Some(code) = moves {
            assert!(a.on_key(key(code), now).is_empty() && a.desk_card().is_some(), "only Enter answers: {code:?}");
        }
        assert_eq!(answer(a.on_key(key(KeyCode::Enter), now)), DeskAnswer::Grill(question("g1"), choice), "{moves:?}");
        assert!(a.desk_card().is_none() && a.grill_keys().is_empty());
    }
}

#[test]
fn what_is_typed_is_a_message_and_answers_nothing() {
    for text in ["hey can you also list 2 files", "2 more things, please", "22", "1 2 3", "x"] {
        let (mut a, now) = asked();
        for c in text.chars() {
            assert!(a.on_key(key(KeyCode::Char(c)), now).is_empty(), "{text:?} at {c:?}");
        }
        assert_eq!(a.editor.text(), text, "every letter is the message's");
        assert!(a.desk_card().is_none() && a.desk_waits() && a.grill_keys() == ["g1"], "and the question waits: {text:?}");
        a.editor.set("");
        a.drop_withdrawn_cards();
        assert!(a.desk_card().is_some(), "until the box is free again");
        a.on_key(key(KeyCode::Enter), Instant::now());
        assert!(a.desk_card().is_some(), "where the Enter that sent the message is no answer");
    }
}

#[test]
fn a_key_typed_as_the_card_comes_answers_nothing() {
    let (mut a, _) = asked();
    assert!(a.on_key(key(KeyCode::Enter), Instant::now()).is_empty());
    assert!(a.desk_card().is_some());
}

#[test]
fn the_question_outlives_its_turn_and_holds_up_no_turn() {
    let (mut a, _) = asked();
    a.open_tasks = Some(tasks(1));
    a.on_front(FrontMsg::TurnEnded);
    a.drop_withdrawn_cards();
    assert!(a.desk_card().is_some(), "the workers wait for it");
    assert!(a.waiting_since().is_some(), "so nothing is collected meanwhile");
    assert!(a.turn_waits_since().is_none(), "though the planner waits for nobody");
    a.desk.grills.clear();
    a.drop_withdrawn_cards();
    assert!(a.desk_card().is_none(), "nobody waits for it any more");
}

#[test]
fn a_message_being_written_is_not_taken_over() {
    let mut a = app();
    a.conversation = Some("c".into());
    a.desk.of = a.conversation.clone();
    a.on_front(FrontMsg::TurnStarted);
    a.editor.set("and also ");
    a.desk.grills = vec![question("g1")];
    a.drop_withdrawn_cards();
    let now = Instant::now() + CARD_GRACE;
    assert!(a.desk_card().is_none() && a.desk_waits());
    assert!(drawn(&a).contains("Kael has a question: send or clear your message to see it"));
    a.on_key(key(KeyCode::Char('1')), now);
    assert_eq!(a.editor.text(), "and also 1", "the keys are the message's");
    a.on_key(key(KeyCode::Enter), now);
    a.drop_withdrawn_cards();
    assert!(a.desk_card().is_some(), "it comes once the box is free");
}

#[test]
fn it_gives_way_to_the_turns_own_cards_and_a_command_can_be_typed_over_it() {
    let (mut a, _) = asked();
    let (reply, _rx) = std::sync::mpsc::channel();
    a.on_front(FrontMsg::Confirm { question: "Undo?".into(), reply });
    assert!(a.desk_card().is_none());
    a.on_key(key(KeyCode::Char('n')), Instant::now() + CARD_GRACE);
    a.drop_withdrawn_cards();
    assert!(a.desk_card().is_some());
    let now = Instant::now() + CARD_GRACE;
    a.on_key(key(KeyCode::Char('/')), now);
    assert_eq!(a.editor.text(), "/");
    assert!(!drawn(&a).contains("Skip it"), "the box is back for the command");
    a.on_key(key(KeyCode::Esc), now);
    assert!(a.editor.is_empty() && drawn(&a).contains("Skip it"), "and Esc drops the command, not the question");
}

#[test]
fn esc_and_ctrl_c_stop_what_runs_and_answer_nothing() {
    for stop in [with(KeyCode::Char('c'), KeyModifiers::CONTROL), key(KeyCode::Esc)] {
        let (mut a, now) = asked();
        let actions = a.on_key(stop, now);
        assert!(matches!(actions.as_slice(), [Action::Stop]), "{actions:?}");
        assert!(a.desk_card().is_some(), "the question waits");
    }
    let (mut a, now) = asked();
    a.on_front(FrontMsg::TurnEnded);
    a.workers = vec![WorkerChip { id: "w1".into(), running: true, ..Default::default() }];
    a.drop_withdrawn_cards();
    assert!(a.on_key(key(KeyCode::Esc), now).is_empty() && drawn(&a).contains("esc again stops the worker"), "{}", drawn(&a));
    assert!(matches!(a.on_key(key(KeyCode::Esc), now).as_slice(), [Action::StopWorkers]));
}

#[test]
fn a_number_typed_before_a_paste_is_part_of_the_message() {
    let (mut a, now) = asked();
    a.on_key(key(KeyCode::Char('2')), now);
    a.on_paste(" more files");
    assert_eq!(a.editor.text(), "2 more files");
}

#[test]
fn a_worker_that_joins_is_named_without_moving_the_choice() {
    let (mut a, now) = asked();
    a.on_key(key(KeyCode::Char('3')), now);
    a.desk.grills = vec![GrillQuestion { parts: vec!["login".into(), "payments".into(), "docs".into(), "tests".into()], ..question("g1") }];
    a.drop_withdrawn_cards();
    assert!(drawn(&a).contains("This job looks risky: login, payments, docs and 1 more."), "{}", drawn(&a));
    let answer = answer(a.on_key(key(KeyCode::Enter), now));
    assert!(matches!(answer, DeskAnswer::Grill(_, GrillChoice::Skip)), "{answer:?}");
}

#[test]
fn work_two_workers_do_not_agree_on_is_put_to_the_person_with_what_is_wrong() {
    let mut a = app();
    a.conversation = Some("c".into());
    a.desk.of = a.conversation.clone();
    a.open_tasks = Some(tasks(1));
    a.desk.stuck = vec![stuck()];
    a.drop_withdrawn_cards();
    let text = drawn(&a);
    for part in ["w2 grilled w1's work (login) 3 times and says this is still wrong:", "- src/a.rs:4 - an empty list panics", "1 Keep fixing", "2 Merge it anyway", "3 Drop it"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    let now = Instant::now() + CARD_GRACE;
    for (number, picked) in [('1', StuckAnswer::KeepFixing), ('2', StuckAnswer::MergeAnyway), ('3', StuckAnswer::Drop)] {
        a.desk.stuck = vec![stuck()];
        a.drop_withdrawn_cards();
        a.on_key(key(KeyCode::Char(number)), now + CARD_GRACE);
        assert_eq!(answer(a.on_key(key(KeyCode::Enter), now + CARD_GRACE)), DeskAnswer::Stuck(stuck(), picked), "{number}");
    }
}

#[test]
fn a_long_list_of_problems_leaves_room_for_the_choices() {
    let mut a = app();
    a.conversation = Some("c".into());
    a.desk.of = a.conversation.clone();
    a.desk.stuck = vec![Stuck { wrong: (0..9).map(|n| format!("problem {n} {}", "goes on and on ".repeat(40))).collect(), ..stuck() }];
    a.drop_withdrawn_cards();
    let text = drawn(&a);
    assert!(text.contains("3 Drop it") && text.contains("2 Merge it anyway"), "{text}");
}

#[test]
fn a_message_that_starts_with_a_number_leaves_no_choice_marked() {
    let (mut a, now) = asked();
    for c in "3 more things".chars() {
        a.on_key(key(KeyCode::Char(c)), now);
        a.drop_withdrawn_cards();
    }
    assert_eq!(a.editor.take(), "3 more things");
    a.drop_withdrawn_cards();
    assert_eq!(a.desk_card().unwrap().cursor, 0);
}

#[test]
fn a_small_window_says_that_problems_are_cut_and_how_many_there_are() {
    let mut a = app();
    a.conversation = Some("c".into());
    a.desk.of = a.conversation.clone();
    a.desk.stuck = vec![Stuck { wrong: (0..5).map(|n| format!("src/file{n}.rs:4 - problem {n} loses rows")).collect(), ..stuck() }];
    a.drop_withdrawn_cards();
    for (cols, rows) in [(60, 20), (60, 14), (40, 12)] {
        let (frame, _) = crate::views::frontend_view::render_full(&a, cols, rows, Instant::now(), crate::render::Style::off());
        let text = frame.rows.join("\n");
        assert!((text.contains(" … +") || text.contains("… and 1 more, in /worker w1")) && text.contains("All 5 problems stay") && text.contains("3 Drop it"), "{cols}x{rows}:\n{text}");
    }
}

/// Whether the card stays away while the person is where `enter` brings them, takes none of
/// `keys` there, and is back, with its grace, once they left with Esc.
fn stays_away(enter: impl Fn(&mut App), keys: &[KeyCode]) -> App {
    let (mut a, now) = asked();
    a.working = None;
    a.desk.stuck = vec![stuck()];
    enter(&mut a);
    a.drop_withdrawn_cards();
    assert!(a.desk_card().is_none() && a.desk_waits());
    assert!(drawn(&a).contains("Kael has a question: leave this list to see it"), "{}", drawn(&a));
    for code in keys {
        let done = a.on_key(key(*code), now);
        assert!(!done.iter().any(|act| matches!(act, Action::Desk(_))), "{code:?}: {done:?}");
        a.drop_withdrawn_cards();
    }
    assert_eq!((a.desk.stuck.len(), a.desk.grills.len(), a.editor.text()), (1, 1, ""));
    a
}

#[test]
fn the_card_leaves_the_keys_to_the_plan_while_the_person_is_in_it() {
    let into_the_plan = |a: &mut App| {
        a.plan_panel.store = Some(std::sync::Arc::new(super::plan_panel::Nowhere));
        a.on_front(FrontMsg::PlanBegins(Box::new(super::plan_panel::plan_of(&["one", "two"]))));
        a.on_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL), Instant::now());
    };
    let mut typed = vec![KeyCode::Char('a')];
    typed.extend("handle 3 cases".chars().map(KeyCode::Char));
    let mut a = stays_away(into_the_plan, &typed);
    assert!(drawn(&a).contains("handle 3 cases"), "every key reached the step: {}", drawn(&a));
    let now = Instant::now() + CARD_GRACE;
    a.on_key(key(KeyCode::Esc), now);
    a.on_key(key(KeyCode::Esc), now);
    assert!(a.on_key(key(KeyCode::Enter), now).is_empty(), "an Enter meant for the plan answers nothing");
    a.drop_withdrawn_cards();
    assert!(a.desk_card().is_some(), "out of the plan, it is asked");
    stays_away(into_the_plan, &[KeyCode::Down, KeyCode::Char(' '), KeyCode::Enter]);
}

#[test]
fn the_card_leaves_the_keys_to_the_list_of_workers_and_of_agents() {
    let workers = |a: &mut App| {
        a.workers = vec![WorkerChip { id: "wab-1".into(), running: true, ..Default::default() }, WorkerChip { id: "wab-2".into(), running: true, ..Default::default() }];
        a.team_focus = Some("wab-2".into());
    };
    let a = stays_away(workers, &[KeyCode::Up]);
    assert_eq!(a.team_selected(), Some("wab-1"));
    let a = stays_away(workers, &[KeyCode::Enter]);
    assert!(a.worker_view.is_some(), "Enter opens the worker");
    let agents = |a: &mut App| {
        a.fullscreen = true;
        a.agent_view_command("/agentview");
        a.on_key(key(KeyCode::Char('/')), Instant::now());
    };
    let a = stays_away(agents, &"log 3".chars().map(KeyCode::Char).collect::<Vec<_>>());
    assert_eq!(a.agent_view.unwrap().search.as_deref(), Some("log 3"));
}

#[test]
fn the_mode_stays_in_view_while_the_card_waits() {
    let (mut a, now) = asked();
    assert!(drawn(&a).contains("EDIT   [1-3"), "{}", drawn(&a));
    a.on_key(key(KeyCode::BackTab), now);
    let mode = a.mode.name().to_uppercase();
    assert!(mode != "EDIT" && drawn(&a).contains(&format!("{mode}   [1-3")), "{}", drawn(&a));
    a.on_key(key(KeyCode::Char('h')), now);
    assert!(drawn(&a).contains("Kael has a question") && drawn(&a).lines().last().unwrap().contains(&mode), "{}", drawn(&a));
}

#[test]
fn always_answers_every_question_that_waits() {
    let (mut a, now) = asked();
    a.desk.grills.push(question("g2"));
    a.on_key(key(KeyCode::Char('2')), now);
    assert!(matches!(answer(a.on_key(key(KeyCode::Enter), now)), DeskAnswer::Grill(_, GrillChoice::Always)));
    a.drop_withdrawn_cards();
    assert!(a.desk_card().is_none() && a.desk.always);
}

#[test]
fn a_question_of_a_conversation_that_was_left_is_not_asked_here() {
    let (mut a, _) = asked();
    a.desk.stuck = vec![stuck()];
    for left in [Some("other".to_string()), None] {
        a.conversation = left;
        a.drop_withdrawn_cards();
        assert!(a.desk_card().is_none() && !a.desk_waits() && a.grill_keys().is_empty(), "{:?}", a.conversation);
    }
    a.conversation = Some("c".into());
    a.drop_withdrawn_cards();
    assert!(a.desk_card().is_some(), "back in it, it is asked again");
}
