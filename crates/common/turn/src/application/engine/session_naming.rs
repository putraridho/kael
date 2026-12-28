//! Naming the session automatically: a provisional name from the first message at once, then
//! a name a cheap model writes from the first exchange, saved with the session. Every front end
//! (the terminal, `-p`, Flashboard, Turnout) gets the same name the same way; a name the person
//! gives is never replaced. When the person asks for a new name (`/rename` alone), the same models
//! write one from the whole chat, and it may take the place of any name.
//!
//! The naming call is an ordinary routed request under the session's rules: only usable
//! models, cheapest tier first; the privacy policy decides what may leave and to whom
//! (secrets blanked, the audit log told); a failure fails over to the next model. It runs in plan
//! mode with no saved CLI session, so it reads nothing and changes nothing, and it is metered.

use std::time::Duration;

use kael_approval::domain::mode::Mode;
use kael_backend::{self as backend, Event, TurnRequest};
use kael_catalog::domain::model_table::ModelSpec;
use kael_session::domain::session::Sessions;
use kael_session::domain::session_name::{clean_generated_name, naming_request, provisional_name, NameSource, NewName};
use kael_shared::{Measurement, ProviderId, Usage};

use crate::application::guards::{CatchUps, TurnFacts};
use crate::domain::naming_model::{naming_candidates, NAMING_REASON};
use super::Engine;

/// A naming attempt that has not answered by then is dropped and the next model is tried.
const NAMING_IDLE: Duration = Duration::from_secs(45);
/// At most this many models are asked for one name.
const NAMING_ATTEMPTS: usize = 3;

/// What naming came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Naming {
    /// The session was named; the text is the new name.
    Named(String),
    /// Nothing to do: the person named it, it is already named by a model, or nothing has
    /// been answered yet.
    NotNeeded,
    /// No model may be asked: none is usable, or the privacy policy keeps the exchange here.
    /// The provisional name stays.
    NoModel,
    /// Every model asked failed; the provisional name stays and a later turn tries again.
    Failed(String),
}

/// Why there is no name from the whole chat. The session keeps the one it has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoName {
    /// Nothing is answered yet.
    NothingAnswered,
    /// Nothing is asked since `/compact`.
    JustCompacted,
    /// Part of the chat ran on the uncensored model: no other model is asked about it.
    Uncensored,
    /// The privacy rules keep the chat from every model that could be asked, and what they say.
    Private(String),
    /// No model that writes names is usable now.
    NoModel,
    /// Every model asked failed: what the first one said.
    Failed(String),
}

/// Where a name a model wrote because the person asked for one went, and what became of it there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Landed {
    Here(NewName),
    /// Another conversation is open, so to the saved session of the one it is for; `None` when it
    /// could not be saved there.
    Left(Option<NewName>),
}

impl Engine {
    /// The provisional name, from the message the person is sending: given at once (no model),
    /// so the tab, the header and the session list never show a raw first line. Nothing happens
    /// when the session already has a name.
    pub fn name_from_first_message(&mut self, message: &str) -> Option<&str> {
        if self.sessions.name().is_none() {
            if let Some(name) = provisional_name(message) {
                self.sessions.offer_name(&name, NameSource::FirstMessage);
            }
        }
        self.sessions.name()
    }

    /// Whether a model should name the session now (see [`Engine::name_session`]).
    pub fn wants_session_name(&self) -> bool {
        self.sessions.wants_generated_name()
    }

    /// Ask a cheap model for the session's name and save it. Call between turns, with the
    /// engine idle: it runs one short read-only request. Safe to call after every turn: it only
    /// asks while the session still wants a name, and a failure leaves it to the next call.
    pub async fn name_session(&mut self) -> Naming {
        if !self.sessions.wants_generated_name() {
            return Naming::NotNeeded;
        }
        self.refresh_guards();
        let Some((first_message, first_answer)) = self.sessions.first_exchange().map(|(p, r)| (p.to_string(), r.to_string())) else {
            return Naming::NotNeeded;
        };
        if self.sessions.name().is_none() {
            if let Some(name) = provisional_name(&first_message) {
                self.sessions.offer_name(&name, NameSource::FirstMessage);
            }
        }
        let request = naming_request(&self.guards.blank_secrets(&first_message), &self.guards.blank_secrets(&first_answer));
        let candidates = if self.sessions.ran_uncensored() { Vec::new() } else { self.naming_candidates().await.unwrap_or_default() };
        if candidates.is_empty() {
            self.save_quietly();
            return Naming::NoModel;
        }
        let named = match self.first_name(candidates, &request).await {
            Ok(name) if self.sessions.offer_name(&name, NameSource::Generated) => Naming::Named(name),
            Ok(_) => return Naming::NotNeeded,
            Err(failures) => Naming::Failed(failures.join("; ")),
        };
        self.save_quietly();
        named
    }

