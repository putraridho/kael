//! Watch-only streaming for browser viewers of `kael party`: never opens tasks, never
//! starts runners, never counts as a terminal, and wakes cleanly when an unloaded task opens.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use kael_session::infrastructure::task_db;
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::application::party_feed::WATCHER_CAP;
use crate::domain::party_event::{BoardTask, Numbered, PartyEvent, PartyLine};
use crate::infrastructure::desktop_history;
use crate::infrastructure::party_wire::write_line;

use super::{lock, PartyHost, PartyTask};

/// Tracks active browser watchers so shutdown can signal `Bye` and await drain.
pub(super) struct Watchers {
    next_id: u64,
    pub(super) running: usize,
    pub(super) closing: Option<&'static str>,
    live: HashMap<u64, oneshot::Sender<&'static str>>,
}

impl Default for Watchers {
    fn default() -> Self {
        Self { next_id: 1, running: 0, closing: None, live: HashMap::new() }
    }
}

/// RAII handle keeping a watcher registered until its WebSocket finishes sending `Bye` + `Close`.
pub(super) struct ActiveWatcher {
    host: PartyHost,
    id: u64,
}

impl Drop for ActiveWatcher {
    fn drop(&mut self) {
        let mut watchers = lock(&self.host.inner.watchers);
        watchers.live.remove(&self.id);
        watchers.running = watchers.running.saturating_sub(1);
        let count = watchers.running;
        self.host.inner.watchers_tx.send_replace(count);
    }
}

impl PartyHost {
    pub(super) fn try_register_watcher(
        &self,
        max: usize,
    ) -> Option<(ActiveWatcher, oneshot::Receiver<&'static str>)> {
        let (tx, rx) = oneshot::channel();
        let id = {
            let mut watchers = lock(&self.inner.watchers);
            if watchers.running >= max {
                return None;
            }
            let id = watchers.next_id;
            watchers.next_id += 1;
            watchers.running += 1;
            let count = watchers.running;
            if let Some(why) = watchers.closing {
                let _ = tx.send(why);
            } else {
                watchers.live.insert(id, tx);
            }
            self.inner.watchers_tx.send_replace(count);
            id
        };
        Some((ActiveWatcher { host: self.clone(), id }, rx))
    }

    pub(super) async fn close_all_watchers(&self, why: &'static str) {
        let (senders, mut rx) = {
            let mut watchers = lock(&self.inner.watchers);
            watchers.closing = Some(why);
            let senders: Vec<_> = watchers.live.drain().map(|(_, tx)| tx).collect();
            (senders, self.inner.watchers_tx.subscribe())
        };
        for tx in senders {
            let _ = tx.send(why);
        }
        let _ = tokio::time::timeout(Duration::from_millis(900), rx.wait_for(|&c| c == 0)).await;
    }

    /// Streams board updates and (optionally) one task's events into `tx` until the receiver
    /// closes. When `epoch` is present, non-empty, and differs from this daemon's epoch,
    /// replay restarts from event `0`.
    pub(super) async fn watch(
        &self,
        task: Option<String>,
        after: u64,
        epoch: Option<String>,
        tx: mpsc::Sender<String>,
    ) {
        let after = if epoch.as_deref().is_none_or(|e| e.is_empty() || e == self.inner.epoch) {
            after
        } else {
            0
        };
        let mut board_rx = self.inner.board_tx.subscribe();
        let Some(key) = task else {
            self.stream_board_only(&mut board_rx, &tx).await;
            return;
        };

        let board = self.board_line();
        let board_row = match &board {
            PartyLine::Board { tasks } => tasks.iter().find(|row| row.task == key).cloned(),
            _ => None,
        };

        let (loaded, parked_rx) = {
            let tasks = lock(&self.inner.tasks);
            if let Some(existing) = tasks.get(&key).cloned() {
                (Some(existing), None)
            } else if board_row.is_some() {
                let (wake_tx, wake_rx) = oneshot::channel();
                let mut parked = lock(&self.inner.parked_watchers);
                let waiters = parked.entry(key.clone()).or_default();
                waiters.retain(|s| !s.is_closed());
                waiters.push(wake_tx);
                (None, Some(wake_rx))
            } else {
                (None, None)
            }
        };

        if let Some(loaded) = loaded {
            self.stream_loaded_task(loaded, after, &mut board_rx, &tx).await;
            return;
        }

        let (Some(row), Some(mut wake_rx)) = (board_row, parked_rx) else {
            self.stream_board_only(&mut board_rx, &tx).await;
            return;
        };

        let synthetic = self.synthetic_turns(&key, &row);
        let first = synthetic.first().map_or(0, |e| e.n);
        let last = synthetic.last().map_or(0, |e| e.n);
        let joined = PartyLine::Joined {
            task: key,
            dir: row.dir,
            mode: String::new(),
            first,
            last,
            terminals: 0,
            epoch: self.inner.epoch.clone(),
        };
        if tx.send(write_line(&joined)).await.is_err() {
            return;
        }
        if tx.send(write_line(&board)).await.is_err() {
            return;
        }
        for event in synthetic {
            if event.n > after && tx.send(write_line(&PartyLine::Event(event))).await.is_err() {
                return;
            }
        }

        let woken = loop {
            tokio::select! {
                res = &mut wake_rx => match res {
                    Ok(task) => break Some(task),
                    Err(_) => break None,
                },
                update = board_rx.recv() => {
                    let line = match update {
                        Ok(line) => line,
                        Err(broadcast::error::RecvError::Lagged(_)) => self.board_line(),
                        Err(broadcast::error::RecvError::Closed) => return,
                    };
                    if tx.send(write_line(&line)).await.is_err() {
                        return;
                    }
                }
                _ = tx.closed() => return,
            }
        };

        match woken {
            Some(task) => {
                self.stream_loaded_task(task, 0, &mut board_rx, &tx).await;
            }
            None => {
                self.pump_board(&mut board_rx, &tx).await;
            }
        }
    }

