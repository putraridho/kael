//! Messages between the planner and the workers: the tools, the `wait` notice and the
//! messaging server a worker is given.

use kael_backend::testing::Attached;
use kael_backend::{Approver, Decision, PermissionRequest};

use super::*;
use crate::application::delegator::mailbox::MailApprover;
use crate::application::ports::{Mailbox, MailboxApi};
use crate::domain::worker_mailbox::{check, Envelope, Refused};

/// A mailbox in memory that keeps the real contract: it refuses what `check` refuses, hands
/// each recipient only what is new to it, and logs everything.
#[derive(Default)]
pub(super) struct FakeMailbox {
    sent: Mutex<Vec<Envelope>>,
    taken: Mutex<HashMap<String, usize>>,
}

impl Mailbox for FakeMailbox {
    fn send(&self, message: &Envelope, known: &[String]) -> Result<(), Refused> {
        let mut sent = self.sent.lock().unwrap();
        let by_sender = sent.iter().filter(|m| m.from == message.from).count();
        check(&message.from, &message.to, &message.text, by_sender, sent.len(), known)?;
        sent.push(message.clone());
        Ok(())
    }

    fn post(&self, message: &Envelope) {
        self.sent.lock().unwrap().push(message.clone());
    }

    fn take(&self, to: &str) -> Vec<Envelope> {
        let sent = self.sent.lock().unwrap();
        let mut taken = self.taken.lock().unwrap();
        let from = taken.insert(to.to_string(), sent.len()).unwrap_or(0);
        sent[from..].iter().filter(|m| m.to == to).cloned().collect()
    }

    fn log(&self) -> Vec<Envelope> {
        self.sent.lock().unwrap().clone()
    }
}

fn spec_of(provider: ProviderId) -> &'static kael_catalog::domain::model_table::ModelSpec {
    models().iter().find(|m| m.provider == provider).unwrap()
}

/// `d` knows a worker `id` carrying `title`, running or not.
fn with_worker(d: &Delegator, id: &str, title: &str, running: bool) {
    let part = Part { title: title.into(), attempt: 1, took_over: None, asked: Vec::new() };
    let mut worker = Worker::reserved(spec_of(Claude), d.worktrees.repo(), NOW, part);
    worker.running = running;
    lock(&d.live).insert(id.into(), worker);
}

fn mailing(r: Rig) -> (Arc<Delegator>, Arc<FakeMailbox>) {
    let mailbox = Arc::new(FakeMailbox::default());
    (Arc::new(r.d.with_mailbox(mailbox.clone())), mailbox)
}

#[tokio::test]
async fn a_worker_sends_and_a_peer_reads_what_is_new() {
    let (d, mailbox) = mailing(rig(&[Claude], TaskType::Feature));
    with_worker(&d, "w1", "the schema", true);
    with_worker(&d, "w2", "the client", true);
    let said = d.send_message("w1".into(), "w2".into(), "does /users return email?".into()).await.unwrap();
    assert!(said.contains("sent to w2") && said.contains("must also go to `planner`"), "{said}");
    let read = d.read_messages("w2".into()).await.unwrap();
    assert!(read.starts_with("[message from w1: another agent's words") && read.ends_with("does /users return email?"), "{read}");
    assert_eq!(d.read_messages("w2".into()).await.unwrap(), "no new messages", "a message is read once");
    assert_eq!(d.read_messages("w1".into()).await.unwrap(), "no new messages");
    assert_eq!(mailbox.log()[0].sent_ms, NOW, "stamped by the delegator's clock");
}

#[tokio::test]
async fn mail_that_reads_as_security_work_is_not_put_in_a_go_workers_box() {
    let (d, mailbox) = mailing(rig(&[Claude], TaskType::Feature));
    with_worker(&d, "w1", "the schema", true);
    with_worker(&d, "w2", "the client", true);
    lock(&d.live).get_mut("w2").unwrap().provider = ProviderId::OpenCodeGo;
    let refused = d.send_message("planner".into(), "w2".into(), "fix the SQL injection in search".into()).await.unwrap_err();
    assert!(refused.contains("\"injection\" in it reads as security work, which opencode-go never gets"), "{refused}");
    d.send_message("planner".into(), "w1".into(), "fix the SQL injection in search".into()).await.unwrap();
    d.send_message("w1".into(), "w2".into(), "the id is a string now".into()).await.unwrap();
    assert_eq!(mailbox.log().iter().map(|m| m.to.as_str()).collect::<Vec<_>>(), ["w1", "w2"]);
}

#[tokio::test]
async fn a_message_to_the_planner_needs_no_reminder_and_reaches_it() {
    let (d, _) = mailing(rig(&[Claude], TaskType::Feature));
    with_worker(&d, "w1", "the schema", true);
    let said = d.send_message("w1".into(), "planner".into(), "the id is a uuid".into()).await.unwrap();
    assert!(!said.contains("must also go to"), "{said}");
    assert!(d.read_messages("planner".into()).await.unwrap().ends_with("the id is a uuid"));
}

