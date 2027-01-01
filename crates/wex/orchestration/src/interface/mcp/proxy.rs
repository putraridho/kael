//! `delegate_mcp` as a planner starts it: find the daemon (starting it when none answers),
//! say hello, then pipe the planner's lines to it and its answers back.

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;

use super::daemon::{address_of, read_address, Address, Hello, PartyHello, PartyRead, PartyWrite, Welcome, ADDRESS_PREFIX, VERSION};
use crate::infrastructure::worker_tasks_file;

/// How long a started daemon may take to answer.
const START_WITHIN: Duration = Duration::from_secs(5);
/// How long one try to reach the daemon may take.
const TRY_WITHIN: Duration = Duration::from_secs(2);

/// File recording which live daemon's `env` currently hosts the shared party board.
const PARTY_PIN_FILE: &str = "party-daemon.env";
/// A connection the daemon accepted.
pub(super) struct Linked {
    read: BufReader<OwnedReadHalf>,
    write: OwnedWriteHalf,
}

/// Reach the daemon that the address file for `hello`'s environment under `state` names,
/// if it is this build's and it accepts `hello` (its token filled in from the file).
async fn reach(state: &Path, hello: &Hello) -> Option<Linked> {
    knock(read_address(state, &hello.env).filter(|a| a.version == VERSION)?, hello).await
}

/// Reach the daemon that still holds the open work of `hello`'s conversation. It can be another
/// than the one its environment names: the settings, the keys, the version or the client that
/// starts this server changed since the workers did, or the daemon is off by now (not `on`). Such
/// a daemon first is asked to let go of the work, which it does once every task is collected:
/// `None` then, for the caller's own server takes the work over.
pub(super) async fn reach_holder(state: &Path, hello: &Hello, on: bool) -> Option<Linked> {
    let conversation = hello.conversation.as_deref()?;
    let holders = match hello.worker {
        None => worker_tasks_file::holders(state, conversation),
        Some(_) => worker_tasks_file::open_tasks(state, conversation).map(|open| open.server.pid).into_iter().collect(),
    };
    for pid in holders {
        let Some(address) = address_of(state, pid) else { continue };
        let own = on && address.env == hello.env && address.version == VERSION;
        if !own && hello.worker.is_none() && knock(address.clone(), &Hello { release: true, ..hello.clone() }).await.is_some() {
            continue;
        }
        if let Some(linked) = knock(address, hello).await {
            return Some(linked);
        }
    }
    None
}

/// Connect to the daemon at `address` and say `hello` with its token.
async fn knock(address: Address, hello: &Hello) -> Option<Linked> {
    let stream = tokio::time::timeout(TRY_WITHIN, TcpStream::connect(("127.0.0.1", address.port))).await.ok()?.ok()?;
    let (read, mut write) = stream.into_split();
    let mut read = BufReader::new(read);
    let hello = Hello { token: address.token, version: VERSION.to_string(), ..hello.clone() };
    let mut line = serde_json::to_string(&hello).ok()?;
    line.push('\n');
    tokio::time::timeout(TRY_WITHIN, async {
        write.write_all(line.as_bytes()).await?;
        write.flush().await
    })
    .await
    .ok()?
    .ok()?;
    let mut answer = String::new();
    tokio::time::timeout(TRY_WITHIN, read.read_line(&mut answer)).await.ok()?.ok()?;
    let welcome: Welcome = serde_json::from_str(answer.trim()).ok()?;
    welcome.ok.then_some(Linked { read, write })
}

/// The daemon for `state`: first the one that holds the conversation's open work, then this
/// build's, started with `start` when it does not answer. `None` when it cannot be reached: the
/// caller then runs the workers itself, as before.
pub(super) async fn connect(state: &Path, hello: &Hello, start: impl FnOnce() -> std::io::Result<()>) -> Option<Linked> {
    if let Some(linked) = reach_holder(state, hello, true).await {
        return Some(linked);
    }
    if let Some(linked) = reach(state, hello).await {
        return Some(linked);
    }
    start().ok()?;
    let deadline = tokio::time::Instant::now() + START_WITHIN;
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if let Some(linked) = reach(state, hello).await {
            return Some(linked);
        }
    }
    None
}

/// Start the daemon from this same program, cut loose from the planner and the terminal: its
/// own process group (Unix) or a detached process (Windows), so closing either leaves it
/// running, with nothing on its standard streams. It outlives the turn whose MCP proxy started
/// it, so it does not carry that turn's mark: it is not something the turn left running.
pub(super) fn start_daemon(state: &Path) -> std::io::Result<()> {
    start_daemon_from(&std::env::current_exe()?, state)
}

