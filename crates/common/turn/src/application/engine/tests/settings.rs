//! Settings the person changes while a turn runs: the model, the effort and the mode reach the
//! running answer, the rest the next step.

use super::*;
use crate::application::engine::Settings;
use crate::domain::effort::EffortSetting;
use kael_backend::Effort;

/// Hangs the first time it runs in its folder and answers after that.
const HANGS_ONCE: &str = "if [ -e went-on ]; then printf 'FIN:the answer\\n'; else touch went-on; printf 'TOOL:Edit a.txt\\nTEXT:half an answer\\n'; sleep 30; fi";

fn ready_in(dir: &Path, ready: &[ProviderId]) -> Rig {
    let mut r = rig_in(dir.to_path_buf(), &states_for(ready), OK);
    r.engine = r.engine.with_idle_timeout(Duration::from_secs(10));
    r
}

/// Run a turn on a copy's person who sets `change` at the turn's first tool call.
async fn changed_meanwhile(r: &mut Rig, prompt: &str, change: impl FnOnce(&mut Engine)) -> TurnReport {
    let mut beside = r.engine.beside();
    let base = beside.settings();
    let (to, news) = tokio::sync::watch::channel(base.clone());
    r.engine.follow_settings(Some(news));
    change(&mut beside);
    r.ui.set_on_tool = Some((to, beside.settings()));
    let report = tokio::time::timeout(Duration::from_secs(8), r.turn(prompt, want(TaskType::Feature))).await.expect("the hanging attempt was left");
    r.engine.take_settings(&base, beside.settings());
    report
}

fn hanging(repo: &Repo, ready: &[ProviderId]) -> (Rig, ProviderId) {
    let r = ready_in(&repo.0, ready);
    let first = first_choice(TaskType::Feature, ready);
    r.script(first, HANGS_ONCE);
    (r, first)
}

#[tokio::test]
async fn another_model_takes_the_running_answer_over_at_once() {
    let repo = Repo::new("moved-model", true);
    let (mut r, first) = hanging(&repo, &[Claude, Codex]);
    let other = if first == Claude { Codex } else { Claude };
    let report = changed_meanwhile(&mut r, "add a retry", |e| e.set_pin(Pin::Provider(other))).await;
    assert_eq!((report.status, report.provider), (TurnStatus::Answered, Some(other)));
    let started = r.started();
    assert_eq!(started.len(), 2, "{started:?}");
    assert_eq!(r.engine.sessions.turns(), 2, "what was written before, and the answer");
    let told = &started[1].prompt;
    assert!(told.contains("half an answer") && told.contains("a.txt"), "it knows what was done: {told}");
    assert!(told.contains("you go on from there") && asked(told).ends_with("add a retry"), "{told}");
    assert_eq!(told.matches("[continue]").count(), 1, "{told}");
    assert!(r.ui.notes.iter().any(|n| n.starts_with(&format!("moved to {other}"))), "{:?}", r.ui.notes);
    assert_eq!(*r.engine.pin(), Pin::Provider(other), "and it holds for the next turns");
    assert!(r.engine.runtime.cooldowns.active(first, NOW).is_none() && r.engine.runtime.blocked.is_empty(), "nothing failed");

    let next = r.turn("and a test", want(TaskType::Feature)).await;
    assert_eq!(next.provider, Some(other));
    assert!(!r.started()[2].prompt.contains("[continue]"));
}

#[tokio::test]
async fn a_stop_before_the_answer_goes_on_under_the_new_setting_is_a_stop() {
    let (status, log) = stopped_between("moved-stopped", false).await;
    assert_eq!(status, TurnStatus::Cancelled);
    assert_eq!(log.iter().map(|t| t.written()).collect::<Vec<_>>(), [Some("half an answer"), Some("")]);
    assert!(log[0].moved().is_some() && log[1].stopped().is_some());
    assert_eq!(log[0].shown.asked_ms, log[1].shown.asked_ms, "two parts of one turn");
}

#[tokio::test]
async fn that_stop_is_kept_once_when_another_model_failed_before() {
    let (status, log) = stopped_between("moved-stopped-failed", true).await;
    assert_eq!(status, TurnStatus::Cancelled);
    assert_eq!(log.iter().map(|t| t.written()).collect::<Vec<_>>(), [None, Some("half an answer"), Some("")]);
}

