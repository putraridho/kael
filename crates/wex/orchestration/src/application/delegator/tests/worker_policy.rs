use super::*;

/// Refuses the models in `denied`, and paid ones (DeepSeek) on a retry when paid-fallback is off.
#[derive(Default)]
pub(super) struct PickyPolicy {
    pub(super) denied: Vec<(ProviderId, &'static str)>,
    pub(super) paid_fallback_off: bool,
}

impl WorkerPolicy for PickyPolicy {
    fn screen(&self, repo: &Path, outgoing: &str, brief: &str) -> Screen {
        OpenPolicy.screen(repo, outgoing, brief)
    }

    fn admits(&self, provider: ProviderId, model: &str, attempts: u32) -> bool {
        !self.denied.contains(&(provider, model)) && (provider != DeepSeek || !self.paid_fallback_off || attempts == 0)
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

fn policy_rig(ready: &[ProviderId], policy: PickyPolicy) -> Rig {
    let mut rig = rig(ready, TaskType::Feature);
    *lock(&rig.d.runtime) = Runtime::for_tests(kael_shared::ALL_PROVIDERS.iter().map(|provider| availability(*provider, ready.contains(provider))).collect());
    rig.scripts.lock().unwrap().insert(DeepSeek, OK);
    rig.d.policy = Arc::new(policy);
    rig
}

#[tokio::test]
async fn model_admission_filters_before_worker_pick_without_removing_the_provider() {
    let rig = policy_rig(&[Claude], PickyPolicy { denied: vec![(Claude, "claude-haiku-5-5")], ..PickyPolicy::default() });
    let result = rig.d.delegate(brief("x")).await;
    assert!(result.ok, "{:?}", result.error);
    assert_eq!(result.model.as_deref(), Some("claude-sonnet-5-5"));

    let rig = policy_rig(&[Claude, Codex], PickyPolicy { denied: vec![(Claude, "claude-sonnet-5-5")], ..PickyPolicy::default() });
    assert_eq!(rig.d.delegate(brief("x")).await.provider, Some(Codex));
}

#[tokio::test]
async fn when_no_model_is_admitted_nothing_starts_and_no_worktree_is_made() {
    let rig = policy_rig(&[DeepSeek], PickyPolicy { denied: vec![(DeepSeek, "deepseek-flash"), (DeepSeek, "deepseek-v4-pro")], ..PickyPolicy::default() });
    let result = rig.d.delegate(brief("x")).await;
    assert!(!result.ok);
    assert!(rig.started.lock().unwrap().is_empty());
    assert!(rig.wt.created.lock().unwrap().is_empty());
}

#[tokio::test]
async fn paid_fallback_off_allows_initial_paid_work_but_blocks_paid_retry() {
    let rig = policy_rig(&[DeepSeek], PickyPolicy { paid_fallback_off: true, ..PickyPolicy::default() });
    assert_eq!(rig.d.delegate(brief("x")).await.provider, Some(DeepSeek));

    for paid_fallback_off in [true, false] {
        let rig = policy_rig(&[Claude, DeepSeek], PickyPolicy { paid_fallback_off, ..PickyPolicy::default() });
        rig.scripts.lock().unwrap().insert(Claude, QUOTA);
        let result = rig.d.delegate(brief("x")).await;
        assert_eq!(result.ok, !paid_fallback_off, "{:?}", result.error);
        assert_eq!(rig.started.lock().unwrap().len(), if paid_fallback_off { 1 } else { 2 });
    }
}

/// Denies every permission request with `NO_ONE_TO_ASK`, as non-interactive workers do when a
/// Bash command falls outside the worker allowlist.
struct DenyUnaskedPolicy;

impl WorkerPolicy for DenyUnaskedPolicy {
    fn screen(&self, repo: &Path, outgoing: &str, brief: &str) -> Screen {
        OpenPolicy.screen(repo, outgoing, brief)
    }

    fn admits(&self, provider: ProviderId, model: &str, attempts: u32) -> bool {
        OpenPolicy.admits(provider, model, attempts)
    }

    fn outgoing(&self, prompt: &str, provider: ProviderId, model: &str, now_ms: u64) -> String {
        OpenPolicy.outgoing(prompt, provider, model, now_ms)
    }

    fn request(&self, dir: &Path, model: &str, prompt: String, read_only: bool, leave: Leave) -> kael_backend::TurnRequest {
        OpenPolicy.request(dir, model, prompt, read_only, leave)
    }

    fn approver(&self, _dir: &Path, _read_only: bool, _repo: &Path, _leave: LeaveNow, _on_skip: OnSkip) -> Arc<dyn kael_backend::Approver> {
        struct DenyAll;
        impl kael_backend::Approver for DenyAll {
            fn decide<'a>(
                &'a self,
                _req: &'a kael_backend::PermissionRequest,
            ) -> std::pin::Pin<Box<dyn std::future::Future<Output = kael_backend::Decision> + Send + 'a>> {
                Box::pin(async { kael_backend::Decision::Deny { reason: kael_backend::NO_ONE_TO_ASK.into() } })
            }
        }
        Arc::new(DenyAll)
    }
}

/// A scripted CLI that can also emit `ASK:<tool>:<summary>` permission requests and return
/// `ErrorKind::Empty` on `FAIL:empty response`, matching Antigravity ending empty on `reject_once`.
struct AskingCli(ScriptedCli);

impl kael_backend::Backend for AskingCli {
    fn provider(&self) -> ProviderId {
        self.0.provider()
    }
    fn command(&self, req: &kael_backend::TurnRequest) -> tokio::process::Command {
        self.0.command(req)
    }
    fn parse_line(&self, line: &str) -> Vec<kael_backend::Event> {
        if let Some(rest) = line.trim_end().strip_prefix("ASK:") {
            let (tool, summary) = rest.split_once(':').unwrap_or((rest, ""));
            return vec![kael_backend::Event::PermissionRequest(kael_backend::PermissionRequest {
                id: "q1".into(),
                tool: tool.into(),
                input: Default::default(),
                summary: summary.into(),
                blocked_path: None,
            })];
        }
        self.0.parse_line(line)
    }
    fn classify_error(&self, message: &str) -> ErrorKind {
        if message.contains("empty response") {
            ErrorKind::Empty
        } else {
            self.0.classify_error(message)
        }
    }
    fn interactive(&self) -> bool {
        true
    }
    fn stdin_payload(&self, req: &kael_backend::TurnRequest) -> Option<String> {
        Some(format!("{}\n", req.prompt.replace('\n', " ")))
    }
    fn permission_response(&self, req: &kael_backend::PermissionRequest, decision: &kael_backend::Decision) -> Option<String> {
        Some(match decision {
            kael_backend::Decision::Allow | kael_backend::Decision::AllowAlways => format!("{}:ALLOW", req.id),
            kael_backend::Decision::Deny { reason } => format!("{}:DENY:{reason}", req.id),
        })
    }
}

fn asking_rig(script: &'static str) -> Rig {
    let mut rig = rig(&[Gemini], TaskType::Feature);
    let (st, md) = (rig.started.clone(), rig.modes.clone());
    rig.d = rig.d.with_backend_factory(Box::new(move |p| Box::new(AskingCli(fake_cli(p, script, &st, &md)))));
    rig.d.policy = Arc::new(DenyUnaskedPolicy);
    rig
}

#[tokio::test]
async fn a_worker_that_ends_empty_after_a_denied_tool_gets_one_recovery_pass() {
    let rig = asking_rig(
        "read prompt\n\
         case \"$prompt\" in\n\
           *\"tool call was denied\"*) printf 'FIN:edits are in place; checks could not run\\n' ;;\n\
           *) printf 'TOOL:Edit a.rs\\nASK:Bash:node -e 1\\n'; read ans; printf 'FAIL:the CLI returned an empty response\\n' ;;\n\
         esac\n",
    );
    let result = rig.d.delegate(brief("polish the panel")).await;
    assert!(result.ok, "{:?}", result.error);
    assert!(result.summary.contains("edits are in place"), "{}", result.summary);
    let started = rig.started.lock().unwrap();
    assert_eq!(started.len(), 2, "initial pass + one recovery pass");
    assert_eq!(started[0].2, started[1].2, "recovery runs in the same worktree");
    assert!(started[1].3.contains("- ran Edit a.rs"), "recovery recaps prior steps: {}", started[1].3);
    assert!(started[1].3.contains("Do not retry it or work around it"), "{}", started[1].3);
}

#[tokio::test]
async fn a_worker_that_hits_tool_denied_again_on_recovery_fails_without_looping() {
    let rig = asking_rig(
        "read prompt; printf 'ASK:Bash:node -e 1\\n'; read ans; printf 'FAIL:the CLI returned an empty response\\n'",
    );
    let result = rig.d.delegate(brief("polish the panel")).await;
    assert!(!result.ok);
    assert!(result.error.as_deref().unwrap_or("").contains("Bash was denied"), "{:?}", result.error);
    assert_eq!(rig.started.lock().unwrap().len(), 2, "at most one recovery pass, never a loop");
}

/// Denies every call as the CLI's rules do, and says that auto mode skipped it.
struct SkippingPolicy(kael_backend::auto_skip::Refusal);

impl WorkerPolicy for SkippingPolicy {
    fn screen(&self, repo: &Path, outgoing: &str, brief: &str) -> Screen {
        OpenPolicy.screen(repo, outgoing, brief)
    }
    fn outgoing(&self, prompt: &str, provider: ProviderId, model: &str, now_ms: u64) -> String {
        OpenPolicy.outgoing(prompt, provider, model, now_ms)
    }
    fn request(&self, dir: &Path, model: &str, prompt: String, read_only: bool, leave: Leave) -> kael_backend::TurnRequest {
        OpenPolicy.request(dir, model, prompt, read_only, leave)
    }
    fn approver(&self, _dir: &Path, _read_only: bool, _repo: &Path, _leave: LeaveNow, on_skip: OnSkip) -> Arc<dyn kael_backend::Approver> {
        struct Skips(kael_backend::auto_skip::Refusal, OnSkip);
        impl kael_backend::Approver for Skips {
            fn decide<'a>(
                &'a self,
                req: &'a kael_backend::PermissionRequest,
            ) -> std::pin::Pin<Box<dyn std::future::Future<Output = kael_backend::Decision> + Send + 'a>> {
                (self.1)(kael_backend::auto_skip::Skipped::of(req, &self.0));
                Box::pin(async { kael_backend::Decision::Deny { reason: kael_backend::NO_ONE_TO_ASK.into() } })
            }
        }
        Arc::new(Skips(self.0.clone(), on_skip))
    }
}

