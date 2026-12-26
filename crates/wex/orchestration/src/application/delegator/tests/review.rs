use super::*;

#[tokio::test]
async fn the_result_lists_every_file_but_shows_only_whole_files_that_fit() {
    let patch = format!("{}{}{}", file_patch("a.rs", "a", &["b"]), big_patch("big.rs", 30_000), file_patch("c.rs", "a", &["b"]));
    let r = rig_on(FakeWorktrees::new().with_patch(patch), &[Claude], TaskType::Feature);
    let res = r.d.delegate(brief("x")).await;
    assert_eq!(res.files_changed(), ["a.rs", "big.rs", "c.rs"], "the stat list is never cut short");
    assert_eq!(res.shown, ["a.rs", "c.rs"]);
    assert!(!res.diff.contains("big.rs") && res.diff.contains("c.rs") && !res.diff.contains("truncated"));
    let text = res.render();
    assert!(text.contains("big.rs +300 -1") && text.contains("NOT SHOWN here") && text.contains(&format!("show_diff({}, file)", res.worker_id)), "{text}");
}

#[tokio::test]
async fn merge_refuses_what_the_planner_has_not_seen_and_files_lets_the_seen_ones_through() {
    let patch = format!("{}{}{}", file_patch("a.rs", "a", &["b"]), big_patch("big.rs", 30_000), file_patch("c.rs", "a", &["b"]));
    let r = rig_on(FakeWorktrees::new().with_patch(patch), &[Claude], TaskType::Feature);
    let id = r.d.delegate(brief("x")).await.worker_id;
    let err = r.d.merge(&id, None).await.unwrap_err();
    assert!(err.contains("big.rs") && err.contains("show_diff") && err.contains("`files`") && err.contains("a.rs, c.rs"), "{err}");
    assert!(!err.contains("not seen in full: a.rs"), "only the unseen file is named: {err}");
    assert!(r.wt.applied.lock().unwrap().is_empty(), "nothing was applied");
    let err = r.d.merge(&id, Some(vec!["big.rs".into()])).await.unwrap_err();
    assert!(err.contains("none of the requested files has been shown"), "{err}");
    assert!(r.d.merge(&id, Some(vec!["nope.rs".into()])).await.unwrap_err().contains("no file `nope.rs`"));
    assert!(r.d.merge(&id, Some(vec![])).await.unwrap_err().contains("`files` is empty"));
    let msg = r.d.merge(&id, Some(vec!["a.rs".into(), "c.rs".into(), "a.rs".into()])).await.unwrap();
    assert!(msg.contains("a.rs, c.rs") && msg.contains("Not merged yet") && msg.contains("big.rs"), "{msg}");
    let applied = r.wt.applied.lock().unwrap().clone();
    assert_eq!(applied.len(), 1);
    assert!(applied[0].contains("a/a.rs") && applied[0].contains("a/c.rs") && !applied[0].contains("big.rs"), "only those files' hunks");
    assert!(r.wt.removed.lock().unwrap().is_empty(), "the worker is kept for the rest");
    assert!(r.d.merge(&id, None).await.unwrap_err().contains("big.rs"));
    let page = r.d.show_diff(&id, Some("big.rs"), 0).await.unwrap();
    assert!(page.contains("characters 0-20000 of 30") && page.contains("[more: call show_diff") && page.contains("offset 20000"), "{}", &page[page.len() - 300..]);
    assert!(r.d.merge(&id, None).await.is_err(), "one page of a two-page file is not the whole file");
    let page = r.d.show_diff(&id, Some("big.rs"), 20_000).await.unwrap();
    assert!(page.contains("[end]") && page.contains("Every file has now been shown in full"));
    let msg = r.d.merge(&id, None).await.unwrap();
    assert!(msg.starts_with(&format!("merged worker {id}: big.rs")), "{msg}");
    assert!(!r.wt.applied.lock().unwrap()[1].contains("a/a.rs"), "files merged before are not applied twice");
    assert_eq!(r.wt.removed.lock().unwrap().len(), 1, "nothing left: the worktree is gone");
}

