//! Messages between the planner and the workers: the [`MailboxApi`] the delegate server
//! offers, the notice `wait` adds when the planner has mail, and the messaging tools a
//! worker is given.

use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use kael_backend::{Approver, Backend, Decision, ElicitationAnswer, ElicitationRequest, McpAttachment, PermissionRequest, ProviderId, Questioner};

use kael_judgment::domain::security::kept_from_worker;

use crate::application::ports::{BoxFut, Mailbox, MailboxApi};
use crate::domain::worker_mailbox::{inbox_text, Envelope, PLANNER};

use super::{lock, Delegator};

/// What every method says when no mailbox was configured.
const NOT_AVAILABLE: &str = "messaging is not available";

/// The name of the MCP server a worker's messaging tools come from; they reach the worker
/// as `mcp__kael-mail__<tool>`.
pub(super) const MAIL_SERVER: &str = "kael-mail";

/// The messaging tools, by the name the server gives them.
const MAIL_TOOLS: [&str; 3] = ["send_message", "read_messages", "peers"];

/// Writes the file a Claude Code worker's `--mcp-config` reads. The composition root passes
/// `write_mcp_config`; the application never reaches into a backend's infrastructure.
pub type McpWriter = Arc<dyn Fn(&McpAttachment) -> io::Result<()> + Send + Sync>;

/// The server binary a worker's messaging tools run from, and where each worker's config
/// file for it is written.
pub(super) struct WorkerMcp {
    pub(super) bin: PathBuf,
    pub(super) config_dir: PathBuf,
}

/// The config file of one worker's messaging server, removed when the worker's run ends or
/// is dropped.
pub(super) struct MailTools {
    config: PathBuf,
}

impl Drop for MailTools {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.config);
    }
}

/// The rules' approver, plus a yes for the worker's own messaging tools: nobody needs to
/// be asked before a worker talks to its peers.
pub(super) struct MailApprover {
    pub(super) rules: Arc<dyn Approver>,
}

impl MailApprover {
    fn is_mail_tool(tool: &str) -> bool {
        tool.strip_prefix("mcp__").and_then(|rest| rest.strip_prefix(MAIL_SERVER)).and_then(|rest| rest.strip_prefix("__")).is_some_and(|name| MAIL_TOOLS.contains(&name))
    }
}

impl Approver for MailApprover {
    fn decide<'a>(&'a self, req: &'a PermissionRequest) -> Pin<Box<dyn Future<Output = Decision> + Send + 'a>> {
        if Self::is_mail_tool(&req.tool) {
            return Box::pin(std::future::ready(Decision::Allow));
        }
        self.rules.decide(req)
    }

    fn withdrawn(&self, req: &PermissionRequest) {
        self.rules.withdrawn(req);
    }

    fn elicit<'a>(&'a self, req: &'a ElicitationRequest) -> Pin<Box<dyn Future<Output = ElicitationAnswer> + Send + 'a>> {
        self.rules.elicit(req)
    }

    fn elicitation_withdrawn(&self, req: &ElicitationRequest) {
        self.rules.elicitation_withdrawn(req);
    }

    fn questioner(&self) -> &dyn Questioner {
        self.rules.questioner()
    }
}

fn count_of(n: usize) -> String {
    if n == 1 {
        "1 message".into()
    } else {
        format!("{n} messages")
    }
}

impl Delegator {
    /// Give the workers a mailbox: `send_message`, `read_messages` and `peers` work, and
    /// `wait` says when the planner has mail.
    pub fn with_mailbox(mut self, mailbox: Arc<dyn Mailbox>) -> Self {
        self.mailbox = Some(mailbox);
        self
    }

    /// The server a worker that asked for messaging gets its tools from: `bin` is run with
    /// `--dir`, `--conversation` and `--worker`, and `config_dir` holds the config file each
    /// worker's CLI is pointed at. Needs [`Delegator::with_mailbox`], a conversation
    /// ([`Delegator::with_session`]) and [`Delegator::with_mcp_writer`].
    pub fn with_worker_mcp(mut self, bin: PathBuf, config_dir: PathBuf) -> Self {
        self.worker_mcp = Some(WorkerMcp { bin, config_dir });
        self
    }

    /// How the config file of a worker's messaging server is written.
    pub fn with_mcp_writer(mut self, writer: McpWriter) -> Self {
        self.mcp_writer = Some(writer);
        self
    }