/// How a turn ends, and what is kept of it, that is stopped while the CLI is still ending that
/// wrote before a setting changed; with `failed`, after another model's failure.
async fn stopped_between(name: &str, failed: bool) -> (TurnStatus, Vec<kael_session::domain::turn_record::TurnRecord>) {
    let repo = Repo::new(name, true);
    let mut r = ready_in(&repo.0, &[Claude, Codex]);
    let first = first_choice(TaskType::Feature, &[Claude, Codex]);
    let other = if first == Claude { Codex } else { Claude };
    r.script(first, QUOTA);
    r.script(if failed { other } else { first }, "trap '' TERM INT; printf 'TOOL:Read a.txt\\nTEXT:half an answer\\n'; while :; do sleep 0.1; done");
    let mut beside = r.engine.beside();
    let (to, news) = tokio::sync::watch::channel(beside.settings());
    r.engine.follow_settings(Some(news));
    if failed { beside.set_mode(Mode::Plan) } else { beside.set_pin(Pin::Provider(other)) }
    r.ui.set_on_tool = Some((to, beside.settings()));
    let (cancel, later) = (Cancel::new(), Cancel::new());
    let (stop, set) = (cancel.clone(), later.clone());
    r.ui.cancel_on_tool = Some(later);
    tokio::spawn(async move {
        set.cancelled().await;
        tokio::time::sleep(Duration::from_millis(400)).await;
        stop.cancel();
    });
    let judged = Judged::Providers(Some(want(TaskType::Feature)));
    let report = r.engine.run_judged_cancellable("add a retry", judged, &mut r.ui, &cancel).await;
    assert_eq!(r.started().len(), 1 + usize::from(failed), "nothing went on");
    (report.status, r.engine.sessions.log().to_vec())
}

#[tokio::test]
async fn a_newer_model_pick_wins_over_what_the_running_message_asked() {
    let repo = Repo::new("moved-asked", true);
    let mut r = ready_in(&repo.0, &[Claude, Codex]);
    r.script(Claude, HANGS_ONCE);
    r.engine.read_prompt_route("use claude, add a retry");
    let report = changed_meanwhile(&mut r, "use claude, add a retry", |e| e.set_pin(Pin::Provider(Codex))).await;
    assert_eq!((report.status, report.provider), (TurnStatus::Answered, Some(Codex)));
}

#[tokio::test]
async fn a_model_that_cannot_run_leaves_the_answer_where_it_is() {
    let repo = Repo::new("moved-unusable", true);
    let ready = [Claude, Codex];
    let (mut r, first) = (ready_in(&repo.0, &ready), first_choice(TaskType::Feature, &ready));
    r.script(first, ANSWERS_SOON);
    let report = changed_meanwhile(&mut r, "add a retry", |e| e.set_pin(Pin::Provider(Grok))).await;
    assert_eq!((report.status, report.provider), (TurnStatus::Answered, Some(first)), "{:?}", r.ui.notes);
    assert_eq!(r.started().len(), 1, "it was not stopped for it");
    assert!(r.ui.notes.iter().any(|n| n.starts_with("grok can't take this answer over (it isn't ready, /providers shows why), so ")), "{:?}", r.ui.notes);
}

#[tokio::test]
async fn another_effort_goes_on_with_the_same_model() {
    let repo = Repo::new("moved-effort", true);
    let (mut r, first) = hanging(&repo, &[Claude, Codex]);
    let report = changed_meanwhile(&mut r, "add a retry", |e| e.set_effort(EffortSetting::Fixed(Effort::Low))).await;
    assert_eq!((report.status, report.provider), (TurnStatus::Answered, Some(first)));
    assert_eq!(*r.efforts.lock().unwrap(), [Effort::Medium, Effort::Low]);
    assert!(r.ui.notes.iter().any(|n| n.ends_with("goes on from the work so far, now in low effort")), "{:?}", r.ui.notes);
}

