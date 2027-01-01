//! The delegate daemon: one process per state directory that hosts the delegators, so a
//! worker outlives the planner, the Kael session and the terminal that started it.
//!
//! `delegate_mcp` started by a planner no longer runs workers itself: it connects here
//! ([`super::proxy`]) and pipes the planner's JSON-RPC lines through. The daemon keeps one
//! delegator per conversation, so a planner that comes back (the person reopens the
//! conversation) reaches the same delegator and `wait` still collects what its workers did
//! meanwhile. It listens on a loopback port named, with a secret, in an owner-only file
//! ([`address_file`]), and exits on its own once nothing runs and nobody is connected.
//!
//! A newer build's daemon takes the address file over; the older one then exits as soon as
//! nobody is connected and none of its workers runs, and its finished work is adopted from
//! the saved records. A daemon that finds its address file gone writes it again.
//!
//! Workers run with the daemon's environment, so a daemon serves only planners whose
//! settings, keys and endpoints match its own ([`env_print`]): a terminal with other keys
//! gets a daemon of its own.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};

use super::compose::{serve_lines, Ending};
use super::json_rpc::{Role, Server};
use crate::application::delegator::TaskCounts;
use crate::application::ports::{BoxFut, DelegateApi, MailboxApi};
use kael_shared::ProviderId;

/// The start of the name of the file under the state directory that says where the daemon
/// for one environment listens ([`address_file`]).
pub const ADDRESS_PREFIX: &str = "delegate-daemon-";
/// A daemon serves only planners of its own build: a newer Kael starts its own, and the
/// old one exits once its workers are collected.
pub(super) const VERSION: &str = env!("CARGO_PKG_VERSION");
/// How long the daemon stays with nothing running and nobody connected before it exits.
pub const IDLE_EXIT: Duration = Duration::from_secs(10 * 60);
/// How long finished work nobody has collected keeps the daemon up. A planner that comes
/// back within this collects it; after it, the work is still in its worktree and the next
/// server adopts it from the saved record, only the `wait` report is lost.
pub const UNCOLLECTED_KEEP: Duration = Duration::from_secs(24 * 60 * 60);
/// How long a connection may take to say hello.
const HELLO_WITHIN: Duration = Duration::from_secs(5);
/// How often the daemon looks at whether it may exit.
const LOOK_EVERY: Duration = Duration::from_secs(5);

/// Where a running daemon listens, as its [`address_file`] holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Address {
    pub pid: u32,
    pub port: u16,
    /// What a connection must present: only the owner can read the file it is in.
    pub token: String,
    pub version: String,
    /// The [`env_print`] of the environment its workers run with.
    pub env: String,
}

/// The first line a connection sends: who it is and which delegator it wants.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Hello {
    pub(super) token: String,
    pub(super) version: String,
    /// The planner's [`env_print`]: its workers would run with that environment.
    pub(super) env: String,
    pub(super) dir: PathBuf,
    pub(super) planner: String,
    /// `provider:model` pairs no worker may use.
    pub(super) avoid: Vec<String>,
    /// What the planner's message asked not to use, in routing's words.
    #[serde(default)]
    pub(super) asked: Vec<String>,
    pub(super) conversation: Option<String>,
    /// Whether the planner's workers are grilled ([`crate::domain::grilling::GrillMode::as_arg`]).
    #[serde(default)]
    pub(super) grill: String,
    /// The worker this connection is the messaging tools of; none for the planner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) worker: Option<String>,
    /// Kael calls the planner back when its workers have ended ([`Server::called_back`]).
    #[serde(default)]
    pub(super) called_back: bool,
    /// Only asks this daemon to let go of the conversation's finished work: another server, with
    /// other settings or of another version, takes it over.
    #[serde(default)]
    pub(super) release: bool,
    /// A `kael party` terminal: handed to the [`PartyDoor`], with `conversation` as the task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) party: Option<PartyHello>,
    /// Planner connection originating from a `kael party` turn (workers + `party_*`).
    #[serde(default)]
    pub(super) wants_party: bool,
    /// Expose only the `party_*` cross-chat orchestration tools for a `kael party` turn.
    #[serde(default)]
    pub(super) party_only: bool,
    /// Expose only read-only `party_list`, `party_read`, and `party_wait` tools (Plan mode).
    #[serde(default)]
    pub(super) party_read_only: bool,
}

