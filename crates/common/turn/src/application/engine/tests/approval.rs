//! Tool approvals asked of the person through the UI.

use super::*;
use kael_approval::infrastructure::claude_settings_file;
use kael_approval::domain::{always_plan, settings_document};


/// An interactive "CLI" that reads its prompt as one line: asks to run `cargo test --quiet` through Bash and reports the answer.
pub(super) struct AskFake(pub(super) &'static str);

const ASK_SCRIPT: &str = r#"read p; echo "ASK:Bash:cargo test --quiet"; read ans; case "$ans" in ALLOW) echo "FIN:ran";; *) echo "FIN:refused ${ans#DENY:}";; esac"#;

impl Backend for AskFake {
    fn provider(&self) -> ProviderId {
        Claude
    }
    fn command(&self, req: &TurnRequest) -> Command {
        let mut c = Command::new("sh");
        c.arg("-c").arg(self.0).current_dir(&req.dir);
        c
    }
    fn stdin_payload(&self, req: &TurnRequest) -> Option<String> {
        Some(format!("{}\n", req.prompt.replace('\n', " ")))
    }
    fn interactive(&self) -> bool {
        true
    }
    fn parse_line(&self, line: &str) -> Vec<Event> {
        match line.trim_end().split_once(':') {
            Some((asks @ ("ASK" | "RETRY"), rest)) => {
                let (tool, summary) = rest.split_once(':').unwrap_or((rest, ""));
                let mut input = json!({ "command": summary });
                if asks == "RETRY" {
                    input[kael_approval::domain::auto_skip::ASKED_AGAIN] = json!("the sandbox stopped it");
                }
                vec![Event::PermissionRequest(PermissionRequest {
                    id: "q1".into(),
                    tool: tool.into(),
                    summary: summary.into(),
                    input: kael_approval::infrastructure::tool_input_wire::tool_input_from_json(&input),
                    blocked_path: None,
                })]
            }
            Some(("ELICIT", id)) => vec![Event::ElicitationRequest(backend::ElicitationRequest {
                id: id.into(), server: "lunagraph".into(), message: "Run command?".into(), kind: backend::ElicitationKind::Form(vec![]),
            })],
            Some(("QUESTIONS", id)) => vec![Event::QuestionRequest(kael_approval::domain::question::QuestionRequest {
                id: id.into(),
                questions: vec![kael_approval::domain::question::Question {
                    id: "which".into(), allow_other: true, header: "H".into(), text: "Which?".into(), multi_select: false,
                    options: ["A", "B"].map(|l| kael_approval::domain::question::QuestionOption { value: l.into(), label: l.into(), description: String::new() }).to_vec(),
                }],
                input: Default::default(),
            })],
            Some(("WITHDRAW", id)) => vec![Event::PermissionWithdrawn { id: id.into() }],
            Some(("FIN", t)) => vec![Event::Finished(backend::Finish { text: t.into(), session_id: None, usage: Usage::default() })],
            _ => vec![],
        }
    }
    fn permission_response(&self, _: &PermissionRequest, d: &Decision) -> Option<String> {
        Some(match d {
            Decision::Allow | Decision::AllowAlways => "ALLOW".to_string(),
            Decision::Deny { reason } => format!("DENY:{reason}"),
        })
    }
    fn elicitation_response(&self, _: &backend::ElicitationRequest, answer: &backend::ElicitationAnswer) -> Option<String> {
        Some(match answer { backend::ElicitationAnswer::Accept(_) => "ACCEPT", backend::ElicitationAnswer::Decline => "DECLINE", backend::ElicitationAnswer::Cancel => "CANCEL" }.into())
    }
    fn question_response(&self, _: &kael_approval::domain::question::QuestionRequest, answers: &[kael_approval::domain::question::Answer]) -> Option<String> {
        Some(format!("{answers:?}"))
    }
    fn classify_error(&self, m: &str) -> ErrorKind {
        classify_common(m).unwrap_or(ErrorKind::Other)
    }
}

/// A UI that answers questions from a list, and records what it was asked and told.
#[derive(Default)]
pub(super) struct Asked {
    pub(super) answers: std::collections::VecDeque<Option<Decision>>,
    pub(super) elicitations: usize,
    pub(super) asked_questions: usize,
    pub(super) questions: Vec<(String, String, Option<String>)>,
    settled: Vec<Settled>,
    texts: Vec<String>,
    notes: Vec<String>,
    pub(super) hints: Vec<String>,
}

impl Ui for Asked {
    fn route(&mut self, _: &str) {}
    fn event(&mut self, e: &Event) {
        match e {
            Event::Text(t) => self.texts.push(t.clone()),
            Event::Hint(h) => self.hints.push(h.clone()),
            _ => {}
        }
    }
    fn note(&mut self, line: &str) {
        self.notes.push(line.into());
    }
    fn elicit(&mut self, _: &backend::ElicitationRequest) -> crate::application::ports::ElicitationReply {
        self.elicitations += 1;
        Box::pin(std::future::ready(backend::ElicitationAnswer::Accept(vec![])))
    }
    fn ask_questions(&mut self, _: &kael_approval::domain::question::QuestionRequest) -> crate::application::ports::QuestionReply {
        self.asked_questions += 1;
        Box::pin(std::future::ready(vec![kael_approval::domain::question::Answer::label("B")]))
    }
    fn ask_permission(&mut self, req: &PermissionRequest, offer: &Offer) -> Answer {
        let rule = offer.as_ref().ok().and_then(|a| a.rules.first().cloned());
        self.questions.push((req.tool.clone(), req.summary.clone(), rule));
        let answer = self.answers.pop_front().expect("an answer was planned");
        Box::pin(std::future::ready(answer))
    }
    fn permission_settled(&mut self, req: &PermissionRequest, settled: &Settled) {
        self.settled.push(settled.clone());
        if let Settled::NotSaved(e) = settled {
            self.note(&format!("[permissions] {e}; allowed this once, nothing was saved ({})", req.tool));
        }
    }
}

/// A UI that keeps the default `ask_permission`: nobody to ask.
#[derive(Default)]
struct Mute {
    texts: Vec<String>,
    hints: Vec<String>,
}

impl Ui for Mute {
    fn route(&mut self, _: &str) {}
    fn event(&mut self, e: &Event) {
        match e {
            Event::Text(t) => self.texts.push(t.clone()),
            Event::Hint(t) => self.hints.push(t.clone()),
            _ => {}
        }
    }
    fn note(&mut self, _: &str) {}
}

fn ask_engine(name: &str) -> (Engine, PathBuf) {
    ask_engine_running(name, Box::new(|_| Box::new(AskFake(ASK_SCRIPT))))
}

pub(super) fn ask_engine_running(name: &str, backend: BackendFactory) -> (Engine, PathBuf) {
    let dir = std::env::temp_dir().join(format!("jev-turn-ask-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let router = Router::new(TypeSafe::with_url("k", "http://127.0.0.1:1"), 1.0);
    let engine = Engine::new(Runtime::for_tests(vec![availability(Claude, State::Ready)]), router, dir.clone(), crate::infrastructure::engine_adapters::real())
        .with_track_changes(false)
        .with_persistence(None)
        .with_backend_factory(backend)
        .with_idle_timeout(Duration::from_secs(5))
        .with_turn_log(None);
    (engine, dir)
}

pub(super) async fn ask_turn(engine: &mut Engine, ui: &mut dyn Ui) -> TurnReport {
    engine.run_judged("run the tests", Judged::Providers(Some(want(TaskType::Feature))), ui).await
}

#[tokio::test]
async fn an_allowed_tool_call_runs_and_the_person_was_asked_once_with_the_rule_on_offer() {
    let (mut engine, dir) = ask_engine("allow");
    let mut ui = Asked { answers: [Some(Decision::Allow)].into(), ..Asked::default() };
    let report = ask_turn(&mut engine, &mut ui).await;
    assert_eq!((report.status, report.text.as_str()), (TurnStatus::Answered, "ran"));
    assert_eq!(ui.questions, vec![("Bash".to_string(), "cargo test --quiet".to_string(), Some("Bash(cargo test:*)".to_string()))]);
    assert!(!settings_document::local_settings_path(&dir).exists(), "a plain yes saves nothing");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn auto_mode_runs_a_safe_call_without_asking_and_saves_nothing() {
    let (engine, dir) = ask_engine("auto-safe");
    let mut engine = engine.with_mode(Mode::Auto);
    let mut ui = Asked::default();
    let report = ask_turn(&mut engine, &mut ui).await;
    assert_eq!((report.status, report.text.as_str()), (TurnStatus::Answered, "ran"));
    assert!(ui.questions.is_empty(), "nobody was asked: {:?}", ui.questions);
    assert!(ui.hints.iter().any(|h| h.contains("auto-allowed") && h.contains("cargo test --quiet")), "{:?}", ui.hints);
    assert!(!settings_document::local_settings_path(&dir).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn auto_mode_allows_a_call_that_cannot_be_remembered() {
    let script = r#"read p; echo "ASK:Bash:git push"; read ans; case "$ans" in ALLOW) echo "FIN:ran";; *) echo "FIN:refused";; esac"#;
    let (engine, dir) = ask_engine_running("auto-push", Box::new(move |_| Box::new(AskFake(script))));
    let mut engine = engine.with_mode(Mode::Auto);
    let mut ui = Asked::default();
    let report = ask_turn(&mut engine, &mut ui).await;
    assert_eq!((report.status, report.text.as_str()), (TurnStatus::Answered, "ran"));
    assert!(ui.questions.is_empty());
    assert!(ui.hints.iter().any(|h| h.contains("auto-allowed") && h.contains("git push")));
    assert!(!settings_document::local_settings_path(&dir).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_other_modes_still_ask_about_the_same_call() {
    for mode in [Mode::Ask, Mode::Edit] {
        let (engine, dir) = ask_engine(&format!("ask-{mode}"));
        let mut engine = engine.with_mode(mode);
        let mut ui = Asked { answers: [Some(Decision::Allow)].into(), ..Asked::default() };
        ask_turn(&mut engine, &mut ui).await;
        assert_eq!(ui.questions.len(), 1, "{mode}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The turn's answer, the questions it put and the hints it left, in plan mode with a saved rule
/// that allows the call and a person who would say yes.
async fn in_plan(name: &str, call: &'static str) -> (String, usize, Vec<String>) {
    let script: &'static str = Box::leak(format!(r#"read p; echo "ASK:{call}"; read ans; case "$ans" in ALLOW) echo "FIN:ran";; *) echo "FIN:$ans";; esac"#).into_boxed_str());
    let (engine, dir) = ask_engine_running(name, Box::new(move |_| Box::new(AskFake(script))));
    std::fs::create_dir_all(dir.join(".claude")).unwrap();
    std::fs::write(settings_document::local_settings_path(&dir), r#"{"permissions":{"allow":["Bash","Bash(cargo test:*)","Bash(git push)"]}}"#).unwrap();
    let mut engine = engine.with_mode(Mode::Plan).with_allowed_tools("Bash");
    let mut ui = Asked { answers: [Some(Decision::Allow)].into(), ..Asked::default() };
    let report = ask_turn(&mut engine, &mut ui).await;
    let _ = std::fs::remove_dir_all(&dir);
    (report.text, ui.questions.len(), ui.hints)
}

#[tokio::test]
async fn plan_mode_refuses_a_change_without_asking_whatever_was_allowed_before() {
    for (name, call) in [("plan-test", "Bash:cargo test --quiet"), ("plan-push", "Bash:git push"), ("plan-write", "Write:new.txt"), ("plan-mcp", "mcp__db__query:x")] {
        let (text, questions, hints) = in_plan(name, call).await;
        assert!(text.contains("plan mode") && questions == 0, "{call}: {text}, {questions} questions");
        assert!(hints.iter().any(|h| h.contains("not run: plan mode changes nothing")), "{call}: {hints:?}");
    }
}

#[tokio::test]
async fn plan_mode_reads_the_project_freely_and_asks_about_the_rest() {
    let (text, questions, _) = in_plan("plan-read", "Bash:git log --oneline -5").await;
    assert_eq!((text.as_str(), questions), ("ran", 0));
    for (name, call) in [("plan-far", "Bash:cat /etc/hosts"), ("plan-shown", "ExitPlanMode:the plan")] {
        let (text, questions, _) = in_plan(name, call).await;
        assert_eq!((text.as_str(), questions), ("ran", 1), "{call}");
    }
}

#[tokio::test]
async fn edit_mode_accepts_a_rename_inside_the_project_like_an_edit_and_asks_in_ask_mode() {
    let script = r#"read p; echo "ASK:Bash:mv notes.md docs.md"; read ans; case "$ans" in ALLOW) echo "FIN:ran";; *) echo "FIN:refused";; esac"#;
    for (mode, asked) in [(Mode::Edit, false), (Mode::Ask, true)] {
        let (engine, dir) = ask_engine_running(&format!("rename-{mode}"), Box::new(move |_| Box::new(AskFake(script))));
        std::fs::write(dir.join("notes.md"), "n").unwrap();
        let mut engine = engine.with_mode(mode);
        let mut ui = Asked { answers: [Some(Decision::Allow)].into(), ..Asked::default() };
        let report = ask_turn(&mut engine, &mut ui).await;
        assert_eq!((report.status, report.text.as_str()), (TurnStatus::Answered, "ran"), "{mode}");
        assert_eq!(!ui.questions.is_empty(), asked, "{mode}: {:?}", ui.questions);
        assert_eq!(ui.hints.iter().any(|h| h.contains("rename inside the project")), !asked, "{mode}: {:?}", ui.hints);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[tokio::test]
async fn always_runs_the_call_and_saves_the_rule_in_the_project() {
    let (mut engine, dir) = ask_engine("always");
    let mut ui = Asked { answers: [Some(Decision::AllowAlways)].into(), ..Asked::default() };
    let report = ask_turn(&mut engine, &mut ui).await;
    assert_eq!(report.text, "ran");
    let saved = claude_settings_file::load(&settings_document::local_settings_path(&dir)).unwrap();
    assert_eq!(saved.list(settings_document::List::Allow), ["Bash(cargo test:*)"]);
    assert!(ui.notes.is_empty(), "{:?}", ui.notes);
    let always = always_plan::Always { rules: vec!["Bash(cargo test:*)".into()], folder: None };
    assert_eq!(ui.settled, [Settled::Remembered(always)], "the UI hears what was saved, after the save");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_rule_taken_back_is_asked_about_again_in_the_next_turn_of_the_same_chat() {
    let (mut engine, dir) = ask_engine("always-back");
    let asked = |answer: Decision| Asked { answers: [Some(answer)].into(), ..Asked::default() };
    let mut ui = asked(Decision::AllowAlways);
    ask_turn(&mut engine, &mut ui).await;
    let mut ui = asked(Decision::Allow);
    ask_turn(&mut engine, &mut ui).await;
    assert!(ui.questions.is_empty(), "the rule answers: {:?}", ui.questions);
    assert_eq!(claude_settings_file::remove_allow_rule(&dir, "Bash(cargo test:*)"), Ok(true));
    let mut ui = asked(Decision::Allow);
    ask_turn(&mut engine, &mut ui).await;
    assert_eq!(ui.questions.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_rule_always_saves_is_not_a_change_of_the_turn_so_undo_keeps_it() {
    let script = r#"read p; echo "ASK:Bash:cargo test --quiet"; read ans; echo made > made.txt; echo "FIN:ran""#;
    let (engine, dir) = ask_engine_running("always-undo", Box::new(move |_| Box::new(AskFake(script))));
    kael_testkit::git_repo::init_with_commit(&dir, &[("a.txt", "a\n")]);
    let mut engine = engine.with_track_changes(true).with_working_tree(std::sync::Arc::new(kael_changes::infrastructure::git_tree::GitWorkingTree));
    let mut ui = Asked { answers: [Some(Decision::AllowAlways)].into(), ..Asked::default() };
    let report = ask_turn(&mut engine, &mut ui).await;
    assert_eq!(report.text, "ran");
    let changes = report.changes.expect("the turn made a file");
    let paths: Vec<&str> = changes.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, ["made.txt"], "the saved rule is the person's choice, not the model's edit");
    engine.undo_last().unwrap();
    assert!(!dir.join("made.txt").exists());
    assert!(settings_document::local_settings_path(&dir).exists(), "/undo must not delete the saved rule");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn always_that_cannot_be_saved_still_allows_once_and_says_so() {
    let (mut engine, dir) = ask_engine("always-blocked");
    std::fs::write(dir.join(".claude"), "x").unwrap();
    let mut ui = Asked { answers: [Some(Decision::AllowAlways)].into(), ..Asked::default() };
    let report = ask_turn(&mut engine, &mut ui).await;
    assert_eq!(report.text, "ran");
    assert!(ui.notes.iter().any(|n| n.contains("[permissions]") && n.contains("nothing was saved")), "{:?}", ui.notes);
    assert!(matches!(ui.settled.as_slice(), [Settled::NotSaved(_)]), "never told 'always' when nothing was saved: {:?}", ui.settled);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_denied_tool_call_tells_the_model_why_and_the_turn_goes_on() {
    let (mut engine, dir) = ask_engine("deny");
    let denial = Decision::Deny { reason: "the user denied this tool call".into() };
    let mut ui = Asked { answers: [Some(denial)].into(), ..Asked::default() };
    let report = ask_turn(&mut engine, &mut ui).await;
    assert_eq!((report.status, report.text.as_str()), (TurnStatus::Answered, "refused the user denied this tool call"));
    assert!(!settings_document::local_settings_path(&dir).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_failed_check_after_a_tool_denial_never_starts_a_quality_retry() {
    let repo = Repo::new("deny-quality-retry", true);
    let script = "read p; echo more >> a.txt; echo 'ASK:Bash:cargo test --quiet'; read ans; echo FIN:partial";
    let mut r = rig_in(repo.0.clone(), &states_for(&[Claude]), OK);
    let checks = super::quality::FakeChecks::new(vec![super::quality::failing()], None);
    r.engine = r.engine.with_track_changes(true)
        .with_verify(crate::domain::verify_mode::VerifyMode::Command("c".into()), Some(checks), None)
        .with_backend_factory(Box::new(move |_| Box::new(AskFake(script))));
    let mut ui = Asked { answers: [Some(Decision::Deny { reason: "do not run it".into() })].into(), ..Asked::default() };
    let report = ask_turn(&mut r.engine, &mut ui).await;
    assert_eq!(report.attempts, 1);
    assert!(matches!(report.verification, Some(crate::domain::verification::Verification::Failed { .. })));
    assert_eq!(ui.questions.len(), 1);
}

#[tokio::test]
async fn ctrl_c_at_the_question_cancels_the_turn_and_kills_the_cli() {
    let (mut engine, dir) = ask_engine("interrupt");
    let mut ui = Asked { answers: [None].into(), ..Asked::default() };
    let cancel = Cancel::new();
    let report = engine
        .run_judged_cancellable("run the tests", Judged::Providers(Some(want(TaskType::Feature))), &mut ui, &cancel)
        .await;
    assert_eq!(report.status, TurnStatus::Cancelled);
    assert!(cancel.is_cancelled());
    assert!(report.text.is_empty());
    assert_eq!(ui.questions.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// [`Asked`] that tells the CLI it was asked (a file `asked` in `dir`), and once the person's
/// answer is in, waits for the CLI (its pid in `cli.pid`) to have exited before the turn goes
/// on: the CLI's end is then ready at the same moment as the answer.
struct OutlivedByTheAnswer {
    asked: Asked,
    dir: PathBuf,
}

impl OutlivedByTheAnswer {
    /// Until `ps` says the CLI is gone or a zombie (exited, not yet reaped).
    fn wait_for_the_cli_to_exit(&self) {
        let pid = std::fs::read_to_string(self.dir.join("cli.pid")).expect("the CLI wrote its pid before asking");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let out = std::process::Command::new("ps").args(["-o", "stat=", "-p", pid.trim()]).output().expect("ps runs");
            let stat = String::from_utf8_lossy(&out.stdout);
            if stat.trim().is_empty() || stat.trim_start().starts_with('Z') {
                return;
            }
            assert!(Instant::now() < deadline, "the CLI never exited: {stat}");
            std::thread::yield_now();
        }
    }
}

impl Ui for OutlivedByTheAnswer {
    fn route(&mut self, r: &str) {
        self.asked.route(r)
    }
    fn event(&mut self, e: &Event) {
        self.asked.event(e)
    }
    fn note(&mut self, line: &str) {
        self.asked.note(line)
    }
    fn ask_permission(&mut self, req: &PermissionRequest, offer: &Offer) -> Answer {
        std::fs::write(self.dir.join("asked"), "").unwrap();
        self.asked.ask_permission(req, offer)
    }
    fn permission_settled(&mut self, req: &PermissionRequest, settled: &Settled) {
        self.wait_for_the_cli_to_exit();
        self.asked.permission_settled(req, settled)
    }
}

#[tokio::test]
async fn ctrl_c_at_the_question_cancels_the_turn_even_when_the_cli_has_already_finished() {
    let script = r#"read p; echo $$ > cli.pid; echo "ASK:Bash:cargo test --quiet"; while [ ! -e asked ]; do sleep 0.01; done; echo "FIN:finished anyway""#;
    for round in 0..8 {
        let (mut engine, dir) = ask_engine_running(&format!("interrupt-finished-{round}"), Box::new(move |_| Box::new(AskFake(script))));
        let mut ui = OutlivedByTheAnswer { asked: Asked { answers: [None].into(), ..Asked::default() }, dir: dir.clone() };
        let cancel = Cancel::new();
        let report = engine.run_judged_cancellable("run the tests", Judged::Providers(Some(want(TaskType::Feature))), &mut ui, &cancel).await;
        assert_eq!(report.status, TurnStatus::Cancelled, "round {round}: {:?}", report.text);
        assert!(report.text.is_empty(), "round {round}: {:?}", report.text);
        assert_eq!(ui.asked.questions.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[tokio::test]
async fn a_ui_that_cannot_ask_denies_at_once_with_a_hint_and_never_hangs() {
    let (mut engine, dir) = ask_engine("mute");
    let mut ui = Mute::default();
    let started = Instant::now();
    let report = ask_turn(&mut engine, &mut ui).await;
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_eq!(report.status, TurnStatus::Answered);
    assert!(report.text.starts_with("refused no one to ask"), "{}", report.text);
    assert!(ui.hints.iter().any(|t| t.contains("denied Bash") && t.contains("CODE_ALLOWED_TOOLS")), "{:?}", ui.hints);
    assert!(ui.texts.iter().all(|t| !t.contains("denied Bash")), "a hint is never answer text: {:?}", ui.texts);
    assert!(!settings_document::local_settings_path(&dir).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn code_allowed_tools_answers_a_cli_that_asks_the_host_even_with_nobody_to_ask() {
    let (engine, dir) = ask_engine("allowed-setting");
    let mut engine = engine.with_allowed_tools("Bash(cargo test:*)");
    let mut ui = Mute::default();
    let report = ask_turn(&mut engine, &mut ui).await;
    assert_eq!((report.status, report.text.as_str()), (TurnStatus::Answered, "ran"));
    assert!(ui.hints.iter().any(|t| t.contains("allowed (CODE_ALLOWED_TOOLS)") && t.contains("cargo test")), "{:?}", ui.hints);
    let mut plan = engine.with_allowed_tools("Bash(cargo test:*)");
    plan.set_mode(Mode::Plan);
    let report = ask_turn(&mut plan, &mut Mute::default()).await;
    assert!(report.text.contains("plan mode"), "{}", report.text);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn backends_without_a_host_protocol_are_never_asked() {
    let mut r = rig(&[Claude]);
    let mut ui = Asked::default();
    let report = r.engine.run_judged("add a retry", Judged::Providers(Some(want(TaskType::Feature))), &mut ui).await;
    assert_eq!(report.status, TurnStatus::Answered);
    assert!(ui.questions.is_empty());
}

/// Records that the wait for the person's answer was dropped.
struct DropFlag(Arc<std::sync::atomic::AtomicBool>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// A UI whose first question waits for a key that never comes (the person is thinking),
/// and which answers yes to any later one. It records the wait being dropped and the
/// withdrawal it was told about.
#[derive(Default)]
struct Waiting {
    asked: usize,
    dropped: Arc<std::sync::atomic::AtomicBool>,
    withdrawn: Vec<String>,
}

impl Ui for Waiting {
    fn route(&mut self, _: &str) {}
    fn event(&mut self, _: &Event) {}
    fn note(&mut self, _: &str) {}
    fn ask_permission(&mut self, _: &PermissionRequest, _: &Offer) -> Answer {
        self.asked += 1;
        if self.asked > 1 {
            return Box::pin(std::future::ready(Some(Decision::Allow)));
        }
        let flag = DropFlag(self.dropped.clone());
        Box::pin(async move {
            let _waiting = flag;
            std::future::pending::<Option<Decision>>().await
        })
    }
    fn permission_withdrawn(&mut self, req: &PermissionRequest) {
        self.withdrawn.push(req.id.clone());
    }
}

/// The CLI asks, the person has not answered yet, and the CLI withdraws the question.
const ASK_THEN_WITHDRAW: &str = r#"read p; echo "ASK:Bash:cargo test --quiet"; sleep 0.3; echo "WITHDRAW:q1"; sleep 0.1; echo "FIN:carried on""#;

#[tokio::test]
async fn a_question_the_cli_withdraws_while_the_person_is_still_deciding_is_dropped_and_the_next_turn_works() {
    let turns = Arc::new(AtomicU64::new(0));
    let counted = turns.clone();
    let (mut engine, dir) = ask_engine_running(
        "withdrawn",
        Box::new(move |_| Box::new(AskFake(if counted.fetch_add(1, Ordering::SeqCst) == 0 { ASK_THEN_WITHDRAW } else { ASK_SCRIPT }))),
    );
    let mut ui = Waiting::default();
    let started = Instant::now();
    let report = ask_turn(&mut engine, &mut ui).await;
    assert!(started.elapsed() < Duration::from_secs(4), "the turn must not wait for a key");
    assert_eq!((report.status, report.text.as_str()), (TurnStatus::Answered, "carried on"));
    assert_eq!(ui.asked, 1);
    assert!(ui.dropped.load(Ordering::SeqCst), "the wait for a key was abandoned");
    assert_eq!(ui.withdrawn, vec!["q1".to_string()], "the UI was told which question went away");
    assert!(!settings_document::local_settings_path(&dir).exists());

    let report = ask_turn(&mut engine, &mut ui).await;
    assert_eq!((report.status, report.text.as_str()), (TurnStatus::Answered, "ran"));
    assert_eq!(ui.asked, 2);
    assert_eq!(ui.withdrawn.len(), 1, "an answered question is never reported as withdrawn");
    let _ = std::fs::remove_dir_all(&dir);
}


#[tokio::test]
async fn the_models_questions_go_to_the_ui_and_are_no_approval() {
    let script = r#"read p; echo 'QUESTIONS:q1'; read answer; echo "FIN:$answer""#;
    let (mut engine, dir) = ask_engine_running("questions-edit", Box::new(move |_| Box::new(AskFake(script))));
    let mut ui = Asked::default();
    let report = ask_turn(&mut engine, &mut ui).await;
    assert_eq!(report.text, r#"[Picked { labels: ["B"], other: None }]"#);
    assert_eq!(ui.asked_questions, 1);
    assert!(ui.questions.is_empty() && ui.settled.is_empty(), "a question is not a tool approval");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_ui_that_cannot_ask_refuses_the_models_questions() {
    let script = r#"read p; echo 'QUESTIONS:q1'; read answer; echo "FIN:$answer""#;
    let (engine, dir) = ask_engine_running("questions-mute", Box::new(move |_| Box::new(AskFake(script))));
    let mut ui = Mute::default();
    let mut engine = engine;
    let report = ask_turn(&mut engine, &mut ui).await;
    assert_eq!(report.text, "[NobodyThere]");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_person_is_asked_for_what_a_server_wants_to_know() {
    let script = r#"read p; echo 'ELICIT:e1'; read answer; echo "FIN:$answer""#;
    let (engine, dir) = ask_engine_running("elicitation-edit", Box::new(move |_| Box::new(AskFake(script))));
    let mut engine = engine;
    let mut ui = Asked::default();
    let report = ask_turn(&mut engine, &mut ui).await;
    assert_eq!((report.status, report.text.as_str()), (TurnStatus::Answered, "ACCEPT"));
    assert_eq!(ui.elicitations, 1);
    assert!(ui.questions.is_empty());
    assert!(ui.settled.is_empty());
    assert!(!settings_document::local_settings_path(&dir).exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn the_check_kael_picks_itself_is_asked_about_in_ask_mode_and_a_no_leaves_the_change_unchecked() {
    use super::quality::FakeChecks;
    use crate::domain::verify_mode::VerifyMode;
    use kael_orchestration::application::ports::CheckRun;
    const EDITS: &str = "read p; echo more >> a.txt; echo FIN:edited";
    let check = |name: &'static str, mode: Mode, verify: VerifyMode, answers: Vec<Option<Decision>>| async move {
        let repo = Repo::new(name, true);
        let checks = FakeChecks::new(vec![CheckRun::Passed], Some("npm test"));
        let engine = rig_in(repo.0.clone(), &states_for(&[Claude]), "").engine.with_backend_factory(Box::new(|_| Box::new(AskFake(EDITS))));
        let mut engine = engine.with_track_changes(true).with_mode(mode).with_verify(verify, Some(checks.clone()), Some(checks.clone()));
        let mut ui = Asked { answers: answers.into(), ..Asked::default() };
        let report = ask_turn(&mut engine, &mut ui).await;
        assert_eq!(report.status, TurnStatus::Answered, "{name}");
        (ui.questions, checks.ran())
    };
    let deny = Decision::Deny { reason: "no".into() };
    let card = vec![("Bash".to_string(), "npm test".to_string(), Some("Bash(npm test:*)".to_string()))];
    assert_eq!(check("check-yes", Mode::Ask, VerifyMode::Auto, vec![Some(Decision::Allow)]).await, (card.clone(), vec!["npm test".to_string()]));
    assert_eq!(check("check-no", Mode::Ask, VerifyMode::Auto, vec![Some(deny)]).await, (card, vec![]));
    assert_eq!(check("check-edit", Mode::Edit, VerifyMode::Auto, vec![]).await, (vec![], vec!["npm test".to_string()]));
    assert_eq!(check("check-named", Mode::Ask, VerifyMode::Command("make t".into()), vec![]).await, (vec![], vec!["make t".to_string()]), "named with /verify");
}

#[tokio::test]
async fn edit_mode_allows_project_edits_and_asks_for_protected_paths() {
    let protected_script = r#"read p; echo "ASK:Bash:cat ~/.ssh/id_rsa"; read ans; case "$ans" in ALLOW) echo "FIN:ran";; *) echo "FIN:refused";; esac"#;
    let (engine, dir) = ask_engine_running("edit-protected-bash", Box::new(move |_| Box::new(AskFake(protected_script))));
    let mut engine = engine.with_mode(Mode::Edit);
    let mut ui = Asked { answers: [Some(Decision::Deny { reason: "no".into() })].into(), ..Asked::default() };
    let report = ask_turn(&mut engine, &mut ui).await;
    assert_eq!(report.text, "refused");
    assert_eq!(ui.questions.len(), 1, "protected path must still ask in edit mode");
    let _ = std::fs::remove_dir_all(&dir);

    struct FileAskFake(&'static str);
    impl Backend for FileAskFake {
        fn provider(&self) -> ProviderId { Claude }
        fn command(&self, req: &TurnRequest) -> Command {
            let mut c = Command::new("sh");
            c.arg("-c").arg(self.0).current_dir(&req.dir);
            c
        }
        fn stdin_payload(&self, req: &TurnRequest) -> Option<String> { Some(format!("{}\n", req.prompt)) }
        fn interactive(&self) -> bool { true }
        fn parse_line(&self, line: &str) -> Vec<Event> {
            match line.trim_end().split_once(':') {
                Some(("EDIT", path)) => vec![Event::PermissionRequest(PermissionRequest {
                    id: "e1".into(),
                    tool: "Edit".into(),
                    summary: path.into(),
                    input: kael_approval::infrastructure::tool_input_wire::tool_input_from_json(&json!({ "file_path": path })),
                    blocked_path: None,
                })],
                Some(("FIN", t)) => vec![Event::Finished(backend::Finish { text: t.into(), session_id: None, usage: Usage::default() })],
                _ => vec![],
            }
        }
        fn permission_response(&self, _: &PermissionRequest, d: &Decision) -> Option<String> {
            Some(match d { Decision::Allow | Decision::AllowAlways => "ALLOW".into(), Decision::Deny { .. } => "DENY".into() })
        }
        fn classify_error(&self, m: &str) -> ErrorKind { classify_common(m).unwrap_or(ErrorKind::Other) }
    }

    let edit_in_project = r#"read p; echo "EDIT:src/a.rs"; read ans; echo "FIN:$ans""#;
    let (engine, dir) = ask_engine_running("edit-mode-allows-edit", Box::new(move |_| Box::new(FileAskFake(edit_in_project))));
    let mut engine = engine.with_mode(Mode::Edit);
    let mut ui = Asked::default();
    let report = ask_turn(&mut engine, &mut ui).await;
    assert_eq!(report.text, "ALLOW");
    assert!(ui.questions.is_empty(), "Edit inside project is auto-allowed in Edit mode");
    let _ = std::fs::remove_dir_all(&dir);

    let edit_hook = r#"read p; echo "EDIT:.git/hooks/pre-commit"; read ans; echo "FIN:$ans""#;
    let (engine, dir) = ask_engine_running("edit-mode-protected-hook", Box::new(move |_| Box::new(FileAskFake(edit_hook))));
    let mut engine = engine.with_mode(Mode::Edit);
    let mut ui = Asked { answers: [Some(Decision::Deny { reason: "no".into() })].into(), ..Asked::default() };
    let report = ask_turn(&mut engine, &mut ui).await;
    assert_eq!(report.text, "DENY");
    assert_eq!(ui.questions.len(), 1, "protected .git/hooks must still ask in Edit mode");
    let _ = std::fs::remove_dir_all(&dir);
}