#[tokio::test]
async fn plan_mode_stops_what_may_edit_and_goes_on_read_only() {
    let repo = Repo::new("moved-mode", true);
    let (mut r, _) = hanging(&repo, &[Claude, Codex]);
    let report = changed_meanwhile(&mut r, "add a retry", |e| e.set_mode(Mode::Plan)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    assert_eq!(r.started().iter().map(|s| s.mode).collect::<Vec<_>>(), [Mode::Edit, Mode::Plan]);
}

#[tokio::test]
async fn into_auto_mode_and_out_of_it_a_cli_starts_again_that_asks_differently_then() {
    for (provider, from, to, attempts) in [
        (Claude, Mode::Edit, Mode::Auto, 2),
        (Claude, Mode::Ask, Mode::Auto, 2),
        (Claude, Mode::Auto, Mode::Edit, 2),
        (Codex, Mode::Edit, Mode::Auto, 2),
        (Grok, Mode::Auto, Mode::Edit, 2),
        (Claude, Mode::Edit, Mode::Edit, 1),
    ] {
        let repo = Repo::new("into-auto", true);
        let mut r = ready_in(&repo.0, &[provider]);
        r.engine.set_mode(from);
        r.script(provider, ANSWERS_SOON);
        let report = changed_meanwhile(&mut r, "add a retry", |e| e.set_mode(to)).await;
        let modes: Vec<Mode> = r.started().iter().map(|s| s.mode).collect();
        assert_eq!((report.status, modes.len(), *modes.last().unwrap()), (TurnStatus::Answered, attempts, to), "{provider} {from} to {to}");
    }
}

/// Answers a moment after its first tool call.
const ANSWERS_SOON: &str = "printf 'TOOL:Edit a.txt\\n'; sleep 0.4; printf 'FIN:the answer\\n'";

#[tokio::test]
async fn what_the_running_answer_can_follow_does_not_start_it_again() {
    let repo = Repo::new("stays", true);
    let changes: [fn(&mut Engine); 4] = [
        |e| e.set_pin(Pin::Provider(Claude)),
        |e| e.set_effort(EffortSetting::Fixed(Effort::Medium)),
        |e| e.set_orchestrate(true),
        |e| e.sessions.set_name(Some("parser fix")),
    ];
    for change in changes {
        let mut r = ready_in(&repo.0, &[Claude]);
        r.script(Claude, ANSWERS_SOON);
        let report = changed_meanwhile(&mut r, "add a retry", change).await;
        assert_eq!((report.status, r.started().len()), (TurnStatus::Answered, 1));
        let mut wanted = rig(&[Claude]).engine;
        change(&mut wanted);
        let both = |e: &Engine| (e.mode(), e.pin().clone(), e.effort(), e.orchestrate(), e.sessions.name().map(String::from));
        assert_eq!(both(&r.engine), both(&wanted), "and it holds from now on");
    }
}

#[tokio::test]
async fn a_turn_in_a_mode_of_its_own_keeps_it() {
    let repo = Repo::new("borrowed", true);
    let mut r = ready_in(&repo.0, &[Claude]);
    r.script(Claude, ANSWERS_SOON);
    let base = r.engine.settings();
    let (to, news) = tokio::sync::watch::channel(base.clone());
    r.engine.follow_settings(Some(news));
    r.engine.lend_mode(Mode::Plan);
    let mut after: Settings = base.clone();
    after.mode = Mode::Auto;
    r.ui.set_on_tool = Some((to, after.clone()));
    let report = r.turn("review the changes", want(TaskType::Review)).await;
    assert_eq!((report.status, r.started().len()), (TurnStatus::Answered, 1));
    assert_eq!(r.engine.mode(), Mode::Plan, "/review stays read-only");
    r.engine.take_back_mode();
    assert_eq!(r.engine.mode(), Mode::Auto, "and what was picked meanwhile counts right after it");
    r.engine.take_settings(&base, after);
    assert_eq!(r.engine.mode(), Mode::Auto);
}

#[tokio::test]
async fn a_mode_picked_during_a_recipe_with_its_own_reaches_its_running_step_and_the_next() {
    let repo = Repo::new("recipe-mode", true);
    let (mut r, _) = hanging(&repo, &[Claude]);
    r.engine.set_mode(Mode::Auto);
    let base = r.engine.settings();
    r.engine.lend_mode(Mode::Edit);
    let (to, news) = tokio::sync::watch::channel(base.clone());
    r.engine.follow_settings(Some(news));
    let mut after = base.clone();
    after.mode = Mode::Plan;
    r.ui.set_on_tool = Some((to, after.clone()));
    r.turn("step one", want(TaskType::Feature)).await;
    r.turn("step two", want(TaskType::Feature)).await;
    assert_eq!(r.started().iter().map(|s| s.mode).collect::<Vec<_>>(), [Mode::Edit, Mode::Plan, Mode::Plan]);
    r.engine.take_back_mode();
    r.engine.take_settings(&base, after);
    assert_eq!(r.engine.mode(), Mode::Plan);
}

#[test]
fn a_mode_picked_while_a_message_is_compacted_first_counts_for_its_answer() {
    let mut r = rig(&[Claude]);
    let (mut beside, base, to) = following(&mut r);
    beside.set_mode(Mode::Plan);
    {
        let context = r.engine.summary_context(None);
        assert!(context.engine.stays_read_only());
        to.send_replace(beside.settings());
        context.engine.take_news();
        assert_eq!(context.engine.mode(), Mode::Plan);
    }
    assert_eq!((r.engine.mode(), r.engine.stays_read_only()), (Mode::Plan, false));
    beside.set_mode(Mode::Edit);
    to.send_replace(beside.settings());
    r.engine.take_news();
    assert_eq!(r.engine.mode(), Mode::Edit);
    r.engine.take_settings(&base, beside.settings());
    assert_eq!(r.engine.mode(), Mode::Edit);
}

#[tokio::test]
async fn a_copy_shows_what_the_running_turn_changed_so_far_and_saves_nothing() {
    let repo = Repo::new("so-far", true);
    let mut r = ready_in(&repo.0, &[Claude]);
    r.engine = r.engine.with_track_changes(true);
    r.script(Claude, "echo three >> a.txt; printf 'TOOL:Edit a.txt\\n'; sleep 0.8; printf 'FIN:done\\n'");
    let mut beside = r.engine.beside();
    assert!(!beside.look_at_running_turn().await, "no turn runs yet");
    let looking = async {
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            if beside.look_at_running_turn().await {
                break;
            }
        }
        beside
    };
    let (report, mut beside) = tokio::join!(r.turn("add a line", want(TaskType::Feature)), looking);
    assert_eq!(beside.last_changes().expect("changes so far").files[0].path, "a.txt");
    assert_eq!(report.changes.expect("changes").files.len(), 1);
    assert!(beside.is_beside() && beside.save_now().is_ok() && beside.session_path().is_none());
}