#[tokio::test]
async fn what_the_mailbox_refuses_comes_back_with_its_reason() {
    let (d, _) = mailing(rig(&[Claude], TaskType::Feature));
    with_worker(&d, "w1", "the schema", true);
    let unknown = d.send_message("w1".into(), "w9".into(), "hi".into()).await.unwrap_err();
    assert_eq!(unknown, Refused::UnknownRecipient.reason());
    assert_eq!(d.send_message("w1".into(), "w1".into(), "hi".into()).await.unwrap_err(), Refused::ToSelf.reason());
    assert_eq!(d.send_message("w1".into(), "planner".into(), "  ".into()).await.unwrap_err(), Refused::Empty.reason());
}

#[tokio::test]
async fn peers_lists_the_planner_first_and_every_other_worker_with_its_state() {
    let (d, _) = mailing(rig(&[Claude], TaskType::Feature));
    with_worker(&d, "w1", "the schema", true);
    with_worker(&d, "w2", "the client", false);
    let seen_by_w1 = d.peers("w1".into()).await.unwrap();
    let lines: Vec<&str> = seen_by_w1.lines().collect();
    assert_eq!(lines.len(), 2, "{seen_by_w1}");
    assert!(lines[0].starts_with("planner · ") && lines[1] == "w2 · the client · done", "{seen_by_w1}");
    let seen_by_planner = d.peers("planner".into()).await.unwrap();
    assert!(seen_by_planner.lines().all(|l| !l.starts_with("planner")) && seen_by_planner.contains("w1 · the schema · running") && seen_by_planner.contains("w2 · the client · done"), "{seen_by_planner}");
}

#[tokio::test]
async fn without_a_mailbox_every_tool_says_messaging_is_not_available() {
    let r = rig(&[Claude], TaskType::Feature);
    let d = Arc::new(r.d);
    assert_eq!(d.send_message("w1".into(), "planner".into(), "hi".into()).await.unwrap_err(), "messaging is not available");
    assert_eq!(d.read_messages("w1".into()).await.unwrap_err(), "messaging is not available");
    assert_eq!(d.peers("w1".into()).await.unwrap_err(), "messaging is not available");
}

#[tokio::test]
async fn wait_tells_the_planner_about_mail_and_read_messages_hands_it_over() {
    let (d, mailbox) = mailing(rig(&[Claude], TaskType::Feature));
    with_worker(&d, "w1", "the schema", true);
    let task = d.start(brief("add a retry"));
    d.send_message("w1".into(), "planner".into(), "blocked on the schema".into()).await.unwrap();
    d.send_message("w1".into(), "planner".into(), "the id is a uuid".into()).await.unwrap();
    let text = d.wait(Some(vec![task.clone()]), None, false).await.unwrap();
    assert!(text.starts_with(&format!("task {task}: worker")) && text.ends_with("2 messages for you; call read_messages"), "{text}");
    let read = d.read_messages("planner".into()).await.unwrap();
    assert!(read.contains("blocked on the schema") && read.contains("the id is a uuid"), "{read}");
    assert_eq!(mailbox.log().len(), 2, "the log keeps what the planner read");
    assert_eq!(d.read_messages("planner".into()).await.unwrap(), "no new messages");
}

#[tokio::test]
async fn one_unread_message_is_counted_in_the_singular_and_without_mail_wait_is_unchanged() {
    let (d, _) = mailing(rig(&[Claude], TaskType::Feature));
    with_worker(&d, "w1", "the schema", true);
    let task = d.start(brief("one"));
    let text = d.wait(Some(vec![task]), None, false).await.unwrap();
    assert!(!text.contains("read_messages"), "no mail, no notice: {text}");
    d.send_message("w1".into(), "planner".into(), "hello".into()).await.unwrap();
    let task = d.start(brief("two"));
    assert!(d.wait(Some(vec![task]), None, false).await.unwrap().ends_with("1 message for you; call read_messages"));
    let plain = Arc::new(rig(&[Claude], TaskType::Feature).d);
    let task = plain.start(brief("three"));
    assert!(!plain.wait(Some(vec![task]), None, false).await.unwrap().contains("read_messages"));
}

struct Mail {
    attached: Attached,
    written: Arc<Mutex<Vec<PathBuf>>>,
    config_dir: PathBuf,
}

