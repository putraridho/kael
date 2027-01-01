//! The daemon that hosts workers past their planner, and the pipe a planner reaches it by.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use super::FakeApi;
use crate::application::delegator::TaskCounts;
use crate::interface::mcp::daemon::{self, may_exit, read_address, Address, Hello, Hosted, IdleRule, Make, Welcome, address_file, env_print_of, IDLE_EXIT, UNCOLLECTED_KEEP, VERSION};
use crate::interface::mcp::proxy;
use kael_shared::ProviderId;

type Made = Arc<Mutex<Vec<(Hello, Arc<FakeApi>)>>>;

fn maker() -> (Make, Made) {
    let made: Made = Arc::default();
    let seen = made.clone();
    let make: Make = Box::new(move |hello: &Hello| {
        let api = Arc::new(FakeApi::default());
        seen.lock().unwrap().push((hello.clone(), api.clone()));
        api as Arc<dyn Hosted>
    });
    (make, made)
}

#[test]
fn a_daemon_of_another_version_is_seen_by_the_lock_it_holds() {
    let state = kael_testkit::temp_folder::Dir::new();
    let hold = |version: &str| {
        let file = std::fs::File::create(state.path().join(format!("{}e1-{version}.lock", daemon::ADDRESS_PREFIX))).unwrap();
        file.try_lock().unwrap();
        file
    };
    let _ours = hold(VERSION);
    assert!(!daemon::older_daemon_runs(state.path()));
    let older = hold("0.0.1");
    assert!(daemon::older_daemon_runs(state.path()));
    drop(older);
    assert!(!daemon::older_daemon_runs(state.path()), "only its file is left");
}

fn never(_: usize, _: TaskCounts, _: Duration) -> bool {
    false
}

fn quiet_for_a_moment(connections: usize, counts: TaskCounts, quiet: Duration) -> bool {
    connections == 0 && counts.running == 0 && quiet >= Duration::from_millis(150)
}

fn rule(may_exit: fn(usize, TaskCounts, Duration) -> bool) -> IdleRule {
    IdleRule { look_every: Duration::from_millis(20), may_exit }
}

/// Start a daemon for `state` in this process; returns once its address file is written.
async fn start(state: &Path, idle: IdleRule) -> (tokio::task::JoinHandle<anyhow::Result<()>>, Made) {
    let (make, made) = maker();
    let at = state.to_path_buf();
    let handle = tokio::spawn(async move { daemon::run(&at, "", make, idle).await });
    for _ in 0..200 {
        if read_address(state, "").is_some() {
            return (handle, made);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the daemon never wrote its address");
}

fn hello(conversation: Option<&str>) -> Hello {
    Hello { dir: PathBuf::from("/repo"), planner: "claude:claude-opus-5-5".into(), conversation: conversation.map(String::from), ..Hello::default() }
}

fn rpc(id: u64, method: &str, params: Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

fn tool(id: u64, name: &str, args: Value) -> String {
    rpc(id, "tools/call", json!({ "name": name, "arguments": args }))
}

/// Pipe `lines` through a planner connection for `conversation`; the answers, by id.
async fn talk(state: &Path, conversation: Option<&str>, lines: &[String]) -> Vec<Value> {
    talk_as(state, &hello(conversation), lines).await
}

async fn talk_as(state: &Path, hello: &Hello, lines: &[String]) -> Vec<Value> {
    let linked = proxy::connect(state, hello, || Err(std::io::Error::other("no daemon to start"))).await.expect("the daemon answers");
    let (mut to_daemon, input) = tokio::io::duplex(1 << 16);
    let (output, from_daemon) = tokio::io::duplex(1 << 16);
    let piping = tokio::spawn(proxy::pipe(linked, BufReader::new(input), output));
    for l in lines {
        to_daemon.write_all(format!("{l}\n").as_bytes()).await.unwrap();
    }
    let mut answers: Vec<Value> = Vec::new();
    let mut read = BufReader::new(from_daemon).lines();
    while answers.len() < lines.len() {
        let line = tokio::time::timeout(Duration::from_secs(5), read.next_line()).await.expect("an answer in time").unwrap().expect("the pipe stays open");
        answers.push(serde_json::from_str(&line).unwrap());
    }
    drop(to_daemon);
    piping.await.unwrap().unwrap();
    answers.sort_by_key(|a| a["id"].as_u64());
    answers
}

#[test]
fn the_daemon_exits_only_when_nobody_is_connected_nothing_runs_and_it_has_been_quiet() {
    let none = TaskCounts::default();
    assert!(may_exit(0, none, IDLE_EXIT));
    assert!(!may_exit(0, none, IDLE_EXIT - Duration::from_secs(1)), "not quiet long enough");
    assert!(!may_exit(1, none, IDLE_EXIT * 10), "a planner is connected");
    assert!(!may_exit(0, TaskCounts { running: 1, uncollected: 0 }, UNCOLLECTED_KEEP * 2), "a worker runs");
    let waiting = TaskCounts { running: 0, uncollected: 2 };
    assert!(!may_exit(0, waiting, IDLE_EXIT), "finished work nobody collected keeps it up");
    assert!(may_exit(0, waiting, UNCOLLECTED_KEEP), "but not forever");
}

#[test]
fn every_provider_survives_the_hello() {
    for p in kael_shared::ALL_PROVIDERS {
        let h = Hello { avoid: vec![format!("{p}:some-model"), "nobody:x".into(), "no-colon".into()], ..Hello::default() };
        assert_eq!(h.avoided().into_iter().collect::<Vec<_>>(), vec![(p, "some-model".to_string())], "{p}");
    }
    assert!(Hello { avoid: vec!["claude:m".into()], ..Hello::default() }.avoided().contains(&(ProviderId::Claude, "m".into())));
}

#[tokio::test]
async fn a_planner_talks_to_the_delegator_through_the_daemon() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "talk");
    let (_daemon, made) = start(&state, rule(never)).await;
    let answers = talk(&state, Some("c1"), &[rpc(1, "initialize", json!({ "protocolVersion": "2025-06-18" })), rpc(2, "tools/list", json!({})), tool(3, "delegate", json!({ "brief": "add the retry" }))]).await;
    assert_eq!(answers.len(), 3, "{answers:?}");
    assert_eq!(answers[0]["result"]["serverInfo"]["name"], "kael-delegate");
    assert!(answers[1]["result"]["tools"].as_array().is_some_and(|t| !t.is_empty()));
    let made = made.lock().unwrap();
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].1.delegated.lock().unwrap()[0].brief, "add the retry");
    assert_eq!((made[0].0.dir.as_path(), made[0].0.planner.as_str()), (Path::new("/repo"), "claude:claude-opus-5-5"));
}

