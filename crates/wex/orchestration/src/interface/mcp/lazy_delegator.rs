//! The real delegator, built on first use: probing providers takes seconds and the MCP
//! handshake must not wait for it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::sync::OnceCell;

use kael_judgment::application::judge::Router;
use kael_judgment::infrastructure::typesafe_http::TypeSafe;
use crate::application::delegator::Delegator;
use crate::application::ports::{router_judge, BoxFut, DelegateApi, MailboxApi, StepBoard, WorkerPolicy};
use crate::domain::delegation::DelegateRequest;
use crate::domain::grilling::GrillMode;
use crate::infrastructure::adapters;
use crate::infrastructure::git_worktrees::GitWorktrees;
use crate::infrastructure::grill_desk_file::DeskFiles;
use crate::infrastructure::worker_file::Store;
use crate::infrastructure::worker_mailbox_file::MailboxFiles;
use crate::infrastructure::worker_pilot_file::FilePilot;
use kael_providers::application::provider_registry::Runtime;
use kael_shared::infrastructure::jsonl_log as log;

/// The privacy policy and permission mode workers run under, built from the state directory
/// and the project: the binary supplies it (it lives outside this context).
pub type PolicyFor = Box<dyn Fn(&Path, &Path) -> Arc<dyn WorkerPolicy> + Send + Sync>;

/// The plan beside the chat of a conversation (`state directory`, `conversation`): the binary
/// supplies it, as plans are kept outside this context.
pub type StepsFor = Box<dyn Fn(&Path, &str) -> Arc<dyn StepBoard> + Send + Sync>;

/// A planner's `provider:model` and the models its workers may not use.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Plan {
    pub(super) planner: String,
    pub(super) avoid: HashSet<(kael_shared::ProviderId, String)>,
    pub(super) asked: Vec<String>,
    /// Whether its workers are grilled.
    pub(super) grill: GrillMode,
    /// A later planner took over: look at the saved records again before its first call,
    /// so finished work of a daemon that has exited since (an older build's) is adopted.
    pub(super) look_again: bool,
}

/// Builds the real [`Delegator`] on first use: probing providers takes seconds and the
/// MCP handshake must not wait for it.
pub(super) struct Lazy {
    pub(super) dir: PathBuf,
    /// The latest planner and the models it rules out: a daemon's delegator serves the
    /// conversation's next planner too, which may rule out others ([`Lazy::replan`]).
    pub(super) plan: Mutex<Plan>,
    pub(super) conversation: Option<String>,
    pub(super) cell: OnceCell<Arc<Delegator>>,
    pub(super) policy_for: Arc<PolicyFor>,
    pub(super) steps_for: Arc<StepsFor>,
    pub(super) verify_gate: Arc<tokio::sync::Semaphore>,
}

impl Lazy {
    async fn build(&self) -> Result<Arc<Delegator>> {
        let router = Arc::new(Router::new(TypeSafe::from_env().unwrap_or_else(|_| TypeSafe::unconfigured()), 1.0).with_jev_timeout_from(&kael_shared::infrastructure::system_host::SystemHost));
        let state = log::state_dir().context("no state directory (is HOME set?)")?;
        let worktrees = GitWorktrees::new(&self.dir, state.join("worktrees"))?;
        let mut runtime = Runtime::start(std::sync::Arc::new(kael_providers::infrastructure::probe_facts::SystemProbes)).await;
        runtime.attach_project(&self.dir);
        let delegator = Delegator::new(runtime, router_judge(router), Box::new(worktrees), adapters::real((self.policy_for)(&state, &self.dir)))
            .with_log(log::path_from_env("JEV_DELEGATE_LOG", "orchestration.jsonl"))
            .with_claims(Some(state.join(kael_shared::application::claimed_changes::FILE)))
            .with_session(self.conversation.clone())
            .with_steps(self.conversation.as_deref().map(|c| (self.steps_for)(&state, c)))
            .with_auto_merge(auto_merge_on(kael_shared::infrastructure::env_file::lookup("JEV_AUTO_MERGE").as_deref()))
            .with_verify_gate(self.verify_gate.clone())
            .with_records(Arc::new(Store { dir: state.join("workers") }))
            .with_pilot(Arc::new(FilePilot::new(&state)))
            .with_mailbox(Arc::new(MailboxFiles::new(&state, self.conversation.as_deref())))
            .with_desk(Arc::new(DeskFiles::new(&state)));
        let delegator = match std::env::current_exe() {
            Ok(bin) => delegator.with_worker_mcp(bin, state.clone()).with_mcp_writer(Arc::new(kael_backend::infrastructure::claude::claude_cli::mcp_config::write_mcp_config)),
            Err(_) => delegator,
        };
        delegator.recover().await;
        Ok(Arc::new(delegator))
    }

