//! The uncensored model, picked under `/settings` (`/settings uncensored [<model>|auto]`): where a
//! turn goes when it is judged one ordinary models would refuse, or when its message asks for
//! uncensored ("uncensored: …", "from now on use uncensored"). `auto` lets the router pick by tier.
//! It is always available once a built-in host ([`kael_catalog::domain::uncensored`]) has its key;
//! the pick is kept for the next session. Opening the pick fetches the catalog of each host that
//! lists one (NanoGPT's whole catalog), without the key, and keeps it for the next session.

use super::pickers::{keys, Choice, Picker};
use crate::render::look::Look;
use crate::render::sheet::Tone;
use crate::repl::session::Repl;
use kael_catalog::domain::model_table::ModelSpec;
use kael_catalog::domain::uncensored::{self as uncensored, Host, HOSTS};

/// One host as the picker lists it: whether its key is set, and how its catalog went.
pub(in crate::repl) struct HostFacts {
    pub host: Host,
    pub key_set: bool,
    pub catalog: Catalog,
}

/// What became of a host's catalog when the pick opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::repl) enum Catalog {
    /// The host lists none, or none was asked for (local-only, or fetching is off).
    NotFetched,
    /// It was fetched just now.
    Fetched,
    /// It could not be fetched: what was kept from before, if anything, is listed.
    Missed,
}

fn catalog_line(f: &HostFacts) -> Option<String> {
    let more = uncensored::listed::listed(f.host).len();
    match f.catalog {
        Catalog::Fetched => Some(format!("{}: its whole catalog, {} models; the uncensored ones come first.", f.host.label, f.host.models.len() + more)),
        Catalog::Missed if more > 0 => Some(format!("{} could not be reached: its catalog from before is listed.", f.host.label)),
        Catalog::Missed => Some(format!("{} could not be reached: only its uncensored models are listed.", f.host.label)),
        Catalog::NotFetched => None,
    }
}

/// What `/settings uncensored auto` sets, and how it reads: no model picked, so the router
/// picks one by tier for each uncensored turn.
pub const AUTO: &str = "auto";

/// The uncensored model as a setting reads it: its [`short_name`], or `auto (by tier)`.
pub fn setting_name(picked: Option<&'static ModelSpec>) -> String {
    picked.map_or_else(|| format!("{AUTO} (by tier)"), short_name)
}

/// How a model is written on one line: `glm-5.3-uncensored (NanoGPT)`.
pub fn short_name(spec: &ModelSpec) -> String {
    match uncensored::split(spec.id) {
        Some((host, id)) => format!("{} ({})", id.rsplit('/').next().unwrap_or(id), host.label),
        None => spec.id.to_string(),
    }
}

fn group_label(f: &HostFacts) -> String {
    match f.key_set {
        true => format!("{} · key set", f.host.label),
        false => format!("{} · no key", f.host.label),
    }
}

/// `/settings uncensored`: `auto` first, then each host's models under its name with whether
/// its key is set, the one uncensored turns go to marked.
pub(in crate::repl) fn uncensored_picker(current: Option<&'static ModelSpec>, hosts: &[HostFacts], lk: &Look) -> Picker {
    let mut choices = vec![Choice::new(AUTO, "picked by tier", current.is_none()).runs(format!("/settings uncensored {AUTO}"))];
    for f in hosts {
        for m in uncensored::models_of(f.host) {
            let id = uncensored::split(m.id).map_or(m.id, |(_, id)| id);
            let reads = if uncensored::reads_images(m.id) { " · images" } else { "" };
            let about = format!("{} · {}{reads}", m.tier.word(), kael_shared::domain::wording::human_count(m.context_tokens));
            choices.push(
                Choice::new(id, about, current.is_some_and(|c| c.id == m.id))
                    .runs(format!("/settings uncensored {}", m.id))
                    .group(group_label(f))
                    .tone(if f.key_set { Tone::Plain } else { Tone::Off }),
            );
        }
    }
    Picker {
        title: "uncensored model".into(),
        right: format!("now {}", setting_name(current)),
        placeholder: Some("type to filter".into()),
        choices,
        empty: "no model matches".into(),
        detail: std::iter::once("Used for a turn ordinary models would refuse, or one that asks.".to_string())
            .chain(std::iter::once("Ask with \u{201c}uncensored: \u{2026}\u{201d}; \u{201c}from now on use uncensored\u{201d} keeps it.".to_string()))
            .chain(hosts.iter().filter_map(catalog_line))
            .chain(hosts.iter().filter(|f| !f.key_set).map(|f| format!("{} needs {} in ~/.kael.env.", f.host.label, f.host.key_setting)))
            .chain(std::iter::once(lk.faint("Each host gets only its own key. Kept for the next session.")))
            .collect(),
        enter: "use".into(),
        esc: "close".into(),
        printed_keys: keys(&[("/settings uncensored <model>", "use it")]),
        ..Picker::default()
    }
}