    async fn stream_board_only(
        &self,
        board_rx: &mut broadcast::Receiver<PartyLine>,
        tx: &mpsc::Sender<String>,
    ) {
        let joined = PartyLine::Joined {
            task: String::new(),
            dir: String::new(),
            mode: String::new(),
            first: 0,
            last: 0,
            terminals: 0,
            epoch: self.inner.epoch.clone(),
        };
        if tx.send(write_line(&joined)).await.is_err() {
            return;
        }
        if tx.send(write_line(&self.board_line())).await.is_err() {
            return;
        }
        self.pump_board(board_rx, tx).await;
    }

    async fn pump_board(
        &self,
        board_rx: &mut broadcast::Receiver<PartyLine>,
        tx: &mpsc::Sender<String>,
    ) {
        loop {
            tokio::select! {
                update = board_rx.recv() => {
                    let line = match update {
                        Ok(line) => line,
                        Err(broadcast::error::RecvError::Lagged(_)) => self.board_line(),
                        Err(broadcast::error::RecvError::Closed) => return,
                    };
                    if tx.send(write_line(&line)).await.is_err() {
                        return;
                    }
                }
                _ = tx.closed() => return,
            }
        }
    }

    async fn stream_loaded_task(
        &self,
        task: Arc<PartyTask>,
        after: u64,
        board_rx: &mut broadcast::Receiver<PartyLine>,
        tx: &mpsc::Sender<String>,
    ) {
        let range = task.feed.watch_range();
        let joined = task.joined_line(range.first, range.last);
        if tx.send(write_line(&joined)).await.is_err() {
            return;
        }
        if tx.send(write_line(&self.board_line())).await.is_err() {
            return;
        }

        let mut seen = after;
        let mut live_rx = loop {
            match task.feed.try_attach_watcher(seen, WATCHER_CAP) {
                Ok(rx) => break rx,
                Err(missed) => {
                    for event in missed {
                        seen = seen.max(event.n);
                        if tx.send(write_line(&PartyLine::Event(event))).await.is_err() {
                            return;
                        }
                    }
                }
            }
        };

        loop {
            tokio::select! {
                event = live_rx.recv() => match event {
                    Some(event) => {
                        if tx.send(write_line(&PartyLine::Event(event))).await.is_err() {
                            return;
                        }
                    }
                    None => return,
                },
                update = board_rx.recv() => {
                    let line = match update {
                        Ok(line) => line,
                        Err(broadcast::error::RecvError::Lagged(_)) => self.board_line(),
                        Err(broadcast::error::RecvError::Closed) => return,
                    };
                    if tx.send(write_line(&line)).await.is_err() {
                        return;
                    }
                }
                _ = tx.closed() => return,
            }
        }
    }

    fn synthetic_turns(&self, key: &str, row: &BoardTask) -> Vec<Numbered> {
        if row.group == task_db::SUGGESTED {
            return Vec::new();
        }
        let Some(state_dir) = self.inner.state_dir.as_deref() else {
            return Vec::new();
        };
        let saved = desktop_history::saved_turns_of(state_dir, Path::new(&row.dir), key);
        let mut n = 0u64;
        let mut out = Vec::with_capacity(saved.len() * 2);
        for (idx, (prompt, reply)) in saved.into_iter().enumerate() {
            n += 1;
            out.push(Numbered {
                task: key.to_string(),
                n,
                at_ms: row.updated_ms,
                event: PartyEvent::User { text: prompt },
            });
            if !reply.is_empty() {
                n += 1;
                out.push(Numbered {
                    task: key.to_string(),
                    n,
                    at_ms: row.updated_ms,
                    event: PartyEvent::Text { answer: (idx + 1) as u64, text: reply },
                });
            }
        }
        out
    }
}
