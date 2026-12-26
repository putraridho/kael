//! Auto mode: nobody is there, so nothing waits. A call runs or is skipped, a question is the
//! model's own to answer, and the person finds the list when they are back.

use super::approval::{ask_engine_running, ask_turn, AskFake, Asked};
use super::*;
use kael_approval::domain::auto_skip::{by_auto, Skipped, Why, NOTE};

/// Asks to run one command and says what it was told.
const PUSHES: &str = r#"read p; echo "ASK:Bash:git push --force"; read ans; echo "FIN:$ans""#;
const READS_A_KEY: &str = r#"read p; echo "ASK:Bash:cat ~/.ssh/id_rsa"; read ans; echo "FIN:$ans""#;
const WRITES_A_HOOK: &str = r#"read p; echo "ASK:Bash:cp x .git/hooks/pre-commit"; read ans; echo "FIN:$ans""#;
const ASKS_WHICH: &str = r#"read p; echo 'QUESTIONS:q1'; read ans; echo "FIN:$ans""#;
const WANTS_A_FORM: &str = r#"read p; echo 'ELICIT:e1'; read ans; echo "FIN:$ans""#;

fn engine_in(name: &str, mode: Mode, script: &'static str) -> (Engine, PathBuf) {
    let (engine, dir) = ask_engine_running(&format!("unattended-{name}"), Box::new(move |_| Box::new(AskFake(script))));
    (engine.with_mode(mode).with_allowed_tools(""), dir)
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
    for (name, script, runs) in [("push", PUSHES, true), ("key", READS_A_KEY, false), ("hook", WRITES_A_HOOK, false)] {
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
    r.engine = r.engine.with_mode(Mode::Auto).with_idle_timeout(Duration::from_secs(5)).with_backend_factory(Box::new(move |_| Box::new(AskFake(refused))));
    let report = r.turn("push it", want(TaskType::Feature)).await;
    assert_eq!((report.status, report.attempts, report.skipped.len()), (TurnStatus::Answered, 1, 1));

    let repo = Repo::new("skip-quality-retry", true);
    let edits = r#"read p; echo more >> a.txt; echo "ASK:Bash:git push --force"; read ans; echo FIN:partial"#;
    let mut r = rig_in(repo.0.clone(), &states_for(&[Claude]), OK);
    let checks = super::quality::FakeChecks::new(vec![super::quality::failing(), super::quality::failing()], None);
    r.engine = r.engine.with_track_changes(true).with_mode(Mode::Auto).with_idle_timeout(Duration::from_secs(5))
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
        assert!(!r.started()[1].prompt.contains(NOTE), "{provider}");
    }
}
