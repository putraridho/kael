use super::*;

const SLOW: &str = "sleep 0.4; printf 'FIN:did the piece\\n'";

/// Until task `id` has ended, without collecting it.
async fn ended(d: &Delegator, id: &str) {
    let mut rx = lock(&d.tasks)[&task_number(id).unwrap()].done.clone();
    let _ = rx.wait_for(|done| *done).await;
}

/// An idle limit that no `wait` of these tests comes near.
const PATIENT: Duration = Duration::from_secs(30);

#[tokio::test]
async fn start_returns_at_once_and_the_work_lands_only_when_waited_for() {
    let (r, _) = tested(rig(&[Claude], TaskType::Feature), CheckRun::Passed);
    r.scripts.lock().unwrap().insert(Claude, SLOW);
    let (d, wt) = (Arc::new(r.d.with_idle_timeout(PATIENT)), r.wt);
    let begun = Instant::now();
    let id = d.start(brief("add a retry"));
    assert_eq!(id, "t1");
    assert!(begun.elapsed() < Duration::from_millis(200), "start does not wait for the worker");
    ended(&d, &id).await;
    assert!(wt.applied.lock().unwrap().is_empty(), "tested, but nothing lands while the planner may be editing");
    let text = d.wait(None, None, false).await.unwrap();
    assert!(text.starts_with("task t1: worker ") && text.contains("done, auto-merged"), "{text}");
    assert_eq!(wt.applied.lock().unwrap().len(), 1, "landed by wait");
    assert!(d.wait(None, None, false).await.unwrap().contains("every task has been collected"), "each task is collected once");
    assert!(d.wait(Some(vec!["t1".into()]), None, false).await.unwrap_err().contains("unknown task `t1`"));
}

#[tokio::test]
async fn parallel_tasks_fan_out_and_one_wait_collects_them_all() {
    let r = rig_on(FakeWorktrees::slow(Duration::from_millis(100)), &[Claude, Codex], TaskType::Feature);
    let d = Arc::new(r.d.with_idle_timeout(PATIENT));
    let (a, b) = (d.start(brief("one")), d.start(brief("two")));
    assert_ne!(a, b);
    let text = d.wait(None, None, false).await.unwrap();
    assert!(text.contains("task t1: worker") && text.contains("task t2: worker"), "{text}");
    let providers: HashSet<_> = r.started.lock().unwrap().iter().map(|s| s.0).collect();
    assert_eq!(providers.len(), 2, "the second pick saw the first as running");
}

#[tokio::test]
async fn a_timed_wait_reports_what_ended_and_lists_the_rest() {
    let r = rig(&[Claude, Codex], TaskType::Feature);
    r.scripts.lock().unwrap().insert(Codex, SLOW);
    let d = Arc::new(r.d.with_idle_timeout(PATIENT));
    let (fast, slow) = (d.start(brief("one")), d.start(brief("two")));
    ended(&d, &fast).await;
    let text = d.wait(None, Some(Duration::ZERO), false).await.unwrap();
    assert!(text.contains(&format!("task {fast}: worker")), "{text}");
    assert!(text.contains(&format!("Still running after 0ms: {slow} (running for ")) && text.contains("Call wait again"), "{text}");
    let text = d.wait(Some(vec![slow.clone(), slow.clone()]), None, false).await.unwrap();
    assert!(text.starts_with(&format!("task {slow}: worker")) && !text.contains("Still running"), "named once, collected once: {text}");
}

#[tokio::test]
async fn wait_any_returns_as_soon_as_the_first_task_finishes() {
    let r = rig(&[Claude, Codex], TaskType::Feature);
    let folder = kael_testkit::temp_folder::Dir::new();
    let go = folder.path().join("go");
    let until_told = format!("until [ -e '{}' ]; do sleep 0.02; done; printf 'FIN:did the piece\\n'", go.display());
    r.scripts.lock().unwrap().insert(Codex, Box::leak(until_told.into_boxed_str()));
    let d = Arc::new(r.d.with_idle_timeout(PATIENT));
    let (fast, slow) = (d.start(brief("one")), d.start(brief("two")));
    let text = d.wait(None, None, true).await.unwrap();
    assert!(text.contains(&format!("task {fast}: worker")), "{text}");
    assert!(text.contains(&format!("Still running: {slow}")), "{text}");
    std::fs::write(&go, "").unwrap();
    let rest = d.wait(None, None, true).await.unwrap();
    assert!(rest.contains(&format!("task {slow}: worker")) && !rest.contains("Still running"), "{rest}");
}