    /// Ask a cheap model for a name from the whole chat, because the person asked for one
    /// (`/rename` alone). Call it on a copy ([`Engine::beside`]): the session takes the name with
    /// [`Engine::take_asked_name`]. `asking` is called once a model is to be asked.
    pub async fn ask_for_a_name(&mut self, asking: impl FnOnce()) -> Result<String, NoName> {
        let Some(request) = self.sessions.whole_chat_request(|text| self.guards.blank_secrets(text)) else {
            let compacted = self.sessions.turns() == 0 && self.sessions.carries_on().is_some();
            return Err(if compacted { NoName::JustCompacted } else { NoName::NothingAnswered });
        };
        if self.sessions.ran_uncensored() {
            return Err(NoName::Uncensored);
        }
        let candidates = self.naming_candidates().await.map_err(NoName::Private)?;
        if candidates.is_empty() {
            return Err(NoName::NoModel);
        }
        asking();
        self.first_name(candidates, &request).await.map_err(|failures| NoName::Failed(failures.into_iter().next().unwrap_or_default()))
    }

    /// Give the conversation the `name` that `copy` asked a model for ([`Engine::ask_for_a_name`]),
    /// in place of any but one the person gave it since the copy was made. [`Engine::save_name`] then
    /// saves it with the conversation that is open here.
    pub fn take_asked_name(&mut self, copy: &Self, name: &str) -> Landed {
        let was = copy.sessions.full_name();
        if !self.chat().is(&copy.chat()) {
            return Landed::Left(self.name_left_session(copy, |left| left.take_asked_name(name, was)));
        }
        Landed::Here(self.sessions.take_asked_name(name, was))
    }

    /// Count what the naming requests of `copy` used.
    pub fn take_naming_spend(&mut self, copy: &Self) {
        for (spec, usage) in &copy.naming_spend {
            self.guards.record_spend(spec.provider, spec.id, usage);
        }
    }

    /// The first name one of `candidates` writes, or what each of them failed with.
    async fn first_name(&mut self, candidates: Vec<&'static ModelSpec>, request: &str) -> Result<String, Vec<String>> {
        let mut failures = Vec::new();
        for spec in candidates.into_iter().take(NAMING_ATTEMPTS) {
            match self.ask_for_name(spec, request).await {
                Ok(name) => return Ok(name),
                Err(why) => failures.push(format!("{} {}: {why}", spec.provider, spec.id)),
            }
        }
        Err(failures)
    }

    /// Take the name a copy of this engine asked a model for ([`Engine::name_session`] on
    /// [`Engine::beside`]) meanwhile, with what the request used, and save it: `None` when there is
    /// none or the person named the session. A saved session that they named meanwhile, before it was
    /// compacted or in another Kael, keeps that name. Once another conversation is open, the one that was
    /// left gets it, and `None` is the answer too.
    pub fn take_name(&mut self, copy: &Self) -> Option<&str> {
        self.take_naming_spend(copy);
        if copy.sessions.wants_generated_name() {
            return None;
        }
        let name = copy.sessions.name()?;
        if !self.chat().is(&copy.chat()) {
            self.name_left_session(copy, |left| left.offer_name(name, NameSource::Generated));
            return None;
        }
        if !self.sessions.offer_name(name, NameSource::Generated) {
            return None;
        }
        let _ = self.save_name_by(&mut |saved| {
            saved.offer_name(name, NameSource::Generated);
        });
        self.sessions.name()
    }

    /// Have `rename` name the saved session of the conversation `copy` was made of, which is not open
    /// here. `None` when it is not saved.
    fn name_left_session<T>(&self, copy: &Self, mut rename: impl FnMut(&mut Sessions) -> T) -> Option<T> {
        let mut done = None;
        let named = self.session_store.name_in(self.persist.as_ref()?, copy.chat().file.as_ref()?, &mut |left| done = Some(rename(left)));
        done.filter(|_| named.is_ok())
    }

