//! Owns `kael doctor` and `kael -p`. Must not run a session.

use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};
use crate::cli_args as cli;
use crate::cli_args::{Args, PromptSource};
use crate::console::terminal_ui::Console;
use kael_shared::infrastructure::jsonl_log as log;
use crate::repl::session::turn_race::SigInt;
use crate::repl::session::Repl;
use crate::views::status_facts as views;
use super::setup::{engine_for, jev_client, router_for, start_runtime, stay_here_when_unsure, PastOutcomes, ProbeMode};


/// `kael doctor`: the report on stdout; exit 1 when something is a Problem.
pub(super) async fn doctor(dir: &Path, console: &Console) -> i32 {
    let (mut runtime, _) = start_runtime(console, ProbeMode::Live, true).await;
    runtime.attach_project(dir);
    let handshake = runtime.handshake(false).await;
    let mut inputs = kael_doctor::infrastructure::gather_inputs::gather(&runtime, dir).await;
    inputs.handshake = handshake;
    let report = kael_doctor::domain::diagnose::diagnose(&inputs);
    console.out(&views::doctor::doctor_text(&report, console.out_style(), console.width()));
    i32::from(views::doctor::has_problem(&report))
}


/// `kael -p`: one turn. The answer alone on stdout; exit 0 answered, 1 failed, 130 stopped.
pub(super) async fn print_mode(args: &Args, source: &PromptSource, dir: &Path, slip: Option<&str>, console: Console, state_dir: Option<PathBuf>) -> i32 {
    let past = PastOutcomes::start();
    let prompt = match source {
        PromptSource::Text(t) => t.clone(),
        PromptSource::Stdin => {
            let mut text = String::new();
            if let Err(e) = std::io::stdin().read_to_string(&mut text) {
                eprintln!("kael: cannot read the prompt from stdin: {e}");
                return 2;
            }
            text
        }
    };
    if prompt.trim().is_empty() {
        eprintln!("kael: no prompt given (nothing on stdin)\n{}", cli::USAGE);
        return 2;
    }
    if let Some(notice) = views::startup::saved_caps_notice(state_dir.as_deref(), std::io::stderr().is_terminal()) {
        console.err(&crate::render::notice(crate::render::Notice::NeedsYou, &notice, console.err_style()));
    }
    let router = router_for(jev_client());
    let (runtime, _) = start_runtime(&console, ProbeMode::Cached, true).await;
    let persist = if args.resume { state_dir.clone() } else { None };
    let engine = engine_for(args, runtime, router, dir.to_path_buf(), &console, None, past).with_persistence_and_settings(persist, state_dir.as_deref());
    let mut repl = Repl::new(engine, console.clone(), std::env::var("HOME").ok(), false);
    repl.enforce_team_limit();
    stay_here_when_unsure(&mut repl.engine.guards, slip, &console);
    let servers = repl.project_servers_news("run kael in this folder, then /mcp approve");
    let at = "run kael in this folder, then ";
    for notice in servers.into_iter().chain(repl.engine.folder_news(at)).chain(repl.engine.settings_news(at)) {
        console.err(&crate::render::notice(crate::render::Notice::NeedsYou, &notice, console.err_style()));
    }
    if args.resume {
        resume_quietly(&mut repl, &console);
    }
    let mut sigint = match SigInt::install() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("kael: cannot listen for Ctrl-C: {e}");
            return 1;
        }
    };
    match &args.repeat {
        Some(repeat) => repl.repeat_shot(&prompt, args.format, repeat, &mut sigint, &mut crate::repl::headless::sleeper()).await,
        None => repl.one_shot_as(&prompt, args.format, &mut sigint).await,
    }
}

/// `-c`: load the saved session and say so on stderr; nothing to continue is not an error.
pub(super) fn resume_quietly(repl: &mut Repl, console: &Console) {
    let style = console.err_style();
    match repl.engine.resume() {
        Ok(info) => console.err(&format!("  {}", views::startup::resumed_line(&info, log::now_ms(), style))),
        Err(e) => console.err(&format!("  {}", style.dim(&format!("starting fresh: {e}")))),
    }
}