#[tokio::test]
async fn a_planner_that_comes_back_to_its_conversation_finds_the_same_delegator() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "back");
    let (_daemon, made) = start(&state, rule(never)).await;
    talk(&state, Some("c1"), &[tool(1, "delegate", json!({ "brief": "first" }))]).await;
    let later = talk(&state, Some("c1"), &[tool(1, "wait", json!({}))]).await;
    assert!(later[0]["result"]["content"][0]["text"].as_str().is_some_and(|t| t.contains("task t1")), "{later:?}");
    assert_eq!(made.lock().unwrap().len(), 1, "the planner that came back reached the same delegator");
    let first = made.lock().unwrap()[0].1.clone();
    assert_eq!((first.delegated.lock().unwrap().len(), first.waited.lock().unwrap().len()), (1, 1));

    talk(&state, Some("c2"), &[rpc(1, "ping", json!({}))]).await;
    assert_eq!(made.lock().unwrap().len(), 2, "another conversation has its own");
    talk(&state, None, &[rpc(1, "ping", json!({}))]).await;
    talk(&state, None, &[rpc(1, "ping", json!({}))]).await;
    assert_eq!(made.lock().unwrap().len(), 4, "a planner with no conversation shares with nobody");
}

#[tokio::test]
async fn the_next_planner_of_a_conversation_brings_its_own_planner_and_avoided_models() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "renew");
    let (_daemon, made) = start(&state, rule(never)).await;
    talk(&state, Some("c1"), &[rpc(1, "ping", json!({}))]).await;
    let next = Hello { planner: "codex:gpt-6".into(), avoid: vec!["codex:gpt-6".into()], ..hello(Some("c1")) };
    talk_as(&state, &next, &[rpc(1, "ping", json!({}))]).await;
    let mail_tools = Hello { planner: String::new(), avoid: vec![], worker: Some("w1".into()), ..hello(Some("c1")) };
    talk_as(&state, &mail_tools, &[rpc(1, "ping", json!({}))]).await;
    let made = made.lock().unwrap();
    assert_eq!(made.len(), 1);
    assert_eq!(*made[0].1.renewed.lock().unwrap(), vec!["codex:gpt-6".to_string()], "the first planner made it, the second renewed it, and a worker's messaging tools changed nothing");
}

#[tokio::test]
async fn a_connection_with_the_wrong_token_version_or_environment_is_turned_away() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "refuse");
    let (_daemon, made) = start(&state, rule(never)).await;
    let address = read_address(&state, "").unwrap();
    for (token, version, env, why) in [("guess", VERSION, "", "wrong token"), (address.token.as_str(), "0.0.1", "", "not 0.0.1"), (address.token.as_str(), VERSION, "other-keys", "other settings or keys")] {
        let stream = tokio::net::TcpStream::connect(("127.0.0.1", address.port)).await.unwrap();
        let (read, mut write) = stream.into_split();
        let line = serde_json::to_string(&Hello { token: token.into(), version: version.into(), env: env.into(), ..hello(Some("c1")) }).unwrap();
        write.write_all(format!("{line}\n").as_bytes()).await.unwrap();
        let mut answer = String::new();
        BufReader::new(read).read_line(&mut answer).await.unwrap();
        let welcome: Welcome = serde_json::from_str(answer.trim()).unwrap();
        assert!(!welcome.ok && welcome.error.as_deref().is_some_and(|e| e.contains(why)), "{welcome:?}");
    }
    assert!(made.lock().unwrap().is_empty(), "nothing was built for a refused connection");
}

#[tokio::test]
async fn no_daemon_or_another_builds_daemon_means_starting_one() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "start");
    let old = Address { pid: 1, port: 9, token: "t".into(), version: "0.0.1".into(), env: String::new() };
    std::fs::write(state.join(address_file("")), serde_json::to_string(&old).unwrap()).unwrap();
    let started: Arc<Mutex<Option<Made>>> = Arc::default();
    let (slot, at) = (started.clone(), state.clone());
    let linked = proxy::connect(&state, &hello(Some("c1")), move || {
        let (make, made) = maker();
        *slot.lock().unwrap() = Some(made);
        tokio::spawn(async move { daemon::run(&at, "", make, rule(never)).await });
        Ok(())
    })
    .await;
    assert!(linked.is_some(), "the daemon it started answered");
    assert!(started.lock().unwrap().is_some(), "an older build's daemon is not used");
    assert_eq!(read_address(&state, "").unwrap().version, VERSION);

    let nowhere = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "nowhere");
    assert!(proxy::connect(&nowhere, &hello(None), || Err(std::io::Error::other("cannot start"))).await.is_none(), "then the planner serves itself");
}

