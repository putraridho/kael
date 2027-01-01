//! Asking routing for the one model of an attempt, or the tier's best model when routing is off.

use std::collections::{HashMap, HashSet};

use kael_catalog::domain::model_table::LADDER_TIERS;
use kael_backend::{ProviderId};
use kael_catalog::domain::model_table as catalog;
use kael_catalog::domain::model_table::{find, ModelSpec, TaskType};
use crate::application::guards::{CatchUps, TurnFacts};
use kael_judgment::domain::security::{is_security_sensitive, security_reason};
use kael_judgment::domain::want::CodeWant;
use kael_routing::domain::decide as routing;
use kael_routing::domain::decide::{NoRoute, Pin, PinOrigin, RouteDecision, RouteInput, RoutingState, SignalSource, Signals};
use kael_routing::domain::prompt_route::named;
use crate::application::judged::Judged;
use crate::domain::delivered_context::Outgoing;
use crate::domain::effort::{lift_for, EffortFacts};
use crate::domain::go_rule::{KeptFromGo, ANOTHER_WAY};
use crate::domain::mcp_access;
use crate::domain::plan_notes;
use crate::domain::route_facts::RouteFacts;
use super::attempt::Chosen;
use super::plan_orchestration::Applied;
use super::{Engine, CATCH_UP_TOKENS};


/// The setting that turns off "an upgrade waits on a large warm cache" (`off`): every upgrade
/// is then immediate, as it was before the rule.
const UPGRADE_WAITS_SETTING: &str = "JEV_UPGRADE_WAITS";

/// What the turn before left that counts against its model: an undone change, else a failed
/// check.
fn setback_of(prior: &kael_shared::domain::acceptance::Prior) -> Option<routing::Setback> {
    if prior.reverted {
        Some(routing::Setback::Reverted)
    } else {
        prior.failed_check.then_some(routing::Setback::FailedCheck)
    }
}

/// What one route decision is made from: the request and the state it is judged against.
#[derive(Clone, Copy)]
pub(super) struct ChooseInput<'a> {
    pub(super) judged: &'a Judged,
    pub(super) signals: Option<&'a Signals>,
    pub(super) prompt: &'a str,
    pub(super) base: &'a RoutingState,
    pub(super) excluded: &'a HashSet<(ProviderId, String)>,
    pub(super) attempts: u32,
    /// An attempt of this turn failed on the user's pin (or the pinned model is unknown to its
    /// provider): route automatically for the rest of the turn. The pin itself stays.
    pub(super) pin_released: bool,
    /// How the last attempt failed (`codex failed (network)`), when one did.
    pub(super) failed: Option<&'a str>,
    pub(super) now: u64,
}

impl Engine {
    /// The model for one attempt. A model the person asked for that cannot take the turn is
    /// said so, and the turn routes automatically among what was not ruled out; what was
    /// ruled out is never used, and when nothing else is left the refusal says so.
    pub(super) fn choose(&mut self, input: ChooseInput<'_>) -> Result<Chosen, NoRoute> {
        if let Some(route) = self.uncensored_route(input.judged, input.prompt) {
            self.git_snapshot = None;
            self.start_conversation();
            return self.choose_uncensored(route, input.prompt, input.excluded, input.base, input.attempts, input.now);
        }
        let chosen = match self.choose_asked(input, None) {
            Err(NoRoute::PinUnusable { what }) if self.asks_pin().is_some() => {
                let want = self.asks_pin().map(|w| named(&w)).unwrap_or_default();
                let note = format!("{want} can't take this turn ({}): routing automatically", plain_reason(&what));
                self.choose_asked(input, Some(note))
            }
            chosen => chosen,
        };
        chosen.map_err(|e| match (e, self.asked.avoid_summary()) {
            (NoRoute::NothingUsable { task }, Some(avoided)) => {
                let kept = self.kept_from_go(input.judged, input.signals, input.now).filter(|_| !self.asked.rules_out(ProviderId::OpenCodeGo, ""));
                let go = kept.map(|kept| format!(", and opencode-go is left out ({})", kept.clause())).unwrap_or_default();
                NoRoute::Asked { why: format!("{avoided}{go}, and nothing else can take this {task} turn") }
            }
            (e, _) => e,
        })
    }

    /// Whether `provider` can reach the session's other repositories; every provider can
    /// when there are none.
    /// The team file's name as this project has it, for route notes.
    fn team_file(&self) -> String {
        crate::application::team_rules::file_in(kael_shared::domain::kael_names::project_folder_name_with(&self.dir, &|p| self.host.exists(p)))
    }