    /// The delegator, built on first use, under the latest planner's plan.
    pub(super) async fn delegator(&self) -> Result<&Arc<Delegator>> {
        let d = self.cell.get_or_try_init(|| self.build()).await?;
        let Plan { planner, avoid, asked, grill, look_again } = {
            let mut plan = self.plan.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            let now = plan.clone();
            plan.look_again = false;
            now
        };
        d.replan(planner, avoid, asked, grill);
        if look_again {
            d.recover().await;
        }
        Ok(d)
    }

    /// The conversation's next planner took over: its plan holds from the next call on.
    pub(super) fn replan(&self, plan: Plan) {
        *self.plan.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = plan;
    }

    /// The delegator, built on demand (after a restart a worker lives only in the saved
    /// registry), or why delegation is unavailable.
    async fn known(&self) -> Result<&Arc<Delegator>, String> {
        self.delegator().await.map_err(|e| format!("delegation is not available: {e:#}"))
    }
}

/// Every call goes to the real delegator's own [`DelegateApi`] once it is built.
impl DelegateApi for Lazy {
    fn list_models(&self) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { DelegateApi::list_models(self.known().await?).await })
    }

    fn start(&self, req: DelegateRequest) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move {
            match self.known().await {
                Ok(d) => DelegateApi::start(d, req).await,
                Err(e) => Err(format!("{e}. Do this piece yourself.")),
            }
        })
    }

    fn wait(&self, task_ids: Option<Vec<String>>, timeout: Option<Duration>, any: bool) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { Arc::clone(self.known().await?).wait_detached(task_ids, timeout, any).await })
    }

    fn collect(&self, task_ids: Option<Vec<String>>) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { DelegateApi::collect(self.known().await?, task_ids).await })
    }

    fn show_diff(&self, worker_id: String, file: Option<String>, offset: usize) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { DelegateApi::show_diff(self.known().await?, worker_id, file, offset).await })
    }

    fn show_report(&self, worker_id: String, offset: usize) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { DelegateApi::show_report(self.known().await?, worker_id, offset).await })
    }

    fn merge(&self, worker_id: String, files: Option<Vec<String>>) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { DelegateApi::merge(self.known().await?, worker_id, files).await })
    }

    fn discard(&self, worker_id: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { DelegateApi::discard(self.known().await?, worker_id).await })
    }

    fn undo(&self, worker_id: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { DelegateApi::undo(self.known().await?, worker_id).await })
    }

    fn stop(&self, task_id: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { DelegateApi::stop(self.known().await?, task_id).await })
    }
}

/// Every messaging call goes to the real delegator's own [`MailboxApi`] once it is built.
impl MailboxApi for Lazy {
    fn send_message(&self, me: String, to: String, text: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { MailboxApi::send_message(self.known().await?, me, to, text).await })
    }

    fn read_messages(&self, me: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { MailboxApi::read_messages(self.known().await?, me).await })
    }

    fn peers(&self, me: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { MailboxApi::peers(self.known().await?, me).await })
    }
}

/// Auto-merge is on unless `JEV_AUTO_MERGE` says off (`0`, `off`, `false`, `no`).
pub(super) fn auto_merge_on(setting: Option<&str>) -> bool {
    !setting.map(str::trim).is_some_and(|v| ["0", "off", "false", "no"].iter().any(|off| v.eq_ignore_ascii_case(off)))
}
