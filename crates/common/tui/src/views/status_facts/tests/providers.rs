use super::*;
use kael_providers::application::provider_registry::BlockReason;
use crate::render::ProviderStatus;
use super::super::providers::{avail_rows, complete_ctx, holds, status_facts};

#[test]
fn rows_carry_the_probe_and_what_happened_since() {
    let mut rt = runtime();
    rt.cool_down(Codex, Some("1760003600"), NOW);
    rt.blocked.insert(Grok, BlockReason::Auth);
    rt.blocked.insert(Claude, BlockReason::UnusableHere);
    let rows = avail_rows(&rt, NOW);
    assert_eq!(rows.iter().map(|r| r.provider.as_str()).collect::<Vec<_>>(), ["claude", "deepseek", "codex", "antigravity", "grok"]);
    assert_eq!(rows[1].status, ProviderStatus::NoKey);
    assert_eq!(rows[2].status, ProviderStatus::Ready);
    assert!(rows[2].cooldown.as_deref().is_some_and(|c| c.contains('h') || c.contains('m')), "{:?}", rows[2].cooldown);
    assert_eq!(rows[3].status, ProviderStatus::NotInstalled);
    assert_eq!(rows[4].status, ProviderStatus::NotLoggedIn);
    assert!(rows[4].detail.contains("/providers refresh"));
    assert_eq!(rows[0].status, ProviderStatus::Unknown, "blocked for this directory");
    assert!(rows[0].detail.contains("/new"));
}

#[test]
fn opencode_go_rows_name_claude_and_what_to_do_about_the_key() {
    use kael_providers::domain::availability::{Availability, State};
    use kael_shared::ProviderId::OpenCodeGo;
    let go = Availability { provider: OpenCodeGo, state: State::Ready, plan: Some("go".into()), models: None, detail: String::new(), verified: false };
    let mut rt = kael_providers::application::provider_registry::Runtime::for_tests(vec![go]);
    assert_eq!(avail_rows(&rt, NOW)[0].via.as_deref(), Some("claude"));
    rt.blocked.insert(OpenCodeGo, BlockReason::Auth);
    let refused = &avail_rows(&rt, NOW)[0];
    assert_eq!(refused.status, ProviderStatus::NotLoggedIn);
    assert!(refused.detail.starts_with("correct `OPENCODE_API_KEY`"), "{}", refused.detail);
    rt.blocked.insert(OpenCodeGo, BlockReason::UnusableHere);
    let old = &avail_rows(&rt, NOW)[0];
    assert!(old.detail.contains("claude update") && old.detail.contains("/new"), "{}", old.detail);
}

#[test]
fn holds_name_only_what_keeps_a_provider_back_now() {
    assert!(holds(&runtime(), NOW).is_empty(), "{:?}", holds(&runtime(), NOW));
    let mut rt = runtime();
    rt.cool_down(Codex, Some("1760003600"), NOW);
    rt.blocked.insert(Grok, BlockReason::Auth);
    let held = holds(&rt, NOW);
    assert_eq!(held.len(), 2, "{held:?}");
    assert!(held[0].starts_with("codex cooling down for "), "{held:?}");
    assert!(held[1].starts_with("grok blocked: its login failed"), "{held:?}");
}

#[test]
fn completion_knows_the_usable_providers_models_and_changed_files() {
    let e = engine(runtime());
    let ctx = complete_ctx(&e, NOW);
    assert_eq!(ctx.ready_providers, ["claude", "codex"]);
    assert!(ctx.models.iter().all(|m| m.starts_with("claude:") || m.starts_with("codex:")), "{:?}", ctx.models);
    assert!(ctx.models.contains(&"codex:gpt-6.1-sol".to_string()));
    assert!(ctx.changed_files.is_empty());
}

#[test]
fn status_lists_ready_providers_and_cooldowns() {
    let mut rt = runtime();
    rt.cool_down(Codex, Some("1760003600"), NOW);
    let e = engine(rt);
    let f = status_facts(&e, None, Some("/home/me"), NOW);
    assert_eq!(f.project, "~/proj");
    assert!(f.routing_on && !f.orchestrate);
    assert_eq!(f.pin, "auto");
    assert_eq!(f.ready.iter().map(|r| r.provider.as_str()).collect::<Vec<_>>(), ["claude"], "codex is cooling down");
    assert_eq!(f.cooldowns.len(), 1);
    assert_eq!(f.cooldowns[0].0, "codex");
    assert_eq!(f.turns, 0);
}

#[test]
fn completion_offers_each_server_once_and_in_quotes_when_it_needs_them() {
    use kael_backend::infrastructure::mcp_list::{Listed, Place};
    let server = |name: &str, place| Listed { name: name.into(), place, held: Vec::new() };
    let servers = [server("db", Place::Everywhere), server("db", Place::Project), server("my notes", Place::Project), server("kael", Place::Kael)];
    assert_eq!(super::super::providers::mcp_names(&servers, &|listed| listed.place != Place::Kael), ["db", "\"my notes\""]);
}
