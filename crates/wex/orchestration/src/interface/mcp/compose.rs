//! The delegate_mcp process: command line, then one of three ways to serve the planner.
//! Normally it pipes the planner's lines to the daemon that hosts the workers
//! ([`super::daemon`], started when none answers); `--daemon` is that daemon; and when the
//! daemon cannot be reached, or `JEV_DELEGATE_DAEMON=off`, it serves the planner itself as
//! before, its workers ending with it. Serving reads one request per line, runs each in its
//! own task and writes from a single writer task, so concurrent calls never interleave
//! their output lines.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, OnceCell};
use tokio::task::JoinSet;

use super::daemon::{self, Hello, Hosted, IdleRule, Make};
use super::json_rpc::{handle, Role, Server};
use super::lazy_delegator::{Lazy, Plan, PolicyFor, StepsFor};
use super::proxy;
use crate::application::delegator::TaskCounts;
use crate::application::ports::BoxFut;
use crate::domain::grilling::GrillMode;
use crate::infrastructure::stale_configs::{config_owner_alive, remove_stale_delegate_configs};
use crate::infrastructure::worker_file::has_leftovers;
use kael_shared::infrastructure::jsonl_log as log;
use kael_shared::ProviderId;

/// What the command line says.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Args {
    pub(super) dir: Option<PathBuf>,
    pub(super) planner: String,
    /// Models no worker may use: what the person ruled out for the planner's turn.
    pub(super) avoid: HashSet<(ProviderId, String)>,
    /// What the message itself asked not to use, in routing's words.
    pub(super) asked: Vec<String>,
    /// The conversation the planner belongs to (its saved session's key).
    pub(super) conversation: Option<String>,
    /// Kael calls the planner back when its workers have ended. Holds only through the daemon:
    /// workers that run in this process end with the planner's turn.
    pub(super) call_back: bool,
    /// Whether the planner's workers are grilled before their work merges.
    pub(super) grill: GrillMode,
    /// Be the daemon that hosts every planner's workers.
    pub(super) daemon: bool,
    /// Serve only the messaging tools, as this worker.
    pub(super) worker: Option<String>,
    /// Connect to the shared party daemon for a `kael party` planner turn (workers + `party_*`).
    pub(super) wants_party: bool,
    /// Serve only the `party_*` cross-chat orchestration tools for a `kael party` chat.
    pub(super) party_only: bool,
    /// Serve only the read-only `party_list`, `party_read`, and `party_wait` tools (Plan mode).
    pub(super) party_read_only: bool,
}

const USAGE: &str = "usage: delegate_mcp [--dir <dir>] [--planner <provider:model>] [--avoid <provider:model>,...] [--asked <words>,...] [--conversation <key>] [--call-back] [--grill <on|off|ask:key>] [--worker <id>] [--party|--party-only|--party-read-only] | delegate_mcp --daemon";

/// `--dir`, `--planner`, `--avoid` and `--conversation` from the command line.
pub(super) fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Args> {
    let mut parsed = Args::default();
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--dir" => parsed.dir = Some(PathBuf::from(it.next().context("--dir needs a value")?)),
            "--planner" => parsed.planner = it.next().context("--planner needs a value")?,
            "--call-back" => parsed.call_back = true,
            "--grill" => parsed.grill = GrillMode::from_arg(&it.next().context("--grill needs a value")?),
            "--daemon" => parsed.daemon = true,
            "--party" => parsed.wants_party = true,
            "--party-only" => parsed.party_only = true,
            "--party-read-only" => parsed.party_read_only = true,
            "--worker" => parsed.worker = Some(it.next().context("--worker needs a value")?).filter(|s| !s.is_empty()),
            "--conversation" => parsed.conversation = Some(it.next().context("--conversation needs a value")?).filter(|s| !s.is_empty()),
            "--asked" => parsed.asked = it.next().context("--asked needs a value")?.split(',').filter(|w| !w.is_empty()).map(String::from).collect(),
            "--avoid" => {
                for pair in it.next().context("--avoid needs a value")?.split(',').filter(|p| !p.is_empty()) {
                    let (provider, model) = pair.split_once(':').with_context(|| format!("--avoid takes provider:model, not {pair}"))?;
                    parsed.avoid.insert((provider.parse().map_err(anyhow::Error::msg)?, model.to_string()));
                }
            }
            other => anyhow::bail!("unknown option {other} ({USAGE})"),
        }
    }
    if (parsed.party_only || parsed.party_read_only || parsed.wants_party) && parsed.worker.is_some() {
        anyhow::bail!("--party/--party-only/--party-read-only cannot be combined with --worker");
    }
    Ok(parsed)
}