    /// The models that may be asked: usable now, and admitted by the privacy policy for all of the
    /// chat. `Err` is what the policy says when it alone leaves none. A long chat takes seconds to
    /// check, so whoever quits can stop it between two turns. OpenCode Go names only a chat that it
    /// took part in and that had no security work.
    async fn naming_candidates(&mut self) -> Result<Vec<&'static ModelSpec>, String> {
        let now = (self.now)();
        let usable = self.runtime.usable(now);
        let allow = self.runtime.allow;
        let go = self.sessions.security().is_none() && self.sessions.providers_used().contains(&ProviderId::OpenCodeGo);
        let mut admitted = naming_candidates(&usable, |spec| allow.permits(spec.billing) && (go || spec.provider != ProviderId::OpenCodeGo));
        let mut refused = None;
        let files = self.guards.verdict_on_files(&self.dir, &self.sessions.files());
        admitted.retain(|spec| {
            let denial = files.denial(spec.provider);
            let keep = denial.is_none();
            refused = refused.take().or(denial);
            keep
        });
        for text in self.sessions.whole_text() {
            tokio::task::yield_now().await;
            let turn = TurnFacts { root: &self.dir, prompt: &text, catch_ups: &CatchUps::default(), task: None, attached: &[], pinned: false, attempts: 0 };
            let verdict = self.guards.verdict(&turn);
            admitted.retain(|spec| {
                let denial = verdict.denial(spec.provider);
                let keep = denial.is_none();
                refused = refused.take().or(denial);
                keep
            });
        }
        match refused {
            Some(why) if admitted.is_empty() => Err(why),
            _ => Ok(admitted),
        }
    }

    /// One naming request to `spec`: plan mode, no saved CLI session, secrets blanked and
    /// audited and metered like any attempt.
    async fn ask_for_name(&mut self, spec: &'static ModelSpec, request: &str) -> Result<String, String> {
        let now = (self.now)();
        let sent = self.guards.outgoing_of_blanked(request, spec.provider, spec.id, now).prompt;
        let mut cli = (self.backend_factory)(spec.provider);
        cli.set_effort(kael_backend::Effort::Low);
        let req = TurnRequest {
            dir: self.host.temp_dir(),
            model: spec.id.to_string(),
            prompt: sent,
            images: Vec::new(),
            session_id: None,
            mode: Mode::Plan,
            trust_project_settings: false,
            extra_dirs: Vec::new(),
        };
        let runtime = &mut self.runtime;
        let mut on_event = |e: &Event| {
            if let Event::Plan(plan) = e {
                runtime.note_plan(spec.provider, plan.clone());
            }
        };
        let started = (self.now)();
        let result = backend::run_turn(&*cli, &req, NAMING_IDLE, &mut on_event).await;
        self.log_naming(spec, &result, (self.now)().saturating_sub(started));
        let usage = match &result {
            Ok(out) => out.usage,
            Err(e) => e.usage.unwrap_or(Usage { measurement: Measurement::Unavailable, ..Usage::default() }),
        };
        self.guards.record_spend(spec.provider, spec.id, &usage);
        self.naming_spend.push((spec, usage));
        let now = (self.now)();
        match result {
            Ok(out) => {
                self.runtime.note_success(spec.provider, now);
                clean_generated_name(&out.text).ok_or_else(|| "no usable name in the answer".to_string())
            }
            Err(e) => {
                let mut excluded = std::collections::HashSet::new();
                let _ = self.runtime.react(spec.provider, spec.id, &e, &mut excluded, now);
                Err(e.message)
            }
        }
    }

    /// A naming request is an attempt like any other in the turn log, so its cost and its
    /// failures are seen; its reason says what it was.
    fn log_naming(&self, spec: &ModelSpec, result: &Result<kael_backend::TurnOutcome, kael_backend::TurnError>, wall_ms: u64) {
        let Some(path) = &self.turn_log else { return };
        let row = crate::application::ports::AttemptRow {
            provider: spec.provider,
            model: spec.id,
            session: None,
            conversation: self.conversation_ms,
            reason: NAMING_REASON,
            jev: &serde_json::Value::Null,
            result,
            wall_ms,
            attempt: 1,
            orchestrated: false,
            cancelled: false,
            notes: &[],
            surface: self.surface,
            trial: Default::default(),
        };
        self.turn_log_writer.append(path, &row);
    }
}