    fn reaches_session_dirs(&self, provider: ProviderId) -> bool {
        self.session_dirs.is_empty() || (self.backend_factory)(provider).capabilities().extra_dirs.is_supported()
    }

    /// Whether `model` sees this turn's attached images; every model does when none are attached.
    fn sees_attached(&self, provider: ProviderId, model: &str) -> bool {
        self.images.is_empty() || find(provider, model).is_none_or(catalog::sees_images)
    }

    /// Whether there is a key for OpenCode's Go plan, whatever it is worth now.
    pub(super) fn has_go_key(&self) -> bool {
        self.runtime.avail.iter().any(|a| a.provider == ProviderId::OpenCodeGo && a.state != kael_providers::domain::availability::State::NoKey)
    }

    /// Why OpenCode's Go plan, which is ready, takes no part in this turn by itself.
    pub(super) fn kept_from_go(&self, judged: &Judged, signals: Option<&Signals>, now: u64) -> Option<KeptFromGo> {
        self.runtime.usable(now).has_provider(ProviderId::OpenCodeGo).then(|| self.security_here(judged, signals))?
    }

    /// Whether the person's message is security work, whatever Kael wrote around it.
    fn asked_for_security(&self, judged: &Judged, signals: Option<&Signals>) -> bool {
        self.work.alone.is_none() && judged.is_security_by(signals)
    }

    /// The security work in the message or in what was typed since, else what the conversation had.
    fn security_here(&self, judged: &Judged, signals: Option<&Signals>) -> Option<KeptFromGo> {
        let typed = || self.work.typed.iter().find(|text| is_security_sensitive(text)).map(|text| security_reason(text, "what you typed meanwhile", false));
        let work = self.asked_for_security(judged, signals).then(|| self.reads_as_security("your message")).or_else(typed);
        work.map(KeptFromGo::Work).or_else(|| self.sessions.security().map(|how| KeptFromGo::Before(how.to_string())))
    }

    /// What makes the message, which the person knows as `place`, security work.
    fn reads_as_security(&self, place: &str) -> String {
        security_reason(&self.work.text, if self.work.text.starts_with(plan_notes::CARRY_OUT) { "the plan" } else { place }, true)
    }

    /// Remember that a turn which a model started on, `asked` or told since of security work, had some.
    pub(super) fn note_security(&mut self, asked: bool) {
        let typed = || self.work.typed.iter().find(|text| is_security_sensitive(text)).map(|text| security_reason(text, "an earlier message", false));
        if let Some(how) = asked.then(|| self.reads_as_security("an earlier message")).or_else(typed) {
            self.sessions.had_security(how);
        }
    }

    /// What the person is told, when nothing can take the turn, of a rule that keeps a provider
    /// out of it: sentences, or nothing.
    pub(super) fn left_out(&self, judged: &Judged, signals: Option<&Signals>, error: &NoRoute, now: u64) -> String {
        let barred = if self.runtime.usable(now).has_provider(ProviderId::OpenCodeGo) { "deepseek, grok or opencode-go" } else { "deepseek or grok" };
        match (error, self.kept_from_go(judged, signals, now)) {
            (NoRoute::NothingUsable { .. }, Some(kept @ KeptFromGo::Before(_))) => kept.sentence(),
            (NoRoute::NothingUsable { task: TaskType::Security }, _) => match self.sessions.security().filter(|_| self.work.alone.is_some()) {
                Some(how) => format!("Security work never goes to {barred}, and this conversation had some ({how})."),
                None => format!("Security work never goes to {barred}: {}{ANOTHER_WAY}.", self.reads_as_security("your message")),
            },
            (NoRoute::NothingUsable { .. }, Some(kept)) => kept.sentence(),
            _ => String::new(),
        }
    }

    /// Said once before `provider`, which the person pinned, is sent this turn: when it is Go, and
    /// the conversation had security work.
    pub(super) fn go_hears_of_security_work(&mut self, provider: ProviderId) -> Option<String> {
        let how = self.sessions.security().filter(|_| provider == ProviderId::OpenCodeGo)?.to_string();
        let told = format!("[opencode-go] gets what was said and done before, and that has security work in it ({how}). `/model auto` keeps it out");
        self.sessions.go_untold().then_some(told)
    }