/// Whether planners go through the daemon: unless `JEV_DELEGATE_DAEMON` says off (`0`,
/// `off`, `false`, `no`).
pub fn daemon_on(setting: Option<&str>) -> bool {
    super::lazy_delegator::auto_merge_on(setting)
}

impl Hosted for Lazy {
    fn counts(&self) -> TaskCounts {
        self.cell.get().map(|d| d.task_counts()).unwrap_or_default()
    }

    fn keeps_work(&self) -> bool {
        self.cell.get().is_some_and(|d| d.keeps_work())
    }

    fn let_go(&self) -> BoxFut<'_, ()> {
        Box::pin(async move {
            if let Some(d) = self.cell.get() {
                d.let_go().await;
            }
        })
    }

    fn renew(&self, hello: &Hello) {
        self.replan(Plan { look_again: true, ..plan_of(hello) });
    }
}

fn plan_of(hello: &Hello) -> Plan {
    Plan { planner: hello.planner.clone(), avoid: hello.avoided(), asked: hello.asked.clone(), grill: GrillMode::from_arg(&hello.grill), look_again: false }
}

/// `policy_for` builds what workers answer to (privacy policy, permission mode) from the
/// state directory and the project; `steps_for` finds the plan of a conversation.
pub async fn run(policy_for: PolicyFor, steps_for: StepsFor) -> Result<()> {
    run_with_party(policy_for, steps_for, None).await
}

pub async fn run_with_party(policy_for: PolicyFor, steps_for: StepsFor, party: Option<Arc<dyn daemon::PartyDoor>>) -> Result<()> {
    let Args { dir, planner, avoid, asked, conversation, call_back, grill, daemon, worker, wants_party, party_only, party_read_only } = parse_args(std::env::args().skip(1))?;
    let (policy_for, steps_for) = (Arc::new(policy_for), Arc::new(steps_for));
    let state = log::state_dir();
    if daemon {
        let state = state.context("no state directory (is HOME set?)")?;
        return daemon::run_with_party(&state, &daemon::env_print(), make_lazy(policy_for, steps_for), IdleRule::default(), party).await;
    }
    let dir = match dir {
        Some(d) => d,
        None => std::env::current_dir()?,
    };
    if let Some(state) = &state {
        remove_stale_delegate_configs(state, &config_owner_alive, std::time::SystemTime::now());
        let on = daemon_on(kael_shared::infrastructure::env_file::lookup("JEV_DELEGATE_DAEMON").as_deref());
        let dir = std::fs::canonicalize(&dir).unwrap_or(dir.clone());
        let avoid = avoid.iter().map(|(p, m)| format!("{p}:{m}")).collect();
        let hello = Hello { env: daemon::env_print(), dir, planner: planner.clone(), avoid, asked: asked.clone(), conversation: conversation.clone(), worker: worker.clone(), called_back: call_back, grill: grill.as_arg(), wants_party, party_only, party_read_only, ..Hello::default() };
        let linked = if (party_only || party_read_only) && worker.is_none() {
            proxy::reach_party_control(state, &hello).await
        } else if wants_party && worker.is_none() {
            match proxy::reach_party_control(state, &hello).await {
                Some(linked) => Some(linked),
                None => {
                    let fallback = Hello { wants_party: false, ..hello.clone() };
                    if on {
                        proxy::connect(state, &fallback, || proxy::start_daemon(state)).await
                    } else {
                        proxy::reach_holder(state, &fallback, false).await
                    }
                }
            }
        } else if on {
            proxy::connect(state, &hello, || proxy::start_daemon(state)).await
        } else {
            proxy::reach_holder(state, &hello, false).await
        };
        if let Some(linked) = linked {
            return proxy::pipe(linked, BufReader::new(tokio::io::stdin()), tokio::io::stdout()).await;
        }
    }
    if party_only || party_read_only {
        anyhow::bail!("could not reach kael party daemon for cross-chat tools");
    }
    let lazy = Arc::new(Lazy { dir, plan: Mutex::new(Plan { planner, avoid, asked, grill, look_again: false }), conversation, cell: OnceCell::new(), policy_for, steps_for, verify_gate: Arc::new(tokio::sync::Semaphore::new(1)) });
    if state.is_some_and(|s| has_leftovers(&s)) {
        warm(&lazy);
    }
    let role = worker.map_or(Role::Planner, Role::Worker);
    serve_lines(BufReader::new(tokio::io::stdin()), tokio::io::stdout(), Server { api: lazy.clone(), mail: lazy, party: None, role, called_back: false, only_collects: false }, Ending::FinishAll).await;
    Ok(())
}

