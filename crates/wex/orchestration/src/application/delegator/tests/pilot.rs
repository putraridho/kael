//! Piloting a running worker: a stop ends it with nothing kept, a message to a CLI that cannot
//! take one mid-turn restarts it with the message, and a refused tool call goes to the person
//! watching.

use std::collections::VecDeque;
use std::sync::atomic::AtomicBool;

use kael_backend::{Approver, Decision, PermissionRequest};

use super::*;
use crate::application::delegator::piloted::{Answers, PilotedApprover};
use crate::application::ports::Pilot;
use crate::domain::worker_pilot::{PilotMessage, PilotQuestion};

/// Hands out what a test queued, once, to the first worker that looks (the builder), and to no
/// other.
#[derive(Default)]
pub(super) struct FakePilot {
    to: Mutex<Option<String>>,
    pub(super) queued: Mutex<VecDeque<PilotMessage>>,
    watched: AtomicBool,
    asked: Mutex<Vec<PilotQuestion>>,
    cleared: AtomicUsize,
    finished: Mutex<Vec<String>>,
}

impl Pilot for FakePilot {
    fn take(&self, id: &str) -> Vec<PilotMessage> {
        if self.to.lock().unwrap().get_or_insert_with(|| id.to_string()) != id {
            return Vec::new();
        }
        self.queued.lock().unwrap().drain(..).collect()
    }
    fn watched(&self, _id: &str) -> bool {
        self.watched.load(Ordering::SeqCst)
    }
    fn ask(&self, _id: &str, q: &PilotQuestion) {
        self.asked.lock().unwrap().push(q.clone());
    }
    fn clear_question(&self, _id: &str) {
        self.cleared.fetch_add(1, Ordering::SeqCst);
    }
    fn finish(&self, id: &str) {
        self.finished.lock().unwrap().push(id.to_string());
    }
}

fn piloted(r: Rig, pilot: &Arc<FakePilot>) -> Rig {
    Rig { d: r.d.with_pilot(pilot.clone()).with_idle_timeout(Duration::from_secs(30)), ..r }
}

#[tokio::test]
async fn a_stopped_worker_ends_without_a_retry_and_keeps_nothing() {
    let pilot = Arc::new(FakePilot::default());
    pilot.queued.lock().unwrap().push_back(PilotMessage::Stop);
    let r = piloted(rig(&[Claude, Codex], TaskType::Feature), &pilot);
    r.scripts.lock().unwrap().insert(Claude, "sleep 5");
    r.scripts.lock().unwrap().insert(Codex, "sleep 5");
    let started = Instant::now();
    let out = r.d.delegate(brief("x")).await;
    assert!(started.elapsed() < Duration::from_secs(4), "the turn was cut, not waited out");
    assert!(!out.ok);
    assert!(out.error.as_deref().is_some_and(|e| e.contains("stopped") && e.contains("nothing of its work was kept")), "{:?}", out.error);
    assert_eq!(r.started.lock().unwrap().len(), 1, "no other model was tried");
    assert_eq!(r.wt.removed.lock().unwrap().len(), 1, "its worktree went");
    assert_eq!(pilot.finished.lock().unwrap().len(), 1, "its inbox went");
}

#[tokio::test]
async fn a_message_restarts_a_worker_that_cannot_take_one_mid_turn() {
    let marker = std::env::temp_dir().join(format!("jev-pilot-restart-{}", std::process::id()));
    let _ = std::fs::remove_file(&marker);
    let script: &'static str = Box::leak(
        format!("if [ -e '{m}' ]; then printf 'TOOL:Edit a.rs\\nFIN:redone\\n'; else touch '{m}'; sleep 5; fi", m = marker.display()).into_boxed_str(),
    );
    let pilot = Arc::new(FakePilot::default());
    pilot.queued.lock().unwrap().push_back(PilotMessage::Say("use the old parser".into()));
    let r = piloted(rig(&[Grok], TaskType::Feature), &pilot);
    r.scripts.lock().unwrap().insert(Grok, script);
    let out = r.d.delegate(brief("fix the importer")).await;
    let _ = std::fs::remove_file(&marker);
    assert!(out.ok, "{:?}", out.error);
    let started = r.started.lock().unwrap().clone();
    assert_eq!(started.len(), 2, "one cut turn, one fresh one");
    assert_eq!(started[0].2, started[1].2, "in the same worktree");
    let again = &started[1].3;
    assert!(again.contains("fix the importer") && again.contains("stopped part way") && again.ends_with("use the old parser"), "{again}");
}

