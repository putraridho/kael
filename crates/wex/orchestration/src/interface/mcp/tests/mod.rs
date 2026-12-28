//! Tests of the MCP server, with a fake delegation API that records every call.

mod compose;
mod daemon;
mod json_rpc;
mod tool_calls;
mod tools_list;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use super::json_rpc::{handle, Role, Server};
use crate::application::ports::{BoxFut, DelegateApi, MailboxApi, PartyControl};
use crate::domain::delegation::{DelegateRequest, DelegateResult, Landing, ReviewReason};
use crate::domain::file_patch::FileStat;

/// The arguments of one `wait` call: task ids, timeout, and any.
type WaitCall = (Option<Vec<String>>, Option<Duration>, bool);

/// Records every call; its worker report is canned.
#[derive(Default)]
pub(super) struct FakeApi {
    pub(super) listed_models: Mutex<usize>,
    pub(super) delegated: Mutex<Vec<DelegateRequest>>,
    pub(super) waited: Mutex<Vec<WaitCall>>,
    pub(super) merged: Mutex<Vec<(String, Option<Vec<String>>)>>,
    pub(super) shown: Mutex<Vec<(String, Option<String>, usize)>>,
    pub(super) shown_reports: Mutex<Vec<(String, usize)>>,
    pub(super) discarded: Mutex<Vec<String>>,
    pub(super) undone: Mutex<Vec<String>>,
    pub(super) stopped: Mutex<Vec<String>>,
    /// What the daemon is told this delegator still holds.
    pub(super) counts: Mutex<crate::application::delegator::TaskCounts>,
    /// The tasks each `collect` asked for.
    pub(super) collected: Mutex<Vec<Option<Vec<String>>>>,
    /// The planner of every later connection that took this delegator over.
    pub(super) renewed: Mutex<Vec<String>>,
    /// Every messaging call: which tool, who asked, and the rest.
    pub(super) mail: Mutex<Vec<(String, String, String)>>,
}

impl super::daemon::Hosted for FakeApi {
    fn counts(&self) -> crate::application::delegator::TaskCounts {
        *self.counts.lock().unwrap()
    }

    fn renew(&self, hello: &super::daemon::Hello) {
        self.renewed.lock().unwrap().push(hello.planner.clone());
    }
}

/// The canned result of task t1: a worker waiting for review.
fn canned_result() -> DelegateResult {
    DelegateResult {
        worker_id: "w1".into(),
        provider: Some(kael_backend::ProviderId::Codex),
        model: Some("gpt-6.1-terra".into()),
        summary: "added the retry".into(),
        stats: vec![
            FileStat { path: "src/net.rs".into(), added: 3, removed: 1, binary: false },
            FileStat { path: "src/big.rs".into(), added: 900, removed: 0, binary: false },
        ],
        diff: "diff --git a/src/net.rs b/src/net.rs".into(),
        shown: vec!["src/net.rs".into()],
        ok: true,
        error: None,
        retries: vec![],
        took_over: None,
        grilled: None,
        skipped: vec![],
        landing: Landing::Review(ReviewReason::NoTestCommand),
    }
}

impl MailboxApi for FakeApi {
    fn send_message(&self, me: String, to: String, text: String) -> BoxFut<'_, Result<String, String>> {
        self.mail.lock().unwrap().push(("send_message".into(), me, format!("{to}: {text}")));
        Box::pin(async move { if to == "nobody" { Err("no planner or worker here goes by that name".into()) } else { Ok(format!("sent to {to}")) } })
    }
    fn read_messages(&self, me: String) -> BoxFut<'_, Result<String, String>> {
        self.mail.lock().unwrap().push(("read_messages".into(), me, String::new()));
        Box::pin(async move { Ok("no new messages".into()) })
    }
    fn peers(&self, me: String) -> BoxFut<'_, Result<String, String>> {
        self.mail.lock().unwrap().push(("peers".into(), me, String::new()));
        Box::pin(async move { Ok("planner".into()) })
    }
}

