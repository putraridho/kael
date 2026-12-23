//! Uncensored turns, on a built-in host ([`kael_catalog::domain::uncensored`]) once it has its
//! key. A turn goes there two ways: its message asks ("uncensored: …", "use uncensored", "from
//! now on use uncensored", or the `/model uncensored` pin), or the router sends it, because Jev
//! judges that an ordinary model would refuse it ([`ROUTES_UNCENSORED_P`]), or, when Jev gives
//! no answer, its words name such content. Turning uncensored off (`/providers uncensored off`)
//! stops both. The model is the one picked in `/settings`, or with
//! none picked the router's pick for the turn's tier among the hosts' uncensored models. Such a
//! turn starts no planner or workers, and the session's automatic name is not asked of another
//! model. An uncensored turn only ever goes to an uncensored model: a failed attempt moves to
//! another one when none was picked, and is reported when one was or none is left. Without any
//! host's key the router sends nothing here. The privacy policy still decides what may leave,
//! and local-only mode keeps such a turn here.

use std::collections::HashSet;

use kael_backend::ProviderId;
use kael_catalog::domain::model_table::{ModelSpec, Tier};
use kael_catalog::domain::uncensored::{find, key_of, pick_by_tier, split, Fit, Host};
use kael_routing::domain::decide::Pin;
use kael_routing::domain::decide::{NoRoute, RoutingState};
use crate::application::guards::TurnFacts;
use crate::application::judged::Judged;
use crate::domain::effort::EffortFacts;
use crate::domain::route_facts::RouteFacts;
use super::attempt::Chosen;
use super::Engine;

/// Why an uncensored turn cannot start, in words for the person; `None` when it can.
/// Decided from the picked model, whether its host's key is set, whether images are attached
/// to a model that reads text only, and the session's size.
pub fn uncensored_blocker(spec: &ModelSpec, key_set: bool, images: usize, context_tokens: u64) -> Option<String> {
    let Some((host, _)) = split(spec.id) else {
        return Some(format!("uncensored model {} has no built-in host: pick another in /settings", spec.id));
    };
    if !key_set {
        return Some(format!("an uncensored turn needs {} in ~/.kael.env to use {}: add it, or pick another host's model in /settings", host.key_setting, host.label));
    }
    if images > 0 && !kael_catalog::domain::uncensored::reads_images(spec.id) {
        return Some(format!("{} reads text only, so it cannot see the attached image: pick an uncensored model that reads images in /settings, or ask without uncensored", spec.id));
    }
    (context_tokens > spec.context_tokens).then(|| {
        format!("this session (~{}K tokens) is larger than {}'s window ({}K): /compact first", context_tokens / 1_000, spec.id, spec.context_tokens / 1_000)
    })
}

/// How sure Jev must be that an ordinary model would refuse a request before the router sends
/// it to an uncensored model.
pub const ROUTES_UNCENSORED_P: f64 = 0.7;
/// Jev's very-hard answer from which a routed uncensored turn wants a Top model.
const VERY_HARD_P: f64 = 0.5;

/// How a turn came to be uncensored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum UncensoredRoute {
    /// Its message or the pin asks for uncensored, naming a model or not.
    Asked(Option<&'static ModelSpec>),
    /// The router sends it, for work of this tier.
    Routed(Tier),
}

/// Whether the router sends a turn to an uncensored model, and for which tier: Jev's answer
/// when it gave one, else the request's own words.
pub(super) fn routed_tier(judged: &Judged, prompt: &str) -> Option<Tier> {
    match judged {
        Judged::Providers(Some(want)) => (want.uncensored_p >= ROUTES_UNCENSORED_P)
            .then(|| if want.very_hard_p >= VERY_HARD_P { Tier::Top } else { want.task.needed_tier() }),
        Judged::Providers(None) => kael_judgment::domain::uncensored_cue::names_refused_content(prompt).then_some(Tier::Everyday),
        Judged::Legacy(_) => None,
    }
}

