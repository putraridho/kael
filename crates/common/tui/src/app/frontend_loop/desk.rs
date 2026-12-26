//! Kael's side of the workers' desk ([`GrillDesk`]): it says the person is there to be asked,
//! brings what waits for them and what grillings came to, and leaves their answers.

use std::path::Path;

use kael_approval::domain::mode::Mode;
use kael_orchestration::application::ports::GrillDesk;
use kael_orchestration::domain::grilling::StuckAnswer;
use kael_orchestration::infrastructure::grill_desk_file::DeskFiles;
use kael_turn::domain::team_choice::{GrillQuestion, Grilling, GRILLED_WITHOUT_ASKING};

use crate::app::screen_state::desk::{DeskAnswer, GrillChoice};
use crate::app::screen_state::App;

const ALWAYS: &str = "/settings grilling always";
/// What an answer to a question that is gone gets.
const NOT_WAITING: &str = "That work no longer waits for your answer, so nothing changed.";

/// Read the desk of the conversation on screen again. Called with the workers just read. In auto
/// mode the person is not asked: a card that is open goes, and as nobody says any more that they are
/// there, the workers go on without their answer.
pub(super) fn read(app: &mut App, state_dir: Option<&Path>) {
    let Some((state, conversation)) = state_dir.zip(app.conversation.clone()) else { return };
    let desk = DeskFiles::new(state);
    app.desk.of = Some(conversation.clone());
    let mut grills: Vec<GrillQuestion> = Vec::new();
    let unanswered = desk.unanswered(&conversation);
    let always = app.desk.always && !unanswered.is_empty() && crate::app::preferences::load_grilling(state) == Some(Grilling::Always);
    let mut settled: Vec<&str> = Vec::new();
    for (worker, key) in &unanswered {
        let Some(chip) = app.workers.iter().find(|w| w.running && w.id == *worker) else { continue };
        if always {
            if !settled.contains(&key.as_str()) {
                desk.decide(&conversation, key, true);
                app.desk.news.push(GRILLED_WITHOUT_ASKING.into());
                settled.push(key);
            }
            continue;
        }
        let at = grills.iter().position(|q| q.key == *key).unwrap_or(grills.len());
        if at == grills.len() {
            grills.push(GrillQuestion { conversation: conversation.clone(), key: key.clone(), parts: Vec::new() });
        }
        let part = crate::render::clean(chip.part.title.trim()).into_owned();
        if !part.is_empty() && !grills[at].parts.contains(&part) {
            grills[at].parts.push(part);
        }
    }
    let auto = app.mode == Mode::Auto;
    if auto {
        grills.clear();
    }
    app.desk.grills = grills;
    let asked = app.grill_keys();
    if !auto && (!asked.is_empty() || app.open_tasks.is_some() || app.working.is_some() || app.workers.iter().any(|w| w.running)) {
        desk.attend(&conversation, &asked);
    }
    app.desk.stuck = desk.waiting(&conversation).into_iter().filter(|s| !auto && app.workers.iter().any(|w| w.running && w.id == s.worker_id)).collect();
    app.desk.news.extend(desk.take_news(&conversation).iter().map(|news| crate::render::clean(news).into_owned()));
}