    /// The pin this turn follows: a model the message asks for, else the `/model` or team pin.
    pub(super) fn effective_pin(&self) -> (Pin, PinOrigin) {
        match self.asked.replaces(&self.pin) {
            Some(asked) => (asked, PinOrigin::User),
            None => (self.pin.clone(), self.pin_origin),
        }
    }

    /// The user's own pin (`/model` or asked for in the message) when it chose `provider` for
    /// this turn's attempt; `None` when routing chose, or a team pin did.
    pub(super) fn user_pin_on(&self, provider: ProviderId) -> Option<Pin> {
        let (pin, origin) = self.effective_pin();
        (origin == PinOrigin::User && pin.provider() == Some(provider)).then_some(pin)
    }

    /// The target the asks put in place of the `/model` or team pin, if any.
    pub(super) fn asks_pin(&self) -> Option<Pin> {
        self.asked.want().and(self.asked.replaces(&self.pin))
    }

    /// One route decision. `set_aside` says why the target asked for cannot take the turn,
    /// which then routes automatically. When nothing can take a turn that is security work only by
    /// what Kael wrote, the person's words decide, unless the conversation had such work: then what
    /// Kael sends along tells of it, and only a pinned OpenCode Go gets that.
    fn choose_asked(&mut self, input: ChooseInput<'_>, set_aside: Option<String>) -> Result<Chosen, NoRoute> {
        let found = self.choose_once(input, set_aside.clone());
        let told = self.sessions.security().is_some() && self.effective_pin().0.provider() != Some(ProviderId::OpenCodeGo);
        let Some(alone) = self.work.alone.clone().filter(|_| found.is_err() && !told) else { return found };
        let signals = alone.signals(&self.work.text);
        self.choose_once(ChooseInput { judged: &alone, signals: signals.as_ref(), ..input }, set_aside)
    }