fn bash(command: &str) -> PermissionRequest {
    PermissionRequest { id: "1".into(), tool: "Bash".into(), summary: command.into(), input: Default::default(), blocked_path: None }
}

fn approver(pilot: &Arc<FakePilot>, answers: &Answers) -> PilotedApprover {
    PilotedApprover { rules: Arc::new(kael_backend::NoApprover), pilot: pilot.clone(), leave: Arc::new(|| Leave::Usual), records: None, id: "w1-1".into(), answers: answers.clone(), asked: AtomicU64::new(0), grace: Duration::from_secs(30) }
}

/// Waits until the pilot holds `n` questions; the newest.
async fn asked(pilot: &FakePilot, n: usize) -> PilotQuestion {
    loop {
        if let Some(q) = pilot.asked.lock().unwrap().get(n - 1) {
            return q.clone();
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

#[tokio::test]
async fn a_refused_call_goes_to_the_person_watching_and_their_answer_stands() {
    let pilot = Arc::new(FakePilot::default());
    let answers = Answers::default();
    let a = approver(&pilot, &answers);
    assert!(matches!(a.decide(&bash("rm -rf target")).await, Decision::Deny { .. }), "nobody watching: the rule answers");
    assert!(pilot.asked.lock().unwrap().is_empty());

    pilot.watched.store(true, Ordering::SeqCst);
    let req = bash("rm -rf target");
    let decided = a.decide(&req);
    let answer = async {
        while pilot.asked.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let q = pilot.asked.lock().unwrap()[0].clone();
        assert_eq!((q.number, q.tool.as_str(), q.detail.as_str()), (1, "Bash", "rm -rf target"));
        assert!(answers.give(q.number, true));
    };
    let (decision, ()) = tokio::join!(decided, answer);
    assert_eq!(decision, Decision::Allow);
    assert!(pilot.cleared.load(Ordering::SeqCst) >= 1, "the question came off the screen");

    let decided = a.decide(&req);
    let answer = async {
        while pilot.asked.lock().unwrap().len() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(answers.give(2, false));
    };
    let (decision, ()) = tokio::join!(decided, answer);
    assert!(matches!(decision, Decision::Deny { reason } if reason.contains("said no")));
}

#[tokio::test]
async fn an_answer_wakes_the_waiting_call_at_once() {
    let pilot = Arc::new(FakePilot::default());
    pilot.watched.store(true, Ordering::SeqCst);
    let answers = Answers::default();
    let a = approver(&pilot, &answers);
    let req = bash("rm -rf target");
    let mut took = Vec::new();
    for n in 1..=20 {
        let decided = a.decide(&req);
        let answer = async {
            let q = asked(&pilot, n).await;
            let at = Instant::now();
            assert!(answers.give(q.number, true));
            at
        };
        let (decision, at) = tokio::join!(decided, answer);
        took.push(at.elapsed());
        assert_eq!(decision, Decision::Allow);
    }
    took.sort();
    let median = took[took.len() / 2];
    eprintln!("answer to decision: median {median:?}, slowest {:?}", took[took.len() - 1]);
    assert!(median < Duration::from_millis(50), "an answer should not wait for the next look ({median:?})");
}

#[tokio::test]
async fn a_question_nobody_watches_any_more_gets_the_rules_answer_after_the_grace() {
    let pilot = Arc::new(FakePilot::default());
    pilot.watched.store(true, Ordering::SeqCst);
    let answers = Answers::default();
    let a = PilotedApprover { grace: Duration::from_millis(300), ..approver(&pilot, &answers) };
    let req = bash("rm -rf target");
    let started = Instant::now();
    let decided = a.decide(&req);
    let leave = async {
        asked(&pilot, 1).await;
        pilot.watched.store(false, Ordering::SeqCst);
    };
    let (decision, ()) = tokio::join!(decided, leave);
    let took = started.elapsed();
    assert!(matches!(decision, Decision::Deny { ref reason } if !reason.contains("said no")), "the rule's own refusal: {decision:?}");
    assert!(took >= Duration::from_millis(300) && took < Duration::from_secs(2), "{took:?}");
    assert!(answers.awaited().is_empty(), "nothing waits once the rule answered");
    assert!(pilot.cleared.load(Ordering::SeqCst) >= 1, "the card came down");
}

#[tokio::test]
async fn a_question_a_brief_look_away_does_not_drop() {
    let pilot = Arc::new(FakePilot::default());
    pilot.watched.store(true, Ordering::SeqCst);
    let answers = Answers::default();
    let a = PilotedApprover { grace: Duration::from_millis(600), ..approver(&pilot, &answers) };
    let req = bash("rm -rf target");
    let decided = a.decide(&req);
    let blink = async {
        let q = asked(&pilot, 1).await;
        pilot.watched.store(false, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(350)).await;
        pilot.watched.store(true, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(700)).await;
        assert!(answers.give(q.number, true), "still waiting after the person came back");
    };
    let (decision, ()) = tokio::join!(decided, blink);
    assert_eq!(decision, Decision::Allow);
}

#[tokio::test]
async fn a_late_or_repeated_answer_is_dropped_and_a_dropped_call_waits_no_more() {
    let pilot = Arc::new(FakePilot::default());
    pilot.watched.store(true, Ordering::SeqCst);
    let answers = Answers::default();
    let a = approver(&pilot, &answers);
    let req = bash("rm -rf target");
    assert!(!answers.give(7, true), "no question 7");
    let decided = a.decide(&req);
    let answer = async {
        let q = asked(&pilot, 1).await;
        assert!(answers.give(q.number, false));
        assert!(!answers.give(q.number, true), "the second answer to the same question is dropped");
    };
    let (decision, ()) = tokio::join!(decided, answer);
    assert!(matches!(decision, Decision::Deny { .. }));

    {
        let decided = a.decide(&req);
        tokio::pin!(decided);
        tokio::select! {
            _ = &mut decided => panic!("nobody answered"),
            _ = asked(&pilot, 2) => {}
        }
        assert_eq!(answers.awaited(), vec![2]);
    }
    assert!(answers.awaited().is_empty(), "a dropped call leaves nothing waiting");
    assert!(!answers.give(2, true));
}

/// Rules that refuse for want of someone to ask, but in auto mode as auto mode does.
struct ByLeave(Arc<Mutex<Leave>>);

impl Approver for ByLeave {
    fn decide<'a>(&'a self, _: &'a PermissionRequest) -> std::pin::Pin<Box<dyn std::future::Future<Output = Decision> + Send + 'a>> {
        let auto = *self.0.lock().unwrap() == Leave::All;
        let reason = if auto { "auto mode refused it" } else { kael_backend::NO_ONE_TO_ASK };
        Box::pin(std::future::ready(Decision::Deny { reason: reason.into() }))
    }
}

#[tokio::test]
async fn in_auto_mode_the_person_watching_is_not_asked_and_an_open_question_ends() {
    let pilot = Arc::new(FakePilot::default());
    pilot.watched.store(true, Ordering::SeqCst);
    let (answers, now) = (Answers::default(), Arc::new(Mutex::new(Leave::Usual)));
    let read = now.clone();
    let a = PilotedApprover { rules: Arc::new(ByLeave(now.clone())), leave: Arc::new(move || *read.lock().unwrap()), ..approver(&pilot, &answers) };
    let req = bash("rm -rf target");
    let decided = a.decide(&req);
    let person = async {
        asked(&pilot, 1).await;
        *now.lock().unwrap() = Leave::All;
        Instant::now()
    };
    let (decision, switched) = tokio::join!(decided, person);
    assert!(switched.elapsed() < Duration::from_secs(2), "it does not wait out the grace");
    assert_eq!(decision, Decision::Deny { reason: "auto mode refused it".into() }, "the rules answer again, as they do in auto mode");
    assert!(pilot.cleared.load(Ordering::SeqCst) >= 1 && answers.awaited().is_empty(), "the card came down");

    a.decide(&req).await;
    let unasked = PilotedApprover { rules: Arc::new(kael_backend::NoApprover), leave: Arc::new(|| Leave::All), ..approver(&pilot, &answers) };
    assert!(matches!(unasked.decide(&req).await, Decision::Deny { .. }), "whatever the rules refuse, also a read-only worker's");
    assert_eq!(pilot.asked.lock().unwrap().len(), 1, "watching or not, nobody is asked in auto mode");
}

/// A script for a CLI that cannot take a message mid-turn: the first run hangs (until it is
/// cut), every later run finishes at once. `marker` tells the runs apart.
fn hangs_once(name: &str) -> (&'static str, PathBuf) {
    let marker = std::env::temp_dir().join(format!("jev-pilot-{name}-{}", std::process::id()));
    let _ = std::fs::remove_file(&marker);
    let script = format!("if [ -e '{m}' ]; then printf 'TOOL:Edit a.rs\\nFIN:redone\\n'; else touch '{m}'; sleep 5; fi", m = marker.display());
    (Box::leak(script.into_boxed_str()), marker)
}

#[tokio::test]
async fn a_steerable_worker_takes_the_message_in_its_running_turn() {
    let pilot = Arc::new(FakePilot::default());
    pilot.queued.lock().unwrap().push_back(PilotMessage::Say("also run clippy".into()));
    let r = piloted(rig(&[Claude], TaskType::Feature), &pilot);
    let script: &'static str = Box::leak(format!("{STEERS}while read -r l; do case \"$l\" in MSG:*) echo \"ECHO:${{l#MSG:}}\"; printf 'TOOL:Edit a.rs\\nFIN:took it\\n'; exit 0;; esac; done").into_boxed_str());
    r.scripts.lock().unwrap().insert(Claude, script);
    let started = Instant::now();
    let out = r.d.delegate(brief("fix the importer")).await;
    assert!(out.ok, "{:?}", out.error);
    assert_eq!(r.started.lock().unwrap().len(), 1, "no restart: the message went into the turn");
    assert!(started.elapsed() < Duration::from_secs(4));
}

#[tokio::test]
async fn messages_sent_together_restart_a_worker_once_with_all_of_them() {
    let (script, marker) = hangs_once("together");
    let pilot = Arc::new(FakePilot::default());
    pilot.queued.lock().unwrap().extend([PilotMessage::Say("use the old parser".into()), PilotMessage::Say("and keep the tests".into())]);
    let r = piloted(rig(&[Grok], TaskType::Feature), &pilot);
    r.scripts.lock().unwrap().insert(Grok, script);
    let out = r.d.delegate(brief("fix the importer")).await;
    let _ = std::fs::remove_file(&marker);
    assert!(out.ok, "{:?}", out.error);
    let started = r.started.lock().unwrap().clone();
    assert_eq!(started.len(), 2, "one restart for both");
    assert!(started[1].3.ends_with("use the old parser\n\nand keep the tests"), "{}", started[1].3);
}

#[tokio::test]
async fn a_stop_sent_with_a_message_stops_and_does_not_restart() {
    let (script, marker) = hangs_once("stop-wins");
    let pilot = Arc::new(FakePilot::default());
    pilot.queued.lock().unwrap().extend([PilotMessage::Say("use the old parser".into()), PilotMessage::Restart, PilotMessage::Stop]);
    let r = piloted(rig(&[Grok], TaskType::Feature), &pilot);
    r.scripts.lock().unwrap().insert(Grok, script);
    let out = r.d.delegate(brief("fix the importer")).await;
    let _ = std::fs::remove_file(&marker);
    assert!(!out.ok);
    assert!(out.error.as_deref().is_some_and(|e| e.contains("stopped")), "{:?}", out.error);
    assert_eq!(r.started.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_restart_with_no_message_starts_over_from_the_brief_even_on_a_steerable_cli() {
    let (script, marker) = hangs_once("fresh");
    let script: &'static str = Box::leak(format!("{STEERS}{script}").into_boxed_str());
    let pilot = Arc::new(FakePilot::default());
    pilot.queued.lock().unwrap().push_back(PilotMessage::Restart);
    let r = piloted(rig(&[Codex], TaskType::Feature), &pilot);
    r.scripts.lock().unwrap().insert(Codex, script);
    let out = r.d.delegate(brief("fix the importer")).await;
    let _ = std::fs::remove_file(&marker);
    assert!(out.ok, "{:?}", out.error);
    let started = r.started.lock().unwrap().clone();
    assert_eq!(started.len(), 2);
    assert!(started[1].3.starts_with(&started[0].3) && started[1].3.contains("fresh start"), "{}", started[1].3);
    assert!(pilot.cleared.load(Ordering::SeqCst) >= 1, "a question the cut run left is taken down");
}

/// Lets the first look through and nothing after it, as when the person turns local-only mode on.
#[derive(Default)]
struct KeptSince(std::sync::atomic::AtomicBool);

impl WorkerPolicy for KeptSince {
    fn screen(&self, repo: &Path, outgoing: &str, brief: &str) -> Screen {
        if self.0.swap(true, Ordering::SeqCst) {
            return Screen { permitted: Vec::new(), refusal: "local-only mode is on".into(), judge_prompt: None };
        }
        OpenPolicy.screen(repo, outgoing, brief)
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
async fn a_restart_is_not_sent_once_the_person_keeps_everything_here() {
    let (script, marker) = hangs_once("kept-since");
    let pilot = Arc::new(FakePilot::default());
    pilot.queued.lock().unwrap().push_back(PilotMessage::Restart);
    let mut r = piloted(rig(&[Grok], TaskType::Feature), &pilot);
    r.d.policy = Arc::new(KeptSince::default());
    r.scripts.lock().unwrap().insert(Grok, script);
    let out = r.d.delegate(brief("fix the importer")).await;
    let _ = std::fs::remove_file(&marker);
    assert!(!out.ok && out.error.as_deref().is_some_and(|e| e.contains("local-only mode is on")), "{:?}", out.error);
    assert_eq!(r.started.lock().unwrap().len(), 1);
}

/// Lets every brief through, and keeps any message that mentions a secret from every provider.
struct NoSecrets;

impl WorkerPolicy for NoSecrets {
    fn screen(&self, repo: &Path, outgoing: &str, brief: &str) -> Screen {
        if outgoing.contains("secret") {
            return Screen { permitted: Vec::new(), refusal: "it names a secret".into(), judge_prompt: None };
        }
        OpenPolicy.screen(repo, outgoing, brief)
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
async fn a_message_the_privacy_screen_refuses_never_reaches_the_worker() {
    let pilot = Arc::new(FakePilot::default());
    pilot.queued.lock().unwrap().push_back(PilotMessage::Say("paste the secret token in".into()));
    let mut r = piloted(rig(&[Grok], TaskType::Feature), &pilot);
    r.d.policy = Arc::new(NoSecrets);
    r.scripts.lock().unwrap().insert(Grok, "sleep 0.8; printf 'TOOL:Edit a.rs\\nFIN:did the piece\\n'");
    let out = r.d.delegate(brief("fix the importer")).await;
    assert!(out.ok, "{:?}", out.error);
    let started = r.started.lock().unwrap().clone();
    assert_eq!(started.len(), 1, "no restart carrying it");
    assert!(!started[0].3.contains("secret"));
}

/// The first message stays away from the worker, also when it starts over with the second one,
/// and the work merges as ever.
#[tokio::test]
async fn a_refused_message_never_reaches_the_worker_and_does_not_hold_its_work_up() {
    let secret = ("paste the secret token in", "use the other path");
    for (provider, (refused, again)) in [(ProviderId::OpenCodeGo, ("press escape closes the modal", "press esc closes the modal")), (Grok, secret), (Claude, secret)] {
        let (script, marker) = hangs_once("refused");
        let pilot = Arc::new(FakePilot::default());
        pilot.queued.lock().unwrap().extend([PilotMessage::Say(refused.into()), PilotMessage::Say(again.into()), PilotMessage::Restart]);
        let mut r = piloted(tested(rig(&[provider], TaskType::Feature), CheckRun::Passed).0, &pilot);
        r.d.policy = Arc::new(NoSecrets);
        r.scripts.lock().unwrap().insert(provider, script);
        let out = r.d.delegate(brief("fix the importer")).await;
        let _ = std::fs::remove_file(&marker);
        let started = r.started.lock().unwrap().clone();
        assert_eq!((started.len(), started[1].3.contains(again)), (2, true), "{provider}: started over");
        assert!(started.iter().all(|s| !s.3.contains(refused)), "{provider}: {}", started[1].3);
        assert!(matches!(out.landing, Landing::AutoMerged { .. }), "{provider}: {:?}", out.landing);
        assert!(!out.render().contains(refused), "the planner may not read it either: {}", out.render());
    }
}

#[tokio::test]
async fn a_worker_steered_through_the_real_files_takes_the_message_and_leaves_no_files() {
    use crate::infrastructure::worker_pilot_file::{pilot_dir, send, FilePilot};
    let state = std::env::temp_dir().join(format!("jev-pilot-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&state);
    let r = rig(&[Claude], TaskType::Feature);
    let r = Rig { d: r.d.with_pilot(Arc::new(FilePilot::new(&state))).with_idle_timeout(Duration::from_secs(30)), ..r };
    let script: &'static str = Box::leak(format!("{STEERS}while read -r l; do case \"$l\" in MSG:*) echo \"ECHO:${{l#MSG:}}\"; printf 'TOOL:Edit a.rs\\nFIN:took it\\n'; exit 0;; esac; done").into_boxed_str());
    r.scripts.lock().unwrap().insert(Claude, script);
    let run = r.d.delegate(brief("fix the importer"));
    let person = async {
        let dir = loop {
            if let Some(s) = r.started.lock().unwrap().first() {
                break s.2.clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        let id = dir.file_name().unwrap().to_string_lossy().into_owned();
        send(&state, &id, &PilotMessage::Say("also run clippy".into())).unwrap();
        id
    };
    let (out, id) = tokio::join!(run, person);
    assert!(out.ok, "{:?}", out.error);
    assert_eq!(r.started.lock().unwrap().len(), 1);
    let left: Vec<_> = std::fs::read_dir(pilot_dir(&state)).map(|d| d.flatten().map(|e| e.file_name()).collect()).unwrap_or_default();
    assert!(left.is_empty(), "{id}'s files should go with it: {left:?}");
    let late = send(&state, &id, &PilotMessage::Say("one more thing".into())).unwrap_err();
    assert_eq!(late.kind(), std::io::ErrorKind::NotConnected, "a message after the run is refused, not lost quietly");
    let left: Vec<_> = std::fs::read_dir(pilot_dir(&state)).map(|d| d.flatten().map(|e| e.file_name()).collect()).unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn messages_typed_a_moment_apart_cost_one_restart_not_one_each() {
    let (script, marker) = hangs_once("typed-apart");
    let pilot = Arc::new(FakePilot::default());
    let r = piloted(rig(&[Grok], TaskType::Feature), &pilot);
    r.scripts.lock().unwrap().insert(Grok, script);
    let typist = pilot.clone();
    tokio::spawn(async move {
        for text in ["use the old parser", "and keep the tests", "and no new crates"] {
            typist.queued.lock().unwrap().push_back(PilotMessage::Say(text.into()));
            tokio::time::sleep(Duration::from_millis(700)).await;
        }
    });
    let out = r.d.delegate(brief("fix the importer")).await;
    let _ = std::fs::remove_file(&marker);
    assert!(out.ok, "{:?}", out.error);
    let started = r.started.lock().unwrap().clone();
    assert_eq!(started.len(), 2, "one restart for the three messages");
    assert!(started[1].3.ends_with("use the old parser\n\nand keep the tests\n\nand no new crates"), "{}", started[1].3);
}

/// A run that finishes on its own after a moment the first time (never reading a message),
/// and at once every later time.
fn finishes_soon(name: &str, steers: bool) -> (&'static str, PathBuf) {
    let marker = std::env::temp_dir().join(format!("jev-pilot-{name}-{}", std::process::id()));
    let _ = std::fs::remove_file(&marker);
    let script = format!(
        "{}if [ -e '{m}' ]; then printf 'TOOL:Edit b.rs\\nFIN:did that too\\n'; else touch '{m}'; sleep 0.7; printf 'TOOL:Edit a.rs\\nFIN:done\\n'; fi",
        if steers { STEERS } else { "" },
        m = marker.display()
    );
    (Box::leak(script.into_boxed_str()), marker)
}

#[tokio::test]
async fn a_message_a_steerable_worker_finished_too_soon_to_read_carries_it_on() {
    let (script, marker) = finishes_soon("late-steer", true);
    let pilot = Arc::new(FakePilot::default());
    pilot.queued.lock().unwrap().push_back(PilotMessage::Say("also update the docs".into()));
    let r = piloted(rig(&[Claude], TaskType::Feature), &pilot);
    r.scripts.lock().unwrap().insert(Claude, script);
    let out = r.d.delegate(brief("fix the importer")).await;
    let _ = std::fs::remove_file(&marker);
    assert!(out.ok, "{:?}", out.error);
    let started = r.started.lock().unwrap().clone();
    assert_eq!(started.len(), 2, "it went on with the message it never read");
    assert_eq!(started[0].2, started[1].2, "in the same worktree");
    assert!(started[1].3.contains("finished a pass at it") && started[1].3.ends_with("also update the docs"), "{}", started[1].3);
}

#[tokio::test]
async fn a_held_message_still_reaches_a_worker_that_finished_before_the_person_went_quiet() {
    let (script, marker) = finishes_soon("late-held", false);
    let pilot = Arc::new(FakePilot::default());
    pilot.queued.lock().unwrap().push_back(PilotMessage::Say("also update the docs".into()));
    let r = piloted(rig(&[Grok], TaskType::Feature), &pilot);
    r.scripts.lock().unwrap().insert(Grok, script);
    let out = r.d.delegate(brief("fix the importer")).await;
    let _ = std::fs::remove_file(&marker);
    assert!(out.ok, "{:?}", out.error);
    let started = r.started.lock().unwrap().clone();
    assert_eq!(started.len(), 2);
    assert!(started[1].3.ends_with("also update the docs"), "{}", started[1].3);
}

#[tokio::test]
async fn a_restart_sent_with_a_message_to_a_steerable_worker_restarts_with_the_message() {
    let (script, marker) = hangs_once("steer-restart");
    let script: &'static str = Box::leak(format!("{STEERS}{script}").into_boxed_str());
    let pilot = Arc::new(FakePilot::default());
    pilot.queued.lock().unwrap().extend([PilotMessage::Say("use the old parser".into()), PilotMessage::Restart]);
    let r = piloted(rig(&[Codex], TaskType::Feature), &pilot);
    r.scripts.lock().unwrap().insert(Codex, script);
    let out = r.d.delegate(brief("fix the importer")).await;
    let _ = std::fs::remove_file(&marker);
    assert!(out.ok, "{:?}", out.error);
    let started = r.started.lock().unwrap().clone();
    assert_eq!(started.len(), 2);
    assert!(started[1].3.ends_with("use the old parser") && !started[1].3.contains("fresh start"), "the message was not lost with the cut run: {}", started[1].3);
}

#[tokio::test]
async fn a_worker_that_finished_with_nothing_unread_is_not_run_again() {
    let (script, marker) = finishes_soon("nothing-left", true);
    let pilot = Arc::new(FakePilot::default());
    let r = piloted(rig(&[Claude], TaskType::Feature), &pilot);
    r.scripts.lock().unwrap().insert(Claude, script);
    let out = r.d.delegate(brief("fix the importer")).await;
    let _ = std::fs::remove_file(&marker);
    assert!(out.ok, "{:?}", out.error);
    assert_eq!(r.started.lock().unwrap().len(), 1);
}

/// A test runner that signals once it starts, then polls `stop()` until stopped or `limit` passes.
struct StoppableChecks {
    started: Arc<AtomicBool>,
    calls: Arc<AtomicUsize>,
    limit: Duration,
}

impl Checks for StoppableChecks {
    fn test_command(&self, _dir: &Path) -> Option<String> {
        Some("npm test".into())
    }
    fn run(&self, _dir: &Path, _command: &str, stop: &dyn Fn() -> bool) -> CheckRun {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.started.store(true, Ordering::SeqCst);
        let until = Instant::now() + self.limit;
        while Instant::now() < until {
            if stop() {
                return CheckRun::Stopped;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        CheckRun::Passed
    }
}

#[tokio::test]
async fn a_worker_stays_running_during_verify_and_can_be_stopped_while_tests_run() {
    let pilot = Arc::new(FakePilot::default());
    let started = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let mut r = piloted(rig(&[Claude], TaskType::Feature), &pilot);
    r.d = r.d.with_checks(Box::new(StoppableChecks { started: started.clone(), calls: calls.clone(), limit: Duration::from_secs(5) }));
    let d = Arc::new(r.d);
    let wt = r.wt;
    let run = {
        let d = Arc::clone(&d);
        tokio::spawn(async move { d.delegate(brief("fix it")).await })
    };
    while !started.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(lock(&d.live).values().any(|w| w.running), "worker stays running while its tests execute");
    let t0 = Instant::now();
    pilot.queued.lock().unwrap().push_back(PilotMessage::Stop);
    let out = run.await.unwrap();
    assert!(t0.elapsed() < Duration::from_secs(3), "test run was cut promptly: {:?}", t0.elapsed());
    assert!(!out.ok);
    assert!(out.error.as_deref().is_some_and(|e| e.contains("stopped") && e.contains("nothing of its work was kept")), "{:?}", out.error);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(wt.removed.lock().unwrap().len(), 1, "its worktree was removed");
    assert_eq!(pilot.finished.lock().unwrap().len(), 1, "its pilot inbox was cleaned up");
}

#[tokio::test]
async fn a_worker_waiting_for_the_verify_gate_can_be_stopped_immediately() {
    let pilot = Arc::new(FakePilot::default());
    let gate = Arc::new(tokio::sync::Semaphore::new(1));
    let _held = gate.acquire().await.unwrap();
    let started = Arc::new(AtomicBool::new(false));
    let calls = Arc::new(AtomicUsize::new(0));
    let mut r = piloted(rig(&[Claude], TaskType::Feature), &pilot);
    r.d = r
        .d
        .with_verify_gate(gate.clone())
        .with_checks(Box::new(StoppableChecks { started, calls: calls.clone(), limit: Duration::from_secs(5) }));
    let d = Arc::new(r.d);
    let wt = r.wt;
    let run = {
        let d = Arc::clone(&d);
        tokio::spawn(async move { d.delegate(brief("fix it")).await })
    };
    while r.started.lock().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(lock(&d.live).values().any(|w| w.running), "worker stays running while queued for tests");
    let t0 = Instant::now();
    pilot.queued.lock().unwrap().push_back(PilotMessage::Stop);
    let out = run.await.unwrap();
    assert!(t0.elapsed() < Duration::from_secs(2), "queued verify was stopped without waiting for the gate");
    assert!(!out.ok);
    assert!(out.error.as_deref().is_some_and(|e| e.contains("stopped")), "{:?}", out.error);
    assert_eq!(calls.load(Ordering::SeqCst), 0, "tests never started");
    assert_eq!(wt.removed.lock().unwrap().len(), 1);
    assert_eq!(pilot.finished.lock().unwrap().len(), 1);
}