/// NEXT.md, 6.1.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartyHello {
    /// The last event number the terminal has.
    #[serde(default)]
    pub after: u64,
    /// The mode the person gave with `--mode`: new tasks begin in it and a task this terminal opens
    /// goes on in it. Empty: none was given, so a task keeps its own.
    #[serde(default)]
    pub mode: String,
    /// Saved default mode for brand-new tasks when `--mode` was not given. Never overwrites the
    /// mode of an existing task when opening it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub default_mode: String,
    /// The daemon run `after` counts in, from the last `joined`. A daemon of another run
    /// sends every event again, since its numbers start over. Empty: not known.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub epoch: String,
}

pub type PartyRead = BufReader<tokio::net::tcp::OwnedReadHalf>;
pub type PartyWrite = tokio::net::tcp::OwnedWriteHalf;

/// Serves `kael party` terminals. This crate cannot run turns, so the program passes one in.
pub trait PartyDoor: Send + Sync {
    fn serve(&self, dir: PathBuf, task: Option<String>, hello: PartyHello, read: PartyRead, write: PartyWrite) -> BoxFut<'static, ()>;
    /// Turns queued or running; they keep the daemon up.
    fn busy(&self) -> usize;
    /// Those of [`PartyDoor::busy`] that go on without a person: all that a newer daemon waits for.
    fn at_work(&self) -> usize {
        self.busy()
    }
    /// Tasks waiting on a person (kept longer than idle exit, but yield when superseded).
    fn waiting(&self) -> usize {
        0
    }
    /// Called once, when this process becomes the daemon.
    fn start(&self) {}
    /// Holds off the idle exit (party schedules), but never a newer daemon taking over.
    fn keeps_alive(&self) -> bool {
        false
    }
    /// Closes every browser watch connection before the daemon exits (`why` is `"idle"` or `"superseded"`).
    fn close_watchers(&self, _why: &'static str) -> BoxFut<'static, ()> {
        Box::pin(async {})
    }
    /// Cross-chat orchestration handle for `conversation` when it belongs to `kael party`.
    fn control(&self, _conversation: &str, _dir: &Path) -> Option<Arc<dyn crate::application::ports::PartyControl>> {
        None
    }
}

impl Hello {
    /// Who is on the other end: the planner, a party-only chat, or the worker `--worker` named.
    pub(super) fn role(&self) -> Role {
        if let Some(worker) = self.worker.clone() {
            Role::Worker(worker)
        } else if self.party_read_only {
            Role::PartyReadOnly
        } else if self.party_only {
            Role::PartyOnly
        } else {
            Role::Planner
        }
    }

    /// The models to avoid, skipping any pair that does not parse.
    pub(super) fn avoided(&self) -> HashSet<(ProviderId, String)> {
        self.avoid
            .iter()
            .filter_map(|pair| {
                let (provider, model) = pair.split_once(':')?;
                Some((provider.parse().ok()?, model.to_string()))
            })
            .collect()
    }
}

/// The daemon's answer to a hello.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Welcome {
    pub(super) ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) error: Option<String>,
}

/// A delegator the daemon hosts: the API, and how much it still holds.
pub(super) trait Hosted: DelegateApi + MailboxApi {
    fn counts(&self) -> TaskCounts;
    /// Whether finished work is kept here that nobody has merged or discarded.
    fn keeps_work(&self) -> bool {
        false
    }
    /// The conversation's next planner connected: take its plan (planner, avoided models,
    /// whether to grill).
    fn renew(&self, _hello: &Hello) {}
    /// The conversation goes on at another server: leave it the finished work kept here.
    fn let_go(&self) -> BoxFut<'_, ()> {
        Box::pin(async {})
    }
}

