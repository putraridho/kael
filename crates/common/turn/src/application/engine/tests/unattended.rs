//! Auto mode: nobody is there, so nothing waits. A call runs or is skipped, a question is the
//! model's own to answer, and the person finds the list when they are back.

use super::approval::{ask_engine_running, ask_turn, AskFake, Asked};
use super::*;
use kael_approval::domain::auto_skip::{by_auto, Refusal, Skipped, Why, BACK_NOTE, NOTE, SANDBOX_STOPPED};

/// Asks to run one command and says what it was told.
const PUSHES: &str = r#"read p; echo "ASK:Bash:git push --force"; read ans; echo "FIN:$ans""#;
const READS_A_KEY: &str = r#"read p; echo "ASK:Bash:cat ~/.ssh/id_rsa"; read ans; echo "FIN:$ans""#;
const PUSHES_AND_READS_A_KEY: &str = r#"read p; echo "ASK:Bash:git push --force; cat ~/.ssh/id_rsa"; read ans; echo "FIN:$ans""#;
const WRITES_A_HOOK: &str = r#"read p; echo "ASK:Bash:cp x .git/hooks/pre-commit"; read ans; echo "FIN:$ans""#;
const ASKS_WHICH: &str = r#"read p; echo 'QUESTIONS:q1'; read ans; echo "FIN:$ans""#;
const WANTS_A_FORM: &str = r#"read p; echo 'ELICIT:e1'; read ans; echo "FIN:$ans""#;

fn engine_in(name: &str, mode: Mode, script: &'static str) -> (Engine, PathBuf) {
    let (engine, dir) = ask_engine_running(&format!("unattended-{name}"), Box::new(move |_| Box::new(AskFake(script))));
    (engine.with_mode(mode).with_allowed_tools("").with_auto_guard(true), dir)
}

fn summaries(skipped: &[Skipped]) -> Vec<&str> {
    skipped.iter().map(|s| s.summary.as_str()).collect()
}

/// One turn in auto mode with a person nobody may ask.
async fn alone(name: &str, script: &'static str) -> (TurnReport, Asked, Engine) {
    let (mut engine, dir) = engine_in(name, Mode::Auto, script);
    let mut ui = Asked::default();
    let report = ask_turn(&mut engine, &mut ui).await;
    assert!(ui.questions.is_empty() && ui.asked_questions == 0 && ui.elicitations == 0, "{name}: somebody was asked");
    let _ = std::fs::remove_dir_all(&dir);
    (report, ui, engine)
}

#[tokio::test]
async fn a_call_auto_mode_may_not_make_is_skipped_at_once_and_the_turn_ends_with_the_list() {
    for (name, script, why, command) in [
        ("push", PUSHES, Why::CannotUndo, "git push --force"),
        ("key", READS_A_KEY, Why::Secret, "cat ~/.ssh/id_rsa"),
        ("hook", WRITES_A_HOOK, Why::RunsLater, "cp x .git/hooks/pre-commit"),
    ] {
        let (report, ui, engine) = alone(name, script).await;
        assert_eq!((report.status, report.attempts), (TurnStatus::Answered, 1), "{name}");
        assert!(by_auto(report.text.trim_start_matches("DENY:")), "{name}: the model is told why: {}", report.text);
        assert_eq!(summaries(&report.skipped), [command]);
        assert_eq!(report.skipped[0].why, why);
        assert_eq!(engine.skips().rows(), [(1, report.skipped[0].clone())]);
        assert!(ui.hints.iter().any(|h| h.contains("skipped") && h.contains(command)), "{:?}", ui.hints);
    }
}

