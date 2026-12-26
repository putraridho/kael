//! Owns the provider facts of `/providers`, `/status`, the banner rows and Tab completion, read
//! from the runtime and the engine. Must not print or read the clock (`now_ms` is passed in).

use kael_approval::application::extension_library::{Entry, Library, Origin};
use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::mcp_list::{self, Listed};
use kael_backend::infrastructure::mcp_project_servers;
use kael_backend::ProviderId;
use kael_catalog::domain::model_table as catalog;
use kael_providers::application::provider_registry::{BlockReason, Runtime};
use kael_providers::domain::availability::{Availability, State};
use kael_shared::domain::duration_text::format_left;
use kael_shared::ALL_PROVIDERS;
use kael_turn::application::engine::Engine;
use crate::render::{truncate_to_width, AvailRow, CompleteCtx, ProviderStatus, ReadyProvider, SkillChoice, StatusFacts, SummaryFacts, Whose};
use crate::command::Command;
use kael_backend::infrastructure::plugin_list;
use super::startup::display_path;

fn status_of(state: State) -> ProviderStatus {
    match state {
        State::Ready => ProviderStatus::Ready,
        State::NotInstalled => ProviderStatus::NotInstalled,
        State::NotLoggedIn => ProviderStatus::NotLoggedIn,
        State::NoKey => ProviderStatus::NoKey,
        State::NoPlan => ProviderStatus::NoPlan,
        State::Unknown => ProviderStatus::Unknown,
    }
}

/// One row per provider as `/providers` and the banner show it: the probe, then what has
/// happened since (a usage-limit cooldown, a login that failed, a directory it refuses).
pub fn avail_rows(rt: &Runtime, now_ms: u64) -> Vec<AvailRow> {
    rt.avail.iter().map(|a| avail_row(a, rt, now_ms)).collect()
}

fn avail_row(a: &Availability, rt: &Runtime, now_ms: u64) -> AvailRow {
    let mut row = AvailRow::new(a.provider.as_str(), status_of(a.state));
    row.plan = a.plan.clone();
    row.models = a.models.clone();
    row.detail = a.detail.clone();
    row.verified = a.verified;
    row.cooldown = rt.cooldown_left(a.provider, now_ms).map(format_left);
    row.off = rt.switched_off(a.provider);
    if a.provider == ProviderId::Gemini {
        row.via = Some(kael_providers::infrastructure::backend_factory::gemini_via().to_string());
    }
    if a.provider == ProviderId::DeepSeek {
        row.via = Some(kael_providers::infrastructure::backend_factory::deepseek_via().to_string());
    }
    if a.provider == ProviderId::OpenCodeGo {
        return go_row(row, rt, now_ms);
    }
    match rt.blocked.get(&a.provider) {
        Some(BlockReason::Auth) => {
            row.status = ProviderStatus::NotLoggedIn;
            row.detail = "its login failed this session; log in again, then /providers refresh".into();
        }
        Some(BlockReason::UnusableHere) => {
            row.status = ProviderStatus::Unknown;
            row.detail = "can't run in this directory (/new clears it)".into();
        }
        Some(BlockReason::Unsupported) => {
            row.status = ProviderStatus::Unknown;
            row.detail = "its CLI is no longer supported by the service; see /providers".into();
        }
        None => {}
    }
    row
}

/// OpenCode Go's row: why Kael leaves it out, with the step, whatever its probe said.
fn go_row(mut row: AvailRow, rt: &Runtime, now_ms: u64) -> AvailRow {
    let go = ProviderId::OpenCodeGo;
    row.via = Some("claude".to_string());
    let Some(why) = rt.pin_exclusion(go, now_ms).filter(|_| !row.off && row.cooldown.is_none()) else { return row };
    row.detail = why;
    row.status = match rt.blocked.get(&go) {
        Some(BlockReason::Auth) => ProviderStatus::NotLoggedIn,
        _ if row.status == ProviderStatus::Ready => ProviderStatus::Unknown,
        _ => row.status,
    };
    row
}

/// What holds each provider back right now, for `/health`'s `Now:` line: a usage-limit
/// cooldown, a block this session (in `/providers`' words), or why routing leaves a ready
/// one out (a circuit-breaker pause, a lasting failure). Providers that are simply not set
/// up are `/providers`' business.
pub fn holds(rt: &Runtime, now_ms: u64) -> Vec<String> {
    let rows = avail_rows(rt, now_ms);
    rt.avail
        .iter()
        .zip(rows)
        .filter_map(|(a, row)| {
            let p = a.provider;
            if row.off {
                Some(format!("{p} is off (/providers {p} on)"))
            } else if let Some(left) = rt.cooldown_left(p, now_ms) {
                Some(format!("{p} cooling down for {}", format_left(left)))
            } else if rt.blocked.contains_key(&p) {
                Some(format!("{p} blocked: {}", row.detail))
            } else if a.state == State::Ready {
                rt.exclusion(p, now_ms).map(|why| format!("{p}: {why}"))
            } else {
                None
            }
        })
        .collect()
}

/// The models routing may pick right now, as `provider:model`, in catalog order.
fn usable_models(rt: &Runtime, now_ms: u64) -> Vec<(ProviderId, &'static str)> {
    let usable = rt.usable(now_ms);
    catalog::models().iter().filter(|m| usable.contains(m)).map(|m| (m.provider, m.id)).collect()
}