#[tokio::test]
async fn wait_names_unknown_tasks_and_refuses_an_empty_list() {
    let d = Arc::new(rig(&[Claude], TaskType::Feature).d);
    assert!(d.wait(None, None, false).await.unwrap().contains("every task has been collected"));
    let open = d.start(brief("x"));
    let err = d.wait(Some(vec!["t99".into()]), None, false).await.unwrap_err();
    assert!(err.contains("unknown task `t99`") && err.contains(&format!("uncollected tasks: {open}")), "{err}");
    assert!(d.wait(Some(vec!["nonsense".into()]), None, false).await.is_err());
    assert!(d.wait(Some(vec![]), None, false).await.unwrap_err().contains("`task_ids` is empty"));
    assert!(d.wait(None, None, false).await.unwrap().contains("task t1"));
}

#[tokio::test]
async fn a_task_that_dies_is_reported_as_failed() {
    let d = Arc::new(rig(&[Claude], TaskType::Feature).d);
    let (tx, done) = tokio::sync::watch::channel(false);
    lock(&d.tasks).insert(7, Task { started_ms: NOW, done, outcome: Arc::default(), run: tokio::spawn(async {}).abort_handle(), grill: Default::default(), asked: Vec::new() });
    drop(tx);
    let text = d.wait(None, None, false).await.unwrap();
    assert!(text.starts_with("task t7: ") && text.contains("(no worker): FAILED") && text.contains("stopped unexpectedly"), "{text}");
}

#[tokio::test]
async fn a_detached_wait_dropped_while_it_waits_takes_nothing() {
    let (r, _) = tested(rig(&[Claude], TaskType::Feature), CheckRun::Passed);
    r.scripts.lock().unwrap().insert(Claude, SLOW);
    let (d, wt) = (Arc::new(r.d.with_idle_timeout(PATIENT)), r.wt);
    let id = d.start(brief("add a retry"));
    let waiting = tokio::spawn(Arc::clone(&d).wait_detached(None, None, false));
    tokio::time::sleep(Duration::from_millis(100)).await;
    waiting.abort();
    ended(&d, &id).await;
    assert!(wt.applied.lock().unwrap().is_empty(), "the dropped wait landed nothing");
    let text = d.wait(None, None, false).await.unwrap();
    assert!(text.starts_with("task t1: worker ") && text.contains("done, auto-merged"), "the next wait collects it: {text}");
}

#[tokio::test]
async fn a_detached_wait_dropped_while_it_lands_finishes_landing() {
    let (r, _) = tested(rig_on(FakeWorktrees::slow(Duration::from_millis(300)), &[Claude], TaskType::Feature), CheckRun::Passed);
    let (d, wt) = (Arc::new(r.d), r.wt);
    let id = d.start(brief("add a retry"));
    ended(&d, &id).await;
    let landing = tokio::spawn(Arc::clone(&d).wait_detached(None, None, false));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(!landing.is_finished(), "still applying");
    landing.abort();
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(wt.applied.lock().unwrap().len(), 1);
    assert!(!wt.removed.lock().unwrap().is_empty(), "the landed worker was cleaned up as after any auto-merge");
    assert!(d.wait(None, None, false).await.unwrap().contains("every task has been collected"));
}

/// A test runner that sleeps `delay` and records how many runs overlapped at once.
struct SlowChecks {
    delay: Duration,
    in_flight: Arc<InFlight>,
    ran: Arc<AtomicUsize>,
}

impl Checks for SlowChecks {
    fn test_command(&self, _dir: &Path) -> Option<String> {
        Some("npm test".into())
    }
    fn run(&self, _dir: &Path, _command: &str, _stop: &dyn Fn() -> bool) -> CheckRun {
        let _guard = self.in_flight.enter();
        self.ran.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(self.delay);
        CheckRun::Passed
    }
}

#[tokio::test]
async fn parallel_workers_run_their_tests_one_at_a_time() {
    let in_flight = Arc::new(InFlight::default());
    let ran = Arc::new(AtomicUsize::new(0));
    let mut r = rig(&[Claude, Codex, Gemini], TaskType::Feature);
    r.d = r.d.with_checks(Box::new(SlowChecks { delay: Duration::from_millis(120), in_flight: in_flight.clone(), ran: ran.clone() }));
    let d = Arc::new(r.d.with_idle_timeout(PATIENT));
    let _ = (d.start(brief("one")), d.start(brief("two")), d.start(brief("three")));
    let text = d.wait(None, None, false).await.unwrap();
    assert_eq!(ran.load(Ordering::SeqCst), 3, "every worker's tests ran");
    assert_eq!(in_flight.peak(), 1, "test suites never overlapped across parallel workers");
    assert_eq!(text.matches("done, auto-merged").count(), 3, "{text}");
}