/// The uncensored model in one line for `/providers`, and which hosts have a key. From this
/// machine alone: no host is called.
pub(in crate::repl) fn uncensored_note(current: Option<&'static ModelSpec>, hosts: &[HostFacts]) -> String {
    let keys = hosts.iter().map(|f| format!("{} {}", f.host.label, if f.key_set { "key set" } else { "no key" })).collect::<Vec<_>>().join(", ");
    format!("uncensored: {} · {keys} · ask with \u{201c}uncensored: \u{2026}\u{201d}", setting_name(current))
}

impl Repl {
    /// [`uncensored_note`] for this session.
    pub(in crate::repl) fn uncensored_note(&self) -> String {
        uncensored_note(self.engine.uncensored_model(), &self.uncensored_hosts())
    }

    fn uncensored_hosts(&self) -> Vec<HostFacts> {
        let lookup = |name: &str| kael_shared::infrastructure::env_file::lookup(name);
        HOSTS.iter().map(|h| HostFacts { host: *h, key_set: uncensored::key_of(*h, &lookup).is_some(), catalog: Catalog::NotFetched }).collect()
    }

    /// Fetch the hosts' catalogs and keep them, unless local-only privacy is on or
    /// `KAEL_UNCENSORED_CATALOG=off`: then the models typed into Kael and any catalog kept from
    /// before are what is listed.
    async fn refresh_uncensored_catalogs(&mut self, hosts: &mut [HostFacts]) {
        use kael_providers::infrastructure::uncensored_catalog::{fetching_allowed, refresh_catalogs};
        if !fetching_allowed() || self.engine.guards_and_settings().0.privacy.local_only() {
            return;
        }
        let missed = refresh_catalogs(self.state_dir.as_deref()).await;
        for f in hosts.iter_mut().filter(|f| f.host.catalog.is_some()) {
            f.catalog = if missed.contains(&f.host) { Catalog::Missed } else { Catalog::Fetched };
        }
    }