#[tokio::test]
async fn a_terminal_with_other_keys_gets_a_daemon_of_its_own() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "keys");
    let (_first, first_made) = start(&state, rule(never)).await;
    let other = Hello { env: "other-keys".into(), ..hello(Some("c1")) };
    let started: Arc<Mutex<Option<Made>>> = Arc::default();
    let (slot, at) = (started.clone(), state.clone());
    let linked = proxy::connect(&state, &other, move || {
        let (make, made) = maker();
        *slot.lock().unwrap() = Some(made);
        tokio::spawn(async move { daemon::run(&at, "other-keys", make, rule(never)).await });
        Ok(())
    })
    .await;
    assert!(linked.is_some(), "the second daemon answered");
    assert!(started.lock().unwrap().is_some(), "the first daemon was not used");
    assert!(read_address(&state, "").is_some() && read_address(&state, "other-keys").is_some(), "both stay listed");
    assert!(first_made.lock().unwrap().is_empty());
}

#[test]
fn the_environment_print_follows_keys_and_settings_only() {
    let vars = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
    let base = env_print_of(vars(&[("ANTHROPIC_API_KEY", "k1"), ("JEV_PERMISSION_MODE", "auto"), ("PATH", "/bin")]));
    assert_eq!(base.len(), 16);
    assert_eq!(base, env_print_of(vars(&[("PATH", "/usr/bin:/bin"), ("JEV_PERMISSION_MODE", "auto"), ("ANTHROPIC_API_KEY", "k1"), ("TERM", "xterm"), ("JEV_DELEGATE_DAEMON", "on")])), "order, PATH, TERM and the daemon switch do not matter");
    for changed in [vars(&[("ANTHROPIC_API_KEY", "k2"), ("JEV_PERMISSION_MODE", "auto")]), vars(&[("ANTHROPIC_API_KEY", "k1")]), vars(&[("ANTHROPIC_API_KEY", "k1"), ("JEV_PERMISSION_MODE", "auto"), ("OPENAI_BASE_URL", "http://proxy")]), vars(&[("ANTHROPIC_API_KEY", "k1"), ("JEV_PERMISSION_MODE", "auto"), ("CODEX_HOME", "/w")]), vars(&[("ANTHROPIC_API_KEY", "k1"), ("JEV_PERMISSION_MODE", "auto"), ("CLAUDE_BIN", "/fake/claude")])] {
        assert_ne!(base, env_print_of(changed.clone()), "{changed:?}");
    }
    for (name, value) in [("CLAUDE_CODE_USE_BEDROCK", "1"), ("CLAUDE_CODE_OAUTH_TOKEN", "t"), ("KAEL_CLAUDE_ELSEWHERE", "1")] {
        let whose = vars(&[("ANTHROPIC_API_KEY", "k1"), ("JEV_PERMISSION_MODE", "auto"), (name, value)]);
        assert_ne!(base, env_print_of(whose), "{name} says whose Claude a worker is");
    }
    assert!(!base.contains("k1"));
}

#[tokio::test]
async fn the_daemon_stays_while_a_worker_runs_and_leaves_once_all_is_quiet() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "idle");
    let (daemon, made) = start(&state, rule(quiet_for_a_moment)).await;
    talk(&state, Some("c1"), &[tool(1, "delegate", json!({ "brief": "long one" }))]).await;
    let api = made.lock().unwrap()[0].1.clone();
    *api.counts.lock().unwrap() = TaskCounts { running: 1, uncollected: 0 };
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!daemon.is_finished(), "a worker still runs after its planner left");
    assert!(read_address(&state, "").is_some());
    *api.counts.lock().unwrap() = TaskCounts::default();
    tokio::time::timeout(Duration::from_secs(3), daemon).await.expect("it exits once quiet").unwrap().unwrap();
    assert!(!state.join(address_file("")).exists(), "and takes its address down");
}

#[tokio::test]
async fn a_planner_still_connected_keeps_the_daemon() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "held");
    let (daemon, _made) = start(&state, rule(quiet_for_a_moment)).await;
    let linked = proxy::connect(&state, &hello(Some("c1")), || Err(std::io::Error::other("no"))).await.unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!daemon.is_finished(), "an open connection holds it");
    drop(linked);
    tokio::time::timeout(Duration::from_secs(3), daemon).await.expect("it exits once the planner is gone").unwrap().unwrap();
}

#[tokio::test]
async fn a_second_daemon_for_the_same_build_and_keys_steps_aside() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "lock");
    let (first, _made) = start(&state, rule(never)).await;
    let listed = read_address(&state, "").unwrap();
    let (make, made) = maker();
    tokio::time::timeout(Duration::from_secs(2), daemon::run(&state, "", make, rule(never))).await.expect("the second returns at once").unwrap();
    assert_eq!(read_address(&state, "").unwrap(), listed, "the first stays listed");
    assert!(made.lock().unwrap().is_empty() && !first.is_finished());
}