/// Build the delegator now, in the background, so leftovers of an earlier run are
/// recovered before the first call.
fn warm(lazy: &Arc<Lazy>) {
    let warm = lazy.clone();
    tokio::spawn(async move {
        let _ = warm.delegator().await;
    });
}

/// How the daemon builds a delegator for a planner's hello. Every conversation hosted by the
/// daemon shares one verification gate so parallel swarms across conversations do not overlap
/// heavy test suites.
fn make_lazy(policy_for: Arc<PolicyFor>, steps_for: Arc<StepsFor>) -> Make {
    let verify_gate = Arc::new(tokio::sync::Semaphore::new(1));
    Box::new(move |hello: &Hello| {
        let lazy = Arc::new(Lazy {
            dir: hello.dir.clone(),
            plan: Mutex::new(plan_of(hello)),
            conversation: hello.conversation.clone(),
            cell: OnceCell::new(),
            policy_for: policy_for.clone(),
            steps_for: steps_for.clone(),
            verify_gate: verify_gate.clone(),
        });
        if log::state_dir().is_some_and(|s| has_leftovers(&s)) {
            warm(&lazy);
        }
        lazy as Arc<dyn Hosted>
    })
}

/// A `wait` call: the one call that is dropped, not finished, once its planner is gone. Its
/// planner can no longer read the result, and finishing it would collect (and may land) the
/// work, so the next planner of the conversation could never collect it.
fn is_wait(line: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(line)
        .is_ok_and(|v| v["method"] == "tools/call" && matches!(v["params"]["name"].as_str(), Some("wait" | "party_wait")))
}

/// What becomes of the calls in flight when the planner's input ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Ending {
    /// Every call answers: the process ends next, workers and all.
    FinishAll,
    /// A `wait` is dropped ([`is_wait`]): the workers live on in the daemon for the
    /// conversation's next planner.
    DropWaits,
}

/// Serve JSON-RPC lines from `input` to `output` until `input` ends and every call in
/// flight has answered, as `ending` says: one task per request, one writer.
pub(super) async fn serve_lines<R, W>(input: R, output: W, server: Server, ending: Ending)
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        let mut out = output;
        while let Some(line) = rx.recv().await {
            if out.write_all(line.as_bytes()).await.is_err() || out.write_all(b"\n").await.is_err() || out.flush().await.is_err() {
                break;
            }
        }
    });
    let mut lines = input.lines();
    let (mut in_flight, mut waits) = (JoinSet::new(), JoinSet::new());
    while let Ok(Some(line)) = lines.next_line().await {
        if line.trim().is_empty() {
            continue;
        }
        let (server, tx) = (server.clone(), tx.clone());
        let calls = if ending == Ending::DropWaits && is_wait(&line) { &mut waits } else { &mut in_flight };
        calls.spawn(async move {
            if let Some(reply) = handle(&line, &server).await {
                let _ = tx.send(reply);
            }
        });
    }
    waits.shutdown().await;
    while in_flight.join_next().await.is_some() {}
    drop(tx);
    let _ = writer.await;
}