/// Builds the delegator for a hello's project and conversation.
pub(super) type Make = Box<dyn Fn(&Hello) -> Arc<dyn Hosted> + Send + Sync>;

/// The delegators the daemon hosts and the connections it serves.
pub(super) struct Host {
    token: String,
    /// The [`env_print`] a planner must match.
    env: String,
    make: Make,
    /// One per project and conversation, kept for the daemon's life: a planner that comes
    /// back to its conversation finds its tasks here.
    by_conversation: Mutex<HashMap<(PathBuf, String), Arc<dyn Hosted>>>,
    /// A planner given no conversation gets its own, kept only while it holds tasks.
    loose: Mutex<Vec<Arc<dyn Hosted>>>,
    connections: AtomicUsize,
    /// Those of `connections` that the turns of this daemon's own party tasks hold for their tools.
    from_own_turns: AtomicUsize,
    /// `None` refuses party terminals.
    party: Option<Arc<dyn PartyDoor>>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Counts one open connection while it lives.
struct Connected<'a>(&'a AtomicUsize);

impl<'a> Connected<'a> {
    fn new(n: &'a AtomicUsize) -> Self {
        n.fetch_add(1, Ordering::SeqCst);
        Self(n)
    }
}

impl Drop for Connected<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Host {
    pub(super) fn new(token: String, env: String, make: Make, party: Option<Arc<dyn PartyDoor>>) -> Self {
        Self { token, env, make, by_conversation: Mutex::default(), loose: Mutex::default(), connections: AtomicUsize::new(0), from_own_turns: AtomicUsize::new(0), party }
    }

    pub(super) fn party_busy(&self) -> usize {
        self.party.as_ref().map_or(0, |door| door.busy())
    }

    pub(super) fn party_at_work(&self) -> usize {
        self.party.as_ref().map_or(0, |door| door.at_work())
    }

    pub(super) fn party_waiting(&self) -> usize {
        self.party.as_ref().map_or(0, |door| door.waiting())
    }

    pub(super) fn party_keeps_alive(&self) -> bool {
        self.party.as_ref().is_some_and(|door| door.keeps_alive())
    }