#[tokio::test]
async fn a_daemon_whose_address_was_taken_over_leaves_once_its_work_is_done() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "superseded");
    let (daemon, made) = start(&state, rule(never)).await;
    talk(&state, Some("c1"), &[tool(1, "delegate", json!({ "brief": "long one" }))]).await;
    let api = made.lock().unwrap()[0].1.clone();
    *api.counts.lock().unwrap() = TaskCounts { running: 1, uncollected: 0 };
    let newer = Address { pid: 1, port: 9, token: "t".into(), version: VERSION.into(), env: String::new() };
    std::fs::write(state.join(address_file("")), serde_json::to_string(&newer).unwrap()).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!daemon.is_finished(), "its worker still runs");
    *api.counts.lock().unwrap() = TaskCounts { running: 0, uncollected: 1 };
    tokio::time::timeout(Duration::from_secs(3), daemon).await.expect("it leaves once nothing runs").unwrap().unwrap();
    assert_eq!(read_address(&state, "").unwrap(), newer, "and leaves the newer address alone");
}

#[tokio::test]
async fn a_deleted_address_file_is_written_again() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "relist");
    let (daemon, _made) = start(&state, rule(never)).await;
    let listed = read_address(&state, "").unwrap();
    std::fs::remove_file(state.join(address_file(""))).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(read_address(&state, ""), Some(listed), "listed again");
    assert!(!daemon.is_finished());
}

#[tokio::test]
async fn a_wait_cut_short_by_its_planner_leaving_is_dropped_but_other_calls_finish() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "drop-wait");
    let (_daemon, made) = start(&state, rule(never)).await;
    talk(&state, Some("c1"), &[rpc(1, "ping", json!({}))]).await;
    let linked = proxy::connect(&state, &hello(Some("c1")), || Err(std::io::Error::other("no"))).await.unwrap();
    let (mut to_daemon, input) = tokio::io::duplex(1 << 16);
    let (output, from_daemon) = tokio::io::duplex(1 << 16);
    let piping = tokio::spawn(proxy::pipe(linked, BufReader::new(input), output));
    to_daemon.write_all(format!("{}\n{}\n", tool(1, "wait", json!({ "task_ids": ["slow"] })), tool(2, "merge", json!({ "id": "t1" }))).as_bytes()).await.unwrap();
    let api = made.lock().unwrap()[0].1.clone();
    for _ in 0..100 {
        if !api.waited.lock().unwrap().is_empty() && !api.merged.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    drop(to_daemon);
    tokio::time::timeout(Duration::from_secs(3), piping).await.expect("the slow wait does not hold the planner's exit").unwrap().unwrap();
    let mut read = BufReader::new(from_daemon).lines();
    let mut ids = Vec::new();
    while let Ok(Some(line)) = read.next_line().await {
        ids.push(serde_json::from_str::<Value>(&line).unwrap()["id"].as_u64());
    }
    assert_eq!(ids, vec![Some(2)], "the merge answered, the wait did not");
}

#[tokio::test]
async fn a_conversation_whose_settings_changed_still_collects_its_work_but_starts_none() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "holder");
    let (_daemon, made) = start(&state, rule(never)).await;
    talk(&state, Some("c1"), &[tool(1, "delegate", json!({ "brief": "first" }))]).await;
    let other = Hello { env: "other-keys".into(), ..hello(Some("c1")) };
    let nothing_to_start = || Err(std::io::Error::other("no daemon to start"));
    assert!(proxy::connect(&state, &other, nothing_to_start).await.is_none(), "nothing says that this daemon holds its work");

    let holds = |running| crate::domain::open_tasks::OpenTasks { running, ended: 1, planner: String::new(), noted_ms: 1, server: crate::domain::worker::Owner { pid: std::process::id(), start: None }, grill: Default::default(), asked: Vec::new(), cut_off: false };
    let store = crate::infrastructure::worker_file::Store { dir: state.join("workers") };
    crate::application::ports::Records::note_tasks(&store, "c1", &holds(0));
    crate::application::ports::Records::note_tasks(&store, "c2", &holds(0));
    made.lock().unwrap()[0].1.counts.lock().unwrap().uncollected = 1;
    let answers = talk_as(&state, &other, &[tool(1, "wait", json!({})), tool(2, "delegate", json!({ "brief": "more" }))]).await;
    assert!(answers[0]["result"]["content"][0]["text"].as_str().is_some_and(|t| t.contains("t1")), "{answers:?}");
    assert!(answers[1]["result"]["isError"] == true && answers[1].to_string().contains("no new worker can start"), "{answers:?}");
    assert_eq!(made.lock().unwrap()[0].1.delegated.lock().unwrap().len(), 1);

    let stranger = Hello { conversation: Some("c2".into()), ..other };
    assert!(proxy::connect(&state, &stranger, nothing_to_start).await.is_none(), "a conversation it holds nothing of is turned away");

    made.lock().unwrap()[0].1.counts.lock().unwrap().uncollected = 0;
    made.lock().unwrap()[0].1 = Arc::default();
    assert!(proxy::reach_holder(&state, &Hello { conversation: Some("c1".into()), ..stranger }, true).await.is_none(), "with every task collected it lets go, and their own server takes over");
    talk(&state, Some("c1"), &[tool(1, "wait", json!({}))]).await;
    assert_eq!(made.lock().unwrap().len(), 2, "it kept nothing of the conversation");
}