#[tokio::test]
async fn the_persons_own_rules_allow_what_cannot_be_undone_and_nothing_else() {
    for (name, script, runs) in [("push", PUSHES, true), ("both", PUSHES_AND_READS_A_KEY, false), ("key", READS_A_KEY, false), ("hook", WRITES_A_HOOK, false)] {
        let (engine, dir) = engine_in(&format!("rules-{name}"), Mode::Auto, script);
        let mut engine = engine.with_allowed_tools("Bash(git push:*), Bash(cat:*), Bash(cp:*)");
        let report = ask_turn(&mut engine, &mut Asked::default()).await;
        assert_eq!((report.text == "ALLOW", report.skipped.is_empty()), (runs, runs), "{name}: {}", report.text);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[tokio::test]
async fn the_models_questions_are_its_own_to_answer_and_a_servers_form_is_declined() {
    let (report, ui, _) = alone("question", ASKS_WHICH).await;
    assert_eq!(report.text, "[PickYourself]");
    assert!(ui.hints.iter().any(|h| h.contains("Which?")), "{:?}", ui.hints);
    assert!(report.skipped.is_empty(), "a question is nothing the person can run later");

    let (report, ui, engine) = alone("form", WANTS_A_FORM).await;
    assert_eq!(report.text, "DECLINE");
    assert_eq!((report.skipped[0].tool.as_str(), report.skipped[0].why), ("lunagraph", Why::NeedsPerson));
    assert!(ui.hints.iter().any(|h| h.contains("Run command?")), "{:?}", ui.hints);
    assert_eq!(engine.skips().allow(1), None);
}

#[tokio::test]
async fn a_call_the_person_allowed_from_the_list_runs_once() {
    let (_, _, mut engine) = alone("allow", READS_A_KEY).await;
    let copy = engine.beside();
    std::fs::create_dir_all(engine.dir()).unwrap();
    copy.skips().allow(1).expect("on the list");
    let mut ui = Asked::default();
    let report = ask_turn(&mut engine, &mut ui).await;
    assert_eq!((report.text.as_str(), report.skipped.len()), ("ALLOW", 0));
    assert!(ui.hints.iter().any(|h| h.contains("allowed by you")), "{:?}", ui.hints);
    assert!(engine.skips().rows().is_empty(), "it ran");
    let report = ask_turn(&mut engine, &mut ui).await;
    assert_eq!(summaries(&report.skipped), ["cat ~/.ssh/id_rsa"], "the next one is skipped again");
    engine.skips().allow(2).expect("listed anew");
    engine.new_session();
    let report = ask_turn(&mut engine, &mut ui).await;
    assert_eq!(report.skipped.len(), 1, "a yes stays in its conversation");
    let _ = std::fs::remove_dir_all(engine.dir());
}

/// A person who looks at the first card and picks auto mode instead of answering it.
struct PicksAuto {
    to: tokio::sync::watch::Sender<crate::application::engine::Settings>,
    then: crate::application::engine::Settings,
    asked: usize,
    taken_down: usize,
    hints: Vec<String>,
}

impl PicksAuto {
    fn asked(&mut self) {
        self.asked += 1;
        self.to.send_replace(self.then.clone());
    }
}

impl Ui for PicksAuto {
    fn route(&mut self, _: &str) {}
    fn event(&mut self, e: &Event) {
        if let Event::Hint(h) = e {
            self.hints.push(h.clone());
        }
    }
    fn note(&mut self, _: &str) {}
    fn ask_permission(&mut self, _: &PermissionRequest, _: &Offer) -> Answer {
        self.asked();
        Box::pin(std::future::pending())
    }
    fn permission_settled_by_mode(&mut self, _: &PermissionRequest) {
        self.taken_down += 1;
    }
    fn ask_questions(&mut self, _: &kael_approval::domain::question::QuestionRequest) -> crate::application::ports::QuestionReply {
        self.asked();
        Box::pin(std::future::pending())
    }
    fn questions_withdrawn(&mut self, _: &kael_approval::domain::question::QuestionRequest) {
        self.taken_down += 1;
    }
    fn elicit(&mut self, _: &backend::ElicitationRequest) -> crate::application::ports::ElicitationReply {
        self.asked();
        Box::pin(std::future::pending())
    }
    fn elicitation_withdrawn(&mut self, _: &backend::ElicitationRequest) {
        self.taken_down += 1;
    }
}

/// `engine` hears of settings, and its person picks auto mode at the first card.
fn picks_auto(engine: &mut Engine) -> PicksAuto {
    let mut beside = engine.beside();
    let (to, news) = tokio::sync::watch::channel(beside.settings());
    engine.follow_settings(Some(news));
    beside.set_mode(Mode::Auto);
    PicksAuto { to, then: beside.settings(), asked: 0, taken_down: 0, hints: Vec::new() }
}

#[tokio::test]
async fn auto_mode_picked_while_a_card_is_open_settles_it_the_same_way() {
    let runs_tests = r#"read p; echo "ASK:Bash:cargo test --quiet"; read ans; echo "FIN:$ans""#;
    for (name, script, told, skipped) in [
        ("switch-safe", runs_tests, "ALLOW", 0),
        ("switch-key", READS_A_KEY, "DENY:Kael skipped this call: ", 1),
        ("switch-question", ASKS_WHICH, "[PickYourself]", 0),
        ("switch-form", WANTS_A_FORM, "DECLINE", 1),
    ] {
        let (mut engine, dir) = engine_in(name, Mode::Ask, script);
        let mut ui = picks_auto(&mut engine);
        let report = tokio::time::timeout(Duration::from_secs(8), ask_turn(&mut engine, &mut ui)).await.expect("nothing waits");
        assert!(report.text.starts_with(told), "{name}: {}", report.text);
        assert_eq!((ui.asked, ui.taken_down, report.skipped.len()), (1, 1, skipped), "{name}: {:?}", ui.hints);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[tokio::test]
async fn a_command_that_only_reads_does_not_wait_either_when_the_person_is_in_auto_mode() {
    for (name, script, told, skipped) in [
        ("reads-far", r#"read p; echo "ASK:Bash:cat /etc/hosts"; read ans; echo "FIN:$ans""#, "ALLOW", 0),
        ("reads-key", READS_A_KEY, "DENY:Kael skipped this call: ", 1),
        ("reads-changes", PUSHES, "DENY:Kael is in plan mode", 0),
        ("reads-plan", r#"read p; echo "ASK:ExitPlanMode:the plan"; read ans; echo "FIN:$ans""#, "DENY:This turn only reads", 0),
        ("reads-question", ASKS_WHICH, "[PickYourself]", 0),
    ] {
        let (mut engine, dir) = engine_in(name, Mode::Auto, script);
        engine.lend_mode(Mode::Plan);
        let mut ui = Asked::default();
        let report = ask_turn(&mut engine, &mut ui).await;
        assert!(report.text.starts_with(told), "{name}: {}", report.text);
        assert_eq!((ui.questions.len() + ui.asked_questions, report.skipped.len()), (0, skipped), "{name}");
        engine.take_back_mode();
        assert_eq!(engine.mode(), Mode::Auto);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[tokio::test]
async fn auto_mode_picked_during_a_command_that_only_reads_settles_its_card_and_it_still_only_reads() {
    let (mut engine, dir) = engine_in("lent-switch", Mode::Ask, r#"read p; echo "ASK:Bash:cat /etc/hosts"; read a; echo "ASK:Bash:git push --force"; read b; echo "FIN:$a $b""#);
    engine.lend_mode(Mode::Plan);
    let mut ui = picks_auto(&mut engine);
    let report = tokio::time::timeout(Duration::from_secs(8), ask_turn(&mut engine, &mut ui)).await.expect("nothing waits");
    assert!(report.text.starts_with("ALLOW DENY:Kael is in plan mode"), "{}", report.text);
    assert_eq!((ui.asked, ui.taken_down), (1, 1));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_skip_does_not_send_the_turn_to_another_provider_and_a_failed_check_still_does() {
    let refused = r#"read p; echo "ASK:Bash:git push --force"; read ans; echo "FIN:I couldn't push: the tool call was cancelled.""#;
    let mut r = rig(&[Claude, Codex]);
    r.engine = r.engine.with_mode(Mode::Auto).with_auto_guard(true).with_idle_timeout(Duration::from_secs(5)).with_backend_factory(Box::new(move |_| Box::new(AskFake(refused))));
    let report = r.turn("push it", want(TaskType::Feature)).await;
    assert_eq!((report.status, report.attempts, report.skipped.len()), (TurnStatus::Answered, 1, 1));

    let repo = Repo::new("skip-quality-retry", true);
    let edits = r#"read p; echo more >> a.txt; echo "ASK:Bash:git push --force"; read ans; echo FIN:partial"#;
    let mut r = rig_in(repo.0.clone(), &states_for(&[Claude]), OK);
    let checks = super::quality::FakeChecks::new(vec![super::quality::failing(), super::quality::failing()], None);
    r.engine = r.engine.with_track_changes(true).with_mode(Mode::Auto).with_auto_guard(true).with_idle_timeout(Duration::from_secs(5))
        .with_verify(crate::domain::verify_mode::VerifyMode::Command("c".into()), Some(checks), None)
        .with_backend_factory(Box::new(move |_| Box::new(AskFake(edits))));
    let report = r.turn("fix it", want(TaskType::Feature)).await;
    assert_eq!(report.attempts, 2, "nobody said no: a stronger model tries again");
    assert_eq!(summaries(&report.skipped), ["git push --force"], "both wanted it, and it is told once");
}

#[tokio::test]
async fn every_model_is_told_after_the_persons_words_that_nobody_answers() {
    for provider in [Claude, Codex, Gemini, Grok] {
        let mut r = rig(&[provider]);
        r.engine.set_mode(Mode::Auto);
        r.turn("add a retry", want(TaskType::Feature)).await;
        let sent = &r.started()[0].prompt;
        assert!(sent.starts_with("add a retry") && sent.ends_with(&format!("\n\n(kael: {NOTE})")), "{provider}: {sent}");
        assert_eq!(asked(sent), "add a retry");
        assert_eq!(r.engine.sessions.records()[0].prompt, "add a retry", "{provider}: the conversation keeps the person's words");
        r.engine.set_mode(Mode::Edit);
        r.turn("and a test", want(TaskType::Feature)).await;
        assert!(!r.started()[1].prompt.contains(NOTE) && r.started()[1].prompt.contains(BACK_NOTE), "{provider}: it hears that the person is back");
        r.turn("and the docs", want(TaskType::Feature)).await;
        assert!(!r.started()[2].prompt.ends_with(&format!("(kael: {BACK_NOTE})")), "{provider}: once");
    }
}

#[tokio::test]
async fn a_command_the_sandbox_stopped_runs_a_second_time_only_with_a_yes() {
    let asks_twice = r#"read p; echo "ASK:Bash:git push --force"; read a; echo "RETRY:Bash:git push --force"; read b; echo "FIN:$a $b""#;
    let (_, _, mut engine) = alone("retry", asks_twice).await;
    std::fs::create_dir_all(engine.dir()).unwrap();
    engine.skips().allow(1).expect("on the list");
    let report = ask_turn(&mut engine, &mut Asked::default()).await;
    assert_eq!((report.text.as_str(), report.skipped.len()), ("ALLOW ALLOW", 0), "one yes for the call and its retry");
    let _ = std::fs::remove_dir_all(engine.dir());

    let harmless = r#"read p; echo "RETRY:Bash:python3 s.py"; read a; echo "FIN:$a""#;
    let (report, _, engine) = alone("retry-alone", harmless).await;
    assert_eq!(report.text, format!("DENY:{SANDBOX_STOPPED}"));
    assert!(report.skipped.is_empty() && engine.skips().rows().is_empty(), "it ran, so nothing was skipped");
}

#[tokio::test]
async fn the_cd_of_a_command_counts_for_the_next_one_of_claude_code() {
    let writes_a_hook = r#"read p; echo "ASK:Bash:cd .git/hooks"; read a; echo "ASK:Bash:echo x > pre-commit"; read b; echo "FIN:$a $b""#;
    let (mut engine, dir) = engine_in("cd", Mode::Auto, writes_a_hook);
    std::fs::create_dir_all(dir.join(".git/hooks")).unwrap();
    let report = ask_turn(&mut engine, &mut Asked::default()).await;
    assert!(report.text.starts_with("ALLOW DENY:Kael skipped this call: "), "{}", report.text);
    assert!(report.skipped[0].shown().last().unwrap().replace('\\', "/").ends_with(".git/hooks"), "the list says where: {:?}", report.skipped[0].shown());
    let _ = std::fs::remove_dir_all(&dir);
    let (report, _, _) = alone("cd-nowhere", writes_a_hook).await;
    assert_eq!(report.text, "ALLOW ALLOW", "there was no such folder to go to");
}

#[tokio::test]
async fn a_model_that_only_repeats_a_refused_call_is_stopped() {
    let repeats = r#"read p; while echo "ASK:Bash:git push --force"; do read a; done"#;
    let (report, ui, _) = alone("repeats", repeats).await;
    assert_eq!(report.status, TurnStatus::NoRoute, "there is no other model to go on");
    assert!(report.message.contains("same refused call 20 times"), "{}", report.message);
    assert_eq!(report.skipped.len(), 1);
    assert!(ui.hints.len() < 60, "{}", ui.hints.len());
}

#[tokio::test]
async fn one_that_does_new_work_in_between_or_meets_the_sandbox_goes_on() {
    let works = r#"read p; n=0; while [ $n -lt 25 ]; do n=$((n+1)); echo "ASK:Bash:git push --force"; read a; echo "ASK:Bash:touch f$n"; read a; done; echo "FIN:done""#;
    let (report, _, _) = alone("works", works).await;
    assert_eq!((report.text.as_str(), report.skipped.len()), ("done", 1), "{}", report.message);
    let sandbox = r#"read p; n=0; while [ $n -lt 25 ]; do n=$((n+1)); echo "RETRY:Bash:git add -A"; read a; done; echo "FIN:done""#;
    let (report, _, _) = alone("sandbox", sandbox).await;
    assert_eq!((report.text.as_str(), report.skipped.len()), ("done", 0), "{}", report.message);
}

#[tokio::test]
async fn auto_mode_picked_at_the_card_for_a_check_settles_it() {
    use super::quality::FakeChecks;
    use crate::domain::verify_mode::VerifyMode;
    use kael_orchestration::application::ports::CheckRun;
    let repo = Repo::new("check-card", true);
    let checks = FakeChecks::new(vec![CheckRun::Passed], Some("npm test"));
    let engine = rig_in(repo.0.clone(), &states_for(&[Claude]), "").engine.with_backend_factory(Box::new(|_| Box::new(AskFake("read p; echo more >> a.txt; echo FIN:edited"))));
    let mut engine = engine.with_track_changes(true).with_mode(Mode::Ask).with_verify(VerifyMode::Auto, Some(checks.clone()), Some(checks.clone()));
    let mut ui = picks_auto(&mut engine);
    tokio::time::timeout(Duration::from_secs(8), ask_turn(&mut engine, &mut ui)).await.expect("nothing waits");
    assert_eq!((ui.asked, ui.taken_down), (1, 1));
    assert_eq!(checks.ran(), ["npm test"]);
}

#[tokio::test]
async fn a_call_that_ran_before_its_provider_failed_says_so_on_the_list() {
    let dies = r#"read p; echo "ASK:Bash:git push --force"; read ans; if [ -e once ]; then echo "FIN:$ans"; else touch once; echo 'overloaded' >&2; exit 1; fi"#;
    let repo = Repo::new("ran-already", true);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Claude, Codex]), OK);
    r.engine = r.engine.with_mode(Mode::Auto).with_auto_guard(true).with_idle_timeout(Duration::from_secs(5)).with_backend_factory(Box::new(move |_| Box::new(AskFake(dies))));
    let input = kael_approval::infrastructure::tool_input_wire::tool_input_from_json(&json!({"command": "git push --force"}));
    let req = PermissionRequest { id: "1".into(), tool: "Bash".into(), summary: "git push --force".into(), input, blocked_path: None };
    r.engine.skips().add(Skipped::of(&req, &Refusal::new(Why::CannotUndo, "force-pushes")));
    r.engine.skips().allow(1).unwrap();
    let report = r.turn("push it", want(TaskType::Feature)).await;
    assert_eq!((report.attempts, report.skipped.len()), (2, 1));
    assert!(report.skipped[0].what.starts_with("ran once already"), "{}", report.skipped[0].what);
}

#[tokio::test]
async fn auto_guard_off_allows_guarded_calls_and_sandbox_retries() {
    for (name, script) in [("push", PUSHES), ("key", READS_A_KEY), ("hook", WRITES_A_HOOK)] {
        let (engine, dir) = engine_in(&format!("guard-off-{name}"), Mode::Auto, script);
        let mut engine = engine.with_auto_guard(false);
        let report = ask_turn(&mut engine, &mut Asked::default()).await;
        assert_eq!((report.text.as_str(), report.skipped.len()), ("ALLOW", 0), "{name}: {}", report.text);
        let _ = std::fs::remove_dir_all(&dir);
    }
    let retry = r#"read p; echo "RETRY:Bash:git commit -m ok"; read a; echo "FIN:$a""#;
    let (engine, dir) = engine_in("guard-off-retry", Mode::Auto, retry);
    let mut engine = engine.with_auto_guard(false);
    let report = ask_turn(&mut engine, &mut Asked::default()).await;
    assert_eq!((report.text.as_str(), report.skipped.len()), ("ALLOW", 0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn saved_permissions_allow_cannot_undo_in_auto_mode_only() {
    let (mut engine, dir) = engine_in("saved-cannot-undo", Mode::Auto, PUSHES);
    kael_approval::infrastructure::claude_settings_file::add_allow_rule(&dir, "Bash(git push:*)").unwrap();
    let report = ask_turn(&mut engine, &mut Asked::default()).await;
    assert_eq!((report.text.as_str(), report.skipped.len()), ("ALLOW", 0), "{}", report.text);
    let _ = std::fs::remove_dir_all(&dir);

    let (mut engine, dir) = engine_in("saved-secret-blocked", Mode::Auto, READS_A_KEY);
    kael_approval::infrastructure::claude_settings_file::add_allow_rule(&dir, "Bash(cat:*)").unwrap();
    let report = ask_turn(&mut engine, &mut Asked::default()).await;
    assert_eq!(report.skipped.len(), 1, "saved rules never bypass secret guard: {}", report.text);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn engine_defaults_auto_guard_to_off_and_toggles_at_runtime() {
    let (engine, dir) = ask_engine_running("default-guard-off", Box::new(|_| Box::new(AskFake(PUSHES))));
    assert!(!engine.auto_guard());
    let mut engine = engine.with_mode(Mode::Auto).with_allowed_tools("");
    let report = ask_turn(&mut engine, &mut Asked::default()).await;
    assert_eq!((report.text.as_str(), report.skipped.len()), ("ALLOW", 0));

    engine.set_auto_guard(true);
    assert!(engine.auto_guard());
    let report = ask_turn(&mut engine, &mut Asked::default()).await;
    assert!(report.text.starts_with("DENY:"), "{}", report.text);
    assert_eq!(report.skipped.len(), 1);

    engine.set_auto_guard(false);
    assert!(!engine.auto_guard());
    let report = ask_turn(&mut engine, &mut Asked::default()).await;
    assert_eq!((report.text.as_str(), report.skipped.len()), ("ALLOW", 0));
    let _ = std::fs::remove_dir_all(&dir);
}


