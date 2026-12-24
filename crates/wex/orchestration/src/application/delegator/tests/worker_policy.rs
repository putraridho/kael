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

    fn approver(&self, dir: &Path, read_only: bool, repo: &Path, leave: LeaveNow) -> Arc<dyn kael_backend::Approver> {
        OpenPolicy.approver(dir, read_only, repo, leave)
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

    fn approver(&self, _dir: &Path, _read_only: bool, _repo: &Path, _leave: LeaveNow) -> Arc<dyn kael_backend::Approver> {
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