/// Echoes what it was handed.
#[derive(Default)]
struct EchoDoor {
    tag: String,
    busy: std::sync::atomic::AtomicUsize,
    waiting: std::sync::atomic::AtomicUsize,
    started: std::sync::atomic::AtomicUsize,
    alive: std::sync::atomic::AtomicBool,
    closed: Arc<Mutex<Vec<&'static str>>>,
    close_delay: Option<Duration>,
    watcher_closed: Arc<std::sync::atomic::AtomicBool>,
    close_gate: Option<Arc<tokio::sync::Notify>>,
}

impl daemon::PartyDoor for EchoDoor {
    fn serve(&self, dir: PathBuf, task: Option<String>, hello: daemon::PartyHello, _read: daemon::PartyRead, mut write: daemon::PartyWrite) -> crate::application::ports::BoxFut<'static, ()> {
        let tag = self.tag.clone();
        Box::pin(async move {
            let line = if tag.is_empty() {
                json!({ "dir": dir, "task": task, "after": hello.after, "mode": hello.mode })
            } else {
                json!({ "tag": tag, "dir": dir, "task": task, "after": hello.after, "mode": hello.mode })
            }
            .to_string()
                + "\n";
            let _ = write.write_all(line.as_bytes()).await;
        })
    }

    fn busy(&self) -> usize {
        self.busy.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn at_work(&self) -> usize {
        self.busy().saturating_sub(self.waiting())
    }

    fn control(&self, conversation: &str, _dir: &Path) -> Option<Arc<dyn crate::application::ports::PartyControl>> {
        (conversation == "party-asks").then(|| Arc::new(super::FakeParty::default()) as _)
    }

    fn waiting(&self) -> usize {
        self.waiting.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn start(&self) {
        self.started.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }

    fn keeps_alive(&self) -> bool {
        self.alive.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn close_watchers(&self, why: &'static str) -> crate::application::ports::BoxFut<'static, ()> {
        let closed = self.closed.clone();
        let delay = self.close_delay;
        let watcher_closed = self.watcher_closed.clone();
        let gate = self.close_gate.clone();
        Box::pin(async move {
            closed.lock().unwrap().push(why);
            if let Some(d) = delay {
                tokio::time::sleep(d).await;
            }
            if let Some(g) = gate {
                g.notified().await;
            }
            watcher_closed.store(true, std::sync::atomic::Ordering::SeqCst);
        })
    }
}

#[tokio::test]
async fn a_door_is_started_once_and_its_schedules_hold_off_the_idle_exit() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "party-alive");
    let door = Arc::new(EchoDoor::default());
    door.alive.store(true, std::sync::atomic::Ordering::SeqCst);
    let (daemon, _made) = start_with_door(&state, rule(quiet_for_a_moment), Some(door.clone())).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!daemon.is_finished(), "schedules keep the daemon up with nobody connected and nothing running");
    assert_eq!(door.started.load(std::sync::atomic::Ordering::SeqCst), 1);
    door.alive.store(false, std::sync::atomic::Ordering::SeqCst);
    tokio::time::timeout(Duration::from_secs(3), daemon).await.expect("it rests once no schedule is left").unwrap().unwrap();
}

async fn start_with_door_as(state: &Path, env: &str, idle: IdleRule, door: Option<Arc<dyn daemon::PartyDoor>>) -> (tokio::task::JoinHandle<anyhow::Result<()>>, Made) {
    let (make, made) = maker();
    let at = state.to_path_buf();
    let env_owned = env.to_string();
    let handle = tokio::spawn(async move { daemon::run_with_party(&at, &env_owned, make, idle, door).await });
    for _ in 0..200 {
        if read_address(state, env).is_some() {
            return (handle, made);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the daemon never wrote its address");
}

async fn start_with_door(state: &Path, idle: IdleRule, door: Option<Arc<dyn daemon::PartyDoor>>) -> (tokio::task::JoinHandle<anyhow::Result<()>>, Made) {
    start_with_door_as(state, "", idle, door).await
}

async fn party_first_line(state: &Path, task: Option<&str>) -> Option<Value> {
    let party = daemon::PartyHello { after: 7, mode: "auto".into(), ..Default::default() };
    let never_start = std::path::Path::new("/nonexistent/delegate_mcp");
    let (mut read, _write) = proxy::connect_party_as(state, "", Path::new("/repo"), task.map(String::from), party, never_start).await?;
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(3), read.read_line(&mut line)).await.ok()?.ok()?;
    serde_json::from_str(line.trim()).ok()
}

#[tokio::test]
async fn a_party_terminal_reaches_the_party_door_with_its_project_task_and_hello() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "party-door");
    let (_daemon, made) = start_with_door(&state, rule(never), Some(Arc::new(EchoDoor::default()))).await;
    let first = party_first_line(&state, Some("t1")).await.expect("the door answered");
    assert_eq!(first, json!({ "dir": "/repo", "task": "t1", "after": 7, "mode": "auto" }));
    assert!(made.lock().unwrap().is_empty(), "no delegator is built for a party terminal");
    let answers = talk(&state, Some("c1"), &[rpc(1, "ping", json!({}))]).await;
    assert_eq!(answers.len(), 1, "a planner still reaches its delegator");
    assert_eq!(made.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_daemon_without_a_party_door_turns_party_terminals_away() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "party-none");
    let (_daemon, _made) = start(&state, rule(never)).await;
    assert!(party_first_line(&state, None).await.is_none(), "refused: nothing to serve it");
}

