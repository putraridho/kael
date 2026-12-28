//! The engine under test, with fake CLIs and a recording UI; the tests follow their subjects.

mod approval;
mod blocked;
mod cancel;
mod cache_facts;
mod changes;
mod settings;
mod failover;
mod handoff;
mod orchestration;
mod naming;
mod opencode_go;
mod opencode_go_security;
mod own_chat_files;
mod own_chats;
mod party;
mod persistence;
mod plan_list;
mod quality;
mod reporting;
mod routing;
mod route_note;
mod turn_log;
mod bench_turn;
mod team;
mod trial;
mod unattended;
mod uncensored;

/// What the user asked, without the notes a prompt ends with: every one in auto mode, and every
/// non-Claude one.
fn asked(prompt: &str) -> &str {
    let prompt = prompt.strip_suffix(format!("\n\n(kael: {})", kael_approval::domain::auto_skip::NOTE).as_str()).unwrap_or(prompt);
    prompt.strip_suffix(kael_shared::domain::background::with_note("").as_str()).unwrap_or(prompt)
}

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use kael_catalog::domain::model_table::{MODEL_MID, MODEL_STRONG};
use kael_backend::{
    self as backend, Decision, ErrorKind, Event, McpAttachment, PermissionRequest, ProviderId,
    TurnRequest, Usage,
};
use kael_session::domain::turn_status::TurnStatus;
use kael_catalog::domain::model_table as catalog;
use kael_catalog::domain::model_table::find;
use kael_changes::domain::undo_report::UndoError;
use kael_session::domain::saved_session::ResumeError;
use kael_approval::domain::mode::Mode;
use kael_orchestration::domain::orchestration_gate::{GateSettings, Setup};
use kael_approval::domain::always_plan::{Offer, Settled};
use kael_providers::application::provider_registry::Runtime;
use kael_judgment::application::judge::Router;
use kael_judgment::domain::want::{CodeWant, ProviderWant};
use kael_routing::domain::decide::{Pin, Signals};
use serde_json::{json, Value};
use crate::application::cancel::Cancel;
use crate::application::judged::Judged;
use crate::application::ports::{Answer, Ui};
use crate::application::turn_report::TurnReport;
use crate::domain::failover::{Failover, NoRouteInfo};
use crate::domain::route_facts::RouteFacts;
use crate::infrastructure::git_status::git_status_short;
use kael_backend::{idle_timeout, BackendFactory};
use super::attempt::with_steered;
use super::Engine;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::process::Command;

use kael_providers::domain::availability::{Availability, State};
use kael_backend::testing::{Attached, ScriptedCli, SessionId};
use kael_backend::Backend;
use kael_backend::classify_common;
use kael_catalog::domain::model_table::{default_chain, pick, Allowances, TaskType, Usable};
use kael_judgment::domain::security::Security;
use kael_judgment::infrastructure::typesafe_http::TypeSafe;
use ProviderId::{Claude, Codex, DeepSeek, Gemini, Grok};

const NOW: u64 = 1_760_000_000_000;
const OK: &str = "printf 'TOOL:Edit a.rs\\nFIN:the answer\\n'";
const QUOTA: &str = "printf 'FAIL:usage limit reached|1794853451\\n'";
const NOT_ENTITLED: &str = "printf 'FAIL:model not available on your plan\\n'";
const AUTH: &str = "printf 'FAIL:401 Unauthorized\\n'";
const EMPTY: &str = "printf 'FIN:\\n'";
const OTHER: &str = "printf 'FAIL:segmentation fault\\n'";
const NETWORK: &str = "printf 'FAIL:error sending request: connection refused\\n'";
const DENIED: &str = "printf 'FAIL:HTTP 403 Forbidden\\n'";
const STALL: &str = "sleep 5";
const UNUSABLE_HERE: &str = "printf 'FAIL:Not inside a trusted directory and --skip-git-repo-check was not specified.\\n'";
const FAILS_AFTER_TALKING: &str =
    "printf 'TOOL:Read a.rs\\nTEXT:let me try this approach\\nFAIL:usage limit reached|1794853451\\n'";
const TALKS_THEN_ANSWERS: &str = "printf 'TEXT:first\\nTOOL:Edit b.rs\\nTEXT:second\\nFIN:final\\n'";
const ANSWER_ALREADY_SAID: &str = "printf 'TEXT:thinking\\nTEXT:done\\nFIN:done\\n'";

/// A "CLI" that is a shell script, with a grammar of canned lines (see backend tests).
/// `clock` is the rig's clock, and `attempt_ms` how long (ms) an attempt takes before it
/// reports a failure. Like the real CLIs, claude, deepseek (through claude) and codex can
/// take an MCP server; gemini and grok cannot.
fn fake_cli(
    provider: ProviderId,
    script: &'static str,
    started: &Arc<Mutex<Vec<Started>>>,
    attached: &Attached,
    clock: &Arc<AtomicU64>,
    attempt_ms: &Arc<AtomicU64>,
    usage: Usage ) -> ScriptedCli {
    let (started, clock, attempt_ms) = (started.clone(), clock.clone(), attempt_ms.clone());
    let cli = ScriptedCli::new(provider, script);
    let cli = if script.contains("ECHO:") { cli.steering() } else { cli };
    cli.session_id(SessionId::PerProvider)
        .usage(usage)
        .recording_mcp(attached.clone())
        .on_start(move |req| {
            started.lock().unwrap().push(Started {
                provider,
                model: req.model.clone(),
                prompt: req.prompt.clone(),
                session: req.session_id.clone(),
                extra_dirs: req.extra_dirs.clone(),
                mode: req.mode,
            });
        })
        .on_fail(move || {
            clock.fetch_add(attempt_ms.load(Ordering::SeqCst), Ordering::SeqCst);
        })
}

