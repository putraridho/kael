//! Grilling: finished work is looked at by a second worker before it lands, goes back to its
//! builder until it is accepted, and falls to the planner or the person, never to a merge, when
//! it cannot be.

use std::collections::VecDeque;

use super::mailbox::FakeMailbox;
use super::pilot::FakePilot;
use super::*;
use crate::application::ports::{GrillDesk, Mailbox};
use crate::domain::grilling::{GrillEnd, Stuck, StuckAnswer};
use crate::domain::worker_pilot::PilotMessage;
use crate::infrastructure::grill_desk_file::DeskFiles;

const ACCEPT: &str = "printf 'TOOL:Bash cargo test\\nFIN:VERDICT: ACCEPT\\n'";
const REJECT: &str = "printf 'FIN:PROBLEM: a.rs:1 - page 0 crashes<NL>PROBLEM: a.rs:9 - drops the last row<NL>VERDICT: REJECT\\n'";
const STILL: &str = "printf 'FIN:STILL WRONG: a.rs:1 - page 0 crashes<NL>VERDICT: REJECT\\n'";
const SHRUG: &str = "printf 'FIN:Looks fine to me.\\n'";

/// A rig whose Claude builds and whose Codex reviews with these answers in turn (the last one
/// again and again), on a project whose tests pass, in conversation `c`.
struct Grilling {
    r: Rig,
    desk: Arc<DeskFiles>,
    mail: Arc<FakeMailbox>,
    _state: Scratch,
}

/// A folder removed with the test.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn grilling(ready: &[ProviderId], reviews: &[&'static str]) -> Grilling {
    grilling_with(ready, reviews, CheckRun::Passed)
}

