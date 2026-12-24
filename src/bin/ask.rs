//! One-shot headless turn through any backend, for evals and scripts.
//!
//!   echo "prompt" | ask <provider> <model> <dir>
//!
//! Prints exactly one JSON line (see `turnlog::ask_json`) and exits 0 even when
//! the model failed or local-only mode kept the prompt here (the JSON says so); a non-zero exit means a usage error.
//! `ASK_IDLE_SECS` (default 600) cuts off a CLI that goes quiet. Pass a snapshot
//! directory as `<dir>`: the turn is meant to be read-only.

use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use tokio::io::AsyncReadExt;

use kael::backend::{self, ProviderId, TurnRequest};
use kael::backend::infrastructure::outcome_wire as turnlog;
use kael::turn::infrastructure::local_only;

const DEFAULT_IDLE_SECS: u64 = 600;

fn idle_from_env() -> Duration {
    let secs = std::env::var("ASK_IDLE_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(DEFAULT_IDLE_SECS);
    Duration::from_secs(secs)
}

fn usage_error(msg: &str) -> ExitCode {
    eprintln!("ask: {msg}\nusage: echo PROMPT | ask <provider> <model> <dir>");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    kael::shared::infrastructure::platform::ensure_home();
    kael::shared::infrastructure::env_file::apply_kael_names();
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
        .block_on(async_main())
}

async fn async_main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [provider, model, dir] = args.as_slice() else { return usage_error("expected 3 arguments") };
    let id: ProviderId = match provider.parse() {
        Ok(id) => id,
        Err(e) => return usage_error(&e),
    };
    if !Path::new(dir).is_dir() {
        return usage_error(&format!("`{dir}` is not a directory"));
    }
    let mut prompt = String::new();
    if tokio::io::stdin().read_to_string(&mut prompt).await.is_err() || prompt.trim().is_empty() {
        return usage_error("the prompt on stdin is empty or not UTF-8");
    }
    let full_dir = std::path::absolute(dir).unwrap_or_else(|_| dir.into());
    let req = TurnRequest { dir: full_dir.clone(), model: model.clone(), prompt, images: vec![], session_id: None, mode: Default::default(), trust_project_settings: kael::approval::application::extension_hooks::trust::project_settings_trusted(&full_dir), extra_dirs: vec![] };
    let started = Instant::now();
    let result = match local_only::why(&full_dir) {
        Some(why) => Err(backend::TurnError::new(backend::ErrorKind::Other, format!("nothing was sent: {why}"))),
        None => backend::run_turn(&*kael::providers::infrastructure::backend_factory::backend_for(id), &req, idle_from_env(), &mut |_| {}).await,
    };
    let wall_ms = started.elapsed().as_millis() as u64;
    println!("{}", turnlog::ask_json(id.as_str(), model, &result, wall_ms));
    ExitCode::SUCCESS
}