    pub(super) fn close_party_watchers(&self, why: &'static str) -> BoxFut<'static, ()> {
        match self.party.clone() {
            Some(door) => door.close_watchers(why),
            None => Box::pin(async {}),
        }
    }

    /// The delegator for `hello`: the conversation's own when it names one (built on first
    /// use, and given each later planner's plan; a worker's messaging tools connect here too
    /// and bring none), else a new one.
    fn hosted(&self, hello: &Hello) -> Arc<dyn Hosted> {
        match &hello.conversation {
            Some(conversation) => {
                let key = (hello.dir.clone(), conversation.clone());
                let mut all = lock(&self.by_conversation);
                if let Some(known) = all.get(&key) {
                    if hello.role() == Role::Planner {
                        known.renew(hello);
                    }
                    return known.clone();
                }
                all.entry(key).or_insert_with(|| (self.make)(hello)).clone()
            }
            None => {
                let made = (self.make)(hello);
                lock(&self.loose).push(made.clone());
                made
            }
        }
    }

    pub(super) fn connections(&self) -> usize {
        self.connections.load(Ordering::SeqCst)
    }

    /// The connections from elsewhere. A turn that waits for an answer keeps its own open.
    pub(super) fn connections_from_elsewhere(&self) -> usize {
        self.connections().saturating_sub(self.from_own_turns.load(Ordering::SeqCst))
    }

    /// What every hosted delegator still holds. Drops the loose ones nobody can reach any
    /// more: no tasks left and no connection holding them.
    pub(super) fn counts(&self) -> TaskCounts {
        let mut loose = lock(&self.loose);
        loose.retain(|h| Arc::strong_count(h) > 1 || h.counts() != TaskCounts::default());
        let all = lock(&self.by_conversation);
        all.values().chain(loose.iter()).map(|h| h.counts()).fold(TaskCounts::default(), |a, c| TaskCounts { running: a.running + c.running, uncollected: a.uncollected + c.uncollected })
    }

    /// Check a connection's hello, then serve its JSON-RPC lines until it closes.
    pub(super) async fn serve(self: Arc<Self>, stream: TcpStream) {
        let _counted = Connected::new(&self.connections);
        let (read, mut write) = stream.into_split();
        let mut read = BufReader::new(read);
        let hello = match tokio::time::timeout(HELLO_WITHIN, read_hello(&mut read)).await {
            Ok(Ok(hello)) => hello,
            Ok(Err(e)) => return refuse(&mut write, &e).await,
            Err(_) => return refuse(&mut write, "no hello in time").await,
        };
        if let Some(party) = hello.party.clone() {
            if let Err(e) = self.admit(&hello) {
                return refuse(&mut write, &e).await;
            }
            let Some(door) = self.party.clone() else {
                return refuse(&mut write, "this daemon does not serve party terminals").await;
            };
            if send(&mut write, &Welcome { ok: true, error: None }).await.is_err() {
                return;
            }
            return door.serve(hello.dir.clone(), hello.conversation.clone(), party, read, write).await;
        }
        if hello.release {
            return match self.release(&hello).await {
                true => drop(send(&mut write, &Welcome { ok: true, error: None }).await),
                false => refuse(&mut write, "the conversation is still open here").await,
            };
        }
        if (hello.party_only || hello.party_read_only || hello.wants_party) && hello.worker.is_some() {
            return refuse(&mut write, "party roles cannot be combined with a worker role").await;
        }
        let role = hello.role();
        let only_collects = match self.admit(&hello) {
            Ok(()) => false,
            Err(e) if role.is_party_only() => return refuse(&mut write, &e).await,
            Err(_) if self.holds_work_of(&hello) => true,
            Err(e) => return refuse(&mut write, &e).await,
        };
        let party = if matches!(role, Role::Planner | Role::PartyOnly | Role::PartyReadOnly) {
            self.party_control_for(&hello)
        } else {
            None
        };
        if (role.is_party_only() || hello.wants_party) && party.is_none() {
            return refuse(&mut write, "this daemon does not serve party cross-chat tools for that conversation").await;
        }
        if send(&mut write, &Welcome { ok: true, error: None }).await.is_err() {
            return;
        }
        let _own = (role.is_party_only() || hello.wants_party).then(|| Connected::new(&self.from_own_turns));
        let hosted: Arc<dyn Hosted> = if role.is_party_only() {
            Arc::new(InertHosted)
        } else {
            self.hosted(&hello)
        };
        let server = Server { api: hosted.clone(), mail: hosted, party, role, called_back: hello.called_back, only_collects };
        serve_lines(read, write, server, Ending::DropWaits).await;
    }

    /// Whether `hello` comes from a conversation whose work this daemon still holds: it may
    /// collect it though its own settings, keys or version have changed since.
    fn holds_work_of(&self, hello: &Hello) -> bool {
        let Some(conversation) = hello.conversation.clone().filter(|_| kael_shared::infrastructure::secret::ct_eq(hello.token.as_bytes(), self.token.as_bytes())) else { return false };
        lock(&self.by_conversation).get(&(hello.dir.clone(), conversation)).is_some_and(|h| h.counts() != TaskCounts::default() || h.keeps_work())
    }

    /// Let go of `hello`'s conversation ([`Hello::release`]). `false` when a task of it is left
    /// here or a planner is connected to it.
    async fn release(&self, hello: &Hello) -> bool {
        let Some(conversation) = hello.conversation.clone().filter(|_| kael_shared::infrastructure::secret::ct_eq(hello.token.as_bytes(), self.token.as_bytes())) else { return false };
        let hosted = {
            let mut all = lock(&self.by_conversation);
            let key = (hello.dir.clone(), conversation);
            match all.get(&key) {
                None => return true,
                Some(h) if Arc::strong_count(h) > 1 || h.counts() != TaskCounts::default() => return false,
                Some(_) => all.remove(&key),
            }
        };
        if let Some(hosted) = hosted {
            hosted.let_go().await;
        }
        true
    }

    fn party_control_for(&self, hello: &Hello) -> Option<Arc<dyn crate::application::ports::PartyControl>> {
        hello.conversation.as_deref().and_then(|c| self.party.as_ref()?.control(c, &hello.dir))
    }

    /// Whether `hello` may use this daemon.
    fn admit(&self, hello: &Hello) -> Result<(), String> {
        if !kael_shared::infrastructure::secret::ct_eq(hello.token.as_bytes(), self.token.as_bytes()) {
            Err("wrong token".into())
        } else if hello.version != VERSION {
            Err(format!("this daemon is Kael {VERSION}, not {}", hello.version))
        } else if hello.party.is_none()
            && !hello.role().is_party_only()
            && !(hello.wants_party && self.party_control_for(hello).is_some())
            && hello.env != self.env
        {
            Err("this daemon's workers run with other settings or keys".into())
        } else {
            Ok(())
        }
    }
}

/// Zero-cost placeholder for [`Role::PartyOnly`] connections so they never allocate or leak a
/// delegator in [`Host::by_conversation`].
struct InertHosted;

impl DelegateApi for InertHosted {
    fn list_models(&self) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async { Err("not available in party-only mode".into()) })
    }
    fn start(&self, _req: crate::domain::delegation::DelegateRequest) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async { Err("not available in party-only mode".into()) })
    }
    fn wait(&self, _ids: Option<Vec<String>>, _timeout: Option<Duration>, _any: bool) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async { Err("not available in party-only mode".into()) })
    }
    fn collect(&self, _ids: Option<Vec<String>>) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async { Err("not available in party-only mode".into()) })
    }
    fn show_diff(&self, _id: String, _file: Option<String>, _offset: usize) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async { Err("not available in party-only mode".into()) })
    }
    fn show_report(&self, _id: String, _offset: usize) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async { Err("not available in party-only mode".into()) })
    }
    fn merge(&self, _id: String, _files: Option<Vec<String>>) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async { Err("not available in party-only mode".into()) })
    }
    fn discard(&self, _id: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async { Err("not available in party-only mode".into()) })
    }
    fn undo(&self, _id: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async { Err("not available in party-only mode".into()) })
    }
    fn stop(&self, _id: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async { Err("not available in party-only mode".into()) })
    }
}