impl DelegateApi for FakeApi {
    fn list_models(&self) -> BoxFut<'_, Result<String, String>> {
        *self.listed_models.lock().unwrap() += 1;
        Box::pin(async { Ok("Usable models:\n- codex gpt-6.1-terra (everyday, auto)".into()) })
    }
    fn start(&self, req: DelegateRequest) -> BoxFut<'_, Result<String, String>> {
        let unavailable = req.brief == "unavailable";
        self.delegated.lock().unwrap().push(req);
        Box::pin(async move { if unavailable { Err("delegation is not available: no Jev key".into()) } else { Ok("t1".into()) } })
    }
    fn wait(&self, ids: Option<Vec<String>>, timeout: Option<Duration>, any: bool) -> BoxFut<'_, Result<String, String>> {
        let slow = ids.as_ref().is_some_and(|ids| ids.iter().any(|i| i == "slow"));
        self.waited.lock().unwrap().push((ids, timeout, any));
        Box::pin(async move {
            if slow {
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
            Ok(format!("task t1: {}", canned_result().render()))
        })
    }
    fn collect(&self, ids: Option<Vec<String>>) -> BoxFut<'_, Result<String, String>> {
        self.collected.lock().unwrap().push(ids);
        Box::pin(async { Ok("collected what ended".into()) })
    }
    fn show_diff(&self, id: String, file: Option<String>, offset: usize) -> BoxFut<'_, Result<String, String>> {
        self.shown.lock().unwrap().push((id.clone(), file, offset));
        Box::pin(async move { Ok(format!("diff page of {id}")) })
    }
    fn show_report(&self, id: String, offset: usize) -> BoxFut<'_, Result<String, String>> {
        self.shown_reports.lock().unwrap().push((id.clone(), offset));
        Box::pin(async move {
            if id == "missing" {
                Err(format!("unknown worker id `{id}` (no saved report)"))
            } else {
                Ok(format!("report page of {id} from {offset}"))
            }
        })
    }
    fn merge(&self, id: String, files: Option<Vec<String>>) -> BoxFut<'_, Result<String, String>> {
        self.merged.lock().unwrap().push((id.clone(), files));
        Box::pin(async move { if id == "conflict" { Err("does not apply cleanly".into()) } else { Ok(format!("merged {id}")) } })
    }
    fn discard(&self, id: String) -> BoxFut<'_, Result<String, String>> {
        self.discarded.lock().unwrap().push(id.clone());
        Box::pin(async move { Ok(format!("discarded {id}")) })
    }
    fn undo(&self, id: String) -> BoxFut<'_, Result<String, String>> {
        self.undone.lock().unwrap().push(id.clone());
        Box::pin(async move { if id == "moved-on" { Err("could not undo".into()) } else { Ok(format!("undid {id}")) } })
    }
    fn stop(&self, id: String) -> BoxFut<'_, Result<String, String>> {
        self.stopped.lock().unwrap().push(id.clone());
        Box::pin(async move { Ok(format!("stopped task {id}")) })
    }
}

/// The arguments of one `party_start` call: prompt, optional dir, optional title.
type StartCall = (String, Option<String>, Option<String>);

/// Records every `party_*` cross-chat call for MCP unit tests.
#[derive(Default)]
pub(super) struct FakeParty {
    pub(super) listed: Mutex<usize>,
    pub(super) read: Mutex<Vec<(String, usize)>>,
    pub(super) started: Mutex<Vec<StartCall>>,
    pub(super) sent: Mutex<Vec<(String, String)>>,
    pub(super) waited: Mutex<Vec<WaitCall>>,
    pub(super) stopped: Mutex<Vec<String>>,
    pub(super) resolved: Mutex<Vec<String>>,
}

impl PartyControl for FakeParty {
    fn list(&self) -> BoxFut<'_, Result<String, String>> {
        *self.listed.lock().unwrap() += 1;
        Box::pin(async { Ok("Party chats (1):\n- [everything] \"Everything\"".into()) })
    }
    fn read(&self, task: String, limit: usize) -> BoxFut<'_, Result<String, String>> {
        self.read.lock().unwrap().push((task.clone(), limit));
        Box::pin(async move { Ok(format!("transcript of {task} ({limit})")) })
    }
    fn start(&self, prompt: String, dir: Option<String>, title: Option<String>) -> BoxFut<'_, Result<String, String>> {
        self.started.lock().unwrap().push((prompt, dir, title));
        Box::pin(async { Ok("started party chat [t2]".into()) })
    }
    fn send(&self, task: String, text: String) -> BoxFut<'_, Result<String, String>> {
        self.sent.lock().unwrap().push((task.clone(), text));
        Box::pin(async move { Ok(format!("sent to {task}")) })
    }
    fn wait(&self, tasks: Option<Vec<String>>, timeout: Option<Duration>, any: bool) -> BoxFut<'_, Result<String, String>> {
        self.waited.lock().unwrap().push((tasks, timeout, any));
        Box::pin(async { Ok("- [t2] ready for review".into()) })
    }
    fn stop(&self, task: String) -> BoxFut<'_, Result<String, String>> {
        self.stopped.lock().unwrap().push(task.clone());
        Box::pin(async move { Ok(format!("stopped {task}")) })
    }
    fn resolve(&self, task: String) -> BoxFut<'_, Result<String, String>> {
        self.resolved.lock().unwrap().push(task.clone());
        Box::pin(async move { Ok(format!("resolved {task}")) })
    }
}

pub(super) fn rig_party(role: Role) -> (Server, Arc<FakeApi>, Arc<FakeParty>) {
    let api = Arc::new(FakeApi::default());
    let party = Arc::new(FakeParty::default());
    (
        Server { api: api.clone(), mail: api.clone(), party: Some(party.clone()), role, called_back: false, only_collects: false },
        api,
        party,
    )
}

pub(super) fn rig() -> (Server, Arc<FakeApi>) {
    rig_as(Role::Planner)
}

pub(super) fn rig_as(role: Role) -> (Server, Arc<FakeApi>) {
    let api = Arc::new(FakeApi::default());
    (Server { api: api.clone(), mail: api.clone(), party: None, role, called_back: false, only_collects: false }, api)
}

pub(super) async fn send(server: &Server, msg: Value) -> Value {
    let reply = handle(&msg.to_string(), server).await.expect("a reply");
    serde_json::from_str(&reply).unwrap()
}

pub(super) fn call(id: u64, name: &str, args: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": "tools/call", "params": { "name": name, "arguments": args } })
}