/// What Tab completion may offer: the providers and models that can run now, and the files
/// the last turn changed.
pub fn complete_ctx(engine: &Engine, now_ms: u64) -> CompleteCtx {
    let usable = usable_models(&engine.runtime, now_ms);
    let mut ready_providers: Vec<String> = Vec::new();
    for (p, _) in &usable {
        if !ready_providers.iter().any(|r| r == p.as_str()) {
            ready_providers.push(p.to_string());
        }
    }
    let servers = mcp_servers(engine);
    let names = |wanted: &dyn Fn(&Listed) -> bool| mcp_names(&servers, wanted);
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let (skills, own_commands) = added(&plugin_list::library(engine.dir(), home.as_deref(), &crate::render::taken_names()));
    CompleteCtx {
        ready_providers,
        models: usable.iter().map(|(p, m)| format!("{p}:{m}")).collect(),
        changed_files: engine.last_changes().map(|c| c.files.iter().map(|f| f.path.clone()).collect()).unwrap_or_default(),
        skills,
        own_commands,
        mcp_servers: names(&|listed| listed.held.iter().any(|held| listed.can_remove(held, engine.dir()))),
        mcp_logins: names(&|listed| !listed.logins().is_empty()),
        panels: panel_names(),
    }
}

/// The person's panels, for `/panel` completion.
fn panel_names() -> Vec<String> {
    kael_approval::application::extensions::config_dir(|n| std::env::var(n).ok())
        .map(|config| crate::app::panel_mod::found::find(&config).panels.into_iter().map(|p| p.name).collect())
        .unwrap_or_default()
}

/// Every configured MCP server.
fn mcp_servers(engine: &Engine) -> Vec<Listed> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    mcp_list::read(engine.dir(), home.as_deref(), &mcp_project_servers::read(engine.dir(), &[]), engine.orchestrate()).servers
}

/// The names of those of `servers` that are `wanted`, each once and in quotes when it needs them.
pub(super) fn mcp_names(servers: &[Listed], wanted: &dyn Fn(&Listed) -> bool) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for listed in servers.iter().filter(|listed| wanted(listed)) {
        let name = crate::command::as_typed(&listed.name);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// The most columns of a description that are kept: the menu shows two rows of it.
const LONGEST: usize = 240;

/// What the person, the project and the plugins added, for the completion of `/skill`, and of `/` itself: there
/// without what another command goes before (`/usage`), which `/skill usage` still runs.
pub(super) fn added(lib: &Library) -> (Vec<SkillChoice>, Vec<SkillChoice>) {
    let of = |e: &Entry| match e.origin {
        Origin::Project => Whose::Project,
        Origin::User => Whose::Person,
        Origin::Extension(_) | Origin::Plugin(_) => Whose::Plugin,
    };
    let choice = |e: &Entry| SkillChoice { name: e.name.clone(), description: truncate_to_width(&visible(&e.meta.description), LONGEST), hint: visible(&e.meta.hint), of: of(e) };
    let runs = |e: &&Entry| matches!(crate::command::parse(&format!("/{}", e.name)), Command::Unknown { .. });
    (lib.skills().map(choice).collect(), lib.entries.iter().filter(runs).map(choice).collect())
}

/// The facts of `/status`.
pub fn status_facts(engine: &Engine, last_turn: Option<&SummaryFacts>, home: Option<&str>, now_ms: u64) -> StatusFacts {
    let rt = &engine.runtime;
    let usable = usable_models(rt, now_ms);
    let ready = ALL_PROVIDERS
        .iter()
        .filter(|p| usable.iter().any(|(u, _)| u == *p))
        .map(|p| {
            let usage = rt.plan_usage(*p);
            ReadyProvider {
                provider: p.to_string(),
                plan: rt.avail.iter().find(|a| a.provider == *p).and_then(|a| a.plan.clone()),
                plan_used: usage.as_ref().map(|u| u.utilization),
                plan_window: usage.as_ref().map(|u| crate::render::summary::window_name(&u.window)),
                credit: rt.credit_left(*p),
            }
        })
        .collect();
    let cooldowns = ALL_PROVIDERS
        .iter()
        .filter_map(|p| Some((p.to_string(), format_left(rt.cooldown_left(*p, now_ms)?))))
        .collect();
    StatusFacts {
        project: display_path(engine.dir(), home),
        routing_on: engine.enabled(),
        pin: engine.pin().to_string(),
        orchestrate: engine.orchestrate(),
        ready,
        cooldowns,
        last_turn: last_turn.cloned(),
        turns: engine.sessions.turns_shown(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_approval::application::extension_library::Kind;
    use kael_approval::domain::extension_frontmatter::Meta;

    #[test]
    fn what_was_added_is_offered_by_its_name_and_not_where_another_command_goes_before_it() {
        let entry = |name: &str, kind, origin| Entry { name: name.into(), kind, origin, meta: Meta { description: "Do\u{1b} it".into(), ..Meta::default() }, steps: Vec::new(), path: "x".into(), fills: None };
        let entries = vec![entry("usage", Kind::Skill, Origin::User), entry("tidy", Kind::Command, Origin::Project), entry("kit:go", Kind::Command, Origin::Plugin("kit".into()))];
        let (skills, commands) = added(&Library { entries, ..Library::default() });
        let names = |all: &[SkillChoice]| all.iter().map(|one| one.name.clone()).collect::<Vec<_>>();
        assert_eq!((names(&skills), names(&commands)), (vec!["usage".to_string(), "kit:go".into()], vec!["tidy".to_string(), "kit:go".into()]));
        assert_eq!((commands[0].of, commands[1].of, commands[1].description.as_str()), (Whose::Project, Whose::Plugin, "Do␛ it"));
    }
}