#[derive(Debug, Clone)]
struct Started {
    provider: ProviderId,
    model: String,
    prompt: String,
    session: Option<String>,
    extra_dirs: Vec<PathBuf>,
    mode: Mode,
}

#[derive(Default)]
struct Recorder {
    routes: Vec<String>,
    texts: Vec<String>,
    notes: Vec<String>,
    /// Everything in the order the Ui saw it: "route:", "tool:", "text:", "note:".
    seen: Vec<String>,
    /// Cancel this as soon as a tool call is shown, which is deterministic where a timer is not.
    cancel_on_tool: Option<Cancel>,
    /// Cancel as soon as a note is shown: the failover note, which falls between two attempts.
    cancel_on_note: Option<Cancel>,
    /// Send these settings the first time a tool call is shown, as a command typed then does.
    set_on_tool: Option<(tokio::sync::watch::Sender<super::Settings>, super::Settings)>,
    /// Kept so the running turn's channel stays open.
    sender: Option<tokio::sync::watch::Sender<super::Settings>>,
    /// A message typed into the first attempt, for a script that says `ECHO:` when it took it.
    typed: Option<&'static str>,
    typing: Option<tokio::sync::mpsc::UnboundedSender<String>>,
}

impl Ui for Recorder {
    fn steering(&mut self) -> Option<tokio::sync::mpsc::UnboundedReceiver<String>> {
        let (to, messages) = tokio::sync::mpsc::unbounded_channel();
        to.send(self.typed.take()?.to_string()).unwrap();
        self.typing = Some(to);
        Some(messages)
    }
    fn route(&mut self, line: &str) {
        self.routes.push(line.into());
        self.seen.push("route:".into());
    }
    fn event(&mut self, e: &Event) {
        match e {
            Event::Text(t) => {
                self.texts.push(t.clone());
                self.seen.push(format!("text:{t}"));
            }
            Event::Tool(t) => {
                self.seen.push(format!("tool:{t}"));
                if let Some(c) = &self.cancel_on_tool {
                    c.cancel();
                }
                if let Some((to, settings)) = self.set_on_tool.take() {
                    to.send_replace(settings);
                    self.sender = Some(to);
                }
            }
            Event::Hint(h) => self.seen.push(format!("hint:{h}")),
            _ => {}
        }
    }
    fn note(&mut self, line: &str) {
        self.notes.push(line.into());
        self.seen.push("note:".into());
        if let Some(c) = &self.cancel_on_note {
            c.cancel();
        }
    }
}

struct Rig {
    engine: Engine,
    scripts: Arc<Mutex<HashMap<ProviderId, &'static str>>>,
    started: Arc<Mutex<Vec<Started>>>,
    attached: Arc<Mutex<Vec<(ProviderId, McpAttachment)>>>,
    factory_calls: Arc<Mutex<Vec<ProviderId>>>,
    clock: Arc<AtomicU64>,
    /// How long (ms on `clock`) a fake attempt runs before it reports a failure.
    attempt_ms: Arc<AtomicU64>,
    /// The effort each attempt was started with, when it was given one.
    efforts: Arc<Mutex<Vec<backend::Effort>>>,
    /// Each time a fake CLI was told to go on in a copy; Gemini's can't make one.
    copies: Arc<Mutex<Vec<ProviderId>>>,
    /// What each fake attempt reports as its usage (read when the attempt starts).
    usage: Arc<Mutex<Usage>>,
    ui: Recorder,
}

fn availability(provider: ProviderId, state: State) -> Availability {
    Availability { provider, state, plan: None, models: None, detail: String::new(), verified: true }
}

fn rig_with(states: &[(ProviderId, State)], script: &'static str) -> Rig {
    rig_in(std::env::temp_dir(), states, script)
}

/// A rig whose engine works in `dir`. Change tracking is off unless a test turns it on.
fn rig_in(dir: PathBuf, states: &[(ProviderId, State)], script: &'static str) -> Rig {
    rig_serving(dir, states.iter().map(|(p, s)| availability(*p, *s)).collect(), script)
}