/// The engine follows a copy whose settings the test sends one after the other.
fn following(r: &mut Rig) -> (Engine, Settings, tokio::sync::watch::Sender<Settings>) {
    let beside = r.engine.beside();
    let base = beside.settings();
    let (to, news) = tokio::sync::watch::channel(base.clone());
    r.engine.follow_settings(Some(news));
    (beside, base, to)
}

#[tokio::test]
async fn what_was_changed_and_changed_back_is_as_the_person_left_it() {
    let mut r = rig(&[Claude, Codex]);
    let (mut beside, base, to) = following(&mut r);
    beside.set_mode(Mode::Auto);
    beside.set_pin(Pin::Provider(Codex));
    beside.set_effort(EffortSetting::Fixed(Effort::Low));
    beside.set_orchestrate(!r.engine.orchestrate());
    beside.set_show_thinking(true);
    to.send_replace(beside.settings());
    r.engine.take_news();
    assert_eq!((r.engine.mode(), r.engine.pin().clone()), (Mode::Auto, Pin::Provider(Codex)));
    assert_eq!(r.engine.show_thinking, Some(true), "/thinking during a turn counts for the next one");
    beside.set_mode(base.mode);
    beside.set_pin(base.pin.clone());
    beside.set_effort(base.effort);
    beside.set_orchestrate(!r.engine.orchestrate());
    r.engine.take_settings(&base, beside.settings());
    assert_eq!((r.engine.mode(), r.engine.pin().clone(), r.engine.effort(), r.engine.orchestrate()), (base.mode, base.pin, base.effort, beside.orchestrate()));
}

/// Nothing `rule` keeps from Codex goes there, and Claude is not stopped for it.
async fn refused_by(rule: Option<&str>, change: impl FnOnce(&mut Engine)) -> (Rig, TurnReport) {
    let repo = Repo::new(if rule.is_some() { "moved-refused-by-a-rule" } else { "moved-refused" }, true);
    let mut r = ready_in(&repo.0, &[Claude, Codex]);
    r.engine.set_pin(Pin::Provider(Claude));
    if let Some(rule) = rule {
        r.engine.guards.privacy = crate::domain::privacy::Policy::parse(rule, crate::domain::privacy::Source::User).0;
        r.engine.guards.read = None;
    }
    r.script(Claude, ANSWERS_SOON);
    let report = changed_meanwhile(&mut r, "read private/x.txt", change).await;
    (r, report)
}

