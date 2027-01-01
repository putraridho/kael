//! Cross-chat orchestration for `kael party`: lets one chat inspect, start, steer, wait on,
//! stop, and resolve the other chats on the board without ever bypassing human approvals.

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use kael_approval::domain::mode::Mode;
use kael_backend::TodoState;
use kael_orchestration::application::ports::{BoxFut, PartyControl};
use kael_session::infrastructure::{session_file, task_db};
use tokio::sync::broadcast::error::RecvError;

use super::{lock, PartyHost, PartyTask, EVERYTHING_KEY};
use crate::domain::party_event::{hands_out, is_channel, BoardTask, PartyEvent, PartyLine};

/// Hard cap on concurrently working party chats started or woken via cross-chat tools,
/// preventing runaway recursive spawning across chats.
const MAX_CONCURRENT_WORKING: usize = 10;

/// Default and maximum wait duration for `party_wait`.
const DEFAULT_WAIT_SECS: u64 = 60;
const MAX_WAIT_SECS: u64 = 120;

/// Per-character clip for individual transcript messages returned by `party_read`.
const MAX_MSG_CHARS: usize = 4000;

/// Sensitive subdirectories under `$HOME` that `party_start` refuses to target (in addition
/// to every hidden `.` directory under `$HOME`).
const SENSITIVE_HOME_DIRS: &[&str] = &[".ssh", ".gnupg", ".aws", ".config", ".claude", ".codex", ".grok", ".local/state/kael"];

/// Top-level non-dot directories under `$HOME` that hold secrets or system config.
const SENSITIVE_HOME_NAMES: &[&str] = &["library", "keyrings", "keychains", "secrets", "credentials"];

/// Sensitive system roots that `party_start` refuses to target (Linux and macOS).
const SENSITIVE_SYSTEM_DIRS: &[&str] = &[
    "/etc",
    "/private/etc",
    "/root",
    "/var",
    "/private/var",
    "/usr",
    "/bin",
    "/sbin",
    "/lib",
    "/lib64",
    "/proc",
    "/sys",
    "/dev",
    "/boot",
    "/run",
    "/System",
    "/Library",
];

/// Monotonic permission-level rank: `Plan < Ask < Edit < Auto`.
fn mode_rank(mode: Mode) -> u8 {
    match mode {
        Mode::Plan => 0,
        Mode::Ask => 1,
        Mode::Edit => 2,
        Mode::Auto => 3,
    }
}

/// Returns the stricter of `a` and `b`.
fn min_mode(a: Mode, b: Mode) -> Mode {
    if mode_rank(a) <= mode_rank(b) { a } else { b }
}

/// RAII reservation slot on [`PartyHost::inner::in_flight_starts`] so concurrent `party_start`
/// and `party_send` calls cannot bypass `MAX_CONCURRENT_WORKING` across async `.await` points.
struct StartReservation {
    host: PartyHost,
}

impl StartReservation {
    fn acquire(host: &PartyHost, caller_key: &str) -> Result<Self, String> {
        let _guard = lock(&host.inner.start_cap_lock);
        let running_now = host
            .all()
            .iter()
            .filter(|t| {
                if t.key == caller_key {
                    return false;
                }
                let meta = lock(&t.meta);
                meta.group != "resolved"
                    && t.questions.open_count() == 0
                    && (t.working.load(Ordering::SeqCst) > 0 || t.workers_active.load(Ordering::SeqCst) || meta.status == "working")
            })
            .count();
        let in_flight = host.inner.in_flight_starts.load(Ordering::SeqCst);
        if running_now + in_flight >= MAX_CONCURRENT_WORKING {
            return Err(format!(
                "too many party chats already working ({}/{MAX_CONCURRENT_WORKING}); wait or stop one first",
                running_now + in_flight
            ));
        }
        host.inner.in_flight_starts.fetch_add(1, Ordering::SeqCst);
        Ok(Self { host: host.clone() })
    }
}