    fn choose_once(&mut self, input: ChooseInput<'_>, set_aside: Option<String>) -> Result<Chosen, NoRoute> {
        let ChooseInput { judged, signals, prompt, base, excluded, attempts, pin_released, failed, now } = input;
        self.git_snapshot = None;
        let conversation = self.start_conversation();
        let asks_pin = self.asks_pin();
        let after_failure = failed.filter(|_| asks_pin.is_some() && pin_released);
        let routes_itself = pin_released || set_aside.is_some();
        let (pin, pin_origin) = if routes_itself { (Pin::Auto, PinOrigin::User) } else { self.effective_pin() };
        let kept = self.kept_from_go(judged, signals, now);
        let on_go = pin.provider() == Some(ProviderId::OpenCodeGo);
        let kept = kept.filter(|kept| !on_go || pin_origin == PinOrigin::Team || matches!(kept, KeptFromGo::Work(_)));
        let fits_go = |provider| provider != ProviderId::OpenCodeGo || kept.is_none();
        if let Judged::Legacy(want) = judged {
            let usable = self.runtime.usable(now).filter(|provider, model| fits_go(provider) && !self.asked.rules_out(provider, model) && self.reaches_session_dirs(provider) && self.sees_attached(provider, model));
            let refused = kept.as_ref().filter(|_| on_go).map(KeptFromGo::clause);
            let chosen = self.legacy_choice(want, base, (&pin, pin_origin), refused, excluded, &usable)?;
            let provider = chosen.spec.provider;
            let catch_ups = self.privacy_catch_ups(&catalog::Usable::all_of([provider]));
            let turn = TurnFacts {
                root: &self.dir,
                prompt,
                catch_ups: &catch_ups,
                task: None,
                attached: &self.images,
                pinned: true,
                attempts,
            };
            self.guards.privacy_allows(provider, &turn, now).map_err(|why| NoRoute::Refused { why })?;
            return Ok(chosen);
        }
        let (mut pin, mut pin_origin, mut kept_note) = (pin, pin_origin, None);
        if let Some(kept) = kept.as_ref().filter(|_| on_go) {
            if pin_origin == PinOrigin::User {
                return Err(NoRoute::PinUnusable { what: format!("pinned {pin} cannot be used: {}{ANOTHER_WAY}", kept.clause()) });
            }
            kept_note = Some(format!("{} pin to {pin} skipped: {}", self.team_file(), kept.clause()));
            (pin, pin_origin) = (Pin::Auto, PinOrigin::User);
        }
        let usable = self.runtime.usable(now).without(excluded).filter(|provider, model| {
            fits_go(provider) && !self.asked.rules_out(provider, model) && self.reaches_session_dirs(provider) && self.sees_attached(provider, model)
                && self.quality.retry_floor.is_none_or(|floor| find(provider, model).is_some_and(|m| m.tier >= floor))
        });
        let mut named_servers = mcp_access::named_in((self.mcp_discovery)(&self.dir, prompt), prompt);
        if named_servers.iter().any(|server| server.providers.contains(&ProviderId::Grok)) && !(self.backend_factory)(ProviderId::Grok).supports_mcp() {
            named_servers.iter_mut().for_each(|server| server.providers.retain(|provider| *provider != ProviderId::Grok));
        }
        self.named_mcp = named_servers.iter().map(|s| s.name.clone()).collect();
        let user_pinned = pin_origin == PinOrigin::User && !matches!(pin, Pin::Auto);
        if pin_origin == PinOrigin::User {
            if let Pin::Model(p, id) = &pin {
                if !self.sees_attached(*p, id) {
                    return Err(NoRoute::PinUnusable { what: format!("pinned {id} cannot be used: it cannot see the attached images") });
                }
            }
            let pinned = pin.provider();
            if let Some((p, why)) = pinned.and_then(|p| Some((p, self.runtime.pin_exclusion(p, now)?))) {
                return Err(NoRoute::PinUnusable { what: format!("pinned provider {p} cannot be used: {why}") });
            }
            if let Pin::Model(p, id) = &pin {
                if self.runtime.model_switched_off(*p, id) {
                    return Err(NoRoute::PinUnusable {
                        what: format!("pinned model {p}:{id} cannot be used: you turned it off; /model {p}:{id} on turns it back on"),
                    });
                }
            }
            if let Some(steered) = base.steered_off.filter(|p| pinned == Some(*p)) {
                return Err(NoRoute::PinUnusable {
                    what: format!(
                        "pinned {steered} was rerouted by its backend (the AI Controller served a different model); /model {} again to retry it, or use /model auto or pick another provider",
                        pin
                    ),
                });
            }
        }
        let team_pin_reachable = match (&pin, pin_origin) {
            (Pin::Provider(p), PinOrigin::Team) => usable.has_provider(*p).then_some(*p),
            (Pin::Model(p, id), PinOrigin::Team) => {
                catalog::find(*p, id).is_some_and(|spec| usable.contains(spec)).then_some(*p)
            }
            _ => None,
        };
        let team_pin_failed = attempts > 0 && team_pin_reachable.is_none() && pin_origin == PinOrigin::Team && !matches!(pin, Pin::Auto);
        let catch_ups = self.privacy_catch_ups(&usable);
        let turn = TurnFacts {
            root: &self.dir,
            prompt,
            catch_ups: &catch_ups,
            task: signals.filter(|s| s.source == SignalSource::Jev).map(|s| s.task),
            attached: &self.images,
            pinned: !matches!(pin, Pin::Auto) && pin_origin == PinOrigin::User,
            attempts,
        };
        self.guards.set_fundings(self.runtime.fundings.clone());
        let restricted = self.guards.restrict(&usable, &turn).map_err(|why| NoRoute::Refused { why })?;
        if attempts == 0 {
            self.guards.audit_blocked(&restricted.blocked, now);
        }
        if let Some((p, why)) = asks_pin.as_ref().or(Some(&pin).filter(|_| pin_origin == PinOrigin::User)).filter(|_| !routes_itself).and_then(Pin::provider).and_then(|p| restricted.blocked.iter().find(|(b, _)| *b == p)) {
            return Err(NoRoute::PinUnusable { what: format!("your privacy rules keep this turn from {p}: {why}") });
        }
        let kept_from_own = restricted.blocked.iter().find(|(p, _)| attempts == 0 && self.sessions.own_chat_of(*p).is_some());
        let kept_from_own = kept_from_own.map(|(p, why)| format!("your privacy rules keep this chat from {p}: {why}"));
        if attempts == 0 {
            self.kept_from_own.clone_from(&kept_from_own);
        }
        let (usable, rule_notes) = (restricted.usable, restricted.notes);
        let context_tokens = (self.sessions.context_tokens_estimate() as u64).max(self.last_context_tokens);
        let reserves = self.outgoing_reserves(&usable, prompt, context_tokens);
        let usable = usable.with_reserves(reserves);
        let names_of = |servers: &[mcp_access::McpAccess]| servers.iter().map(|server| server.name.clone()).collect::<Vec<_>>().join(", ");
        let asked_for: Vec<mcp_access::McpAccess> = named_servers.iter().filter(|server| server.is_asked_for(prompt)).cloned().collect();
        let having = [&named_servers, &asked_for].map(|servers| {
            (names_of(servers), usable.filter(|provider, _| !servers.is_empty() && servers.iter().all(|server| server.providers.contains(&provider))))
        });
        let who_has = having.iter().find(|(_, models)| !models.is_empty());
        let preferred = who_has.map(|(_, models)| models);
        let plan = |p: ProviderId| self.runtime.plan_utilization(p);
        let headroom = |p: ProviderId| self.runtime.expiring_headroom(p);
        let input = RouteInput {
            signals,
            prompt_words: prompt.split_whitespace().count(),
            pin: &pin,
            usable: &usable,
            allow: &self.runtime.allow,
            overrides: &self.runtime.overrides,
            context_tokens,
            plan_utilization: &plan,
            expiring_headroom: &headroom,
            now_ms: now,
            records: self.quality.learn.then(|| &self.quality.past.get().records).filter(|r| !r.is_empty()),
            video: routing::situation::mentions_video(prompt),
            setback: self.quality.prior.as_ref().and_then(setback_of),
            defer_upgrades: matches!(self.effort, crate::domain::effort::EffortSetting::Auto | crate::domain::effort::EffortSetting::Fixed(kael_backend::Effort::High))
                && !kael_shared::domain::switch::switched_off(self.host.env(UPGRADE_WAITS_SETTING).as_deref()),
            minimum_tier: self.quality.retry_floor,
        };
        let mut state = base.clone();
        if
            state.warm
                .as_ref()
                .is_some_and(|w| w.backend != self.runtime.fundings.identity(w.provider))
        {
            state.warm = None;
        }
        let (decision, input, team_note) = match team_pin_reachable {
            Some(p) if !usable.has_provider(p) => {
                let note = format!("{} pin to {pin} skipped: your routing rules exclude {p}", self.team_file());
                let auto = RouteInput { pin: &Pin::Auto, ..input };
                let (decision, input) = decide_preferring_mcp(&mut state, auto, preferred)?;
                (decision, input, Some(note))
            }
            Some(_) => match routing::decide(&mut state, &input) {
                Err(NoRoute::PinUnusable { what }) => {
                    state = base.clone();
                    let auto = RouteInput { pin: &Pin::Auto, ..input };
                    let (decision, input) = decide_preferring_mcp(&mut state, auto, preferred)?;
                    (decision, input, Some(format!("{} pin skipped: {what}", self.team_file())))
                }
                decided => (decided?, input, Some(format!("pinned by {}", self.team_file()))),
            },
            None if team_pin_failed => {
                let note = format!("{} pin to {pin} skipped: it failed this turn", self.team_file());
                let auto = RouteInput { pin: &Pin::Auto, ..input };
                let (decision, input) = decide_preferring_mcp(&mut state, auto, preferred)?;
                (decision, input, Some(note))
            }
            None => {
                let (decision, input) = decide_preferring_mcp(&mut state, input, preferred)?;
                (decision, input, None)
            }
        };
        let plan = self.plan_orchestration(prompt, signals, &decision, &input, base);
        if self.collects_work() && matches!(plan.outcome, kael_orchestration::domain::orchestration_gate::Outcome::Unavailable(_)) {
            return Err(NoRoute::NothingUsable { task: decision.task });
        }
        let without_go = self.has_go_key() && self.security_here(judged, signals).is_some();
        let team = self.team_score(signals, &decision, &plan);
        let team_notice = plan.notice();
        let Applied { spec, reason, mcp, planner_note, grill } = self.apply_orchestration(plan, &decision, &conversation, without_go);
        let mcp_note = (!named_servers.is_empty()).then(|| {
            let names = who_has.map_or_else(|| names_of(&named_servers), |(names, _)| names.clone());
            if !matches!(input.pin, Pin::Auto) {
                let kept = if user_pinned { "your pin kept" } else { "team pin kept" };
                format!("MCP: {names} ({kept})")
            } else if preferred.is_some_and(|models| models.contains(spec)) {
                let without: Vec<_> = named_servers.iter().filter(|server| !server.providers.contains(&spec.provider)).cloned().collect();
                let end = if without.is_empty() { String::new() } else { format!("; {} has no {}", spec.provider, names_of(&without)) };
                format!("MCP: {names}{end}")
            } else if failed.is_some() {
                format!("MCP: no other provider that can take this turn has {names}; routing normally")
            } else {
                format!("MCP: no eligible provider is configured for {names}; routing normally")
            }
        });
        let intent = match (&set_aside, after_failure) {
            (Some(note), _) => std::iter::once(note.clone()).chain(self.asked.avoid_clauses()).collect(),
            (None, Some(failed)) => std::iter::once(format!("{failed}: continuing on {}", spec.id)).chain(self.asked.avoid_clauses()).collect(),
            (None, None) if self.collects_work() => self.asked.avoid_clauses(),
            (None, None) => self.asked.clauses(),
        };
        let notes: Vec<String> = team_note.into_iter().chain(kept_note).chain(kept_from_own).chain(rule_notes).chain(mcp_note).collect();
        let reason = if notes.is_empty() { reason } else { format!("{reason}; {}", notes.join("; ")) };
        let reason = asked_first(&reason, &intent);
        let facts = RouteFacts {
            provider: spec.provider.to_string(),
            model: spec.id.to_string(),
            task: learned_task(decision.task, signals).to_string(),
            reason: reason.clone(),
            switched_provider: decision.switched_provider,
            dropped_tier: decision.dropped_tier,
            team,
        };
        let effort = EffortFacts {
            tier: spec.tier,
            task: decision.judged.then_some(decision.task),
            very_hard: decision.very_hard,
            follow_up: decision.follow_up,
            lift: if spec.tier < decision.task.needed_tier() { 2 } else { lift_for(decision.adjustment) },
            previous: self.last_effort,
        };
        let shaped_by: Vec<&str> = decision.shaped_by.iter().map(|s| s.as_str())
            .chain((attempts > 0).then_some("failover"))
            .chain((team_pin_reachable.is_some() || team_pin_failed).then_some("team_pin"))
            .chain(preferred.filter(|models| models.contains(spec)).map(|_| "mcp"))
            .chain(mcp.is_some().then_some("orchestrated"))
            .collect();
        let route = self.route_note(decision.rule.as_str(), &shaped_by, decision.task.as_str(), super::route_note::confidence_in(decision.task, signals), now);
        Ok(Chosen { spec, reason, facts, state, legacy_tier: None, mcp, planner_note, grill, notice: set_aside.into_iter().chain(team_notice).reduce(|all, more| format!("{all}\n{more}")).filter(|_| attempts == 0), effort, route })
    }

