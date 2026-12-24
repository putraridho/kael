//! The editor on the other end: one ordered stream of lines out, and the questions waiting
//! for its answers.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde::Serialize;
use tokio::sync::{mpsc, oneshot};

use super::wire::{AskPermission, Failure, Id, Notification, Outcome, Request, Response, RpcError, SessionUpdate, Update};

/// Cheap to clone; every clone writes to the same editor.
#[derive(Clone)]
pub struct Peer {
    out: mpsc::UnboundedSender<String>,
    asked: Arc<Mutex<HashMap<Id, oneshot::Sender<Outcome>>>>,
    next: Arc<AtomicI64>,
}

impl Peer {
    pub fn new(out: mpsc::UnboundedSender<String>) -> Self {
        Self { out, asked: Arc::default(), next: Arc::new(AtomicI64::new(1)) }
    }

    fn send<T: Serialize>(&self, message: &T) {
        match serde_json::to_string(message) {
            Ok(line) => drop(self.out.send(line)),
            Err(e) => eprintln!("kael-acp: cannot encode a message: {e}"),
        }
    }

    pub fn reply<R: Serialize>(&self, id: Id, result: R) {
        self.send(&Response { jsonrpc: "2.0", id, result });
    }

    pub fn fail(&self, id: Id, code: i32, message: impl Into<String>) {
        self.send(&Failure { jsonrpc: "2.0", id, error: RpcError { code, message: message.into() } });
    }

    pub fn update(&self, session_id: &str, update: Update) {
        let params = SessionUpdate { session_id: session_id.to_string(), update };
        self.send(&Notification { jsonrpc: "2.0", method: "session/update", params });
    }

    /// Put a permission question to the editor. The receiver errs if the editor goes away.
    pub fn ask(&self, question: AskPermission) -> oneshot::Receiver<Outcome> {
        let id = Id::Number(self.next.fetch_add(1, Ordering::Relaxed));
        let (answer, receiver) = oneshot::channel();
        self.asked.lock().unwrap_or_else(PoisonError::into_inner).insert(id.clone(), answer);
        self.send(&Request { jsonrpc: "2.0", id, method: "session/request_permission", params: question });
        receiver
    }

    /// The editor answered question `id`; an unknown id is ignored.
    pub fn answered(&self, id: &Id, outcome: Outcome) {
        let waiting = self.asked.lock().unwrap_or_else(PoisonError::into_inner).remove(id);
        if let Some(waiting) = waiting {
            drop(waiting.send(outcome));
        }
    }

    /// Nobody will answer any more: every waiting question ends.
    pub fn forget_questions(&self) {
        self.asked.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }
}