#[tokio::test]
async fn a_model_the_privacy_rules_refuse_does_not_stop_the_running_one() {
    let (r, report) = refused_by(Some("block private/** from codex"), |e| e.set_pin(Pin::Provider(Codex))).await;
    assert_eq!((report.status, report.provider, r.started().len()), (TurnStatus::Answered, Some(Claude), 1));
    assert!(r.ui.notes.iter().any(|n| n.starts_with("codex can't take this answer over (") && n.contains("private/")), "{:?}", r.ui.notes);
}

#[tokio::test]
async fn nothing_more_leaves_once_local_only_is_on() {
    let (r, report) = refused_by(None, |e| {
        e.guards.privacy.set_local_only(true).unwrap();
        e.set_effort(EffortSetting::Fixed(Effort::Low));
    })
    .await;
    assert_eq!((report.status, r.started().len()), (TurnStatus::Answered, 1));
    assert!(r.ui.notes.iter().any(|n| n.contains("can't be started again (local-only mode is on)")), "{:?}", r.ui.notes);
}

#[tokio::test]
async fn a_pick_counts_once_the_sessions_ask_is_dropped() {
    let repo = Repo::new("moved-dropped", true);
    let mut r = ready_in(&repo.0, &[Claude, Codex]);
    r.script(Claude, HANGS_ONCE);
    r.engine.read_prompt_route("from now on use claude. Add a retry");
    let report = changed_meanwhile(&mut r, "from now on use claude. Add a retry", |e| {
        e.hear_session();
        e.set_pin(Pin::Provider(Codex));
        assert!(e.clear_session_asks());
    })
    .await;
    assert_eq!((report.status, report.provider), (TurnStatus::Answered, Some(Codex)));
}

#[tokio::test]
async fn a_pick_during_the_collecting_turn_moves_it() {
    let repo = Repo::new("moved-collecting", true);
    let mut r = super::orchestration::orchestrating(ready_in(&repo.0, &[Claude, Codex]));
    r.script(Claude, HANGS_ONCE);
    r.engine.call_planner_back("claude:claude-opus-5-5", &[], Default::default());
    let report = changed_meanwhile(&mut r, "[workers] collect them", |e| e.set_pin(Pin::Provider(Codex))).await;
    assert_eq!((report.status, report.provider), (TurnStatus::Answered, Some(Codex)), "{:?}", r.ui.notes);
}

#[tokio::test]
async fn plan_mode_ends_the_collecting_turn_for_nothing_may_merge() {
    let repo = Repo::new("plan-collecting", true);
    let mut r = super::orchestration::orchestrating(ready_in(&repo.0, &[Claude]));
    r.script(Claude, HANGS_ONCE);
    r.engine.call_planner_back("claude:claude-opus-5-5", &[], Default::default());
    let report = changed_meanwhile(&mut r, "[workers] collect them", |e| e.set_mode(Mode::Plan)).await;
    assert_eq!((report.status, r.started().len()), (TurnStatus::Cancelled, 1), "no read-only model is asked to merge");
}

/// A check that fails, during which the person sets something.
struct PickedMeanwhile(Mutex<Option<(tokio::sync::watch::Sender<Settings>, Settings)>>, Mutex<Vec<tokio::sync::watch::Sender<Settings>>>);

impl kael_orchestration::application::ports::Checks for PickedMeanwhile {
    fn test_command(&self, _dir: &Path) -> Option<String> {
        None
    }
    fn run(&self, _dir: &Path, _command: &str, _stop: &dyn Fn() -> bool) -> kael_orchestration::application::ports::CheckRun {
        if let Some((to, settings)) = self.0.lock().unwrap().take() {
            to.send_replace(settings);
            self.1.lock().unwrap().push(to);
        }
        super::quality::failing()
    }
}

