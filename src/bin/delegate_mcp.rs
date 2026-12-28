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

fn main() -> anyhow::Result<()> {
    kael::shared::infrastructure::platform::ensure_home();
    kael::shared::infrastructure::env_file::apply_kael_names();
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(async {
            let party: std::sync::Arc<dyn kael::orchestration::interface::mcp::daemon::PartyDoor> = std::sync::Arc::new(kael::turn::infrastructure::party_host::PartyHost::real());
            let served = kael::orchestration::interface::mcp::compose::run_with_party(
                Box::new(|state, dir| {
                    let mut guards = kael::turn::application::guards::Guards::load(&kael::shared::infrastructure::system_host::SystemHost, std::sync::Arc::new(kael::turn::infrastructure::privacy_audit::FilePrivacyAudit), Some(state), dir);
                    guards.set_fundings(kael::providers::infrastructure::funding_probe::detect(&kael::providers::infrastructure::funding_probe::SystemAccountFacts));
                    std::sync::Arc::new(kael::turn::infrastructure::worker_policy::GuardedWorkers::new(guards).following(state, dir, kael::turn::infrastructure::local_only::why))
                }),
                Box::new(|state, conversation| std::sync::Arc::new(kael::turn::infrastructure::plan_steps::PlanSteps::new(state, conversation))),
                Some(party),
            )
            .await;
            kael::backend::end_all();
            kael::backend::stops_ended().await;
            served
        })
}