#[tokio::test]
async fn delegators_sharing_a_verify_gate_run_their_tests_one_at_a_time() {
    let gate = Arc::new(tokio::sync::Semaphore::new(1));
    let in_flight = Arc::new(InFlight::default());
    let ran = Arc::new(AtomicUsize::new(0));
    let mut a = rig(&[Claude], TaskType::Feature);
    a.d = a
        .d
        .with_verify_gate(gate.clone())
        .with_checks(Box::new(SlowChecks { delay: Duration::from_millis(120), in_flight: in_flight.clone(), ran: ran.clone() }));
    let mut b = rig(&[Codex], TaskType::Feature);
    b.d = b
        .d
        .with_verify_gate(gate)
        .with_checks(Box::new(SlowChecks { delay: Duration::from_millis(120), in_flight: in_flight.clone(), ran: ran.clone() }));
    let (res_a, res_b) = tokio::join!(a.d.delegate(brief("one")), b.d.delegate(brief("two")));
    assert!(res_a.ok && res_b.ok);
    assert_eq!(ran.load(Ordering::SeqCst), 2);
    assert_eq!(in_flight.peak(), 1, "shared verify gate serialized tests across conversations");
}

/// What the records were last told of the open tasks.
#[derive(Default)]
struct Noted(Mutex<Vec<(String, crate::domain::open_tasks::OpenTasks)>>, std::sync::atomic::AtomicBool);

impl Records for Noted {
    fn save(&self, _s: &crate::domain::worker::Saved) {}
    fn remove(&self, _id: &str) {}
    fn load(&self) -> Vec<crate::domain::worker::Saved> {
        Vec::new()
    }
    fn note_tasks(&self, conversation: &str, tasks: &crate::domain::open_tasks::OpenTasks) {
        self.0.lock().unwrap().push((conversation.into(), tasks.clone()));
    }
    fn take_stop(&self, _conversation: &str) -> bool {
        self.1.swap(false, Ordering::SeqCst)
    }
}

#[tokio::test]
async fn a_planner_that_is_called_back_collects_what_ended_and_is_told_to_leave_the_rest() {
    let r = rig(&[Claude, Codex], TaskType::Feature);
    r.scripts.lock().unwrap().insert(Codex, SLOW);
    let noted = Arc::new(Noted::default());
    let d = Arc::new(r.d.with_records(noted.clone()).with_session(Some("conv".into())).with_idle_timeout(PATIENT));
    let now = || {
        let (conversation, tasks) = noted.0.lock().unwrap().last().cloned().unwrap();
        (conversation, tasks.running, tasks.ended, tasks.ready())
    };
    let (fast, slow) = (d.start(brief("one")), d.start(brief("two")));
    ended(&d, &fast).await;
    let begun = Instant::now();
    let text = d.collect_ended(None).await.unwrap();
    assert!(begun.elapsed() < Duration::from_millis(300), "it never waits for the slow one");
    assert!(text.contains(&format!("task {fast}: worker")) && text.contains(&format!("Still running: {slow}")), "{text}");
    assert!(text.contains("end your turn") && !text.contains("Call wait again"), "{text}");
    assert_eq!(now(), ("conv".into(), 1, 0, false));
    ended(&d, &slow).await;
    while !now().3 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(d.collect_ended(None).await.unwrap().contains(&format!("task {slow}: worker")));
    assert_eq!(now(), ("conv".into(), 0, 0, false), "nothing is left to call the planner back for");
    assert_eq!(noted.0.lock().unwrap().last().unwrap().1.planner, "claude:claude-opus-5-5");
}