    /// Per usable provider, the tokens its request adds to the session's size `shared_tokens`
    /// (see [`Outgoing::reserve`]), counted at that provider's own characters per token.
    pub(super) fn outgoing_reserves(
        &self,
        usable: &catalog::Usable,
        prompt: &str,
        shared_tokens: u64
    ) -> HashMap<ProviderId, u64> {
        let session_chars = self.sessions.context_chars();
        let prompt_chars = prompt.chars().count();
        kael_shared::ALL_PROVIDERS
            .into_iter()
            .filter(|p| usable.has_provider(*p))
            .map(|p| {
                let request = Outgoing {
                    session_chars,
                    shared_tokens,
                    prompt_chars,
                    catch_up: self.sessions.missed_turns(p) > 0,
                };
                (p, request.reserve(self.ratios.get(p)))
            })
            .collect()
    }

    /// What each usable provider would get with the prompt: the plan beside the chat, and when it
    /// is behind what it would be caught up with (the same text prompt_for sends, git status
    /// included), for the privacy check; only worth building
    /// when a rule could match it. The git status it read is kept, so what was checked is
    /// what is sent.
    fn privacy_catch_ups(&mut self, usable: &catalog::Usable) -> CatchUps {
        let usable: Vec<ProviderId> = kael_shared::ALL_PROVIDERS.into_iter().filter(|p| usable.has_provider(*p)).collect();
        self.privacy_catch_ups_for(usable)
    }