/// `kael party` is another program, so it names the `delegate_mcp` binary.
pub(super) fn start_daemon_from(bin: &Path, state: &Path) -> std::io::Result<()> {
    let mut cmd = std::process::Command::new(bin);
    cmd.env_remove(kael_backend::TURN_MARK_VAR);
    cmd.arg("--daemon").current_dir(state).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    #[cfg(windows)]
    {
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    let child = cmd.spawn()?;
    std::thread::spawn(move || {
        let mut child = child;
        let _ = child.wait();
    });
    Ok(())
}

/// Starts the daemon from `delegate_bin` when none answers.
pub async fn connect_party(state: &Path, dir: &Path, task: Option<String>, party: PartyHello, delegate_bin: &Path) -> Option<(PartyRead, PartyWrite)> {
    connect_party_as(state, &super::daemon::env_print(), dir, task, party, delegate_bin).await
}

fn read_party_pin(state: &Path) -> Option<String> {
    std::fs::read_to_string(state.join(PARTY_PIN_FILE)).ok().map(|s| s.trim().to_string())
}

fn write_party_pin(state: &Path, env: &str) {
    let _ = kael_shared::infrastructure::private_file::write_atomic(&state.join(PARTY_PIN_FILE), env);
}

async fn reach_party(state: &Path, hello: &Hello, failed: &mut HashSet<(u32, u16)>) -> Option<Linked> {
    if let Some(pinned_env) = read_party_pin(state) {
        if let Some(address) = read_address(state, &pinned_env).filter(|a| a.version == VERSION) {
            let key = (address.pid, address.port);
            if !failed.contains(&key) {
                if let Some(linked) = knock(address, hello).await {
                    return Some(linked);
                }
                failed.insert(key);
            }
        }
    }
    let files = std::fs::read_dir(state).ok()?.flatten().filter(|f| f.file_name().to_str().is_some_and(|n| n.starts_with(ADDRESS_PREFIX) && n.ends_with(".json")));
    let mut candidates: Vec<Address> = files
        .filter_map(|entry| {
            let raw = std::fs::read_to_string(entry.path()).ok()?;
            let address = serde_json::from_str::<Address>(&raw).ok()?;
            (address.version == VERSION).then_some(address)
        })
        .collect();
    candidates.sort_by(|a, b| a.env.cmp(&b.env).then_with(|| a.pid.cmp(&b.pid)).then_with(|| a.port.cmp(&b.port)));
    for address in candidates {
        let key = (address.pid, address.port);
        if failed.contains(&key) {
            continue;
        }
        let chosen_env = address.env.clone();
        if let Some(linked) = knock(address, hello).await {
            write_party_pin(state, &chosen_env);
            return Some(linked);
        }
        failed.insert(key);
    }
    None
}

/// Reaches the live daemon hosting the shared party board for a `--party-only` MCP session,
/// never spawning a second duplicate daemon.
pub(super) async fn reach_party_control(state: &Path, hello: &Hello) -> Option<Linked> {
    reach_party(state, hello, &mut HashSet::new()).await
}

pub(super) async fn connect_party_as(state: &Path, env: &str, dir: &Path, task: Option<String>, party: PartyHello, delegate_bin: &Path) -> Option<(PartyRead, PartyWrite)> {
    let hello = Hello { env: env.to_string(), dir: dir.to_path_buf(), conversation: task, party: Some(party), ..Hello::default() };
    let mut failed = HashSet::new();
    if let Some(Linked { read, write }) = reach_party(state, &hello, &mut failed).await {
        return Some((read, write));
    }
    start_daemon_from(delegate_bin, state).ok()?;
    let deadline = tokio::time::Instant::now() + START_WITHIN;
    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if let Some(Linked { read, write }) = reach_party(state, &hello, &mut failed).await {
            return Some((read, write));
        }
    }
    None
}

/// This program's input, read on a thread of its own that nobody waits for. `tokio::io::stdin` reads
/// on a thread of the runtime, which the runtime waits for when it ends: a proxy whose daemon died
/// would stay until its planner says something, while the planner waits for the proxy's answer.
pub(super) fn planner_input() -> BufReader<tokio::io::DuplexStream> {
    const AT_ONCE: usize = 64 * 1024;
    let (mut into, input) = tokio::io::duplex(AT_ONCE);
    let runtime = tokio::runtime::Handle::current();
    std::thread::spawn(move || {
        let (mut stdin, mut some) = (std::io::stdin().lock(), vec![0; AT_ONCE]);
        loop {
            match std::io::Read::read(&mut stdin, &mut some) {
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Ok(0) | Err(_) => return,
                Ok(n) if runtime.block_on(into.write_all(&some[..n])).is_err() => return,
                Ok(_) => {}
            }
        }
    });
    BufReader::new(input)
}

/// Pipe `input` lines to the daemon and its lines to `output` until the planner closes
/// `input` and the daemon has answered what was in flight, or the daemon goes away.
pub(super) async fn pipe<R, W>(linked: Linked, input: R, mut output: W) -> Result<()>
where
    R: tokio::io::AsyncBufRead + Unpin + Send + 'static,
    W: tokio::io::AsyncWrite + Unpin,
{
    let Linked { mut read, mut write } = linked;
    let upstream = tokio::spawn(async move {
        let mut lines = input.lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if write.write_all(line.as_bytes()).await.is_err() || write.write_all(b"\n").await.is_err() || write.flush().await.is_err() {
                break;
            }
        }
        let _ = write.shutdown().await;
    });
    let mut line = String::new();
    loop {
        line.clear();
        match read.read_line(&mut line).await {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                output.write_all(line.as_bytes()).await?;
                output.flush().await?;
            }
        }
    }
    upstream.abort();
    Ok(())
}