impl MailboxApi for InertHosted {
    fn send_message(&self, _me: String, _to: String, _text: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async { Err("not available in party-only mode".into()) })
    }
    fn read_messages(&self, _me: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async { Err("not available in party-only mode".into()) })
    }
    fn peers(&self, _me: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async { Err("not available in party-only mode".into()) })
    }
}

impl Hosted for InertHosted {
    fn counts(&self) -> TaskCounts {
        TaskCounts::default()
    }
}

async fn read_hello<R: tokio::io::AsyncBufRead + Unpin>(read: &mut R) -> Result<Hello, String> {
    let mut line = String::new();
    read.read_line(&mut line).await.map_err(|e| e.to_string())?;
    serde_json::from_str(line.trim()).map_err(|e| format!("not a hello: {e}"))
}

async fn send<W: tokio::io::AsyncWrite + Unpin, T: Serialize>(write: &mut W, value: &T) -> std::io::Result<()> {
    let mut line = serde_json::to_string(value).map_err(std::io::Error::other)?;
    line.push('\n');
    write.write_all(line.as_bytes()).await?;
    write.flush().await
}

async fn refuse<W: tokio::io::AsyncWrite + Unpin>(write: &mut W, why: &str) {
    let _ = send(write, &Welcome { ok: false, error: Some(why.to_string()) }).await;
}

/// Whether the daemon may exit: nobody connected, nothing running, and quiet long enough
/// (much longer while finished work waits to be collected).
pub fn may_exit(connections: usize, counts: TaskCounts, quiet: Duration) -> bool {
    connections == 0 && counts.running == 0 && quiet >= if counts.uncollected == 0 { IDLE_EXIT } else { UNCOLLECTED_KEEP }
}