/// [`asking_rig`] in conversation `c`, in auto mode, whose every call is skipped because it publishes.
fn skipping_rig(script: &'static str) -> (Rig, PathBuf) {
    use kael_backend::auto_skip::{Refusal, Why};
    let mut rig = asking_rig(script);
    let state = temp_dir("skips");
    let file = crate::domain::leave::mode_file(&state, "c");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "auto").unwrap();
    rig.d.policy = Arc::new(SkippingPolicy(Refusal::new(Why::CannotUndo, "publishes a package")));
    rig.d = rig
        .d
        .with_session(Some("c".into()))
        .with_records(Arc::new(Store { dir: state.join("workers") }))
        .with_desk(Arc::new(crate::infrastructure::grill_desk_file::DeskFiles::new(&state)));
    (rig, state)
}

#[tokio::test]
async fn what_auto_mode_skipped_reaches_the_planner_and_the_person() {
    let (rig, state) = skipping_rig("read prompt; printf 'TOOL:Edit a.rs\\nASK:Bash:npm publish\\nASK:Bash:npm publish\\n'; read ans; read ans; printf 'FIN:did the rest\\n'");
    let result = rig.d.delegate(DelegateRequest { part: Some("Release".into()), ..brief("release it") }).await;
    assert!(result.ok, "{:?}", result.error);
    let rendered = result.render();
    assert_eq!(rendered.matches("Skipped in auto: `npm publish` (it publishes a package)").count(), 1, "tried twice, told once: {rendered}");
    assert!(rendered.contains("tell the user that it was left out"), "{rendered}");
    let told = crate::infrastructure::grill_desk_file::take_skipped(&state, "c");
    assert_eq!(told.iter().map(|s| (s.summary.as_str(), s.worker.as_deref(), s.can_run())).collect::<Vec<_>>(), [("npm publish", Some("Release"), false)]);
    let steps = Store { dir: state.join("workers") }.steps(&result.worker_id);
    assert!(steps.iter().any(|s| matches!(s, crate::domain::worker_step::WorkerStep::Note(t) if t.contains("skipped") && t.contains("npm publish"))), "{steps:?}");
    assert!(rig.started.lock().unwrap()[0].3.starts_with("Nobody is there to answer"), "it is told so");
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn the_recovery_pass_is_told_what_was_refused_and_why() {
    let (rig, state) = skipping_rig(
        "read prompt\n\
         case \"$prompt\" in\n\
           *\"tool call was denied\"*) printf 'FIN:the rest is in place\\n' ;;\n\
           *) printf 'TOOL:Edit a.rs\\nASK:Bash:npm publish\\n'; read ans; printf 'FAIL:the CLI returned an empty response\\n' ;;\n\
         esac\n",
    );
    let result = rig.d.delegate(brief("release it")).await;
    assert!(result.ok && result.render().contains("Skipped in auto: `npm publish`"), "{}", result.render());
    let started = rig.started.lock().unwrap();
    assert_eq!(started.len(), 2);
    assert!(started[1].3.contains("- npm publish: it publishes a package"), "{}", started[1].3);
    assert_eq!(started[1].3.matches("Nobody is there to answer").count(), 1);
    let _ = std::fs::remove_dir_all(&state);
}

const ENDS_ON_A_REFUSAL: &str = "read prompt; printf 'TOOL:Edit a.rs\\nASK:Bash:npm publish\\n'; read ans; printf 'FAIL:the CLI returned an empty response\\n'";

#[tokio::test]
async fn work_whose_worker_ends_on_a_refusal_goes_to_the_planner_and_is_not_lost() {
    let (rig, state) = skipping_rig(ENDS_ON_A_REFUSAL);
    let result = rig.d.delegate(brief("release it")).await;
    assert_eq!(result.landing, Landing::Review(ReviewReason::NoReport));
    assert!(result.ok && !result.stats.is_empty() && !result.shown.is_empty(), "the planner sees what it changed");
    assert!(rig.wt.applied.lock().unwrap().is_empty(), "nothing merges by itself");
    assert!(rig.wt.removed.lock().unwrap().is_empty(), "its worktree is kept to merge from");
    let rendered = result.render();
    assert!(rendered.contains("may not be finished") && rendered.contains("Skipped in auto: `npm publish`"), "{rendered}");
    rig.d.merge(&result.worker_id, None).await.unwrap();
    assert_eq!(rig.wt.applied.lock().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn a_worker_that_ends_on_a_refusal_with_nothing_done_fails_and_says_what_was_refused() {
    let (rig, state) = skipping_rig(ENDS_ON_A_REFUSAL);
    *rig.wt.patch.lock().unwrap() = Some(String::new());
    let result = rig.d.delegate(brief("release it")).await;
    let rendered = result.render();
    assert!(!result.ok && rendered.contains("FAILED") && rendered.contains("Skipped in auto: `npm publish`"), "{rendered}");
    assert_eq!(rig.wt.removed.lock().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn work_whose_changes_cannot_be_read_after_a_refusal_is_kept() {
    let (rig, state) = skipping_rig(ENDS_ON_A_REFUSAL);
    rig.wt.diff_fails.store(true, Ordering::SeqCst);
    let result = rig.d.delegate(brief("release it")).await;
    let error = result.error.clone().unwrap_or_default();
    assert!(!result.ok && error.contains("could not be read") && error.contains("They are kept in"), "{error}");
    assert!(rig.wt.removed.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn work_is_kept_when_the_recovery_pass_ends_with_no_answer_and_no_other_refusal() {
    let (rig, state) = skipping_rig(
        "read prompt\n\
         case \"$prompt\" in\n\
           *\"tool call was denied\"*) printf 'TOOL:Edit b.rs\\nFAIL:the CLI returned an empty response\\n' ;;\n\
           *) printf 'TOOL:Edit a.rs\\nASK:Bash:npm publish\\n'; read ans; printf 'FAIL:the CLI returned an empty response\\n' ;;\n\
         esac\n",
    );
    let result = rig.d.delegate(brief("release it")).await;
    assert_eq!(result.landing, Landing::Review(ReviewReason::NoReport), "{}", result.render());
    assert!(rig.wt.removed.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&state);
}

#[tokio::test]
async fn a_grilling_that_was_asked_for_is_not_dropped_silently() {
    use crate::application::ports::GrillDesk as _;
    let (rig, state) = skipping_rig(ENDS_ON_A_REFUSAL);
    rig.d.replan(String::new(), Default::default(), Vec::new(), crate::domain::grilling::GrillMode::On);
    let result = rig.d.delegate(brief("release it")).await;
    assert_eq!(result.landing, Landing::Review(ReviewReason::NoReport));
    assert!(result.render().contains("grilling: not done: the builder ended without a report"), "{}", result.render());
    let news = crate::infrastructure::grill_desk_file::DeskFiles::new(&state).take_news("c");
    assert!(news.iter().any(|n| n.contains("was not grilled: the builder ended without a report")), "{news:?}");
    let report = Store { dir: state.join("workers") }.read_report(&result.worker_id);
    assert!(report.is_some_and(|r| r.contains("without an answer")));
    let _ = std::fs::remove_dir_all(&state);
}