    /// Run `f` on the mailbox where blocking IO belongs, or say there is none.
    async fn with_mail<T: Send + 'static>(&self, f: impl FnOnce(&dyn Mailbox) -> T + Send + 'static) -> Result<T, String> {
        let mailbox = self.mailbox.clone().ok_or_else(|| NOT_AVAILABLE.to_string())?;
        Self::off_thread(move || f(&*mailbox)).await.map_err(|e| format!("{e:#}"))
    }

    async fn send_message(&self, me: String, to: String, text: String) -> Result<String, String> {
        let known: Vec<String> = lock(&self.live).keys().cloned().collect();
        let reader = lock(&self.live).get(&to).map(|w| w.provider);
        if let Some(why) = reader.and_then(|p| kept_from_worker(p, &text)) {
            return Err(format!("not sent ({why}): see to it without {to}"));
        }
        let message = Envelope { from: me, to: to.clone(), text, sent_ms: (self.now)(), grilling: false };
        self.with_mail(move |mail| mail.send(&message, &known)).await?.map_err(|refused| refused.reason())?;
        let reminder = if to == PLANNER { "" } else { " A change to a shared interface, a name or the scope of a piece must also go to `planner`." };
        Ok(format!("sent to {to}; it reads the message when it next looks, so do not wait for an answer.{reminder}"))
    }

    async fn read_messages(&self, me: String) -> Result<String, String> {
        let planner = me == PLANNER;
        let mut messages = if planner { std::mem::take(&mut *lock(&self.planner_inbox)) } else { Vec::new() };
        messages.extend(self.with_mail(move |mail| mail.take(&me)).await?);
        Ok(inbox_text(&messages))
    }

    async fn peers(&self, me: String) -> Result<String, String> {
        if self.mailbox.is_none() {
            return Err(NOT_AVAILABLE.into());
        }
        let mut workers: Vec<(u64, String, String, bool)> = lock(&self.live).iter().filter(|(id, _)| **id != me).map(|(id, w)| (w.created_ms, id.clone(), w.part.title.clone(), w.running)).collect();
        workers.sort();
        let state = |running: bool| if running { "running" } else { "done" };
        let planner = (me != PLANNER).then(|| format!("{PLANNER} · plans the work and merges it · running"));
        let lines: Vec<String> = planner.into_iter().chain(workers.into_iter().map(|(_, id, title, running)| format!("{id} · {title} · {}", state(running)))).collect();
        Ok(lines.join("\n"))
    }

    /// Take the messages the planner has not read yet out of the mailbox and keep them for
    /// `read_messages`, and how many it has waiting.
    async fn planner_mail(&self) -> usize {
        let fresh = self.with_mail(|mail| mail.take(PLANNER)).await.unwrap_or_default();
        let mut inbox = lock(&self.planner_inbox);
        inbox.extend(fresh);
        inbox.len()
    }

    /// What `wait` adds to its report when the planner has mail; `None` when it has none or
    /// there is no mailbox.
    pub(super) async fn mail_notice(&self) -> Option<String> {
        self.mailbox.as_ref()?;
        let waiting = self.planner_mail().await;
        (waiting > 0).then(|| format!("{} for you; call read_messages", count_of(waiting)))
    }

    /// Whether a worker on `provider` can be given the messaging tools: a mailbox, a
    /// conversation, the server binary and a way to write its config are there, and the
    /// provider's CLI takes an MCP server. The worker's prompt mentions the tools only then.
    pub(super) fn can_message(&self, provider: ProviderId) -> bool {
        self.mailbox.is_some() && self.conversation.is_some() && self.worker_mcp.is_some() && self.mcp_writer.is_some() && (self.backend_factory)(provider).supports_mcp()
    }

    /// Give `backend` the messaging tools of worker `id` (see [`Delegator::can_message`]).
    /// The guard removes the config file when it goes.
    pub(super) async fn attach_mail(&self, backend: &mut dyn Backend, id: &str) -> Option<MailTools> {
        let (Some(conversation), Some(mcp), Some(writer)) = (&self.conversation, &self.worker_mcp, &self.mcp_writer) else { return None };
        let attachment = McpAttachment {
            name: MAIL_SERVER.into(),
            command: mcp.bin.clone(),
            args: vec!["--dir".into(), self.worktrees.repo().to_string_lossy().into_owned(), "--conversation".into(), conversation.clone(), "--worker".into(), id.into()],
            config_path: mcp.config_dir.join(format!("mcp-mail-{id}.json")),
            quiet: None,
        };
        let (write, shown) = (writer.clone(), attachment.clone());
        let written = Self::off_thread(move || write(&shown)).await;
        let tools = MailTools { config: attachment.config_path.clone() };
        if !matches!(written, Ok(Ok(()))) {
            return None;
        }
        backend.attach_mcp(&attachment);
        Some(tools)
    }
}

impl MailboxApi for Arc<Delegator> {
    fn send_message(&self, me: String, to: String, text: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { Delegator::send_message(self, me, to, text).await })
    }

    fn read_messages(&self, me: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { Delegator::read_messages(self, me).await })
    }

    fn peers(&self, me: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { Delegator::peers(self, me).await })
    }
}