    /// Whether the privacy rules let `provider` have what it would be caught up with now.
    pub(super) fn may_have_the_chat(&mut self, provider: ProviderId) -> bool {
        let catch_ups = self.privacy_catch_ups_for([provider]);
        catch_ups.refused.is_empty() && catch_ups.texts.iter().all(|(p, text)| self.guards.text_permitted(&self.dir, text, *p))
    }

    /// [`Engine::privacy_catch_ups`] for these providers. One that is to copy the chat of its own
    /// app gets all of that, whether in the copy or as text, and in the copy also all its tools got.
    /// A turn's answer can have what was in a file that the text does not name, so whoever is told
    /// of the conversation is checked for the files of all its turns too.
    pub(super) fn privacy_catch_ups_for(&mut self, providers: impl IntoIterator<Item = ProviderId>) -> CatchUps {
        if self.guards.privacy.rule_count() == 0 {
            return CatchUps::default();
        }
        let providers: Vec<ProviderId> = providers.into_iter().collect();
        let plan = self.plan_text();
        let mut texts: Vec<(ProviderId, String)> = providers.iter().filter(|_| !plan.is_empty()).map(|p| (*p, plan.clone())).collect();
        let mut refused = Vec::new();
        for p in &providers {
            let copied = self.sessions.own_chat_of(*p).and_then(|chat| self.session_store.own_chat_now(chat, &self.dir));
            if let Some(chat) = copied {
                refused.extend(self.guards.verdict_on_files(&self.dir, [(*p, &chat.files)]).denial(*p).map(|why| (*p, why)));
            }
            texts.extend(self.sessions.own_chat_transcript(*p).map(|text| (*p, text)));
        }
        let told: Vec<ProviderId> = providers.iter().copied().filter(|p| self.sessions.is_to_be_told(*p)).collect();
        if !told.is_empty() && self.sessions.files_of_turns().next().is_some() {
            let verdict = self.guards.verdict_on_files(&self.dir, self.sessions.files_of_turns());
            refused.extend(told.into_iter().filter_map(|p| Some((p, verdict.denial(p)?))));
        }
        let behind: Vec<ProviderId> = providers.into_iter().filter(|p| self.sessions.missed_turns(*p) > 0).collect();
        if !behind.is_empty() {
            let git = (self.git_status)(&self.dir);
            texts.extend(behind.into_iter().filter_map(|p| self.sessions.catch_up(p, &git, CATCH_UP_TOKENS).map(|t| (p, t))));
            self.git_snapshot = Some(git);
        }
        CatchUps { texts, refused }
    }