#[tokio::test]
async fn a_party_door_with_work_keeps_the_daemon_and_lets_it_go_once_quiet() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "party-busy");
    let door = Arc::new(EchoDoor::default());
    door.busy.store(1, std::sync::atomic::Ordering::SeqCst);
    let (daemon, _made) = start_with_door(&state, rule(quiet_for_a_moment), Some(door.clone())).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!daemon.is_finished(), "a party task that works holds the daemon with nobody connected");
    door.busy.store(0, std::sync::atomic::Ordering::SeqCst);
    tokio::time::timeout(Duration::from_secs(3), daemon).await.expect("it exits once the party is quiet").unwrap().unwrap();
}

#[tokio::test]
async fn a_party_terminal_with_different_env_is_admitted_while_a_planner_is_refused() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "party-admit-env");
    let (_daemon, _made) = start_with_door(&state, rule(never), Some(Arc::new(EchoDoor::default()))).await;
    let address = read_address(&state, "").unwrap();

    for (token, version, party, ok, why) in [
        (address.token.as_str(), VERSION, None, false, Some("other settings or keys")),
        ("guess", VERSION, Some(daemon::PartyHello::default()), false, Some("wrong token")),
        (address.token.as_str(), "0.0.1", Some(daemon::PartyHello::default()), false, Some("not 0.0.1")),
        (address.token.as_str(), VERSION, Some(daemon::PartyHello { after: 3, mode: "auto".into(), ..Default::default() }), true, None),
    ] {
        let stream = tokio::net::TcpStream::connect(("127.0.0.1", address.port)).await.unwrap();
        let (read, mut write) = stream.into_split();
        let line = serde_json::to_string(&Hello { token: token.into(), version: version.into(), env: "other".into(), party, ..hello(Some("t1")) }).unwrap();
        write.write_all(format!("{line}\n").as_bytes()).await.unwrap();
        let mut answer = String::new();
        BufReader::new(read).read_line(&mut answer).await.unwrap();
        let welcome: Welcome = serde_json::from_str(answer.trim()).unwrap();
        assert_eq!(welcome.ok, ok, "{welcome:?}");
        if let Some(expected) = why {
            assert!(welcome.error.as_deref().is_some_and(|e| e.contains(expected)), "{welcome:?}");
        }
    }
}

#[tokio::test]
async fn party_terminals_with_different_envs_reach_the_same_daemon() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "party-shared");
    let (_daemon, _made) = start_with_door(&state, rule(never), Some(Arc::new(EchoDoor::default()))).await;
    let stale = Address { pid: 1, port: 9, token: "t".into(), version: "0.0.1".into(), env: "old".into() };
    std::fs::write(state.join(address_file("old")), serde_json::to_string(&stale).unwrap()).unwrap();
    let dead_same_ver = Address { pid: 2, port: 1, token: "dead".into(), version: VERSION.into(), env: "dead-same".into() };
    std::fs::write(state.join(address_file("dead-same")), serde_json::to_string(&dead_same_ver).unwrap()).unwrap();

    let never_start = Path::new("/nonexistent/delegate_mcp");
    for (env, task, after) in [("env-one", "t1", 1), ("env-two", "t2", 2)] {
        let party = daemon::PartyHello { after, mode: "auto".into(), ..Default::default() };
        let (mut read, _write) = proxy::connect_party_as(&state, env, Path::new("/repo"), Some(task.into()), party, never_start).await.expect("reaches the shared daemon");
        let mut line = String::new();
        tokio::time::timeout(Duration::from_secs(3), read.read_line(&mut line)).await.unwrap().unwrap();
        let got: Value = serde_json::from_str(line.trim()).unwrap();
        assert_eq!(got, json!({ "dir": "/repo", "task": task, "after": after, "mode": "auto" }));
    }
}

#[tokio::test]
async fn two_existing_daemons_route_all_party_terminals_to_one_shared_board() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "party-no-split");
    let door_a = Arc::new(EchoDoor { tag: "daemon-a".into(), ..Default::default() });
    let door_b = Arc::new(EchoDoor { tag: "daemon-b".into(), ..Default::default() });
    let (_da, _ma) = start_with_door_as(&state, "env-a", rule(never), Some(door_a)).await;
    let (_db, _mb) = start_with_door_as(&state, "env-b", rule(never), Some(door_b)).await;

    let never_start = Path::new("/nonexistent/delegate_mcp");
    let mut tags = Vec::new();
    for env in ["env-b", "env-a", "env-c"] {
        let party = daemon::PartyHello { after: 0, mode: "auto".into(), ..Default::default() };
        let (mut read, _write) = proxy::connect_party_as(&state, env, Path::new("/repo"), Some("t1".into()), party, never_start).await.expect("connects");
        let mut line = String::new();
        tokio::time::timeout(Duration::from_secs(3), read.read_line(&mut line)).await.unwrap().unwrap();
        let got: Value = serde_json::from_str(line.trim()).unwrap();
        tags.push(got["tag"].as_str().unwrap().to_string());
    }
    assert_eq!(tags, ["daemon-a", "daemon-a", "daemon-a"], "no split-brain even when terminal env matches daemon-b");
}