impl Engine {
    /// The uncensored model picked in `/settings`; `None` lets the router pick by tier.
    pub fn uncensored_model(&self) -> Option<&'static ModelSpec> {
        self.uncensored_model
    }

    /// Pick the model uncensored turns go to; `None` lets the router pick by tier.
    pub fn set_uncensored_model(&mut self, model: Option<&'static ModelSpec>) {
        self.uncensored_model = model;
    }

    fn has_key(&self, host: Host) -> bool {
        key_of(host, &|name| self.host.env(name)).is_some()
    }

    /// Whether a turn may go to `host`: its key is set, its balance can pay (when checked), and
    /// neither the host nor the word `uncensored` was turned off (`/providers nanogpt off`,
    /// `/providers uncensored off`).
    fn host_open(&self, host: Host) -> bool {
        self.has_key(host)
            && !self.runtime.switched_off(host.provider)
            && !self.runtime.switched_off(ProviderId::Uncensored)
            && !self.runtime.out_of_credit(host.provider)
            && !self.runtime.credit_unverified(host.provider)
    }

    fn no_uncensored_fit(&self, only: Option<ProviderId>, images: bool, context_tokens: u64, now: u64) -> String {
        for host in kael_catalog::domain::uncensored::HOSTS {
            if only.is_some_and(|o| host.provider != o) || !self.has_key(*host) || self.runtime.switched_off(host.provider) {
                continue;
            }
            if self.runtime.out_of_credit(host.provider) || self.runtime.credit_unverified(host.provider) {
                if let Some(why) = self.runtime.exclusion(host.provider, now) {
                    return format!("{}: {why}", host.provider);
                }
            }
        }
        no_fit(images, context_tokens)
    }

    /// Whether the pin asks for uncensored: the word, one of its hosts, or a model of a host.
    fn pin_asks_uncensored(pin: &Pin) -> bool {
        pin.provider().is_some_and(|p| p.is_or_hosts(ProviderId::Uncensored))
    }

    /// The host the pin holds uncensored turns to (`/model nanogpt`); `None` for the word
    /// `uncensored`, which any host with a key may answer.
    fn pinned_host(pin: &Pin) -> Option<ProviderId> {
        match pin {
            Pin::Provider(p) if p.is_uncensored_host() => Some(*p),
            _ => None,
        }
    }

    /// Whether this turn is uncensored and how: asked by its message or the pin, else sent by
    /// the router when routing is automatic and a host has its key.
    pub(super) fn uncensored_route(&self, judged: &Judged, prompt: &str) -> Option<UncensoredRoute> {
        match self.effective_pin().0 {
            pin @ (Pin::Provider(_) | Pin::Model(..)) if Self::pin_asks_uncensored(&pin) => {
                return Some(UncensoredRoute::Asked(match &pin {
                    Pin::Model(_, id) => find(id),
                    _ => None,
                }));
            }
            Pin::Auto => {}
            _ => return None,
        }
        let keyed = kael_catalog::domain::uncensored::HOSTS.iter().any(|h| self.host_open(*h));
        let ruled_out = self.asked.rules_out(ProviderId::Uncensored, "");
        keyed.then(|| routed_tier(judged, prompt)).flatten().filter(|_| !ruled_out).map(UncensoredRoute::Routed)
    }

    /// Whether this turn's message or the pin asks for uncensored, before Jev is asked.
    pub(super) fn uncensored_asked(&self) -> bool {
        Self::pin_asks_uncensored(&self.effective_pin().0)
    }

    /// The model of an uncensored attempt. A model the message named or `/settings` picked is
    /// tried once per turn; with none, the router picks by tier ([`pick_by_tier`]), skipping
    /// the ones that failed this turn. Nothing is sent without the host's key or past the
    /// privacy policy.
    pub(super) fn choose_uncensored(&mut self, route: UncensoredRoute, prompt: &str, excluded: &HashSet<(ProviderId, String)>, base: &RoutingState, attempts: u32, now: u64) -> Result<Chosen, NoRoute> {
        if self.runtime.switched_off(ProviderId::Uncensored) {
            return Err(NoRoute::Refused { why: "uncensored is turned off: /providers uncensored on turns it back on".into() });
        }
        let only = Self::pinned_host(&self.effective_pin().0);
        let named = match route {
            UncensoredRoute::Asked(named) => named.or(self.uncensored_model),
            UncensoredRoute::Routed(_) => self.uncensored_model,
        };
        let failed = |m: &ModelSpec| excluded.contains(&(m.provider, m.id.to_string()));
        let context_tokens = (self.sessions.context_tokens_estimate() as u64).max(self.last_context_tokens);
        let spec = match named {
            Some(spec) if failed(spec) => {
                return Err(NoRoute::Refused { why: format!("{} failed this turn: ask again, pick another uncensored model in /settings, or ask without uncensored", spec.id) });
            }
            Some(spec) => spec,
            None => {
                let tier = match route {
                    UncensoredRoute::Routed(tier) => tier,
                    UncensoredRoute::Asked(_) => Tier::Top,
                };
                let has_key = |h: Host| self.host_open(h) && only.is_none_or(|o| h.provider == o);
                let fit = Fit { has_key: &has_key, failed: &failed, images: !self.images.is_empty(), context_tokens };
                match pick_by_tier(tier, &fit) {
                    Some(spec) => spec,
                    None if attempts > 0 => return Err(NoRoute::Refused { why: "every uncensored model that fits this turn failed, and an uncensored task goes to no other model: ask again".into() }),
                    None => return Err(NoRoute::Refused { why: self.no_uncensored_fit(only, !self.images.is_empty(), context_tokens, now) }),
                }
            }
        };
        if self.runtime.switched_off(spec.provider) {
            return Err(NoRoute::Refused { why: format!("{} is turned off: /providers {} on turns it back on", spec.provider, spec.provider) });
        }
        if self.runtime.out_of_credit(spec.provider) || self.runtime.credit_unverified(spec.provider) {
            let why = self.runtime.exclusion(spec.provider, now).unwrap_or_else(|| "the account has no spendable credit".into());
            return Err(NoRoute::Refused { why: format!("{}: {why}", spec.provider) });
        }
        let key_set = split(spec.id).is_some_and(|(host, _)| self.has_key(host));
        if let Some(why) = uncensored_blocker(spec, key_set, self.images.len(), context_tokens) {
            return Err(NoRoute::Refused { why });
        }
        let catch_ups = self.privacy_catch_ups_for([spec.provider]);
        let turn = TurnFacts { root: &self.dir, prompt, catch_ups: &catch_ups, task: None, attached: &self.images, pinned: true, attempts };
        self.guards.privacy_allows(spec.provider, &turn, now).map_err(|why| NoRoute::Refused { why })?;
        let reason = match route {
            UncensoredRoute::Asked(_) => "uncensored mode".to_string(),
            UncensoredRoute::Routed(tier) => format!("uncensored task ({} tier)", tier.word()),
        };
        let facts = RouteFacts { provider: spec.provider.to_string(), model: spec.id.to_string(), reason: reason.clone(), ..RouteFacts::default() };
        let effort = EffortFacts { previous: self.last_effort, ..EffortFacts::of_tier(spec.tier) };
        let route = self.route_note(super::route_note::UNCENSORED_RULE, &[], "", None, now);
        Ok(Chosen { spec, reason, facts, state: base.clone(), legacy_tier: None, mcp: None, planner_note: None, grill: crate::domain::team_choice::GrillPick::Off, notice: None, effort, route })
    }
}