impl Drop for StartReservation {
    fn drop(&mut self) {
        self.host.inner.in_flight_starts.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Bound to one caller chat inside [`PartyHost`], implementing [`PartyControl`].
pub(super) struct PartyTaskControl {
    host: PartyHost,
    caller_key: String,
    default_dir: PathBuf,
}

impl PartyTaskControl {
    pub(super) fn new(host: PartyHost, caller_key: String, default_dir: PathBuf) -> Self {
        Self { host, caller_key, default_dir }
    }

    fn mode_of(&self, key: &str) -> Mode {
        if let Some(task) = lock(&self.host.inner.tasks).get(key).cloned() {
            return task.mode();
        }
        if let Some(state_dir) = self.host.inner.state_dir.as_deref() {
            if let Some(mode) = task_db::mode(state_dir, key).ok().flatten().and_then(|m| m.parse().ok()) {
                return mode;
            }
        }
        Mode::Ask
    }

    /// A chat that hands work out ends its turn and is told how the task goes.
    fn watch(&self, key: &str) {
        if let Some(state_dir) = self.host.inner.state_dir.as_deref().filter(|_| hands_out(&self.caller_key)) {
            let _ = task_db::watch(state_dir, key, &self.caller_key);
        }
    }

    /// Nobody writes to `Everything` or stops it from another chat, and only `Everything` does to a channel.
    fn is_above(&self, key: &str) -> bool {
        key == EVERYTHING_KEY || (is_channel(key) && self.caller_key != EVERYTHING_KEY)
    }

    /// A channel looks after the tasks of its own repo, and every other chat after all of them.
    fn looks_after(&self, task: &BoardTask) -> bool {
        !is_channel(&self.caller_key) || task.task == self.caller_key || task.channel.as_ref() == Some(&self.caller_key)
    }

    fn caller_mode(&self) -> Mode {
        self.mode_of(&self.caller_key)
    }

    fn board_tasks(&self) -> Vec<BoardTask> {
        match self.host.board_line() {
            PartyLine::Board { tasks } => tasks,
            _ => Vec::new(),
        }
    }

    /// True only while `key` is actively working (and neither resolved nor blocked on a user
    /// question), matching [`PartyHost::update_meta`].
    fn is_task_working(&self, key: &str, _board_row: Option<&BoardTask>) -> bool {
        let Some(live) = lock(&self.host.inner.tasks).get(key).cloned() else {
            return false;
        };
        let meta = lock(&live.meta);
        if meta.group == "resolved" || live.questions.open_count() > 0 {
            return false;
        }
        live.working.load(Ordering::SeqCst) > 0
            || live.workers_active.load(Ordering::SeqCst)
            || meta.status == "working"
    }

    fn task_exists(&self, key: &str) -> bool {
        if lock(&self.host.inner.tasks).contains_key(key) {
            return true;
        }
        self.host.inner.state_dir.as_deref().is_some_and(|s| task_db::get(s, key).ok().flatten().is_some())
    }

    fn resolve_target_dir(&self, dir: Option<String>) -> Result<(PathBuf, bool), String> {
        let base = std::fs::canonicalize(&self.default_dir).unwrap_or_else(|_| self.default_dir.clone());
        let Some(raw) = dir else {
            return Ok((base, false));
        };
        let raw_path = PathBuf::from(&raw);
        let candidate = if raw_path.is_relative() { base.join(&raw_path) } else { raw_path };
        if !candidate.is_dir() {
            return Err(format!("folder `{raw}` does not exist"));
        }
        let canon = std::fs::canonicalize(&candidate).map_err(|_| format!("folder `{raw}` could not be resolved"))?;
        if canon.parent().is_none() {
            return Err(format!("refusing to start a party chat in root folder `{}`", canon.display()));
        }
        if canon == base {
            return Ok((canon, false));
        }
        if let Ok(rel) = canon.strip_prefix(&base) {
            if rel.components().any(|c| matches!(c, Component::Normal(s) if s.to_string_lossy().starts_with('.'))) {
                return Err(format!("refusing to start a party chat in hidden folder `{}`", canon.display()));
            }
        } else if canon.components().any(|c| matches!(c, Component::Normal(s) if s.to_string_lossy().starts_with('.'))) {
            return Err(format!("refusing to start a party chat in hidden folder `{}`", canon.display()));
        }
        let in_worktree_base = self.host.inner.state_dir.as_deref().is_some_and(|state_dir| {
            let state_canon = std::fs::canonicalize(state_dir).unwrap_or_else(|_| state_dir.to_path_buf());
            base.starts_with(&state_canon) && canon.starts_with(&base)
        });
        if !in_worktree_base {
            if let Some(state_dir) = self.host.inner.state_dir.as_deref() {
                let state_canon = std::fs::canonicalize(state_dir).unwrap_or_else(|_| state_dir.to_path_buf());
                if canon.starts_with(&state_canon) {
                    return Err("refusing to start a party chat inside Kael's state directory".into());
                }
            }
            if let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from) {
                let home_canon = std::fs::canonicalize(&home).unwrap_or(home);
                if canon == home_canon {
                    return Err("refusing to start a party chat directly in your home folder".into());
                }
                if let Ok(rel) = canon.strip_prefix(&home_canon) {
                    let mut parts = rel.components().filter_map(|c| match c {
                        Component::Normal(s) => Some(s.to_string_lossy()),
                        _ => None,
                    });
                    if let Some(first) = parts.next() {
                        if first.starts_with('.') || SENSITIVE_HOME_NAMES.contains(&first.to_ascii_lowercase().as_str()) {
                            return Err(format!("refusing to start a party chat in protected folder `{}`", canon.display()));
                        }
                        if parts.any(|p| p.starts_with('.')) {
                            return Err(format!("refusing to start a party chat in hidden folder `{}`", canon.display()));
                        }
                    }
                }
                for sub in SENSITIVE_HOME_DIRS {
                    let blocked = home_canon.join(sub);
                    if canon.starts_with(&blocked) || std::fs::canonicalize(&blocked).is_ok_and(|b| canon.starts_with(&b)) {
                        return Err(format!("refusing to start a party chat in protected folder `{}`", canon.display()));
                    }
                }
            }
        }
        let is_var_temp = canon.starts_with("/var/tmp")
            || canon.starts_with("/private/var/tmp")
            || canon.starts_with("/var/folders")
            || canon.starts_with("/private/var/folders");
        for sys in SENSITIVE_SYSTEM_DIRS {
            if is_var_temp && matches!(*sys, "/var" | "/private/var") {
                continue;
            }
            let blocked = Path::new(sys);
            if canon.starts_with(blocked) || std::fs::canonicalize(blocked).is_ok_and(|b| canon.starts_with(&b)) {
                return Err(format!("refusing to start a party chat in system folder `{}`", canon.display()));
            }
        }
        let outside = !canon.starts_with(&base);
        Ok((canon, outside))
    }

    fn format_task_line(&self, t: &BoardTask) -> String {
        let mine = if t.task == self.caller_key { " (this chat)" } else { "" };
        let mode = self.mode_of(&t.task).name();
        let what = if is_channel(&t.task) { "channel " } else { "" };
        let mut line = format!("- [{}] {what}\"{}\" ({}, {}, {mode} mode){mine} in {}", t.task, t.title, t.group, t.status, t.dir);
        if let Some(q) = &t.question {
            line.push_str(&format!("\n  waiting on user ({}): {}", q.ask, first_line(&q.summary)));
        } else if let Some(s) = t.summary.as_deref().filter(|s| !s.trim().is_empty()) {
            line.push_str(&format!("\n  latest: {}", clip(s.trim(), 200)));
        }
        if !t.workers.is_empty() {
            let live = t.workers.iter().filter(|w| matches!(w.state.as_str(), "running" | "grilling")).count();
            line.push_str(&format!("\n  workers: {live}/{} live", t.workers.len()));
            if let Some(g) = t.grill.as_deref().filter(|g| !g.is_empty()) {
                line.push_str(&format!(" ({g})"));
            }
        }
        line
    }

    fn read_live_transcript(task: &PartyTask, limit: usize) -> Vec<String> {
        let mut items: Vec<String> = Vec::new();
        for ev in task.feed.snapshot() {
            match ev.event {
                PartyEvent::User { text } => items.push(format!("user: {}", clip(text.trim(), MAX_MSG_CHARS))),
                PartyEvent::Text { text, .. } if !text.trim().is_empty() => {
                    items.push(format!("assistant: {}", clip(text.trim(), MAX_MSG_CHARS)));
                }
                PartyEvent::Note { text } if !text.trim().is_empty() => {
                    items.push(format!("note: {}", clip(text.trim(), 240)));
                }
                PartyEvent::ToolResult { ok: false, text, .. } if !text.trim().is_empty() => {
                    items.push(format!("tool error: {}", first_line(&text)));
                }
                PartyEvent::TurnEnded { status, text, .. } if status != "answered" => {
                    let why = first_line(&text);
                    if why.is_empty() {
                        items.push(format!("turn {status}"));
                    } else {
                        items.push(format!("turn {status}: {why}"));
                    }
                }
                _ => {}
            }
        }
        let drop_n = items.len().saturating_sub(limit);
        items.into_iter().skip(drop_n).collect()
    }

    /// Reads a cold historical task's saved turns straight from the session database without
    /// constructing an `Engine` or spawning background watchers in daemon memory.
    fn read_cold_transcript(&self, task_key: &str, dir: &str, limit: usize) -> Vec<String> {
        let Some(state_dir) = self.host.inner.state_dir.as_deref() else {
            return Vec::new();
        };
        let project = Path::new(dir);
        let path = session_file::project_sessions_dir(state_dir, project).join(format!("{task_key}.json"));
        let Ok(saved) = session_file::load_path(project, &path).or_else(|_| session_file::load_moved(&path)) else {
            return Vec::new();
        };
        let mut items = Vec::new();
        for turn in saved.sessions.log() {
            if turn.moved().is_some() || turn.is_note() {
                continue;
            }
            let prompt = turn.asked();
            if !prompt.is_empty() {
                items.push(format!("user: {}", clip(prompt, MAX_MSG_CHARS)));
            }
            if !turn.reply.trim().is_empty() {
                items.push(format!("assistant: {}", clip(turn.reply.trim(), MAX_MSG_CHARS)));
            }
        }
        let drop_n = items.len().saturating_sub(limit);
        items.into_iter().skip(drop_n).collect()
    }
}

fn first_line(text: &str) -> String {
    clip(text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default(), 240)
}

pub(super) fn clip(text: &str, max_chars: usize) -> String {
    let mut out: String = text.chars().take(max_chars).collect();
    if text.chars().count() > max_chars {
        out.push('…');
    }
    out
}

impl PartyControl for PartyTaskControl {
    fn list(&self) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move {
            let mut tasks = self.board_tasks();
            tasks.retain(|task| self.looks_after(task));
            let schedules = match self.host.schedules_line() {
                PartyLine::Schedules { schedules } => schedules,
                _ => Vec::new(),
            };
            let mut out = String::new();
            if tasks.is_empty() {
                out.push_str("No party chats yet.\n");
            } else {
                out.push_str(&format!("Party chats ({}):\n", tasks.len()));
                for t in &tasks {
                    out.push_str(&self.format_task_line(t));
                    out.push('\n');
                }
            }
            if !schedules.is_empty() {
                out.push_str(&format!("\nSchedules ({}):\n", schedules.len()));
                for s in &schedules {
                    out.push_str(&format!("- [{}] \"{}\" every {} in {}\n", s.id, s.title, s.every, s.dir));
                }
            }
            Ok(out.trim_end().to_string())
        })
    }

    fn read(&self, task_key: String, limit: usize) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move {
            let limit = limit.clamp(1, 50);
            let board = self.board_tasks();
            let Some(row) = board.into_iter().find(|t| t.task == task_key) else {
                return Err(format!("task `{task_key}` not found"));
            };
            let mode = self.mode_of(&task_key).name();
            let mut out = format!(
                "Task [{}] \"{}\"\nstatus: {} · group: {} · mode: {} · dir: {}\n",
                row.task, row.title, row.status, row.group, mode, row.dir
            );
            if let Some(q) = &row.question {
                out.push_str(&format!(
                    "open question (only the user can answer): {} — {} [choices: {}]\n",
                    q.ask,
                    first_line(&q.summary),
                    q.choices.join(", ")
                ));
            }
            if !row.todos.is_empty() {
                out.push_str("plan:\n");
                for todo in &row.todos {
                    let mark = match todo.state {
                        TodoState::Done => "✓",
                        TodoState::Doing => "●",
                        TodoState::Open => "○",
                    };
                    out.push_str(&format!("  {mark} {}\n", todo.text));
                }
            }
            if !row.workers.is_empty() {
                out.push_str("workers:\n");
                for w in &row.workers {
                    let act = w.activity.as_deref().map(|a| format!(" — {}", first_line(a))).unwrap_or_default();
                    out.push_str(&format!("  - {} [{}] ({}){act}\n", w.title, w.state, w.model));
                }
            }
            if row.group == "suggested" {
                if let Some(prompt) = row.prompt.as_deref().filter(|p| !p.trim().is_empty()) {
                    out.push_str(&format!("\nsuggested prompt (waiting for user to accept):\n{}\n", clip(prompt, MAX_MSG_CHARS)));
                }
                return Ok(out.trim_end().to_string());
            }
            if let Some(state_dir) = self.host.inner.state_dir.as_deref().filter(|_| hands_out(&self.caller_key)) {
                let _ = task_db::seen(state_dir, &task_key, &self.caller_key);
            }
            let live = lock(&self.host.inner.tasks).get(&task_key).cloned();
            let messages = match live {
                Some(t) => Self::read_live_transcript(&t, limit),
                None => self.read_cold_transcript(&task_key, &row.dir, limit),
            };
            if messages.is_empty() {
                out.push_str("\n(no transcript messages yet)");
            } else {
                out.push_str(&format!("\nrecent transcript ({}):\n", messages.len()));
                for msg in messages {
                    out.push_str(&msg);
                    out.push('\n');
                }
            }
            Ok(out.trim_end().to_string())
        })
    }

    fn start(&self, prompt: String, dir: Option<String>, title: Option<String>) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move {
            let caller = self.caller_mode();
            if caller == Mode::Plan {
                return Err("cannot start another chat in Plan mode; leave Plan mode first".into());
            }
            let prompt = prompt.trim().to_string();
            if prompt.is_empty() {
                return Err("`prompt` is empty".into());
            }
            let (target_dir, outside) = self.resolve_target_dir(dir)?;
            let slot = StartReservation::acquire(&self.host, &self.caller_key)?;
            let mode = if outside { min_mode(caller, Mode::Ask) } else { caller };
            let task = self.host.create_task(target_dir.clone(), mode, &prompt).await;
            let custom_title = title.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(task_db::title_from);
            if let Some(clean_title) = &custom_title {
                let _ = task.rename_tx.send(super::RenameOp::Explicit(clean_title.clone()));
            }
            self.watch(&task.key);
            let Some(_n) = task.send(prompt) else {
                drop(slot);
                self.host.finish_turn_status(&task, "failed");
                return Err("failed to queue the first message on the new chat".into());
            };
            if let Some(clean_title) = custom_title {
                self.host.rename_task_explicit(&task, clean_title);
            }
            drop(slot);
            let title_now = lock(&task.meta).title.clone();
            Ok(format!(
                "started party chat [{}] \"{}\" in {} ({} mode). It runs in parallel on the board; use party_wait or party_read to check it.",
                task.key,
                title_now,
                target_dir.display(),
                task.mode().name()
            ))
        })
    }

    fn send(&self, task_key: String, text: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move {
            let text = text.trim().to_string();
            if text.is_empty() {
                return Err("`text` is empty".into());
            }
            if task_key == self.caller_key {
                return Err("cannot send a message to your own chat".into());
            }
            if self.is_above(&task_key) {
                return Err("cannot send a message to the chat that hands out the work".into());
            }
            let caller_mode = self.caller_mode();
            if caller_mode == Mode::Plan {
                return Err("cannot send to another chat in Plan mode; leave Plan mode first".into());
            }
            if !self.task_exists(&task_key) {
                return Err(format!("task `{task_key}` not found"));
            }
            if self.host.suggested(&task_key) {
                return Err("that task is a suggestion; only the user can accept or dismiss it".into());
            }
            if lock(&self.host.inner.tasks).get(&task_key).is_some_and(|t| t.questions.open_count() > 0) {
                return Err(format!("task `{task_key}` is waiting for the user to answer a prompt; only the user can answer it first"));
            }
            let target_mode = self.mode_of(&task_key);
            if mode_rank(target_mode) > mode_rank(caller_mode) {
                return Err(format!(
                    "cannot send to task `{task_key}`: it runs in {} mode, which is higher than this chat's {} mode (only the user can steer it)",
                    target_mode.name(),
                    caller_mode.name()
                ));
            }
            let already_working = self.is_task_working(&task_key, None);
            let slot = if already_working { None } else { Some(StartReservation::acquire(&self.host, &self.caller_key)?) };
            let n = {
                let _gate = self.host.gate(&task_key).await;
                let task = self.host.open_task_locked(&task_key, None).await.map_err(str::to_string)?;
                if task.questions.open_count() > 0 {
                    self.host.evict_if_idle(&task_key);
                    return Err(format!("task `{task_key}` is waiting for the user to answer a prompt; only the user can answer it first"));
                }
                if mode_rank(task.mode()) > mode_rank(caller_mode) {
                    self.host.evict_if_idle(&task_key);
                    return Err(format!(
                        "cannot send to task `{task_key}`: it runs in {} mode, which is higher than this chat's {} mode (only the user can steer it)",
                        task.mode().name(),
                        caller_mode.name()
                    ));
                }
                self.watch(&task_key);
                let Some(n) = task.send(text) else {
                    self.host.evict_if_idle(&task_key);
                    return Err(format!("task `{task_key}` is no longer running"));
                };
                self.host.update_meta(&task, |meta| {
                    if meta.group == "resolved" {
                        meta.group = "important".into();
                    }
                });
                n
            };
            drop(slot);
            Ok(format!("queued message onto party chat [{task_key}] (event #{n})."))
        })
    }

    fn wait(&self, tasks: Option<Vec<String>>, timeout: Option<Duration>, any: bool) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move {
            let mut targets: Vec<String> = match tasks {
                Some(list) if !list.is_empty() => {
                    if list.iter().any(|k| k == &self.caller_key) {
                        return Err("cannot wait on your own chat".into());
                    }
                    list
                }
                _ => self
                    .board_tasks()
                    .into_iter()
                    .filter(|t| t.task != self.caller_key && self.looks_after(t) && t.group != "resolved" && self.is_task_working(&t.task, Some(t)))
                    .map(|t| t.task)
                    .collect(),
            };
            targets.sort();
            targets.dedup();
            if targets.is_empty() {
                return Ok("no other party chats are currently working.".into());
            }
            let wait_for = timeout.unwrap_or(Duration::from_secs(DEFAULT_WAIT_SECS)).min(Duration::from_secs(MAX_WAIT_SECS));
            let deadline = Instant::now() + wait_for;
            let mut board_rx = self.host.inner.board_tx.subscribe();
            loop {
                let board = self.board_tasks();
                let states: Vec<(&String, Option<&BoardTask>)> = targets
                    .iter()
                    .map(|k| (k, board.iter().find(|t| &t.task == k)))
                    .collect();
                let settled = |key: &str, t: Option<&BoardTask>| !self.is_task_working(key, t);
                let done = if any {
                    states.iter().any(|(k, t)| settled(k, *t))
                } else {
                    states.iter().all(|(k, t)| settled(k, *t))
                };
                if done || Instant::now() >= deadline {
                    let mut out = String::new();
                    for (key, maybe) in states {
                        match maybe {
                            Some(t) => {
                                out.push_str(&self.format_task_line(t));
                                out.push('\n');
                            }
                            None => out.push_str(&format!("- [{key}] (not found)\n")),
                        }
                    }
                    return Ok(out.trim_end().to_string());
                }
                let remaining = deadline.saturating_duration_since(Instant::now());
                if let Ok(Err(RecvError::Closed)) = tokio::time::timeout(remaining.min(Duration::from_secs(2)), board_rx.recv()).await {
                    let board = self.board_tasks();
                    let mut out = String::new();
                    for key in &targets {
                        match board.iter().find(|t| &t.task == key) {
                            Some(t) => {
                                out.push_str(&self.format_task_line(t));
                                out.push('\n');
                            }
                            None => out.push_str(&format!("- [{key}] (not found)\n")),
                        }
                    }
                    return Ok(out.trim_end().to_string());
                }
            }
        })
    }

    fn stop(&self, task_key: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move {
            let caller_mode = self.caller_mode();
            if caller_mode == Mode::Plan {
                return Err("cannot stop another chat in Plan mode; leave Plan mode first".into());
            }
            if task_key == self.caller_key {
                return Err("cannot stop your own chat".into());
            }
            if self.is_above(&task_key) {
                return Err("cannot stop the chat that hands out the work".into());
            }
            let target_mode = self.mode_of(&task_key);
            if mode_rank(target_mode) > mode_rank(caller_mode) {
                return Err(format!(
                    "cannot stop task `{task_key}`: it runs in {} mode, which is higher than this chat's {} mode",
                    target_mode.name(),
                    caller_mode.name()
                ));
            }
            let Some(task) = lock(&self.host.inner.tasks).get(&task_key).cloned() else {
                if self.host.stop_workers(&task_key) {
                    return Ok(format!("stopped background workers in party chat [{task_key}]."));
                }
                return Err(format!("task `{task_key}` is not running"));
            };
            let stopped_turn = task.stop();
            let stopped_workers = self.host.stop_workers(&task_key);
            if stopped_turn || stopped_workers {
                Ok(format!("stopped running work in party chat [{task_key}]."))
            } else {
                Ok(format!("party chat [{task_key}] had nothing running."))
            }
        })
    }

    fn resolve(&self, task_key: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move {
            let caller_mode = self.caller_mode();
            if caller_mode == Mode::Plan {
                return Err("cannot resolve another chat in Plan mode; leave Plan mode first".into());
            }
            if task_key == self.caller_key {
                return Err("cannot resolve your own chat".into());
            }
            if hands_out(&task_key) {
                return Err("only the user can resolve Everything or a channel".into());
            }
            let _gate = self.host.gate(&task_key).await;
            if self.host.suggested(&task_key) {
                return Err("that task is a suggestion; only the user can accept or dismiss it".into());
            }
            let target_mode = self.mode_of(&task_key);
            if mode_rank(target_mode) > mode_rank(caller_mode) {
                return Err(format!(
                    "cannot resolve task `{task_key}`: it runs in {} mode, which is higher than this chat's {} mode",
                    target_mode.name(),
                    caller_mode.name()
                ));
            }
            let mem = lock(&self.host.inner.tasks).get(&task_key).cloned();
            if let Some(task) = mem {
                task.stop();
                self.host.stop_workers(&task_key);
                for qid in task.questions.abandon_all() {
                    task.feed.push(PartyEvent::QuestionWithdrawn { id: qid });
                }
                self.host.update_meta(&task, |meta| {
                    meta.group = "resolved".into();
                });
                if task.feed.terminals() == 0 {
                    self.host.evict_if_idle(&task_key);
                }
                return Ok(format!("resolved party chat [{task_key}]."));
            }
            if let Some(state_dir) = &self.host.inner.state_dir {
                if let Ok(Some(mut row)) = task_db::get(state_dir, &task_key) {
                    self.host.theirs(&task_key);
                    self.host.stop_workers(&task_key);
                    row.status = "resolved".into();
                    row.group = "resolved".into();
                    row.updated_ms = (self.host.inner.clock)();
                    self.host.persist_row(&row);
                    self.host.broadcast_board();
                    return Ok(format!("resolved party chat [{task_key}]."));
                }
            }
            Err(format!("task `{task_key}` not found"))
        })
    }
}

/// Checks whether `key` is an actively executing party turn hosted by `host` in `dir`, so
/// non-party CLI sessions, cold/idle tasks, and suggestions cannot obtain [`PartyControl`].
pub(super) fn owns_conversation(host: &PartyHost, key: &str, dir: &Path) -> bool {
    if key.is_empty() {
        return false;
    }
    let Some(task) = lock(&host.inner.tasks).get(key).cloned() else {
        return false;
    };
    if task.working.load(Ordering::SeqCst) == 0 {
        return false;
    }
    let want = std::fs::canonicalize(&task.dir).unwrap_or_else(|_| task.dir.clone());
    let got = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    want == got
}