#[tokio::test]
async fn active_party_daemon_stays_pinned_when_another_env_daemon_starts_later() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "party-pin");
    let door_z = Arc::new(EchoDoor { tag: "daemon-z".into(), ..Default::default() });
    let (_dz, _mz) = start_with_door_as(&state, "env-z", rule(never), Some(door_z)).await;

    let never_start = Path::new("/nonexistent/delegate_mcp");
    let connect_tag = |env: &str| {
        let state = state.clone();
        let env = env.to_string();
        async move {
            let party = daemon::PartyHello { after: 0, mode: "auto".into(), ..Default::default() };
            let (mut read, _write) = proxy::connect_party_as(&state, &env, Path::new("/repo"), Some("t1".into()), party, never_start).await.expect("connects");
            let mut line = String::new();
            tokio::time::timeout(Duration::from_secs(3), read.read_line(&mut line)).await.unwrap().unwrap();
            serde_json::from_str::<Value>(line.trim()).unwrap()["tag"].as_str().unwrap().to_string()
        }
    };
    assert_eq!(connect_tag("env-one").await, "daemon-z");

    let door_a = Arc::new(EchoDoor { tag: "daemon-a".into(), ..Default::default() });
    let (_da, _ma) = start_with_door_as(&state, "env-a", rule(never), Some(door_a)).await;
    assert_eq!(connect_tag("env-a").await, "daemon-z", "later daemon with smaller env does not hijack active party board");
}

#[tokio::test]
async fn a_waiting_party_door_stays_alive_past_idle_and_refreshes_window_on_new_wait() {
    fn short_wait(connections: usize, counts: TaskCounts, quiet: Duration) -> bool {
        connections == 0 && counts.running == 0 && quiet >= if counts.uncollected == 0 { Duration::from_millis(120) } else { Duration::from_millis(500) }
    }

    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "party-waiting");
    let door = Arc::new(EchoDoor::default());
    door.waiting.store(1, std::sync::atomic::Ordering::SeqCst);
    let (daemon, _made) = start_with_door(&state, rule(short_wait), Some(door.clone())).await;

    tokio::time::sleep(Duration::from_millis(260)).await;
    assert!(!daemon.is_finished(), "waiting task stays alive past idle window");

    door.waiting.store(2, std::sync::atomic::Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(320)).await;
    assert!(!daemon.is_finished(), "new waiting task refreshed the waiting window");

    door.waiting.store(0, std::sync::atomic::Ordering::SeqCst);
    tokio::time::timeout(Duration::from_secs(3), daemon).await.expect("exits once waiting clears").unwrap().unwrap();
}

#[tokio::test]
async fn a_silent_stale_port_is_skipped_and_does_not_block_reaching_a_live_party_daemon() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "party-silent-stale");
    let silent = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let silent_port = silent.local_addr().unwrap().port();
    let _hold = tokio::spawn(async move {
        let mut sockets = Vec::new();
        while let Ok((s, _)) = silent.accept().await {
            sockets.push(s);
        }
    });
    let stale = Address { pid: 999_999, port: silent_port, token: "stale".into(), version: VERSION.into(), env: "000-stale".into() };
    std::fs::write(state.join(address_file("000-stale")), serde_json::to_string(&stale).unwrap()).unwrap();

    let door = Arc::new(EchoDoor { tag: "real".into(), ..Default::default() });
    let (_d, _m) = start_with_door_as(&state, "zzz-real", rule(never), Some(door)).await;

    let never_start = Path::new("/nonexistent/delegate_mcp");
    let party = daemon::PartyHello { after: 0, mode: "auto".into(), ..Default::default() };
    let (mut read, _write) = proxy::connect_party_as(&state, "any", Path::new("/repo"), Some("t1".into()), party, never_start).await.expect("reaches real daemon past silent stale port");
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(3), read.read_line(&mut line)).await.unwrap().unwrap();
    assert_eq!(serde_json::from_str::<Value>(line.trim()).unwrap()["tag"], "real");
}

#[tokio::test]
async fn idle_exit_closes_party_watchers_before_returning() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "close-idle");
    let door = Arc::new(EchoDoor { close_delay: Some(Duration::from_millis(80)), ..Default::default() });
    let (daemon, _made) = start_with_door(&state, rule(quiet_for_a_moment), Some(door.clone())).await;
    tokio::time::timeout(Duration::from_secs(3), daemon).await.expect("exits after closing watchers").unwrap().unwrap();
    assert_eq!(*door.closed.lock().unwrap(), vec!["idle"]);
    assert!(door.watcher_closed.load(std::sync::atomic::Ordering::SeqCst), "close_watchers finished before run_with_party returned");
}

#[tokio::test]
async fn a_superseded_daemon_leaves_though_a_turn_waits_for_an_answer_but_not_while_one_works() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "superseded-waiting");
    let door = Arc::new(EchoDoor { busy: 2.into(), waiting: 1.into(), ..Default::default() });
    let (daemon, _made) = start_with_door(&state, rule(never), Some(door.clone())).await;
    let _its_tools = proxy::reach_party_control(&state, &Hello { wants_party: true, ..hello(Some("party-asks")) }).await.expect("the turn that waits keeps this open");
    let newer = Address { pid: 1, port: 9, token: "t".into(), version: VERSION.into(), env: String::new() };
    std::fs::write(state.join(address_file("")), serde_json::to_string(&newer).unwrap()).unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!daemon.is_finished(), "one of the two still works");
    door.busy.store(1, std::sync::atomic::Ordering::SeqCst);
    tokio::time::timeout(Duration::from_secs(3), daemon).await.expect("nobody can reach the question here").unwrap().unwrap();
}