#[tokio::test]
async fn show_diff_pages_the_whole_diff_and_a_skipped_page_does_not_count_as_seen() {
    let patch = format!("{}{}", big_patch("big.rs", 30_000), file_patch("z.rs", "a", &["b"]));
    let r = rig_on(FakeWorktrees::new().with_patch(patch), &[Claude], TaskType::Feature);
    let id = r.d.delegate(brief("x")).await.worker_id;
    r.d.show_diff(&id, Some("big.rs"), 20_000).await.unwrap();
    assert!(r.d.merge(&id, Some(vec!["big.rs".into()])).await.unwrap_err().contains("not seen in full"));
    let first = r.d.show_diff(&id, None, 0).await.unwrap();
    assert!(first.contains("characters 0-20000 of 3") && first.contains("Not yet shown in full: big.rs"), "{first}");
    let second = r.d.show_diff(&id, None, 20_000).await.unwrap();
    assert!(second.contains("Every file has now been shown in full"), "{second}");
    assert!(r.d.merge(&id, None).await.unwrap().contains("big.rs, z.rs"));
    let id = r.d.delegate(brief("y")).await.worker_id;
    assert!(r.d.show_diff(&id, Some("nope.rs"), 0).await.unwrap_err().contains("changed no file `nope.rs`"));
    assert!(r.d.show_diff(&id, None, 999_999).await.unwrap_err().contains("past the end"));
    assert!(r.d.show_diff("w0-0", None, 0).await.unwrap_err().contains("unknown worker id"));
}

/// The delegator of a conversation whose person picked `mode` (`None`: Kael wrote none down).
fn in_mode(r: Rig, mode: Option<&str>, name: &str) -> (Rig, PathBuf) {
    let state = temp_dir(name);
    let file = crate::domain::leave::mode_file(&state, "conv");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    if let Some(mode) = mode {
        std::fs::write(&file, mode).unwrap();
    }
    let records = Arc::new(Store { dir: state.join("workers") });
    (Rig { d: r.d.with_records(records).with_session(Some("conv".into())), ..r }, file)
}

#[tokio::test]
async fn in_ask_mode_tested_work_waits_for_the_planner_to_ask_the_person() {
    for (mode, merges) in [(Some("ask"), false), (Some("plan"), false), (Some("edit"), true), (Some("auto"), true), (None, false)] {
        let (r, _) = in_mode(tested(rig(&[Claude], TaskType::Feature), CheckRun::Passed).0, mode, "ask-mode");
        let res = r.d.delegate(brief("add a retry")).await;
        assert!(res.ok, "{:?}", res.error);
        assert_eq!(r.wt.applied.lock().unwrap().len(), usize::from(merges), "{mode:?}");
        if !merges {
            assert_eq!(res.landing, Landing::Review(ReviewReason::AskMode), "{mode:?}");
            assert!(!res.diff.is_empty(), "the planner reads it first");
            r.d.merge(&res.worker_id, None).await.unwrap();
            assert_eq!(r.wt.applied.lock().unwrap().len(), 1, "a yes merges it");
        }
    }
}

#[tokio::test]
async fn the_mode_counts_when_the_work_lands_and_not_when_it_was_handed_out() {
    let (r, file) = in_mode(rig(&[Claude], TaskType::Feature), Some("auto"), "mode-change");
    let leave = r.d.leave_now();
    assert_eq!(leave(), Leave::All);
    std::fs::write(&file, "ask").unwrap();
    assert_eq!(leave(), Leave::Asks);
    std::fs::remove_file(&file).unwrap();
    assert_eq!(leave(), Leave::Asks, "Kael writes it before a planner starts, so its lack means another folder");
}

/// Hears the mode each run was started in, and how far its rules let it go at each question.
#[derive(Default)]
struct HeardLeave {
    starts: Mutex<Vec<Leave>>,
    calls: Arc<Mutex<Vec<Leave>>>,
}