/// Who reviews is told by the prompt, so the script is chosen when the CLI starts.
fn grilling_with(ready: &[ProviderId], reviews: &[&'static str], tests: CheckRun) -> Grilling {
    let (mut r, _) = tested(rig(ready, TaskType::Feature), tests);
    let state = temp_dir("desk");
    let desk = Arc::new(DeskFiles::new(&state));
    let mail = Arc::new(FakeMailbox::default());
    let reviews: Arc<Mutex<VecDeque<&'static str>>> = Arc::new(Mutex::new(reviews.iter().copied().collect()));
    let (started, modes) = (r.started.clone(), r.modes.clone());
    r.d = r
        .d
        .with_session(Some("c".into()))
        .with_desk(desk.clone())
        .with_mailbox(mail.clone())
        .with_grill(GrillMode::On)
        .with_backend_factory(Box::new(move |p| Box::new(Turns { provider: p, reviews: reviews.clone(), started: started.clone(), modes: modes.clone() })));
    r.d.idle_timeout = Duration::from_secs(3);
    r.d.pilot_grace = Duration::from_millis(300);
    Grilling { r, desk, mail, _state: Scratch(state) }
}

/// A CLI that answers a reviewing prompt with the next review and any other with a finished
/// piece of work.
struct Turns {
    provider: ProviderId,
    reviews: Arc<Mutex<VecDeque<&'static str>>>,
    started: Started,
    modes: Modes,
}

impl kael_backend::Backend for Turns {
    fn provider(&self) -> ProviderId {
        self.provider
    }
    fn parse_line(&self, line: &str) -> Vec<kael_backend::Event> {
        ScriptedCli::new(self.provider, OK).parse_line(&line.replace("<NL>", "\n").replace("\\n", "\n"))
    }
    fn classify_error(&self, message: &str) -> ErrorKind {
        ScriptedCli::new(self.provider, OK).classify_error(message)
    }
    fn command(&self, req: &kael_backend::TurnRequest) -> tokio::process::Command {
        let script = if req.prompt.contains("You are grilling") {
            let mut reviews = self.reviews.lock().unwrap();
            if reviews.len() > 1 { reviews.pop_front().unwrap() } else { reviews.front().copied().unwrap_or(ACCEPT) }
        } else {
            OK
        };
        fake_cli(self.provider, script, &self.started, &self.modes).command(req)
    }
}

impl Grilling {
    fn prompts(&self) -> Vec<(ProviderId, String)> {
        self.r.started.lock().unwrap().iter().map(|(p, _, _, prompt)| (*p, prompt.clone())).collect()
    }
}

#[tokio::test]
async fn accepted_work_merges_after_another_provider_looked_at_a_copy_of_it() {
    let g = grilling(&[Claude, Codex], &[ACCEPT]);
    let res = g.r.d.delegate(brief("add paging")).await;
    assert_eq!(res.landing, Landing::AutoMerged { command: Some("cargo test".into()) });
    let report = res.grilled.clone().unwrap();
    assert_eq!((report.end.clone(), report.rounds, report.found.len()), (GrillEnd::Accepted, 1, 0));
    let prompts = g.prompts();
    assert_eq!(prompts.len(), 2);
    assert_ne!(prompts[0].0, prompts[1].0, "someone else looks");
    assert!(prompts[1].1.contains("add paging") && prompts[1].1.contains("did the piece"), "{}", prompts[1].1);
    let dirs: Vec<PathBuf> = g.r.started.lock().unwrap().iter().map(|s| s.2.clone()).collect();
    assert_ne!(dirs[0], dirs[1], "in a copy, not in the builder's worktree");
    assert_eq!(*g.r.wt.copied.lock().unwrap(), [dirs[0].clone()]);
    assert!(g.r.wt.removed.lock().unwrap().contains(&dirs[1]), "the copy is thrown away");
    assert!(lock(&g.r.d.live).is_empty(), "neither worker stays behind");
    let news = g.desk.take_news("c");
    assert_eq!(news.len(), 1);
    assert!(news[0].contains("grilled") && news[0].ends_with("found nothing wrong"), "{news:?}");
    assert!(res.render().contains("grilling: worker"), "{}", res.render());
}

#[tokio::test]
async fn refused_work_goes_back_to_its_builder_and_both_read_each_other() {
    let g = grilling(&[Claude, Codex], &[REJECT, ACCEPT]);
    let res = g.r.d.delegate(brief("add paging")).await;
    assert!(matches!(res.landing, Landing::AutoMerged { .. }), "{:?}", res.landing);
    let report = res.grilled.unwrap();
    assert_eq!((report.rounds, report.found.len(), report.caught()), (2, 2, "found 2 problems, both fixed".to_string()));
    let prompts = g.prompts();
    let who: Vec<ProviderId> = prompts.iter().map(|p| p.0).collect();
    assert_eq!((who[0], who[1], who.len()), (who[2], who[3], 4), "the same two take turns");
    assert!(prompts[2].1.contains("add paging") && prompts[2].1.contains("page 0 crashes") && prompts[2].1.contains("another agent's words"), "{}", prompts[2].1);
    assert!(prompts[3].1.contains("This is round 2") && prompts[3].1.contains("did the piece"), "{}", prompts[3].1);
    let log = g.mail.log();
    assert_eq!(log.len(), 2, "one message each way, for the person to see: {log:?}");
    assert!(log.iter().all(|m| m.grilling) && log[0].from == log[1].to && log[0].to == log[1].from);
    assert!(g.desk.take_news("c")[0].ends_with("found 2 problems, both fixed"));
}

#[tokio::test]
async fn an_unclear_answer_never_merges_the_work() {
    let g = grilling(&[Claude, Codex, Gemini], &[SHRUG]);
    let res = g.r.d.delegate(brief("add paging")).await;
    let Landing::Review(ReviewReason::Grill(why)) = &res.landing else { panic!("{:?}", res.landing) };
    assert!(why.contains("no clear verdict"), "{why}");
    assert!(g.r.wt.applied.lock().unwrap().is_empty());
    assert_eq!(g.prompts().len(), 3, "a second reviewer had a try");
    assert!(g.desk.take_news("c")[0].contains("was not grilled"));
}

#[tokio::test]
async fn a_rejection_in_its_own_words_goes_back_to_the_builder() {
    let g = grilling(&[Claude, Codex], &["printf 'FIN:It takes any password.<NL>VERDICT: REJECT\\n'", ACCEPT]);
    let res = g.r.d.delegate(brief("add paging")).await;
    assert_eq!(res.grilled.unwrap().found, ["It takes any password."]);
    assert!(g.prompts()[2].1.contains("It takes any password."), "the builder reads it");
}

#[tokio::test]
async fn what_an_unclear_review_said_reaches_the_next_reviewer_and_the_planner() {
    let g = grilling(&[Claude, Codex], &["printf 'FIN:It takes any password: line 4.<NL>VERDICT: hm\\n'", ACCEPT]);
    let res = g.r.d.delegate(brief("add paging")).await;
    assert!(g.prompts()[2].1.contains("It takes any password: line 4."), "{}", g.prompts()[2].1);
    assert!(res.render().contains("check this yourself") && res.render().contains("It takes any password: line 4."), "{}", res.render());
}

#[tokio::test]
async fn a_reviewer_that_fails_is_replaced() {
    let g = grilling(&[Claude, Codex, Gemini], &[CRASH, QUOTA, ACCEPT]);
    let res = g.r.d.delegate(brief("add paging")).await;
    assert!(matches!(res.landing, Landing::AutoMerged { .. }), "{:?}", res.landing);
    assert_eq!(lock(&g.r.d.live).len(), 0);
}

#[tokio::test]
async fn with_one_provider_a_fresh_worker_of_it_looks() {
    let g = grilling(&[Claude], &[ACCEPT]);
    let res = g.r.d.delegate(brief("add paging")).await;
    assert!(matches!(res.landing, Landing::AutoMerged { .. }), "{:?}", res.landing);
    assert!(g.prompts().iter().all(|p| p.0 == Claude));
}

#[tokio::test]
async fn work_that_fails_its_tests_goes_to_the_planner_without_a_reviewer() {
    let g = grilling_with(&[Claude, Codex], &[ACCEPT], CheckRun::Failed { output: "1 failed".into() });
    let res = g.r.d.delegate(brief("add paging")).await;
    assert!(matches!(res.landing, Landing::Review(ReviewReason::TestsFailed { .. })));
    assert_eq!(g.prompts().len(), 1);
    assert!(res.render().contains("grilling: not done: its tests did not pass"), "{}", res.render());
}

#[tokio::test]
async fn after_three_rounds_nobody_there_means_the_planner_reviews() {
    let g = grilling(&[Claude, Codex], &[REJECT, STILL]);
    let res = g.r.d.delegate(brief("add paging")).await;
    let Landing::Review(ReviewReason::Grill(why)) = &res.landing else { panic!("{:?}", res.landing) };
    assert!(why.contains("3 times") && why.contains("page 0 crashes") && !why.contains("last row"), "{why}");
    assert_eq!(res.grilled.unwrap().caught(), "found 2 problems, 1 still wrong after 3 rounds");
    assert!(g.desk.waiting("c").is_empty(), "the question is taken back");
    assert_eq!(g.prompts().len(), 6, "three looks and two fixes after the first pass");
}

/// Wait up to five seconds for `f` to give something.
async fn soon<T>(mut f: impl FnMut() -> Option<T>) -> T {
    for _ in 0..500 {
        if let Some(t) = f() {
            return t;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("it never happened");
}

/// Play the person: be there, and answer the first stuck work with `answer`.
async fn answer_stuck(desk: &DeskFiles, answer: StuckAnswer) -> Stuck {
    let stuck = soon(|| {
        desk.attend("c", &[]);
        desk.waiting("c").pop()
    })
    .await;
    desk.answer("c", &stuck.worker_id, answer);
    stuck
}

#[tokio::test]
async fn the_person_decides_about_work_that_stays_wrong() {
    let g = grilling(&[Claude, Codex], &[REJECT, STILL]);
    let (res, stuck) = tokio::join!(g.r.d.delegate(brief("add paging")), answer_stuck(&g.desk, StuckAnswer::MergeAnyway));
    assert_eq!((stuck.rounds, stuck.wrong.len()), (3, 1));
    assert_eq!(res.landing, Landing::AutoMerged { command: None });
    assert!(res.render().contains("the person said to merge it as it is"));

    let g = grilling(&[Claude, Codex], &[REJECT, STILL]);
    let (res, _) = tokio::join!(g.r.d.delegate(brief("add paging")), answer_stuck(&g.desk, StuckAnswer::Drop));
    assert!(!res.ok && res.error.as_deref().unwrap().contains("the person dropped"), "{:?}", res.error);
    assert!(g.r.wt.applied.lock().unwrap().is_empty() && lock(&g.r.d.live).is_empty());
    assert!(g.desk.take_news("c")[0].ends_with("you dropped it"));

    let g = grilling(&[Claude, Codex], &[REJECT, STILL, STILL, ACCEPT]);
    let (res, _) = tokio::join!(g.r.d.delegate(brief("add paging")), answer_stuck(&g.desk, StuckAnswer::KeepFixing));
    assert!(matches!(res.landing, Landing::AutoMerged { command: Some(_) }));
    assert_eq!(res.grilled.unwrap().rounds, 4);
}

/// Bars one provider from every prompt that names a file under `secrets/`.
struct KeepsSecretsFrom(ProviderId);

impl WorkerPolicy for KeepsSecretsFrom {
    fn screen(&self, repo: &Path, outgoing: &str, brief: &str) -> Screen {
        let mut screen = OpenPolicy.screen(repo, outgoing, brief);
        screen.permitted.retain(|p| *p != self.0 || !outgoing.contains("secrets/"));
        screen
    }
    fn outgoing(&self, prompt: &str, provider: ProviderId, model: &str, now_ms: u64) -> String {
        OpenPolicy.outgoing(prompt, provider, model, now_ms)
    }
    fn request(&self, dir: &Path, model: &str, prompt: String, read_only: bool, leave: Leave) -> kael_backend::TurnRequest {
        OpenPolicy.request(dir, model, prompt, read_only, leave)
    }
    fn approver(&self, dir: &Path, read_only: bool, repo: &Path, leave: LeaveNow, on_skip: OnSkip) -> Arc<dyn kael_backend::Approver> {
        OpenPolicy.approver(dir, read_only, repo, leave, on_skip)
    }
}

#[tokio::test]
async fn a_reviewer_is_replaced_once_a_fix_touches_what_it_may_not_see() {
    let mut g = grilling(&[Claude, Codex], &["sleep 1; printf 'FIN:PROBLEM: a.rs:1 - page 0 crashes<NL>VERDICT: REJECT\\n'", ACCEPT]);
    g.r.d.policy = Arc::new(KeepsSecretsFrom(Codex));
    let fix = async {
        soon(|| (g.prompts().len() == 2).then_some(())).await;
        *g.r.wt.patch.lock().unwrap() = Some(file_patch("secrets/prod.env", "a", &["b"]));
    };
    let (res, ()) = tokio::join!(g.r.d.delegate(brief("add paging")), fix);
    let prompts = g.prompts();
    assert_eq!(prompts.iter().map(|p| p.0).collect::<Vec<_>>(), [Claude, Codex, Claude, Claude], "{:?}", res.landing);
    assert!(prompts[3].1.contains("You are grilling") && prompts[3].1.contains("secrets/prod.env"));
    assert!(matches!(res.landing, Landing::AutoMerged { .. }), "{:?}", res.landing);
    assert!(lock(&g.r.d.live).is_empty(), "the one that was replaced is gone");
}

#[tokio::test]
async fn a_builder_is_not_sent_what_it_may_not_see() {
    let mut g = grilling(&[Claude, Codex], &["printf 'FIN:PROBLEM: secrets/prod.env:3 - KEY is empty<NL>VERDICT: REJECT\\n'"]);
    g.r.d.policy = Arc::new(KeepsSecretsFrom(Claude));
    let res = g.r.d.delegate(brief("add paging")).await;
    assert_eq!(g.prompts().len(), 2, "nothing more is sent");
    assert!(matches!(&res.landing, Landing::Review(ReviewReason::Grill(why)) if why.contains("privacy rules")), "{:?}", res.landing);
}

#[tokio::test]
async fn a_message_nobody_read_before_the_merge_is_said_so() {
    for (answer, told) in [(StuckAnswer::MergeAnyway, true), (StuckAnswer::AskPlanner, false)] {
        let mut g = grilling(&[Claude, Codex], &[REJECT, STILL]);
        let pilot = Arc::new(FakePilot::default());
        g.r.d.pilot = Some(pilot.clone());
        let person = async {
            soon(|| {
                g.desk.attend("c", &[]);
                g.desk.waiting("c").pop().map(|_| ())
            })
            .await;
            pilot.queued.lock().unwrap().push_back(PilotMessage::Say("keep the old name".into()));
            answer_stuck(&g.desk, answer).await;
        };
        let (res, ()) = tokio::join!(g.r.d.delegate(brief("add paging")), person);
        assert_eq!(g.desk.take_news("c").iter().any(|news| news.contains("before it could read your last message")), told);
        assert_eq!(res.render().contains("keep the old name"), !told, "{}", res.render());
    }
}

#[tokio::test]
async fn a_worker_stopped_while_its_work_waits_takes_the_question_along() {
    let g = grilling(&[Claude, Codex], &[REJECT, STILL]);
    tokio::select! {
        res = g.r.d.delegate(brief("add paging")) => panic!("it waits for the person: {:?}", res.landing),
        () = soon(|| { g.desk.attend("c", &[]); g.desk.waiting("c").pop().map(|_| ()) }) => {}
    }
    assert!(g.desk.waiting("c").is_empty(), "nothing is left to merge or drop");
}

#[tokio::test]
async fn while_the_person_is_asked_the_work_is_done_and_only_its_merge_waits() {
    for (answer, prompts) in [(true, 2), (false, 1)] {
        let g = grilling(&[Claude, Codex], &[ACCEPT]);
        g.r.d.replan(String::new(), HashSet::new(), Vec::new(), GrillMode::Ask("7".into()));
        let person = async {
            soon(|| {
                g.desk.attend("c", &["7"]);
                (g.r.d.waits_for_person() == 1).then_some(())
            })
            .await;
            assert_eq!(g.prompts().len(), 1, "the piece is built meanwhile");
            assert_eq!(g.desk.unanswered("c").iter().map(|(_, key)| key.as_str()).collect::<Vec<_>>(), ["7"], "whichever Kael is open can ask it");
            assert!(g.r.wt.applied.lock().unwrap().is_empty());
            g.desk.decide("c", "7", answer);
        };
        let (res, ()) = tokio::join!(g.r.d.delegate(brief("add paging")), person);
        assert!(matches!(res.landing, Landing::AutoMerged { .. }), "{:?}", res.landing);
        assert_eq!((g.prompts().len(), res.grilled.is_some()), (prompts, answer));
    }
}

#[tokio::test]
async fn work_that_changes_nothing_is_not_asked_about() {
    let g = grilling(&[Claude, Codex], &[ACCEPT]);
    let asking = DelegateRequest { grill: GrillMode::Ask("7".into()), ..brief("x") };
    assert!(g.r.d.ask_about(&DelegateRequest { read_only: true, ..asking.clone() }, "w1").is_none());
    let asked = g.r.d.ask_about(&asking, "w1");
    assert_eq!(g.desk.unanswered("c"), [("w1".to_string(), "7".to_string())]);
    drop(asked);
    assert!(g.desk.unanswered("c").is_empty(), "the question goes with its worker");
}

#[tokio::test]
async fn a_question_nobody_answers_leaves_the_merge_to_the_planner() {
    let g = grilling(&[Claude, Codex], &[ACCEPT]);
    g.r.d.replan(String::new(), HashSet::new(), Vec::new(), GrillMode::Ask("7".into()));
    g.desk.attend("c", &["8"]);
    let res = g.r.d.delegate(brief("add paging")).await;
    assert!(matches!(res.landing, Landing::Review(ReviewReason::Grill(_))), "{:?}", res.landing);
    let news = g.desk.take_news("c").join("\n");
    assert!(news.contains("you were not here to say whether to grill it") && !news.contains("the person"), "it speaks to them: {news}");
    assert!(g.desk.unanswered("c").is_empty());
}

/// Keeps the mode of conversation `c` where the delegator reads it; what to write to it.
fn with_mode(g: &mut Grilling, mode: &str) -> PathBuf {
    let state = g._state.0.clone();
    let file = crate::domain::leave::mode_file(&state, "c");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, mode).unwrap();
    g.r.d.records = Some(Arc::new(Store { dir: state.join("workers") }));
    g.r.d.pilot_grace = Duration::from_secs(60);
    file
}

#[tokio::test]
async fn auto_mode_asks_nobody_and_the_planner_reviews_at_once() {
    for switched in [false, true] {
        let mut g = grilling(&[Claude, Codex], &[ACCEPT]);
        let file = with_mode(&mut g, if switched { "edit" } else { "auto" });
        g.r.d.replan(String::new(), HashSet::new(), Vec::new(), GrillMode::Ask("7".into()));
        let (d, desk) = (&g.r.d, &g.desk);
        let person = async {
            if switched {
                soon(|| {
                    desk.attend("c", &["7"]);
                    (d.waits_for_person() == 1).then_some(())
                })
                .await;
                std::fs::write(&file, "auto").unwrap();
            }
            Instant::now()
        };
        desk.attend("c", &["7"]);
        let (res, since) = tokio::join!(d.delegate(brief("add paging")), person);
        assert!(since.elapsed() < Duration::from_secs(10), "it does not wait out the grace");
        assert!(matches!(&res.landing, Landing::Review(ReviewReason::Grill(why)) if why.contains("in auto mode the person is not asked")), "{:?}", res.landing);
        assert!(g.r.wt.applied.lock().unwrap().is_empty());
        let news = desk.take_news("c").join("\n");
        assert!(news.contains("auto mode doesn't ask you") && !news.contains("you were not here"), "{news}");
    }
}

#[tokio::test]
async fn an_answer_given_before_auto_mode_still_counts() {
    let mut g = grilling(&[Claude, Codex], &[ACCEPT]);
    with_mode(&mut g, "auto");
    g.r.d.replan(String::new(), HashSet::new(), Vec::new(), GrillMode::Ask("7".into()));
    g.desk.decide("c", "7", true);
    let res = g.r.d.delegate(brief("add paging")).await;
    assert!(matches!(res.landing, Landing::AutoMerged { .. }) && res.grilled.is_some(), "{:?}", res.landing);
}

#[tokio::test]
async fn work_that_stays_wrong_goes_to_the_planner_in_auto_mode() {
    for switched in [false, true] {
        let mut g = grilling(&[Claude, Codex], &[REJECT, STILL]);
        let file = with_mode(&mut g, if switched { "edit" } else { "auto" });
        let (d, desk) = (&g.r.d, &g.desk);
        let there = async {
            loop {
                desk.attend("c", &[]);
                if desk.waiting("c").pop().is_some() {
                    assert!(switched, "nothing is put to the person in auto mode");
                    std::fs::write(&file, "auto").unwrap();
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let res = tokio::select! {
            res = tokio::time::timeout(Duration::from_secs(30), d.delegate(brief("add paging"))) => res.expect("it does not wait"),
            () = there => unreachable!(),
        };
        assert!(matches!(&res.landing, Landing::Review(ReviewReason::Grill(why)) if why.contains("page 0 crashes")), "{:?}", res.landing);
        assert!(desk.waiting("c").is_empty(), "the card goes with it");
    }
}

#[tokio::test]
async fn a_wait_answers_in_time_while_work_waits_for_the_person() {
    let mut g = grilling(&[Claude, Codex], &[ACCEPT]);
    g.r.d.pilot_grace = Duration::from_secs(30);
    let (d, desk) = (Arc::new(g.r.d), g.desk.clone());
    d.replan(String::new(), HashSet::new(), Vec::new(), GrillMode::Ask("7".into()));
    let there = tokio::spawn(async move {
        loop {
            desk.attend("c", &["7"]);
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    });
    d.start(brief("add paging"));
    let text = d.wait(None, None, false).await.unwrap();
    assert!(text.contains("Still running") && text.contains("waits for the person's answer"), "{text}");
    there.abort();
}

#[tokio::test]
async fn a_wait_answers_in_time_while_the_work_is_grilled() {
    let g = grilling(&[Claude, Codex], &["for i in 1 2 3 4 5 6; do sleep 1; printf 'TOOL:Bash cargo test\\n'; done; printf 'FIN:VERDICT: ACCEPT\\n'"]);
    let d = Arc::new(g.r.d);
    d.start(brief("add paging"));
    let started = Instant::now();
    let text = d.wait(None, None, false).await.unwrap();
    assert!(started.elapsed() < d.idle_timeout, "a planner that hears nothing for {:?} is stopped", d.idle_timeout);
    assert!(text.contains("Still running") && text.contains("Call wait again") && !text.contains("the person"), "{text}");
    let mut text = text;
    while text.contains("Still running") {
        text = d.wait(None, None, false).await.unwrap();
    }
    assert!(text.contains("grilling: worker"), "{text}");
}

#[tokio::test]
async fn a_failed_reviewer_is_not_followed_by_one_kept_for_first_tries() {
    let mut g = grilling(&[Claude, Codex, DeepSeek], &[SHRUG, ACCEPT]);
    g.r.d.policy = Arc::new(super::worker_policy::PickyPolicy { paid_fallback_off: true, ..Default::default() });
    let res = g.r.d.delegate(brief("add paging")).await;
    assert!(res.grilled.is_some_and(|report| report.end == GrillEnd::Accepted));
    let who: Vec<ProviderId> = g.prompts().iter().filter(|(_, prompt)| prompt.contains("You are grilling")).map(|p| p.0).collect();
    assert!(who.len() == 2 && who[1] != DeepSeek, "the second look is no first try: {who:?}");
}

#[tokio::test]
async fn a_problem_taken_back_twice_counts_once() {
    const AGAIN: &str = "printf 'FIN:WITHDRAWN: a.rs:1 - page 0 crashes<NL>STILL WRONG: a.rs:9 - drops the last row<NL>VERDICT: REJECT\\n'";
    const DONE: &str = "printf 'FIN:WITHDRAWN: a.rs:1 - page 0 crashes<NL>VERDICT: ACCEPT\\n'";
    let g = grilling(&[Claude, Codex], &[REJECT, AGAIN, DONE]);
    let report = g.r.d.delegate(brief("add paging")).await.grilled.unwrap();
    assert_eq!(report.caught(), "found 2 problems: 1 fixed, 1 taken back after the builder's answer");
}

#[tokio::test]
async fn work_that_dies_with_its_server_while_it_is_grilled_is_kept() {
    let mut g = grilling(&[Claude, Codex], &["sleep 5; printf 'FIN:VERDICT: ACCEPT\\n'"]);
    let state = temp_dir("dies");
    let records = Arc::new(crate::infrastructure::worker_file::Store { dir: state.join("workers") });
    g.r.d.records = Some(records.clone());
    let seen = tokio::select! {
        res = g.r.d.delegate(brief("add paging")) => panic!("it is being grilled: {:?}", res.landing),
        seen = soon(|| records.load().into_iter().find(|s| s.grilling)) => seen,
    };
    assert!(seen.running, "its server is still there");
    soon(|| records.load().is_empty().then_some(())).await;
    let gone = Saved { owner: Some(crate::domain::worker::Owner { pid: u32::MAX - 7, start: Some(1) }), ..seen };
    records.save(&gone);
    let found = records.load().into_iter().find(|s| s.worker_id == gone.worker_id).unwrap();
    assert!(!found.running && found.grilling, "finished, for its conversation to collect");
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn the_planners_own_review_still_comes_after_grilling() {
    let g = grilling(&[Claude, Codex], &[ACCEPT]);
    let res = g.r.d.delegate(DelegateRequest { review: true, ..brief("x") }).await;
    assert_eq!(res.landing, Landing::Review(ReviewReason::Asked));
    assert!(res.grilled.is_some());
}

#[tokio::test]
async fn a_message_sent_while_the_work_is_grilled_reaches_the_builder_and_a_stop_ends_it() {
    let mut g = grilling(&[Claude, Codex], &["sleep 1; printf 'FIN:VERDICT: ACCEPT\\n'", ACCEPT]);
    let pilot = Arc::new(FakePilot::default());
    g.r.d.pilot = Some(pilot.clone());
    let person = async {
        soon(|| (g.prompts().len() == 2).then_some(())).await;
        pilot.queued.lock().unwrap().push_back(PilotMessage::Say("also handle page 0".into()));
    };
    let (res, ()) = tokio::join!(g.r.d.delegate(brief("add paging")), person);
    assert!(matches!(res.landing, Landing::AutoMerged { .. }), "{:?}", res.landing);
    let prompts = g.prompts();
    assert!(prompts[2].1.contains("also handle page 0"), "{}", prompts[2].1);
    assert_eq!(prompts.len(), 4, "and the new work is grilled again");

    let mut g = grilling(&[Claude, Codex], &["sleep 30; printf 'FIN:VERDICT: ACCEPT\\n'"]);
    let pilot = Arc::new(FakePilot::default());
    g.r.d.pilot = Some(pilot.clone());
    let person = async {
        soon(|| (g.prompts().len() == 2).then_some(())).await;
        pilot.queued.lock().unwrap().push_back(PilotMessage::Stop);
        Instant::now()
    };
    let (res, stopped) = tokio::join!(g.r.d.delegate(brief("add paging")), person);
    assert!(!res.ok && res.error.as_deref().unwrap().contains("stopped worker"), "{:?}", res.error);
    assert!(stopped.elapsed() < Duration::from_secs(20), "the reviewer is cut, not waited out");
    soon(|| lock(&g.r.d.live).is_empty().then_some(())).await;
}

#[tokio::test]
async fn parallel_round_one_merges_findings_into_one_batched_fix_and_fresh_sign_off() {
    const P1: &str = "printf 'FIN:PROBLEM: a.rs:1 - missing check<NL>VERDICT: REJECT\\n'";
    const P2: &str = "printf 'FIN:PROBLEM: a.rs:9 - off by one<NL>VERDICT: REJECT\\n'";
    let g = grilling(&[Claude, Codex, Gemini], &[P1, P2, ACCEPT, ACCEPT]);
    g.r.d.set_grill_reviewers(Some(3));
    let res = g.r.d.delegate(brief("add paging")).await;
    assert!(matches!(res.landing, Landing::AutoMerged { .. }), "{:?}", res.landing);
    let report = res.grilled.unwrap();
    assert_eq!(report.end, GrillEnd::Accepted);
    assert_eq!(report.rounds, 2, "round 1 parallel panel + round 2 fresh sign-off");
    assert_eq!(report.found.len(), 2, "both round-1 findings merged: {:?}", report.found);
    let prompts = g.prompts();
    let fix_prompts: Vec<&str> = prompts.iter().map(|(_, p)| p.as_str()).filter(|p| p.contains("grilled your work before it merges")).collect();
    assert_eq!(fix_prompts.len(), 1, "one batched fix pass");
    assert!(fix_prompts[0].contains("missing check") && fix_prompts[0].contains("off by one"), "{}", fix_prompts[0]);
    let r1_prompts: Vec<&str> = prompts.iter().map(|(_, p)| p.as_str()).filter(|p| p.contains("Your review focus in this parallel round")).collect();
    assert_eq!(r1_prompts.len(), 3, "three parallel reviewers ran on round 1");
}

#[tokio::test]
async fn partial_unclear_reviewer_in_parallel_round_never_auto_merges() {
    let g = grilling(&[Claude, Codex, Gemini], &[ACCEPT, SHRUG, ACCEPT]);
    g.r.d.set_grill_reviewers(Some(3));
    let res = g.r.d.delegate(brief("add paging")).await;
    assert!(matches!(res.landing, Landing::Review(ReviewReason::Grill(_))), "unclear reviewer must block auto-merge: {:?}", res.landing);
}

#[tokio::test]
async fn opencode_go_never_grills_whatever_the_work_is() {
    use ProviderId::OpenCodeGo;
    let g = grilling(&[Claude, OpenCodeGo], &[ACCEPT]);
    g.r.d.delegate(brief("add paging")).await;
    assert!(g.prompts().iter().filter(|p| p.1.contains("You are grilling")).all(|p| p.0 == Claude) && g.prompts().len() > 1, "{:?}", g.prompts());
    let alone = grilling(&[OpenCodeGo], &[ACCEPT]);
    let res = alone.r.d.delegate(brief("add paging")).await;
    assert!(matches!(res.landing, Landing::Review(ReviewReason::Grill(_))) && alone.prompts().len() == 1, "{:?} {:?}", res.landing, alone.prompts());
}