    /// Routing off: no judged task, only the upgrade-now, downgrade-slowly tier rule over the
    /// models every ready provider has. Each tier is a ladder of models from any provider, best
    /// measured first ([`catalog::tier_ladder`]); no provider is preferred. A `/model` pin of a
    /// model, or of a provider (its best model of the tier), wins while it can run. A model that
    /// failed this turn (`excluded`) gives way to the next one of the same tier, then the tiers
    /// above, then below, never the light tier unless it was chosen; with none left, nothing is
    /// usable (with no judged task: routing off does not judge one). `refused` says why the pin
    /// cannot be used, when a rule keeps the turn from it.
    fn legacy_choice(&mut self, want: &CodeWant, base: &RoutingState, (pin, origin): (&Pin, PinOrigin), refused: Option<String>, excluded: &HashSet<(ProviderId, String)>, usable: &catalog::Usable) -> Result<Chosen, NoRoute> {
        let allow = self.runtime.allow;
        let context_tokens = (self.sessions.context_tokens_estimate() as u64).max(self.last_context_tokens);
        let open = |s: &ModelSpec| {
            usable.contains(s) && allow.permits(s.billing) && usable.fits(s, context_tokens) && !excluded.contains(&(s.provider, s.id.to_string()))
        };
        let (tier, tier_why) = self.sticky.decide(want, self.downgrade_after);
        let at = tier.min(LADDER_TIERS.len() - 1);
        let rungs = || (at..LADDER_TIERS.len()).chain((1..at).rev()).flat_map(|i| catalog::tier_ladder(LADDER_TIERS[i]));
        let pinned = match pin {
            Pin::Model(p, id) => find(*p, id).filter(|s| open(s)),
            Pin::Provider(p) => rungs().find(|s| s.provider == *p && open(s)),
            Pin::Auto => None,
        };
        let ignored = match (pin, pinned) {
            (Pin::Provider(_) | Pin::Model(..), None) => format!(" (pin {pin} ignored: {})", refused.as_deref().unwrap_or("routing is off and it can't take this turn")),
            _ => String::new(),
        };
        let (spec, why) = match pinned {
            Some(spec) => match origin {
                PinOrigin::User if self.asked.want().is_some() => (spec, "asked for in your message".to_string()),
                PinOrigin::User => (spec, "pinned with /model".to_string()),
                PinOrigin::Team => (spec, format!("pinned by {}", self.team_file())),
            },
            None => (rungs().find(|s| open(s)).ok_or(NoRoute::NothingUsable { task: catalog::TaskType::Unclear })?, tier_why),
        };
        let legacy_tier = LADDER_TIERS.iter().position(|t| *t == spec.tier);
        let asked: String = self.asked.clauses().iter().map(|c| format!("; {c}")).collect();
        let reason = format!("{} {} — {why}{ignored}{asked}", spec.provider, spec.id);
        let facts = RouteFacts {
            provider: spec.provider.to_string(),
            model: spec.id.to_string(),
            reason: reason.clone(),
            ..RouteFacts::default()
        };
        let route = self.route_note(super::route_note::LEGACY_RULE, &[], "", None, (self.now)());
        Ok(Chosen { spec, reason, facts, state: base.clone(), legacy_tier, mcp: None, planner_note: None, grill: crate::domain::team_choice::GrillPick::Off, notice: None, effort: EffortFacts::of_tier(spec.tier), route })
    }

}