impl WorkerPolicy for HeardLeave {
    fn screen(&self, repo: &Path, outgoing: &str, brief: &str) -> Screen {
        OpenPolicy.screen(repo, outgoing, brief)
    }
    fn outgoing(&self, prompt: &str, provider: ProviderId, model: &str, now_ms: u64) -> String {
        OpenPolicy.outgoing(prompt, provider, model, now_ms)
    }
    fn request(&self, dir: &Path, model: &str, prompt: String, read_only: bool, leave: Leave) -> kael_backend::TurnRequest {
        self.starts.lock().unwrap().push(leave);
        OpenPolicy.request(dir, model, prompt, read_only, leave)
    }
    fn approver(&self, _: &Path, _: bool, _: &Path, leave: LeaveNow, _: OnSkip) -> Arc<dyn kael_backend::Approver> {
        *self.calls.lock().unwrap() = vec![leave()];
        let calls = self.calls.clone();
        std::thread::spawn(move || {
            for _ in 0..30 {
                std::thread::sleep(Duration::from_millis(100));
                calls.lock().unwrap().push(leave());
            }
        });
        Arc::new(kael_backend::NoApprover)
    }
}

#[tokio::test]
async fn a_worker_is_started_again_when_auto_comes_on_and_keeps_autos_rules_when_it_goes_off() {
    for (first, then, starts) in [("ask", "auto", vec![Leave::Asks, Leave::All]), ("auto", "ask", vec![Leave::All])] {
        let marker = temp_dir(&format!("into-auto-{first}")).join("ran");
        let (mut r, file) = in_mode(rig(&[Claude], TaskType::Feature), Some(first), &format!("into-auto-{first}-state"));
        let policy = Arc::new(HeardLeave::default());
        r.d = r.d.with_idle_timeout(Duration::from_secs(30));
        r.d.policy = policy.clone();
        let script = format!("if [ -e '{m}' ]; then printf 'TOOL:Edit a.rs\\nFIN:went on\\n'; else touch '{m}'; sleep 3; printf 'TOOL:Edit a.rs\\nFIN:to its end\\n'; fi", m = marker.display());
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        r.scripts.lock().unwrap().insert(Claude, Box::leak(script.into_boxed_str()));
        let person = async {
            while !marker.exists() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            std::fs::write(&file, then).unwrap();
        };
        let (out, ()) = tokio::join!(r.d.delegate(brief("fix the importer")), person);
        assert!(out.ok, "{:?}", out.error);
        assert_eq!(*policy.starts.lock().unwrap(), starts, "{first}");
        let started = r.started.lock().unwrap().clone();
        if first == "ask" {
            assert!(started[1].3.contains("fix the importer") && started[1].3.contains("auto mode was turned on"), "{}", started[1].3);
            assert_eq!(started[0].2, started[1].2, "in the same worktree");
        } else {
            let heard = policy.calls.lock().unwrap().clone();
            assert!(heard[5..20].iter().all(|leave| *leave == Leave::All), "its CLI still asks about every command: {heard:?}");
        }
    }
}