/// A rig whose providers offer exactly what `avail` says.
fn rig_serving(dir: PathBuf, avail: Vec<Availability>, script: &'static str) -> Rig {
    let router = Router::new(TypeSafe::with_url("k", "http://127.0.0.1:1"), 1.0);
    let scripts: Arc<Mutex<HashMap<ProviderId, &'static str>>> = Arc::new(Mutex::new(
        kael_shared::ALL_PROVIDERS.into_iter().map(|p| (p, script)).collect(),
    ));
    let started = Arc::new(Mutex::new(Vec::new()));
    let attached = Arc::new(Mutex::new(Vec::new()));
    let factory_calls = Arc::new(Mutex::new(Vec::new()));
    let clock = Arc::new(AtomicU64::new(NOW));
    let attempt_ms = Arc::new(AtomicU64::new(0));
    let usage = Arc::new(
        Mutex::new(Usage { output_tokens: 7, context_tokens: Some(1000), ..Usage::default() })
    );
    let efforts = Arc::new(Mutex::new(Vec::new()));
    let ef = efforts.clone();
    let copies = Arc::new(Mutex::new(Vec::new()));
    let cp = copies.clone();
    let (s, st, fc, ck, at, fk, am, us) = (
        scripts.clone(),
        started.clone(),
        factory_calls.clone(),
        clock.clone(),
        attached.clone(),
        clock.clone(),
        attempt_ms.clone(),
        usage.clone(),
    );
    let engine = Engine::new(Runtime::for_tests(avail), router, dir, crate::infrastructure::engine_adapters::real())
        .with_track_changes(false)
        .with_working_tree(std::sync::Arc::new(kael_changes::infrastructure::git_tree::GitWorkingTree))
        .with_persistence(None)
        .with_backend_factory(Box::new(move |p| {
            fc.lock().unwrap().push(p);
            let script = s.lock().unwrap()[&p];
            let cli = fake_cli(p, script, &st, &at, &fk, &am, *us.lock().unwrap()).recording_effort(ef.clone());
            Box::new(if p == Gemini { cli } else { cli.copying(cp.clone()) })
        }))
        .with_git_status(Box::new(|_| " M src/a.rs\n".to_string()))
        .with_clock(Box::new(move || ck.load(Ordering::SeqCst)))
        .with_idle_timeout(Duration::from_millis(if cfg!(windows) { 2500 } else { 300 }))
        .with_turn_log(None);
    let mut engine = engine;
    engine.mcp_discovery = Arc::new(Box::new(|_, _| Vec::new()));
    Rig { engine, scripts, started, attached, factory_calls, clock, attempt_ms, efforts, copies,
        usage, ui: Recorder::default() }
}

fn states_for(ready: &[ProviderId]) -> Vec<(ProviderId, State)> {
    let all = [Claude, DeepSeek, Codex, Gemini, Grok];
    all.iter().map(|p| (*p, if ready.contains(p) { State::Ready } else { State::NotLoggedIn })).collect()
}

fn rig(ready: &[ProviderId]) -> Rig {
    rig_with(&states_for(ready), OK)
}

impl Rig {
    fn script(&self, p: ProviderId, s: &'static str) {
        self.scripts.lock().unwrap().insert(p, s);
    }

    async fn turn(&mut self, prompt: &str, w: ProviderWant) -> TurnReport {
        self.engine.run_judged(prompt, Judged::Providers(Some(w)), &mut self.ui).await
    }

    fn started(&self) -> Vec<Started> {
        self.started.lock().unwrap().clone()
    }
}

fn want(task: TaskType) -> ProviderWant {
    ProviderWant {
        task,
        task_confidence: 0.9,
        very_hard_p: 0.0,
        security_p: 0.0,
        edit_p: 0.3,
        continues_p: 0.9,
        correction_p: None,
        uncensored_p: 0.0,
        orchestration: kael_judgment::domain::orchestration::Orchestration::default(),
        security_keywords: Security::None,
        signals: json!({ "task": task.as_str() }).into(),
    }
}

/// A confident new task, which is what lets routing change provider.
fn new_task(task: TaskType) -> ProviderWant {
    ProviderWant { continues_p: 0.1, ..want(task) }
}

const LONG: &str = "please look at the whole module and change how errors are reported to callers";

/// The provider the catalog puts first for `task` when only `ready` are usable.
fn first_choice(task: TaskType, ready: &[ProviderId]) -> ProviderId {
    let usable = Usable::all_of(ready.iter().copied());
    pick(&default_chain(task, false), task, &usable, &Allowances::default(), 0).expect("usable").spec.provider
}

use kael_testkit::git_repo::git;

struct Repo(PathBuf);

impl Repo {
    fn new(name: &str, git_init: bool) -> Self {
        let dir = std::env::temp_dir().join(format!("jev-turn-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = kael_shared::infrastructure::project_folders::real(&dir);
        std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::write(dir.join("b.txt"), "bee\n").unwrap();
        std::fs::write(dir.join(".gitignore"), "*.log\n").unwrap();
        if git_init {
            git(&dir, &["init", "-q"]);
            git(&dir, &["add", "-A"]);
            git(&dir, &["commit", "-q", "-m", "init"]);
        }
        Self(dir)
    }
    fn read(&self, f: &str) -> String {
        std::fs::read_to_string(self.0.join(f)).unwrap()
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Talks, then hangs: a turn that only a cancel can end quickly.
const HANGS: &str = "printf 'TOOL:Read a.rs\\nTEXT:half an answer\\n'; sleep 30";