    /// `/settings uncensored [<model>]`.
    pub(in crate::repl) async fn uncensored_model(&mut self, model: Option<String>) {
        let mut hosts = self.uncensored_hosts();
        let Some(id) = model else {
            self.refresh_uncensored_catalogs(&mut hosts).await;
            self.offer(uncensored_picker(self.engine.uncensored_model(), &hosts, &self.sheet_look()));
            return;
        };
        if id.trim() == AUTO {
            self.engine.set_uncensored_model(None);
            self.remember_pref("the uncensored model", |dir| crate::app::preferences::save_uncensored_model(dir, AUTO));
            self.console.out(&format!("  uncensored model: {}", setting_name(None)));
            return;
        }
        if uncensored::find(&id).is_none() && uncensored::split(&id).is_some_and(|(h, _)| h.catalog.is_some()) {
            self.refresh_uncensored_catalogs(&mut hosts).await;
        }
        let Some(model) = uncensored::find(&id) else {
            self.console.err(&format!("  no uncensored model {id}: /settings uncensored lists them"));
            return;
        };
        self.engine.set_uncensored_model(Some(model));
        self.remember_pref("the uncensored model", |dir| crate::app::preferences::save_uncensored_model(dir, model.id));
        self.console.out(&format!("  uncensored model: {}", short_name(model)));
        if let Some((host, _)) = uncensored::split(model.id).filter(|(h, _)| !hosts.iter().any(|f| f.host == *h && f.key_set)) {
            self.console.err(&format!("  add {}=<key> to ~/.kael.env: uncensored turns are refused until it is set", host.key_setting));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain() -> Look {
        Look::with(crate::render::Style::off(), crate::render::ColorDepth::TrueColor, crate::render::look::DARK)
    }

    #[test]
    fn the_sheet_lists_each_hosts_models_with_its_key() {
        let hosts = [HostFacts { host: HOSTS[0], key_set: false, catalog: Catalog::NotFetched }, HostFacts { host: HOSTS[1], key_set: true, catalog: Catalog::NotFetched }];
        let current = uncensored::find("nanogpt/z-ai/glm-5.3-uncensored");
        let text = uncensored_picker(current, &hosts, &plain()).printed(100, &plain());
        assert!(text.contains("now glm-5.3-uncensored (NanoGPT)"), "{text}");
        assert!(text.contains("Oathbreaker needs OATHBREAKER_API_KEY in ~/.kael.env."), "{text}");
        assert!(!text.contains("NANOGPT_API_KEY"), "a host with its key asks for nothing: {text}");
        assert!(text.to_lowercase().contains("nanogpt · key set") && text.to_lowercase().contains("oathbreaker · no key"), "{text}");
        assert!(text.contains("oathbreaker-glm-5.3") && text.contains("z-ai/glm-5.3-uncensored"), "{text}");
        assert!(text.contains("uncensored: \u{2026}"), "it says how to ask: {text}");
        let auto = uncensored_picker(None, &hosts, &plain());
        assert_eq!(auto.choices[0].name, AUTO);
        assert!(auto.printed(100, &plain()).contains("now auto (by tier)"));
        assert!(text.lines().any(|l| l.contains("kimi-k3.1-pro-uncensored") && l.contains("images")), "{text}");
        assert!(!text.lines().any(|l| l.contains("oathbreaker-glm-5.3") && l.contains("images")), "{text}");
    }

    #[test]
    fn a_fetched_catalog_is_listed_after_the_uncensored_models() {
        let _turn = kael_catalog::domain::uncensored::listed::tests_one_at_a_time();
        let nano = HOSTS[1];
        uncensored::listed::list(nano, vec![uncensored::listed::Listed { id: "openai/gpt-6.1-sol".into(), context_tokens: 1_050_000, reads_images: true, input_price: Some(2.0) }]);
        let hosts = [HostFacts { host: HOSTS[0], key_set: true, catalog: Catalog::NotFetched }, HostFacts { host: nano, key_set: true, catalog: Catalog::Fetched }];
        let text = uncensored_picker(uncensored::find("nanogpt/z-ai/glm-5.3-uncensored"), &hosts, &plain()).printed(100, &plain());
        let typed = text.find("z-ai/glm-5.3-uncensored ").unwrap();
        let listed = text.find("openai/gpt-6.1-sol").expect(&text);
        assert!(typed < listed, "the uncensored models come first: {text}");
        assert!(text.contains(&format!("NanoGPT: its whole catalog, {} models", nano.models.len() + 1)), "{text}");
        let missed = [HostFacts { host: nano, key_set: true, catalog: Catalog::Missed }];
        assert!(uncensored_picker(None, &missed, &plain()).printed(100, &plain()).contains("NanoGPT could not be reached"));
        uncensored::listed::list(nano, Vec::new());
    }

    #[test]
    fn providers_name_the_model_and_which_hosts_have_a_key() {
        let hosts = [HostFacts { host: HOSTS[0], key_set: false, catalog: Catalog::NotFetched }, HostFacts { host: HOSTS[1], key_set: true, catalog: Catalog::NotFetched }];
        let note = uncensored_note(uncensored::find("nanogpt/z-ai/glm-5.3-uncensored"), &hosts);
        assert!(uncensored_note(None, &hosts).starts_with("uncensored: auto (by tier) ·"));
        assert!(note.starts_with("uncensored: glm-5.3-uncensored (NanoGPT) · Oathbreaker no key, NanoGPT key set"), "{note}");
    }

    #[test]
    fn a_short_name_is_the_models_own_and_its_host() {
        let spec = uncensored::find("oathbreaker/oathbreaker-kimi-k3.1-pro").unwrap();
        assert_eq!(short_name(spec), "oathbreaker-kimi-k3.1-pro (Oathbreaker)");
    }
}