/// Leave the person's answer: what they read for it, and the command that keeps an "always".
/// Work that stopped waiting while they read the card is not said to do as they answered.
pub(super) fn leave(answer: &DeskAnswer, state_dir: Option<&Path>, conversation: Option<&str>) -> (String, Option<String>) {
    let Some((state, conversation)) = state_dir.zip(conversation) else { return (NOT_WAITING.into(), None) };
    let desk = DeskFiles::new(state);
    let waits = match answer {
        DeskAnswer::Grill(q, _) => q.conversation == conversation && desk.unanswered(conversation).iter().any(|(_, key)| *key == q.key),
        DeskAnswer::Stuck(s, _) => desk.waiting(conversation).contains(s),
    };
    if !waits {
        let keep = matches!(answer, DeskAnswer::Grill(_, GrillChoice::Always)).then(|| ALWAYS.to_string());
        return (NOT_WAITING.into(), keep);
    }
    match answer {
        DeskAnswer::Grill(q, choice) => {
            desk.decide(&q.conversation, &q.key, *choice != GrillChoice::Skip);
            if *choice == GrillChoice::Always {
                desk.unanswered(conversation).iter().for_each(|(_, key)| desk.decide(conversation, key, true));
            }
            match choice {
                GrillChoice::Once => ("Another worker grills this work before it merges.".into(), None),
                GrillChoice::Always => ("Another worker grills this work before it merges.".into(), Some(ALWAYS.into())),
                GrillChoice::Skip => ("Not grilled: this work merges the usual way.".into(), None),
            }
        }
        DeskAnswer::Stuck(s, answer) => {
            desk.answer(conversation, &s.worker_id, *answer);
            let whose = &s.builder;
            let said = match answer {
                StuckAnswer::MergeAnyway => format!("{whose}'s work merges as it is."),
                StuckAnswer::KeepFixing => format!("{whose} and {} go on fixing it.", s.reviewer),
                StuckAnswer::Drop => format!("{whose}'s work is dropped. Nothing of it was merged."),
                StuckAnswer::AskPlanner => format!("Kael looks at {whose}'s work itself and decides."),
            };
            (said, None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_orchestration::domain::grilling::{GrillMode, Stuck};
    use kael_orchestration::domain::open_tasks::OpenTasks;
    use kael_orchestration::domain::worker::Owner;

    fn at(name: &str) -> (App, std::path::PathBuf) {
        let state = std::env::temp_dir().join(format!("kael-desk-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir_all(&state).unwrap();
        let mut app = crate::app::screen_state::tests_support::app_for_view();
        app.conversation = Some("c".into());
        (app, state)
    }

    fn open() -> OpenTasks {
        OpenTasks { running: 1, ended: 0, planner: String::new(), asked: Vec::new(), grill: GrillMode::Off, noted_ms: 1, server: Owner { pid: 1, start: None }, cut_off: false }
    }

    fn question() -> GrillQuestion {
        GrillQuestion { conversation: "c".into(), key: "g1".into(), parts: Vec::new() }
    }

    fn worker(id: &str, running: bool) -> crate::app::screen_state::WorkerChip {
        crate::app::screen_state::WorkerChip { id: id.into(), running, ..Default::default() }
    }

    #[test]
    fn the_workers_hear_that_the_person_is_asked_and_what_they_say() {
        let (mut app, state) = at("ask");
        let desk = DeskFiles::new(&state);
        app.open_tasks = Some(open());
        read(&mut app, Some(&state));
        assert!(app.desk.grills.is_empty(), "no worker is at work on it yet");
        app.workers = vec![worker("w1", true), worker("w2", true)];
        desk.ask("c", "w1", "g1");
        desk.ask("c", "w2", "g1");
        read(&mut app, Some(&state));
        assert_eq!(app.desk.grills, [question()], "one question, however many workers wait for it");
        assert!(desk.asking("c", "g1"));
        for (key, choice, grill, command) in [("g1", GrillChoice::Skip, false, None), ("g2", GrillChoice::Once, true, None), ("g3", GrillChoice::Always, true, Some("/settings grilling always"))] {
            let answer = DeskAnswer::Grill(GrillQuestion { key: key.into(), ..question() }, choice);
            desk.ask("c", "w3", key);
            let (_, kept) = leave(&answer, Some(&state), Some("c"));
            assert_eq!((desk.decision("c", key), kept.as_deref()), (Some(grill), command), "{choice:?}");
            assert_eq!(leave(&answer, Some(&state), Some("c")).0, NOT_WAITING, "it is settled");
        }
        read(&mut app, Some(&state));
        assert!(app.desk.grills.is_empty(), "answered, so no other model that takes the message up has it asked again");
        assert!(desk.attended("c") && !desk.asking("c", "g1"), "still there, asking nothing");
        std::fs::remove_dir_all(&state).ok();
    }

    #[test]
    fn in_auto_mode_nothing_is_asked_and_the_workers_are_not_kept_waiting() {
        let (mut app, state) = at("auto");
        let desk = DeskFiles::new(&state);
        let stuck = Stuck { worker_id: "w2".into(), builder: "w2".into(), part: String::new(), reviewer: "w3".into(), rounds: 3, wrong: vec!["it panics".into()] };
        app.workers = vec![worker("w1", true), worker("w2", true)];
        desk.ask("c", "w1", "g1");
        desk.put("c", &stuck);
        let at_first = std::time::Instant::now();
        read(&mut app, Some(&state));
        app.lay_out_desk(at_first);
        assert!(app.desk_card().is_some() && desk.asking("c", "g1"));
        app.mode = Mode::Auto;
        std::fs::remove_dir_all(state.join("workers/desk")).unwrap();
        desk.ask("c", "w1", "g1");
        desk.put("c", &stuck);
        desk.tell("c", "news");
        read(&mut app, Some(&state));
        app.lay_out_desk(at_first);
        assert!(app.desk_card().is_none() && app.desk.grills.is_empty() && app.desk.stuck.is_empty(), "the open card goes");
        assert!(!desk.attended("c"), "nobody says the person is there to be asked");
        assert_eq!(app.desk.news, ["news"]);
        app.mode = Mode::Edit;
        read(&mut app, Some(&state));
        assert_eq!((app.desk.grills.len(), app.desk.stuck.len()), (1, 1), "what still waits is asked again out of auto mode");
        std::fs::remove_dir_all(&state).ok();
    }

    #[test]
    fn always_answers_the_other_questions_and_those_that_come_up_later() {
        let (mut app, state) = at("always");
        let desk = DeskFiles::new(&state);
        app.workers = vec![worker("w1", true), worker("w2", true), worker("w3", true)];
        desk.ask("c", "w1", "g1");
        desk.ask("c", "w2", "g2");
        leave(&DeskAnswer::Grill(question(), GrillChoice::Always), Some(&state), Some("c"));
        assert_eq!((desk.decision("c", "g1"), desk.decision("c", "g2")), (Some(true), Some(true)));
        app.desk.always = true;
        crate::app::preferences::save_grilling(&state, Grilling::Always).unwrap();
        desk.ask("c", "w3", "g3");
        read(&mut app, Some(&state));
        assert_eq!((app.desk.grills.len(), desk.decision("c", "g3")), (0, Some(true)));
        assert_eq!(app.desk.news, [GRILLED_WITHOUT_ASKING]);
        crate::app::preferences::save_grilling(&state, Grilling::Ask).unwrap();
        desk.ask("c", "w3", "g4");
        read(&mut app, Some(&state));
        assert_eq!(app.grill_keys(), ["g4"], "taken back in /settings, so asked again");
        std::fs::remove_dir_all(&state).ok();
    }

    #[test]
    fn a_question_about_work_that_is_over_is_not_asked() {
        let (mut app, state) = at("moot");
        app.workers = vec![worker("w1", false)];
        DeskFiles::new(&state).ask("c", "w1", "g1");
        DeskFiles::new(&state).ask("c", "gone", "g2");
        read(&mut app, Some(&state));
        assert!(app.desk.grills.is_empty());
        assert!(!DeskFiles::new(&state).attended("c"), "nothing runs, so nothing is written");
        std::fs::remove_dir_all(&state).ok();
    }

    #[test]
    fn stuck_work_and_news_are_brought_and_the_answer_goes_back() {
        let (mut app, state) = at("stuck");
        let desk = DeskFiles::new(&state);
        let stuck = Stuck { worker_id: "wab-1".into(), builder: "w1".into(), part: String::new(), reviewer: "w2".into(), rounds: 3, wrong: vec!["it panics".into()] };
        desk.put("c", &stuck);
        read(&mut app, Some(&state));
        assert!(app.desk.stuck.is_empty(), "its worker is gone, so there is nothing to merge or drop");
        app.workers = vec![worker("wab-1", true)];
        desk.tell("c", "w2 grilled w1: found \u{1b}[31mnothing wrong");
        read(&mut app, Some(&state));
        assert_eq!((app.desk.stuck.clone(), app.desk.news.len()), (vec![stuck.clone()], 1));
        assert!(!app.desk.news[0].contains('\u{1b}'), "what a model wrote cannot draw on the screen: {:?}", app.desk.news);
        read(&mut app, Some(&state));
        assert_eq!(app.desk.news.len(), 1, "told once");
        let answer = DeskAnswer::Stuck(stuck.clone(), StuckAnswer::Drop);
        for elsewhere in [None, Some("other")] {
            assert_eq!(leave(&answer, Some(&state), elsewhere).0, NOT_WAITING, "nothing is confirmed that was not written: {elsewhere:?}");
        }
        assert_eq!(leave(&answer, Some(&state), Some("c")).0, "w1's work is dropped. Nothing of it was merged.");
        read(&mut app, Some(&state));
        assert!(app.desk.stuck.is_empty(), "answered, so not asked again");
        assert_eq!(desk.take_answer("c", "wab-1"), Some(StuckAnswer::Drop));
        std::fs::remove_dir_all(&state).ok();
    }
}
