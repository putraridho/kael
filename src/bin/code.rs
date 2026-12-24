//! `kael`: a routed coding agent. Each turn runs one provider's coding CLI (Claude Code,
//! Codex, Gemini, DeepSeek through Claude Code, Grok) in your project with tools on. Jev says
//! what kind of task the turn is; the router picks the best model among the providers you can
//! really use, catches it up on what the others did, and fails over to the next one on a limit
//! or an error.
//!
//! The logic lives in `kael::tui::app::code`; this file only starts it. Every exit goes
//! through `run`'s return value, so the terminal guard always runs.
//!
//!   kael [dir]            interactive session
//!   kael -p "prompt"      one turn, only the answer on stdout
//!   kael doctor           check the setup

fn main() {
    if kael::session::interface::plan_mcp::serve_if_asked(std::env::args().skip(1)) {
        return;
    }
    kael::shared::infrastructure::platform::ensure_home();
    kael::shared::infrastructure::env_file::apply_kael_names();
    let startup = kael::tui::app::code::entry::prepare();
    if let Some(code) = startup.done_code() {
        std::process::exit(code);
    }
    let code = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
        .block_on(async move {
            let code = kael::tui::app::code::entry::run_prepared(startup).await;
            kael::backend::stops_ended().await;
            code
        });
    std::process::exit(code);
}
