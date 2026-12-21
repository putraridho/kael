//! delegate_mcp: the MCP server that gives an orchestration PLANNER its `list_models`,
//! `delegate`, `wait`, `show_diff`, `merge`, `discard` and `undo` tools. A planner CLI (Claude
//! Code, Codex) starts it as a stdio child: newline-delimited JSON-RPC 2.0, one message per line.
//!
//! Kael picks every worker's provider and model, whichever planner calls it: `delegate`
//! refuses `provider` and `model`, and takes only an optional `effort` (see
//! `kael::orchestration::application::delegator::Delegator`). docs/delegate-server.md
//! is the reference.
//!
//!   delegate_mcp [--dir <project dir>] [--planner <provider:model>] [--avoid <provider:model>,...] [--conversation <key>]
//!
//! Provider probing and Jev are set up lazily on the first `delegate` call, so the
//! handshake is instant. Stdout is the protocol channel: this binary prints nothing else
//! there. The protocol lives in `src/orchestration/interface/mcp/`.

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    kael::shared::infrastructure::platform::ensure_home();
    kael::shared::infrastructure::env_file::apply_kael_names();
    kael::orchestration::interface::mcp::compose::run(Box::new(|state, dir| {
        let guards = kael::turn::application::guards::Guards::load(&kael::shared::infrastructure::system_host::SystemHost, std::sync::Arc::new(kael::turn::infrastructure::privacy_audit::FilePrivacyAudit), Some(state), dir);
        let mut guards = guards;
        guards.set_fundings(kael::providers::infrastructure::funding_probe::detect(&kael::providers::infrastructure::funding_probe::SystemAccountFacts));
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        let guards = guards.with_ledger(kael::turn::application::usage_account::UsageAccount::worker(
            std::sync::Arc::new(kael::turn::infrastructure::usage_ledger_file::FileUsageLedger),
            std::sync::Arc::new(kael::orchestration::infrastructure::process_liveness::ProcLiveness),
            state.join(kael::turn::application::ports::USAGE_LEDGER_FILE),
            dir,
            now,
        ));
        std::sync::Arc::new(kael::turn::infrastructure::worker_policy::GuardedWorkers::new(guards))
    }))
    .await
}