#[tokio::test]
async fn show_report_persists_full_reports_and_pages_past_truncation() {
    let state = temp_dir("reports");
    let store = Arc::new(Store { dir: state.join("workers") });
    let wt = FakeWorktrees::new();
    let started: Started = Arc::new(Mutex::new(Vec::new()));
    let long_report = format!("{}{}", "A".repeat(20_000), "B".repeat(5_000));
    let tmp_script = state.join("long_report.sh");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(&tmp_script, format!("printf 'FIN:%s\\n' '{long_report}'\n")).unwrap();
    let script: &'static str = Box::leak(format!("sh '{}'", tmp_script.display()).into_boxed_str());
    let scripts: Scripts = Arc::new(Mutex::new(PROVIDERS.iter().map(|p| (*p, script)).collect()));
    let first = delegator_on(&wt, &[Claude], TaskType::Feature, &started, &scripts, &Modes::default()).with_records(store.clone());

    let res = first.delegate(DelegateRequest { read_only: true, ..brief("investigate") }).await;
    assert!(res.ok, "{:?}", res.error);
    assert!(res.summary.contains("report truncated: 21000 more characters not shown"), "{}", res.summary);
    assert!(res.summary.contains("show_report") && res.summary.contains(&res.worker_id) && res.summary.contains("offset 4000"), "{}", res.summary);

    let persisted = state.join("workers").join("reports").join(format!("{}.md", res.worker_id));
    assert_eq!(std::fs::read_to_string(&persisted).unwrap(), long_report);

    let tail_from_summary = first.show_report(&res.worker_id, 4_000).await.unwrap();
    assert!(tail_from_summary.contains("characters 4000-24000 of 25000") && tail_from_summary.contains("offset 24000"), "{tail_from_summary}");

    let page1 = first.show_report(&res.worker_id, 0).await.unwrap();
    assert!(page1.contains("characters 0-20000 of 25000") && page1.contains(&"A".repeat(20_000)) && page1.contains("[more: call show_report"), "{page1}");
    let page2 = first.show_report(&res.worker_id, 20_000).await.unwrap();
    assert!(page2.contains("characters 20000-25000 of 25000") && page2.contains(&"B".repeat(5_000)) && page2.contains("[end]"), "{page2}");

    let second = delegator_on(&wt, &[Claude], TaskType::Feature, &started, &scripts, &Modes::default()).with_records(store);
    let from_disk = second.show_report(&res.worker_id, 20_000).await.unwrap();
    assert!(from_disk.contains(&"B".repeat(5_000)) && from_disk.contains("[end]"));

    assert!(second.show_report(&res.worker_id, 25_000).await.unwrap_err().contains("past the end"));
    assert!(second.show_report("w0-0", 0).await.unwrap_err().contains("unknown worker id"));
}

#[tokio::test]
async fn show_report_rejects_running_worker_while_grilling_even_with_saved_pre_grill_report() {
    struct BlockingChecks {
        entered: Mutex<Option<std::sync::mpsc::Sender<()>>>,
        release: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
    }

    impl Checks for BlockingChecks {
        fn test_command(&self, _dir: &Path) -> Option<String> {
            Some("cargo test".into())
        }
        fn run(&self, _dir: &Path, _command: &str, _stop: &dyn Fn() -> bool) -> CheckRun {
            if let Some(tx) = self.entered.lock().unwrap().take() {
                let _ = tx.send(());
            }
            if let Some(rx) = self.release.lock().unwrap().take() {
                let _ = rx.recv();
            }
            CheckRun::Passed
        }
    }

    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let mut r = rig(&[Claude, Codex], TaskType::Feature);
    r.d = r.d.with_grill(GrillMode::On).with_checks(Box::new(BlockingChecks {
        entered: Mutex::new(Some(entered_tx)),
        release: Mutex::new(Some(release_rx)),
    }));
    let d = Arc::new(r.d);
    let task = tokio::spawn({
        let d = d.clone();
        async move { d.delegate(DelegateRequest { grill: GrillMode::On, ..brief("x") }).await }
    });

    tokio::task::spawn_blocking(move || entered_rx.recv().unwrap()).await.unwrap();
    let id = lock(&d.live).keys().next().unwrap().clone();
    assert!(lock(&d.reports).contains_key(&id), "pre-grill report was saved before grilling");
    let err = d.as_ref().show_report(&id, 0).await.unwrap_err();
    assert_eq!(err, format!("worker {id} is still running"));

    release_tx.send(()).unwrap();
    let res = task.await.unwrap();
    assert!(res.ok, "{:?}", res.error);
    let report = d.as_ref().show_report(&id, 0).await.unwrap();
    assert!(report.contains("did the piece"), "{report}");
}