/// The name of the file that says where the daemon for environment `env` listens.
pub fn address_file(env: &str) -> String {
    format!("{ADDRESS_PREFIX}{env}.json")
}

/// The lock a daemon of this build holds for environment `env` while it runs.
fn lock_file(env: &str) -> String {
    format!("{ADDRESS_PREFIX}{env}-{VERSION}.lock")
}

/// The name of the lock that the daemon of this process holds while it runs.
pub fn own_lock() -> String {
    lock_file(&env_print())
}

/// Whether the lock `name` is one of this version's.
pub fn same_version(name: &str) -> bool {
    name.ends_with(&format!("-{VERSION}.lock"))
}

/// Whether a daemon still runs that holds the lock `name`.
pub fn lock_held(state: &Path, name: &str) -> bool {
    std::fs::File::open(state.join(name)).is_ok_and(|lock| matches!(lock.try_lock(), Err(std::fs::TryLockError::WouldBlock)))
}

/// Whether a daemon of another Kael version still runs, as one does for a while after an update.
pub fn older_daemon_runs(state: &Path) -> bool {
    let Ok(files) = std::fs::read_dir(state) else { return false };
    files.flatten().any(|f| f.file_name().to_str().is_some_and(|n| n.starts_with(ADDRESS_PREFIX) && n.ends_with(".lock") && !same_version(n) && lock_held(state, n)))
}

/// What the address file for `env` under `state` says, if it parses and is for `env`.
pub fn read_address(state: &Path, env: &str) -> Option<Address> {
    let address: Address = serde_json::from_str(&std::fs::read_to_string(state.join(address_file(env))).ok()?).ok()?;
    (address.env == env).then_some(address)
}

/// The address of the daemon with this `pid`, whatever its environment and build.
pub(super) fn address_of(state: &Path, pid: u32) -> Option<Address> {
    let files = std::fs::read_dir(state).ok()?.flatten().filter(|f| {
        let name = f.file_name();
        name.to_str().is_some_and(|n| n.starts_with(ADDRESS_PREFIX) && n.ends_with(".json"))
    });
    files.filter_map(|f| serde_json::from_str::<Address>(&std::fs::read_to_string(f.path()).ok()?).ok()).find(|a| a.pid == pid)
}

/// Whether a variable changes how workers run: jev's own settings, and the keys, tokens,
/// endpoints, programs and config homes of the providers. `PATH` and the like are left out, as they
/// differ between terminals for no reason that matters here.
fn shapes_workers(name: &str) -> bool {
    name != "JEV_DELEGATE_DAEMON" && shapes_workers_at_all(name)
}

fn shapes_workers_at_all(name: &str) -> bool {
    ["JEV_", "CODE_", "CODEX_", "ORCH_", "WORKER_", "ANTHROPIC_", "CLAUDE_CODE_USE_"].iter().any(|start| name.starts_with(start))
        || ["_API_KEY", "_BASE_URL", "_AUTH_TOKEN", "_BIN"].iter().any(|end| name.ends_with(end))
        || ["KAEL_CLAUDE_ELSEWHERE", "CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_CONFIG_DIR", "XDG_CONFIG_HOME", "GEMINI_CLI_HOME"].contains(&name)
}

/// A short print of the variables that shape workers ([`shapes_workers`]), the same for
/// the same values in any order. It names a daemon's address file, so it never holds a value.
pub fn env_print_of(vars: impl IntoIterator<Item = (String, String)>) -> String {
    use std::hash::{Hash, Hasher};
    let mut kept: Vec<(String, String)> = vars.into_iter().filter(|(name, _)| shapes_workers(name)).collect();
    kept.sort();
    let mut h = std::hash::DefaultHasher::new();
    kept.hash(&mut h);
    format!("{:016x}", h.finish())
}

/// [`env_print_of`] this process's environment.
pub fn env_print() -> String {
    env_print_of(std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))))
}

/// Removes the address file when the daemon ends, if it still names this daemon.
struct Listed<'a> {
    state: &'a Path,
    me: Address,
}

