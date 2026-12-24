//! Interactive router REPL. Each line: Jev routes it, the chosen Claude model
//! answers with the FULL transcript (so memory survives switches), and the turn
//! is appended. Set CHEAP_THRESHOLD to the value the `tune` sweep suggests.
//!
//!   kael-chat   (installed by scripts/install.sh; Claude runs via Claude Code)

use std::io::{self, Write};

use anyhow::Result;
use kael::chat::infrastructure::claude_print_cli::{Anthropic, MODEL_CHEAP, MODEL_MID, MODEL_STRONG};
use kael::judgment::application::judge::Router;
use kael::chat::domain::transcript::Transcript;
use kael::judgment::infrastructure::typesafe_http::TypeSafe;
use kael::turn::infrastructure::local_only;

const HELP: &str = "kael-chat: Q&A chat with per-turn model routing (Haiku for simple, Sonnet by default, Opus for hard or security questions)

USAGE:
  kael-chat

IN SESSION:
  /new          clear the conversation
  /quit         exit (or Ctrl-D)

ENVIRONMENT:
  Jev key            TYPESAFE_API_KEY or JEV_API_KEY, else ~/.kael.env
  CHEAP_THRESHOLD    Jev simple confidence for Haiku (default 0.50)
  STRONG_THRESHOLD   Jev reasoning confidence for Opus (default 0.85)
  CLAUDE_BIN         path to the claude binary (default: claude on PATH)

Runs through Claude Code (claude -p) on your Claude subscription. No file or tool
access: for work in a project, use Kael.";

const SYSTEM: &str =
    "You are a concise engineering assistant. Keep continuity across the conversation.";

fn main() -> Result<()> {
    kael::shared::infrastructure::platform::ensure_home();
    kael::shared::infrastructure::env_file::apply_kael_names();
    if let Some(flag) = std::env::args().nth(1) {
        match flag.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            "-V" | "--version" => {
                println!("kael-chat {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            other => anyhow::bail!("unknown argument {other} (try --help)"),
        }
    }
    tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(run())
}

async fn run() -> Result<()> {
    let threshold: f64 = std::env::var("CHEAP_THRESHOLD")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.50); // calibrated: `tune` + 1000-prompt run

    let strong: f64 = std::env::var("STRONG_THRESHOLD")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.85);

    let claude = Anthropic::from_env()?;
    let router = Router::new(TypeSafe::from_env()?, threshold).with_jev_timeout_from(&kael::shared::infrastructure::system_host::SystemHost).with_strong_threshold(strong);
    let mut tx = Transcript::new(SYSTEM);
    let mut prev_model: Option<&'static str> = None;

    println!(
        "kael-chat {} — haiku / sonnet / opus (cheap≥{} strong≥{}) · /new · /quit\n",
        env!("CARGO_PKG_VERSION"), threshold, strong
    );
    let _ = (MODEL_CHEAP, MODEL_STRONG);
    let project = std::env::current_dir().unwrap_or_default();
    if let Some(why) = local_only::why(&project) {
        eprintln!("  [local-only] nothing you write here will be sent: {why}\n");
    }
    let stdin = io::stdin();
    loop {
        print!("> ");
        io::stdout().flush()?;
        let mut line = String::new();
        if stdin.read_line(&mut line)? == 0 {
            break; // EOF
        }
        let prompt = line.trim();
        match prompt {
            "" => continue,
            "/quit" | "/exit" => break,
            "/new" => {
                tx = Transcript::new(SYSTEM);
                prev_model = None;
                println!("  conversation cleared\n");
                continue;
            }
            _ => {}
        }

        if let Some(why) = local_only::why(&project) {
            eprintln!("  [local-only] nothing was sent: {why}\n");
            continue;
        }
        let (model, label) = match router.route_turn(prompt, &tx.recent_context(6), prev_model).await {
            Ok(d) => (d.model, format!("{} ({}, conf {:.2}) — {}", d.model, d.kind, d.confidence, d.reason)),
            Err(e) => (MODEL_MID, format!("{MODEL_MID} — jev unavailable ({e:#}), using the fallback")),
        };
        eprintln!("  [route] {label}");

        tx.push_user(prompt);
        let (reply, usage) = match claude.complete(model, Some(&tx.system), &tx.messages, 1024).await {
            Ok(r) => r,
            Err(e) => {
                tx.messages.pop();
                eprintln!("  [error] {e:#}\n  (conversation kept; send the message again to retry)\n");
                continue;
            }
        };
        prev_model = Some(model);
        tx.push_assistant(&reply);

        println!("{}\n", reply.trim());
        eprintln!(
            "  [usage] in {} out {} cached {}\n",
            usage.input_tokens, usage.output_tokens, usage.cache_read_input_tokens
        );
    }
    Ok(())
}