/// The reason with what the person asked right after its first clause (the task), so the
/// route line shows it even when the rest is cut to the terminal's width.
fn asked_first(reason: &str, asked: &[String]) -> String {
    if asked.is_empty() {
        return reason.to_string();
    }
    let (head, tail) = reason.split_once("; ").map_or((reason, None), |(head, tail)| (head, Some(tail)));
    [head.to_string()].into_iter().chain(asked.iter().cloned()).chain(tail.map(str::to_string)).collect::<Vec<_>>().join("; ")
}

/// Why a pin cannot run, without the words for a `/model` pin: `pinned provider codex
/// cannot be used: not logged in` becomes `not logged in`. One clause of the route line,
/// so it holds no `; `.
pub(super) fn plain_reason(what: &str) -> String {
    let reason = what.split_once("cannot be used: ").map_or(what, |(_, why)| why);
    let reason = reason.strip_suffix(ANOTHER_WAY).unwrap_or(reason);
    reason.strip_prefix("pinned ").unwrap_or(reason).replace("; ", ", ")
}

/// The task a turn is filed under for learned routing: a keyword guess from the local rules is
/// filed as Unclear, as a turn without Jev always was, so it never counts as Jev's evidence. The
/// security rule is a hard rule, not a guess, and keeps its label.
fn learned_task(task: TaskType, signals: Option<&Signals>) -> TaskType {
    match signals {
        Some(s) if s.source == SignalSource::LocalRules && task != TaskType::Security => TaskType::Unclear,
        _ => task,
    }
}

/// An MCP preference only narrows automatic routing when the preferred models can actually
/// serve the turn. Use the full eligible pool otherwise, without changing the routing state.
fn decide_preferring_mcp<'a>(
    state: &mut RoutingState,
    input: RouteInput<'a>,
    preferred: Option<&'a catalog::Usable>,
) -> Result<(RouteDecision, RouteInput<'a>), NoRoute> {
    if let Some(usable) = preferred.filter(|_| matches!(input.pin, Pin::Auto)) {
        let preferred = RouteInput { usable, ..input };
        let mut trial = state.clone();
        match routing::decide(&mut trial, &preferred) {
            Ok(decision) => {
                *state = trial;
                return Ok((decision, preferred));
            }
            Err(NoRoute::NothingUsable { .. }) => {}
            Err(other) => return Err(other),
        }
    }
    Ok((routing::decide(state, &input)?, input))
}

#[cfg(test)]
mod learned_task_tests {
    use super::*;
    use kael_judgment::domain::orchestration::Orchestration;
    use kael_judgment::domain::security::Security;

    fn signals(source: SignalSource) -> Signals {
        Signals {
            source,
            task: TaskType::Explain,
            task_confidence: 0.75,
            very_hard_p: 0.0,
            security_p: 0.0,
            edit_p: 0.1,
            continues_p: 0.3,
            correction_p: None,
            orchestration: Orchestration::default(),
            security_keywords: Security::None,
        }
    }

    #[test]
    fn a_local_rules_guess_is_filed_as_unclear_but_jev_and_the_security_rule_keep_their_label() {
        assert_eq!(learned_task(TaskType::Explain, Some(&signals(SignalSource::LocalRules))), TaskType::Unclear);
        assert_eq!(learned_task(TaskType::Security, Some(&signals(SignalSource::LocalRules))), TaskType::Security);
        assert_eq!(learned_task(TaskType::Explain, Some(&signals(SignalSource::Jev))), TaskType::Explain);
        assert_eq!(learned_task(TaskType::Feature, None), TaskType::Feature);
    }
}
