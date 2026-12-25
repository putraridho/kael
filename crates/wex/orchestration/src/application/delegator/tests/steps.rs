//! The plan's steps while workers carry them out.

use super::*;
use crate::application::ports::{StepBoard, StepEnd};

#[derive(Default)]
struct Board(Mutex<Vec<(String, String)>>);

impl StepBoard for Board {
    fn given(&self, step: &str, worker: &str) {
        self.0.lock().unwrap().push((worker.to_string(), format!("given {step}")));
    }
    fn ended(&self, worker: &str, end: &StepEnd) {
        self.0.lock().unwrap().push((worker.to_string(), format!("{end:?}")));
    }
}

impl Board {
    fn told(&self) -> Vec<String> {
        self.0.lock().unwrap().iter().map(|(_, what)| what.clone()).collect()
    }
}

fn with_board(mut r: Rig) -> (Rig, Arc<Board>) {
    let board = Arc::new(Board::default());
    r.d = r.d.with_steps(Some(board.clone()));
    (r, board)
}

fn for_step(text: &str) -> DelegateRequest {
    DelegateRequest { step: Some("s4".into()), ..brief(text) }
}

#[tokio::test]
async fn a_step_is_ticked_at_the_merge_and_not_when_the_worker_ends() {
    let (r, board) = with_board(rig(&[ProviderId::Codex], TaskType::Feature));
    let result = r.d.delegate(DelegateRequest { review: true, ..for_step("add a flag") }).await;
    assert!(result.ok, "{result:?}");
    assert_eq!(board.told(), ["given s4", "ToMerge"]);
    r.d.merge(&result.worker_id, None).await.unwrap();
    assert_eq!(board.told()[2..], ["Done"]);
}

#[tokio::test]
async fn discarded_work_leaves_its_step_open() {
    let (r, board) = with_board(rig(&[ProviderId::Codex], TaskType::Feature));
    let result = r.d.delegate(DelegateRequest { review: true, ..for_step("add a flag") }).await;
    r.d.discard(&result.worker_id).await.unwrap();
    assert_eq!(board.told(), ["given s4", "ToMerge", "Open"]);
}

#[tokio::test]
async fn a_step_whose_worker_failed_with_no_other_model_left_says_so() {
    let (r, board) = with_board(rig(&[ProviderId::Codex], TaskType::Feature));
    r.scripts.lock().unwrap().insert(ProviderId::Codex, QUOTA);
    let result = r.d.delegate(for_step("add a flag")).await;
    assert!(!result.ok);
    let told = board.told();
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(told[1].starts_with("Failed("), "{told:?}");
}

#[tokio::test]
async fn an_undone_merge_opens_the_step_again() {
    let (r, _) = tested(rig(&[Claude], TaskType::Feature), CheckRun::Passed);
    let (r, board) = with_board(r);
    let result = r.d.delegate(for_step("add a flag")).await;
    r.d.undo(&result.worker_id).await.unwrap();
    assert_eq!(board.told(), ["given s4", "Done", "Open"]);
}

#[tokio::test]
async fn a_step_stays_open_when_the_worker_that_looked_into_it_was_not_told_everything() {
    use super::pilot::FakePilot;
    use crate::domain::worker_pilot::PilotMessage;
    for (said, end) in [("also check the login token", "Open"), ("also check the empty file", "Done")] {
        let (mut r, board) = with_board(rig(&[ProviderId::OpenCodeGo], TaskType::Explain));
        let pilot = Arc::new(FakePilot::default());
        pilot.queued.lock().unwrap().push_back(PilotMessage::Say(said.into()));
        r.d = r.d.with_pilot(pilot);
        let result = r.d.delegate(DelegateRequest { read_only: true, ..for_step("how does it work") }).await;
        assert!(matches!(result.landing, Landing::Report { .. }), "{result:?}");
        assert_eq!(board.told(), ["given s4", end], "{said}");
    }
}