#[tokio::test]
async fn a_pick_during_the_check_is_not_overruled_by_the_retry_after_it() {
    let repo = Repo::new("moved-check", true);
    let mut r = ready_in(&repo.0, &[Claude, Codex]);
    let first = first_choice(TaskType::Feature, &[Claude, Codex]);
    let other = if first == Claude { Codex } else { Claude };
    let (mut beside, base, to) = following(&mut r);
    beside.set_pin(Pin::Provider(other));
    let checks = Arc::new(PickedMeanwhile(Mutex::new(Some((to, beside.settings()))), Mutex::default()));
    r.engine = r.engine.with_track_changes(true).with_verify(crate::domain::verify_mode::VerifyMode::Command("c".into()), Some(checks), None);
    r.script(first, "echo more >> a.txt; printf 'TOOL:Edit a.txt\\nFIN:edited\\n'");
    r.turn("edit a", want(TaskType::Feature)).await;
    assert_eq!(r.started().iter().map(|s| s.provider).collect::<Vec<_>>(), [first], "no retry on a model of Kael's own choice");
    r.engine.take_settings(&base, beside.settings());
    assert_eq!(*r.engine.pin(), Pin::Provider(other));
}

#[test]
fn the_uncensored_pin_runs_on_each_of_its_hosts() {
    use kael_routing::domain::prompt_route::runs;
    assert!(runs(&Pin::Provider(ProviderId::Uncensored), ProviderId::NanoGpt, "yetalabs/kimi-k3.1-pro-abliterated"));
    assert!(!runs(&Pin::Provider(ProviderId::Uncensored), Claude, "claude-sonnet-5-5"));
}

#[tokio::test]
async fn a_name_a_copy_asked_for_goes_to_its_conversation_unless_the_person_named_it() {
    let (repo, state) = (Repo::new("name-copy", true), super::persistence::StateDir::new("name-copy"));
    let mut r = super::persistence::persisting(&repo, &state, &[Claude]);
    r.script(Claude, "printf 'FIN:Retry on timeout\\n'");
    r.turn("add a retry", want(TaskType::Feature)).await;
    let mut copy = r.engine.beside();
    copy.name_session().await;
    assert_eq!(r.engine.take_name(&copy), Some("Retry on timeout"));
    r.engine.sessions.set_name(Some("my own"));
    assert_eq!(r.engine.take_name(&copy), None);
    assert_eq!(r.engine.sessions.name(), Some("my own"));

    r.engine.new_session();
    r.turn("another one", want(TaskType::Feature)).await;
    let (mut copy, left) = (r.engine.beside(), r.engine.session_path().unwrap().to_path_buf());
    copy.name_session().await;
    r.engine.new_session();
    assert_eq!(r.engine.take_name(&copy), None, "another conversation is open");
    assert_eq!(r.engine.sessions.name(), None);
    r.engine.resume_from(&left).unwrap();
    assert_eq!(r.engine.sessions.name(), Some("Retry on timeout"));
}

#[tokio::test]
async fn an_answer_kept_from_a_refused_pick_still_fails_over() {
    let repo = Repo::new("kept-fails", true);
    let ready = [Claude, Codex];
    let (mut r, first) = (ready_in(&repo.0, &ready), first_choice(TaskType::Feature, &ready));
    r.script(first, "printf 'TOOL:Edit a.txt\\n'; sleep 0.4; printf 'FAIL:usage limit reached|1794853451\\n'");
    let report = changed_meanwhile(&mut r, "add a retry", |e| e.set_pin(Pin::Provider(Grok))).await;
    assert_eq!(report.status, TurnStatus::Answered, "{:?}", r.ui.notes);
    assert_ne!(report.provider, Some(first));
}

#[tokio::test]
async fn the_same_pick_again_says_why_it_still_cannot_run() {
    let repo = Repo::new("again", true);
    let mut r = ready_in(&repo.0, &[Codex]);
    r.engine.set_pin(Pin::Provider(Grok));
    r.engine.read_prompt_route("use codex, add a retry");
    r.script(Codex, ANSWERS_SOON);
    let report = changed_meanwhile(&mut r, "use codex, add a retry", |e| e.set_pin(Pin::Provider(Grok))).await;
    assert_eq!((report.status, report.provider), (TurnStatus::Answered, Some(Codex)));
    assert!(r.ui.notes.iter().any(|n| n.starts_with("grok can't take this answer over")), "{:?}", r.ui.notes);
}