impl Drop for Listed<'_> {
    fn drop(&mut self) {
        if read_address(self.state, &self.me.env).as_ref() == Some(&self.me) {
            let _ = std::fs::remove_file(self.state.join(address_file(&self.me.env)));
        }
    }
}

#[cfg(test)]
pub(super) async fn run(state: &Path, env: &str, make: Make, idle: IdleRule) -> Result<()> {
    run_with_party(state, env, make, idle, None).await
}

/// Run the daemon for `state` and environment `env` until it may exit. Workers it hosts are
/// its own children.
/// Two planners that find no daemon at the same moment each start one; only the first to
/// hold this build's lock for `env` serves, and the other exits at once.
pub(super) async fn run_with_party(state: &Path, env: &str, make: Make, idle: IdleRule, party: Option<Arc<dyn PartyDoor>>) -> Result<()> {
    let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(state.join(lock_file(env))).context("could not open the daemon's lock")?;
    if lock.try_lock().is_err() {
        return Ok(());
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.context("could not listen on a loopback port")?;
    let me = Address { pid: std::process::id(), port: listener.local_addr()?.port(), token: kael_shared::infrastructure::secret::new_token(), version: VERSION.to_string(), env: env.to_string() };
    let list = |me: &Address| -> Result<()> {
        kael_shared::infrastructure::private_file::write_atomic(&state.join(address_file(env)), &serde_json::to_string(me)?).context("could not write the daemon's address")
    };
    list(&me)?;
    if let Some(door) = &party {
        door.start();
    }
    let host = Arc::new(Host::new(me.token.clone(), env.to_string(), make, party));
    let _listed = Listed { state, me: me.clone() };
    let mut busy_at = Instant::now();
    let mut prev_uncollected = 0usize;
    let mut look = tokio::time::interval(idle.look_every);
    let shutdown = shutdown_signal();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            _ = &mut shutdown => {
                let _ = tokio::time::timeout(Duration::from_secs(1), host.close_party_watchers("shutdown")).await;
                return Ok(());
            }
            accepted = listener.accept() => {
                if let Ok((stream, peer)) = accepted {
                    if peer.ip().is_loopback() {
                        tokio::spawn(host.clone().serve(stream));
                    }
                }
            }
            _ = look.tick() => {
                let (connections, mut counts) = (host.connections(), host.counts());
                let at_work = counts.running + host.party_at_work();
                counts.running += host.party_busy();
                counts.uncollected += host.party_waiting();
                if connections > 0 || counts.running > 0 || counts.uncollected > prev_uncollected || host.party_keeps_alive() {
                    busy_at = Instant::now();
                }
                prev_uncollected = counts.uncollected;
                let superseded = match read_address(state, env) {
                    Some(listed) => listed != me,
                    None => list(&me).is_err(),
                };
                if (idle.may_exit)(connections, counts, busy_at.elapsed()) || (superseded && host.connections_from_elsewhere() == 0 && at_work == 0) {
                    let why = if superseded { "superseded" } else { "idle" };
                    let _ = tokio::time::timeout(Duration::from_secs(1), host.close_party_watchers(why)).await;
                    return Ok(());
                }
            }
        }
    }
}

/// When the daemon exits, and how often it looks: [`may_exit`] every [`LOOK_EVERY`] for real.
pub(super) struct IdleRule {
    pub(super) look_every: Duration,
    pub(super) may_exit: fn(usize, TaskCounts, Duration) -> bool,
}

impl Default for IdleRule {
    fn default() -> Self {
        Self { look_every: LOOK_EVERY, may_exit }
    }
}

#[cfg(unix)]
async fn shutdown_signal() {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate()).ok();
    let mut int = signal(SignalKind::interrupt()).ok();
    match (&mut term, &mut int) {
        (Some(t), Some(i)) => tokio::select! {
            _ = t.recv() => {}
            _ = i.recv() => {}
        },
        (Some(t), None) => {
            let _ = t.recv().await;
        }
        (None, Some(i)) => {
            let _ = i.recv().await;
        }
        (None, None) => std::future::pending::<()>().await,
    }
}

#[cfg(not(unix))]
async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}
