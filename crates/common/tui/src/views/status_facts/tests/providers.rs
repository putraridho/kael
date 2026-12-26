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
    assert!(refused.detail.contains("OpenCode refused the key (correct `OPENCODE_API_KEY`"), "{}", refused.detail);
}

#[test]
fn a_go_that_is_held_is_not_shown_as_ready_and_says_why() {
    use kael_providers::domain::availability::{Availability, State};
    use kael_shared::ProviderId::OpenCodeGo;
    let go = Availability { provider: OpenCodeGo, state: State::Ready, plan: Some("go".into()), models: None, detail: String::new(), verified: false };
    let runtime = || kael_providers::application::provider_registry::Runtime::for_tests(vec![go.clone()]);
    assert!(avail_rows(&runtime(), NOW)[0].usable());
    for (kind, message, status, says) in [
        (kael_backend::ErrorKind::Denied, "API Error: 403 This model is not available in your region.", ProviderStatus::Unknown, "refused each of its models"),
        (kael_backend::ErrorKind::PlanExcluded, "403 OpenCode Go subscription required.", ProviderStatus::NoPlan, "Use a key from the OpenCode workspace that has the Go plan"),
    ] {
        let mut rt = runtime();
        for model in kael_catalog::domain::model_table::models().iter().filter(|m| m.provider == OpenCodeGo) {
            rt.react(OpenCodeGo, model.id, &kael_backend::TurnError::new(kind.clone(), message), &mut Default::default(), NOW);
        }
        let row = &avail_rows(&rt, NOW)[0];
        assert_eq!((row.status, row.usable()), (status, false));
        assert!(row.detail.contains(says) && row.detail.contains("`/providers refresh`"), "{}", row.detail);
    }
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
    let server = |name: &str, place| Listed { name: name.into(), place, held: Vec::new(), brought: None };
    let servers = [server("db", Place::Everywhere), server("db", Place::Project), server("my notes", Place::Project), server("kael", Place::Kael)];
    assert_eq!(super::super::providers::mcp_names(&servers, &|listed| listed.place != Place::Kael), ["db", "\"my notes\""]);
}

#[test]
fn what_the_person_and_the_project_added_is_offered_with_whose_it_is() {
    use crate::render::Whose;
    let root = kael_testkit::scratch_dir::unique_scratch_dir("status-facts", "added");
    let write = |file: &str, text: &str| {
        let file = root.join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    };
    write("mine/commands/tidy.md", "---\ndescription: Tidy\u{202e} up\nhint: [what\u{202e}]\n---\nTidy $1");
    write("repo/.claude/commands/greet.md", "Greet");
    write("repo/.kael/skills/db/SKILL.md", "Query");
    write("mine/skills/usage/SKILL.md", "Look");
    write("mine/extensions/kit/commands/pack.md", &format!("---\ndescription: {}\n---\nPack", "long ".repeat(200)));
    let (skills, all) = super::super::providers::added(&kael_approval::application::extension_library::Library::discover(&kael_approval::application::extensions::Places { project: root.join("repo"), user: Some(root.join("mine")) }, &crate::render::taken_names()));
    let has = |name: &str| skills.iter().any(|skill| skill.name == name);
    assert_eq!((skills.len(), has("db"), has("usage")), (2, true, true), "/skill usage runs it, and /usage something else");
    let mut rows: Vec<(&str, Whose)> = all.iter().map(|one| (one.name.as_str(), one.of)).collect();
    rows.sort_by_key(|(name, _)| *name);
    assert_eq!(rows, [("db", Whose::Project), ("greet", Whose::Project), ("pack", Whose::Plugin), ("tidy", Whose::Person)]);
    assert!(all.iter().all(|one| one.description.chars().count() <= 240), "{all:?}");
    let tidy = all.iter().find(|one| one.name == "tidy").unwrap();
    assert!(!tidy.hint.contains('\u{202e}') && tidy.hint.starts_with("[what") && !tidy.description.contains('\u{202e}'), "{tidy:?}");
}