/// Why no uncensored model fits: no host has its key, or none reads the attached images or
/// holds the session.
fn no_fit(images: bool, context_tokens: u64) -> String {
    let keys = kael_catalog::domain::uncensored::key_settings();
    match (images, context_tokens) {
        (true, _) => format!("no uncensored model with a key set reads the attached image: add {keys}, or ask without uncensored"),
        (false, 0) => format!("an uncensored turn needs {keys} in ~/.kael.env"),
        (false, _) => format!("no uncensored model with a key set holds this session (~{}K tokens): /compact first, or add {keys}", context_tokens / 1_000),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_catalog::domain::uncensored::find;

    #[test]
    fn a_turn_needs_the_hosts_key_and_room_in_the_window() {
        let spec = find("nanogpt/z-ai/glm-5.3-uncensored").unwrap();
        let no_key = uncensored_blocker(spec, false, 0, 0).unwrap();
        assert!(no_key.contains("NANOGPT_API_KEY") && no_key.contains("NanoGPT"), "{no_key}");
        assert_eq!(uncensored_blocker(spec, true, 0, 10_000), None);
        let image = uncensored_blocker(spec, true, 1, 0).unwrap();
        assert!(image.contains("reads text only"), "{image}");
        let sees = find("nanogpt/deepseek/deepseek-v4.1-flash-uncensored").unwrap();
        assert_eq!(uncensored_blocker(sees, true, 1, 0), None, "a model that reads images takes the screenshot");
        let too_big = uncensored_blocker(spec, true, 0, spec.context_tokens + 1).unwrap();
        assert!(too_big.contains("/compact"), "{too_big}");
    }
}