#[tokio::test]
async fn superseded_exit_closes_party_watchers_with_superseded_reason() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "close-superseded");
    let door = Arc::new(EchoDoor { close_delay: Some(Duration::from_millis(60)), ..Default::default() });
    let (daemon, _made) = start_with_door(&state, rule(never), Some(door.clone())).await;
    let newer = Address { pid: 1, port: 9, token: "t".into(), version: VERSION.into(), env: String::new() };
    std::fs::write(state.join(address_file("")), serde_json::to_string(&newer).unwrap()).unwrap();
    tokio::time::timeout(Duration::from_secs(3), daemon).await.expect("exits once superseded").unwrap().unwrap();
    assert_eq!(*door.closed.lock().unwrap(), vec!["superseded"]);
    assert!(door.watcher_closed.load(std::sync::atomic::Ordering::SeqCst), "close_watchers finished before run_with_party returned");
}

#[tokio::test]
async fn hung_close_watchers_times_out_and_lets_daemon_exit() {
    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "close-hung");
    let gate = Arc::new(tokio::sync::Notify::new());
    let door = Arc::new(EchoDoor { close_gate: Some(gate), ..Default::default() });
    let (daemon, _made) = start_with_door(&state, rule(quiet_for_a_moment), Some(door.clone())).await;
    let started = std::time::Instant::now();
    tokio::time::timeout(Duration::from_secs(4), daemon).await.expect("daemon exit is bounded despite hung close_watchers").unwrap().unwrap();
    assert!(started.elapsed() >= Duration::from_secs(1), "waited up to the 1s close timeout");
    assert_eq!(*door.closed.lock().unwrap(), vec!["idle"]);
    assert!(!door.watcher_closed.load(std::sync::atomic::Ordering::SeqCst));
}

#[tokio::test]
async fn wants_party_planner_and_party_read_only_reach_owning_daemon_across_env_changes() {
    struct OwnedDoor {
        owned: String,
    }
    impl daemon::PartyDoor for OwnedDoor {
        fn serve(&self, _dir: PathBuf, _task: Option<String>, _hello: daemon::PartyHello, _read: daemon::PartyRead, _write: daemon::PartyWrite) -> crate::application::ports::BoxFut<'static, ()> {
            Box::pin(async {})
        }
        fn busy(&self) -> usize {
            0
        }
        fn control(&self, conversation: &str, _dir: &Path) -> Option<Arc<dyn crate::application::ports::PartyControl>> {
            (conversation == self.owned).then(|| Arc::new(super::FakeParty::default()) as Arc<dyn crate::application::ports::PartyControl>)
        }
    }

    let state = kael_testkit::scratch_dir::unique_scratch_dir("daemon", "party-wants");
    let (_non_party, _m0) = start_with_door_as(&state, "aaa-non-party-env", rule(never), None).await;
    let door = Arc::new(OwnedDoor { owned: "party-live".into() });
    let (_d, _m) = start_with_door_as(&state, "daemon-env", rule(never), Some(door)).await;

    let planner_matching_non_party_env = Hello { env: "aaa-non-party-env".into(), wants_party: true, ..hello(Some("party-live")) };
    let linked = proxy::reach_party_control(&state, &planner_matching_non_party_env).await.expect("owned party planner skips non-party daemon with matching env and reaches party daemon");
    let (mut to_d, input) = tokio::io::duplex(1 << 16);
    let (output, from_d) = tokio::io::duplex(1 << 16);
    let pipe = tokio::spawn(proxy::pipe(linked, BufReader::new(input), output));
    to_d.write_all(format!("{}\n", rpc(1, "tools/list", json!({}))).as_bytes()).await.unwrap();
    drop(to_d);
    pipe.await.unwrap().unwrap();
    let mut lines = BufReader::new(from_d).lines();
    let first: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
    let names: Vec<&str> = first["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"delegate") && names.contains(&"party_start"), "planner gets both delegate and party tools: {names:?}");

    let planner_foreign = Hello { env: "stripped-codex-env".into(), wants_party: true, ..hello(Some("not-owned")) };
    assert!(proxy::reach_party_control(&state, &planner_foreign).await.is_none(), "non-owned conversation with different env must be refused");

    let worker_party = Hello { env: "daemon-env".into(), wants_party: true, worker: Some("w1".into()), ..hello(Some("party-live")) };
    assert!(proxy::reach_party_control(&state, &worker_party).await.is_none(), "worker cannot combine with wants_party");

    let ro = Hello { env: "other-env".into(), party_read_only: true, ..hello(Some("party-live")) };
    let linked_ro = proxy::reach_party_control(&state, &ro).await.expect("party_read_only admitted for owned chat");
    let (mut to_ro, in_ro) = tokio::io::duplex(1 << 16);
    let (out_ro, from_ro) = tokio::io::duplex(1 << 16);
    let pipe_ro = tokio::spawn(proxy::pipe(linked_ro, BufReader::new(in_ro), out_ro));
    to_ro.write_all(format!("{}\n", rpc(2, "tools/list", json!({}))).as_bytes()).await.unwrap();
    drop(to_ro);
    pipe_ro.await.unwrap().unwrap();
    let mut lines_ro = BufReader::new(from_ro).lines();
    let first_ro: Value = serde_json::from_str(&lines_ro.next_line().await.unwrap().unwrap()).unwrap();
    let ro_names: Vec<&str> = first_ro["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(ro_names, ["party_list", "party_read", "party_wait"]);
}