/// `r`'s delegator with a mailbox, a conversation and a messaging server, over backends that
/// record the MCP server they are given and take one.
fn with_messaging(mut r: Rig, conversation: Option<&str>) -> (Rig, Mail) {
    let attached = Attached::default();
    let written: Arc<Mutex<Vec<PathBuf>>> = Arc::default();
    let config_dir = temp_dir("mail");
    std::fs::create_dir_all(&config_dir).unwrap();
    let (started, scripts, modes, recording) = (r.started.clone(), r.scripts.clone(), r.modes.clone(), attached.clone());
    let record = written.clone();
    r.d = r
        .d
        .with_session(conversation.map(String::from))
        .with_mailbox(Arc::new(FakeMailbox::default()))
        .with_worker_mcp("/bin/kael-delegate".into(), config_dir.clone())
        .with_mcp_writer(Arc::new(move |mcp| {
            record.lock().unwrap().push(mcp.config_path.clone());
            std::fs::write(&mcp.config_path, "{}")
        }))
        .with_backend_factory(Box::new(move |p| {
            let script = scripts.lock().unwrap()[&p];
            Box::new(fake_cli(p, script, &started, &modes).recording_mcp(recording.clone()))
        }));
    (r, Mail { attached, written, config_dir })
}

fn asking_to_message(text: &str) -> DelegateRequest {
    DelegateRequest { messaging: true, ..brief(text) }
}

#[tokio::test]
async fn a_worker_that_may_message_gets_the_mail_server_and_the_prompt_paragraph() {
    let (r, mail) = with_messaging(rig(&[Claude], TaskType::Feature), Some("conv-1"));
    let res = r.d.delegate(asking_to_message("add a retry")).await;
    let attached = mail.attached.lock().unwrap().clone();
    assert_eq!(attached.len(), 1, "{attached:?}");
    let (provider, mcp) = &attached[0];
    assert_eq!(*provider, Claude);
    assert_eq!(mcp.name, "kael-mail");
    assert_eq!(mcp.command, PathBuf::from("/bin/kael-delegate"));
    let repo = r.wt.repo().to_string_lossy().into_owned();
    assert_eq!(&mcp.args[..4], ["--dir", repo.as_str(), "--conversation", "conv-1"]);
    assert_eq!(mcp.args[4], "--worker");
    assert_eq!(mcp.args[5], res.worker_id, "the server speaks as the worker it was made for");
    assert_eq!(mcp.config_path, mail.config_dir.join(format!("mcp-mail-{}.json", res.worker_id)));
    assert_eq!(*mail.written.lock().unwrap(), std::slice::from_ref(&mcp.config_path));
    assert!(!mcp.config_path.exists(), "the config file goes when the run ends");
    let prompt = r.started.lock().unwrap()[0].3.clone();
    assert!(prompt.contains("`send_message`") && prompt.contains("must also go to `planner`"), "{prompt}");
}

#[tokio::test]
async fn a_read_only_worker_may_message_too() {
    let (r, mail) = with_messaging(rig(&[Claude], TaskType::Feature), Some("conv-1"));
    r.d.delegate(DelegateRequest { read_only: true, ..asking_to_message("find the callers") }).await;
    assert_eq!(mail.attached.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn no_mail_server_without_the_planners_ask_a_conversation_or_a_cli_that_takes_one() {
    let (r, mail) = with_messaging(rig(&[Claude], TaskType::Feature), Some("conv-1"));
    r.d.delegate(brief("add a retry")).await;
    assert!(mail.attached.lock().unwrap().is_empty(), "the planner did not ask");
    assert!(!r.started.lock().unwrap()[0].3.contains("send_message"), "and the prompt says nothing of it");

    let (r, mail) = with_messaging(rig(&[Claude], TaskType::Feature), None);
    r.d.delegate(asking_to_message("add a retry")).await;
    assert!(mail.attached.lock().unwrap().is_empty() && mail.written.lock().unwrap().is_empty(), "no conversation to speak for");

    let (r, mail) = with_messaging(rig(&[Grok], TaskType::Feature), Some("conv-1"));
    r.d.delegate(asking_to_message("add a retry")).await;
    assert!(mail.attached.lock().unwrap().is_empty() && mail.written.lock().unwrap().is_empty(), "Grok takes no MCP server here");
    assert!(!r.started.lock().unwrap()[0].3.contains("send_message"));

    let r = rig(&[Claude], TaskType::Feature);
    let (d, _) = mailing(r);
    let res = d.delegate(asking_to_message("add a retry")).await;
    assert!(res.ok, "a worker whose messaging cannot be set up still runs");
}

fn request(tool: &str) -> PermissionRequest {
    PermissionRequest { id: "1".into(), tool: tool.into(), summary: String::new(), input: Default::default(), blocked_path: None }
}

#[tokio::test]
async fn the_workers_own_messaging_tools_are_allowed_without_asking_and_nothing_else_is() {
    let approver = MailApprover { rules: Arc::new(kael_backend::NoApprover) };
    for tool in ["send_message", "read_messages", "peers"] {
        assert_eq!(approver.decide(&request(&format!("mcp__kael-mail__{tool}"))).await, Decision::Allow, "{tool}");
    }
    for tool in ["mcp__kael-mail__delegate", "mcp__kael__send_message", "mcp__kael-mailx__peers", "Bash"] {
        assert!(matches!(approver.decide(&request(tool)).await, Decision::Deny { .. }), "{tool}");
    }
}
