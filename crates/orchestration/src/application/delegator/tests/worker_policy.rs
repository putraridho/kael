use super::*;

/// Refuses the models in `denied`, and paid ones (DeepSeek) on a retry when paid-fallback is off.
#[derive(Default)]
struct PickyPolicy {
    denied: Vec<(ProviderId, &'static str)>,
    paid_fallback_off: bool,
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

    fn request(&self, dir: &Path, model: &str, prompt: String, read_only: bool) -> kael_backend::TurnRequest {
        OpenPolicy.request(dir, model, prompt, read_only)
    }

    fn approver(&self, dir: &Path, read_only: bool) -> Arc<dyn kael_backend::Approver> {
        OpenPolicy.approver(dir, read_only)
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