#[tokio::test]
async fn stopping_one_task_ends_only_that_worker_and_says_what_runs_meanwhile() {
    let (r, wt) = {
        let r = rig(&[Claude, Codex], TaskType::Feature);
        let wt = r.wt.clone();
        (r, wt)
    };
    r.scripts.lock().unwrap().insert(Codex, "sleep 30; printf 'FIN:did the piece\\n'");
    let d = Arc::new(r.d);
    let (fast, slow) = (d.start(brief("one")), d.start(brief("two")));
    ended(&d, &fast).await;
    let running = d.collect_ended(Some(vec![slow.clone()])).await.unwrap();
    assert!(running.contains("Workers at work:") && running.contains("started") && running.contains("stop(task_id)"), "{running}");
    assert!(Delegator::stop(&d, &fast).unwrap_err().contains("has ended"), "an ended task is collected, not stopped");
    assert!(Delegator::stop(&d, "t99").unwrap_err().contains("unknown task"));
    assert!(Delegator::stop(&d, "nope").unwrap_err().contains("not a task id"));
    assert!(Delegator::stop(&d, &slow).unwrap().contains(&format!("stopped task {slow}")));
    while wt.removed.lock().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(wt.removed.lock().unwrap().len(), 1, "only the stopped worker's worktree goes");
    assert_eq!(d.task_counts(), crate::application::delegator::background::TaskCounts { running: 0, uncollected: 1 });
    let text = d.collect_ended(None).await.unwrap();
    assert!(text.contains(&format!("task {fast}: worker")) && !text.contains(&format!("task {slow}")), "{text}");
}

#[tokio::test]
async fn stopping_everything_ends_the_running_workers_and_collects_nothing() {
    let (r, wt) = { let r = rig(&[Claude, Codex], TaskType::Feature); let wt = r.wt.clone(); (r, wt) };
    r.scripts.lock().unwrap().insert(Codex, SLOW);
    let noted = Arc::new(Noted::default());
    let d = Arc::new(r.d.with_records(noted.clone()).with_session(Some("conv".into())).with_idle_timeout(PATIENT));
    let (fast, _slow) = (d.start(brief("one")), d.start(brief("two")));
    ended(&d, &fast).await;
    noted.1.store(true, Ordering::SeqCst);
    while d.task_counts() != Default::default() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    while wt.removed.lock().unwrap().is_empty() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(wt.removed.lock().unwrap().len(), 1, "the running one's worktree is gone, the finished one's is kept to merge by hand");
    let text = d.collect_ended(None).await.unwrap();
    assert!(text.contains("their changes are kept") && text.matches("\n- w").count() == 1, "the finished one can still be merged by hand: {text}");
    assert!(wt.applied.lock().unwrap().is_empty());
    let next = d.start(brief("three"));
    ended(&d, &next).await;
    let both = d.collect_ended(None).await.unwrap();
    assert!(both.contains(&format!("task {next}")), "new pieces run as ever: {both}");
    assert_eq!(both.matches("\n- w").count(), 1, "and the earlier one is still named, the new one once: {both}");
    for wait in [d.wait(None, None, false).await, d.wait(Some(vec!["t1".into()]), None, false).await] {
        assert!(wait.unwrap().contains("their changes are kept"), "a planner that waits hears of them too");
    }
}

#[tokio::test]
async fn finished_work_goes_to_the_next_server_and_one_that_cannot_have_it_never_says_there_is_none() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("delegator", "let-go");
    let store = || Arc::new(crate::infrastructure::worker_file::Store { dir: state.join("workers") });
    let server = || rig(&[Claude], TaskType::Feature).d.with_records(store()).with_session(Some("conv".into()));
    let first = Arc::new(server());
    let one = first.start(brief("one"));
    ended(&first, &one).await;
    assert!(first.collect_ended(None).await.unwrap().contains("waiting for your review"));
    let second = Arc::new(server());
    for said in [second.collect_ended(None).await, second.wait(None, None, false).await] {
        assert!(said.unwrap().contains("by another background process"), "the first still has it");
    }
    first.let_go().await;
    assert!(!first.keeps_work());
    let left = store().load();
    assert!(left.len() == 1 && left[0].owner.is_none(), "whoever comes next takes it over");
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn a_piece_keeps_to_what_its_own_request_ruled_out() {
    let r = rig(&[Claude, Codex], TaskType::Feature);
    let noted = Arc::new(Noted::default());
    let d = Arc::new(r.d.with_records(noted.clone()).with_session(Some("conv".into())));
    let ruled_out = |p| kael_catalog::domain::model_table::every_model_of(p).collect();
    d.replan("claude:claude-opus-5-5".into(), ruled_out(Codex), vec!["codex".into()], Default::default());
    let one = d.start(brief("one"));
    d.replan("claude:claude-opus-5-5".into(), Default::default(), Vec::new(), Default::default());
    ended(&d, &one).await;
    while !noted.0.lock().unwrap().last().unwrap().1.ready() {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let open = noted.0.lock().unwrap().last().unwrap().1.clone();
    assert_eq!(open.asked, ["codex"], "for the turn that collects it");
}
