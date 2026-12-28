//! Collects the [`Inputs`] snapshot for the doctor from the running session and the machine.

use std::path::Path;

use crate::domain::diagnose::Inputs;
use super::machine_facts::{claude_effort_settings, env_file_facts, in_git_repo, jev_status, state_dir_writable};
use kael_providers::application::provider_registry::{BlockReason, Runtime};
use kael_providers::infrastructure::cooldown_file;
use kael_shared::domain::duration_text::format_left;
use kael_shared::ProviderId;
use kael_shared::ALL_PROVIDERS;

/// Collect the facts. Thin IO: every probe is bounded and a failure becomes a fact.
pub async fn gather(runtime: &Runtime, dir: &Path) -> Inputs {
    let (jev_key_present, jev_reachable, jev_model) = jev_status().await;
    Inputs {
        avail: runtime.avail.clone(),
        jev_key_present,
        jev_reachable,
        jev_model,
        in_git_repo: in_git_repo(dir).await,
        state_dir_writable: Some(state_dir_writable()),
        env_file: env_file_facts(),
        cooldown_lines: cooldown_lines(runtime),
        blocked: blocked(runtime),
        allow_credits: runtime.allow.credits,
        retired: kael_shared::domain::retired_settings::still_set(|name| kael_shared::infrastructure::env_file::lookup(name).is_some()),
        fundings: runtime.fundings.clone(),
        readiness: runtime.readiness_views(now_ms()),
        handshake: Vec::new(),
        claude_effort: claude_effort_settings(dir),
    }
}

/// In-memory cooldowns plus whatever other processes saved.
fn cooldown_lines(runtime: &Runtime) -> Vec<String> {
    let now = now_ms();
    let saved = runtime.cooldown_path.as_deref().map(cooldown_file::load).unwrap_or_default();
    let all = runtime.cooldowns.union(&saved);
    ALL_PROVIDERS.iter().filter_map(|p| Some(format!("{p} cooling for {}", format_left(all.active(*p, now)?)))).collect()
}

fn blocked(runtime: &Runtime) -> Vec<(ProviderId, String)> {
    ALL_PROVIDERS
        .iter()
        .filter_map(|p| {
            let why = runtime.blocked.get(p).map(|reason| block_reason_text(*p, *reason)).or_else(|| {
                runtime.avail.iter().any(|a| a.provider == *p && a.state == kael_providers::domain::availability::State::Ready)
                    .then(|| runtime.exclusion(*p, now_ms())).flatten()
            })?;
            Some((*p, why))
        })
        .collect()
}

fn block_reason_text(provider: ProviderId, reason: BlockReason) -> String {
    match reason {
        BlockReason::Auth if provider == ProviderId::OpenCodeGo => format!("{}. Then /providers refresh", kael_providers::domain::login_hints::login_again(provider)),
        BlockReason::Auth => "its login failed; log in again, then /providers refresh".to_string(),
        BlockReason::UnusableHere => match provider {
            ProviderId::OpenCodeGo => kael_providers::domain::login_hints::unusable_here_hint(provider).to_string(),
            ProviderId::Codex => "needs a git repository here; /new or another folder clears it".to_string(),
            ProviderId::Gemini => "needs a trusted workspace here; /new or another folder clears it".to_string(),
            _ => "refuses to run in this directory; /new or another folder clears it".to_string(),
        },
        BlockReason::Unsupported => match provider {
            ProviderId::Gemini => "Google retired the Gemini CLI login; install Antigravity (agy) and log in there".to_string(),
            _ => "its service no longer accepts this CLI; update or replace it".to_string(),
        },
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}


#[cfg(test)]
mod tests {
    use super::*;
    use ProviderId::{Claude, Codex, Gemini};

    #[test]
    fn block_reasons_are_worded_per_provider() {
        assert!(block_reason_text(Codex, BlockReason::UnusableHere).contains("git repository"));
        assert!(block_reason_text(Gemini, BlockReason::UnusableHere).contains("trusted workspace"));
        assert!(block_reason_text(Claude, BlockReason::Auth).contains("/providers refresh"));
    }
}
