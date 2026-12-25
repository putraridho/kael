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
use kael_session::domain::session_name::{clean_generated_name, naming_request, provisional_name, NameSource};
use kael_shared::domain::secrets::SecretKind;
use kael_shared::{Measurement, Usage};

use crate::application::guards::TurnFacts;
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

/// What asking a model for a name from the whole chat came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskedName {
    /// The name it wrote; the session does not have it yet ([`Engine::take_asked_name`]).
    Written(String),
    /// No model was asked or none wrote one, and why.
    None(NoName),
}

/// Why there is no name from the whole chat. The session keeps the one it has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoName {
    /// Nothing is answered yet.
    NothingAnswered,
    /// Part of the chat ran on the uncensored model: no other model is asked about it.
    Uncensored,
    /// The privacy rules keep the chat from every model that could be asked, and what they say.
    Private(String),
    /// No model that writes names is usable now.
    NoModel,
    /// Every model asked failed: what the first one said.
    Failed(String),
}

/// What became of a name a model wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NewName {
    /// The session is called that now; the name it had.
    Taken { was: Option<String> },
    /// It is the name the session has.
    Same,
    /// The person named the session themselves meanwhile: theirs stays.
    NamedMeanwhile,
    /// Another conversation is open here: whether the one the name is for has it now.
    Elsewhere { named: bool },
}

/// What a naming model is asked, and which secrets were blanked to put it together.
struct NameRequest {
    text: String,
    blanked: Vec<SecretKind>,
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
        let Some((first_message, first_answer)) = self.sessions.first_exchange().map(|(p, r)| (p.to_string(), r.to_string())) else {
            return Naming::NotNeeded;
        };
        if self.sessions.name().is_none() {
            if let Some(name) = provisional_name(&first_message) {
                self.sessions.offer_name(&name, NameSource::FirstMessage);
            }
        }
        let request = NameRequest { text: naming_request(&first_message, &first_answer), blanked: Vec::new() };
        let candidates = if self.ran_uncensored() { Vec::new() } else { self.naming_candidates(&request.text).unwrap_or_default() };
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
    pub async fn ask_for_a_name(&mut self, asking: impl FnOnce()) -> AskedName {
        let mut blanked = Vec::new();
        let text = self.sessions.whole_chat_request(|text| {
            let masked = self.guards.prepared(text);
            blanked.extend(masked.redacted);
            masked.prompt
        });
        let Some(text) = text else { return AskedName::None(NoName::NothingAnswered) };
        if self.ran_uncensored() {
            return AskedName::None(NoName::Uncensored);
        }
        let candidates = match self.naming_candidates(&self.sessions.whole_text()) {
            Ok(candidates) if candidates.is_empty() => return AskedName::None(NoName::NoModel),
            Ok(candidates) => candidates,
            Err(refused) => return AskedName::None(NoName::Private(refused)),
        };
        asking();
        match self.first_name(candidates, &NameRequest { text, blanked }).await {
            Ok(name) => AskedName::Written(name),
            Err(failures) => AskedName::None(NoName::Failed(failures.into_iter().next().unwrap_or_default())),
        }
    }

    /// Give the conversation the `name` that `copy` asked a model for ([`Engine::ask_for_a_name`]),
    /// in place of any but one the person gave it since the copy was made. An engine that is a copy
    /// itself saves nothing: the session does once it takes in what was set.
    /// One compacted since is saved again only with its next message, so its file gets the name too.
    pub fn take_asked_name(&mut self, copy: &Self, name: &str) -> NewName {
        let there = || copy.session_file.as_deref().is_some_and(|path| self.name_left_session(path, |left| left.take_asked_name(name, copy.sessions.full_name())));
        if self.conversation_key() != copy.conversation_key() {
            return NewName::Elsewhere { named: there() };
        }
        if self.sessions.turns() == 0 {
            there();
        }
        if self.sessions.name() == Some(name) {
            return NewName::Same;
        }
        let was = self.sessions.name().map(String::from);
        if !self.sessions.take_asked_name(name, copy.sessions.full_name()) {
            return NewName::NamedMeanwhile;
        }
        self.save_quietly();
        NewName::Taken { was }
    }

    /// Count what the naming requests of `copy` used.
    pub fn take_naming_spend(&mut self, copy: &Self) {
        for (spec, usage) in &copy.naming_spend {
            self.guards.record_spend(spec.provider, spec.id, usage);
        }
    }

    /// The first name one of `candidates` writes, or what each of them failed with.
    async fn first_name(&mut self, candidates: Vec<&'static ModelSpec>, request: &NameRequest) -> Result<String, Vec<String>> {
        let mut failures = Vec::new();
        for spec in candidates.into_iter().take(NAMING_ATTEMPTS) {
            match self.ask_for_name(spec, request).await {
                Ok(name) => return Ok(name),
                Err(why) => failures.push(format!("{} {}: {why}", spec.provider, spec.id)),
            }
        }
        Err(failures)
    }

    /// Whether part of the conversation ran on the uncensored model.
    fn ran_uncensored(&self) -> bool {
        self.sessions.providers_used().iter().any(|p| p.is_uncensored_host())
    }

    /// Take the name a copy of this engine asked a model for ([`Engine::name_session`] on
    /// [`Engine::beside`]) meanwhile, with what the request used, and save it: `None` when there is
    /// none or the person named the session. Once another conversation is open, the one that was
    /// left gets it, and `None` is the answer too.
    pub fn take_name(&mut self, copy: &Self) -> Option<&str> {
        self.take_naming_spend(copy);
        if copy.sessions.wants_generated_name() {
            return None;
        }
        let name = copy.sessions.name()?;
        if self.conversation_key() != copy.conversation_key() {
            self.name_left_session(copy.session_file.as_deref()?, |left| left.offer_name(name, NameSource::Generated));
            return None;
        }
        if !self.sessions.offer_name(name, NameSource::Generated) {
            return None;
        }
        self.save_quietly();
        self.sessions.name()
    }

    /// Name the saved session at `path`, which is not open here, with `named` (`false`: it keeps
    /// its name). `true` once it is saved with it.
    fn name_left_session(&self, path: &std::path::Path, named: impl FnOnce(&mut Sessions) -> bool) -> bool {
        let Some(state) = &self.persist else { return false };
        let Ok(mut saved) = self.session_store.load_path(&self.dir, path) else { return false };
        let revision = self.session_store.revision(path);
        named(&mut saved.sessions) && self.session_store.save_session(state, path, &saved, revision).is_ok()
    }

    /// The models that may be asked: usable now, and admitted by the privacy policy for a request
    /// about `text`. `Err` is what the policy says when it alone leaves none.
    fn naming_candidates(&self, text: &str) -> Result<Vec<&'static ModelSpec>, String> {
        let now = (self.now)();
        let usable = self.runtime.usable(now);
        let allow = self.runtime.allow;
        let turn = TurnFacts { root: &self.dir, prompt: text, catch_ups: &[], task: None, attached: &[], pinned: false, attempts: 0 };
        let verdict = self.guards.verdict(&turn);
        let ready = naming_candidates(&usable, |spec| allow.permits(spec.billing));
        let refused = ready.first().and_then(|spec| verdict.denial(spec.provider));
        let admitted: Vec<_> = ready.into_iter().filter(|spec| verdict.permits(spec.provider)).collect();
        match refused {
            Some(why) if admitted.is_empty() => Err(why),
            _ => Ok(admitted),
        }
    }

    /// One naming request to `spec`: plan mode, no saved CLI session, secrets blanked and
    /// audited and metered like any attempt.
    async fn ask_for_name(&mut self, spec: &'static ModelSpec, request: &NameRequest) -> Result<String, String> {
        let now = (self.now)();
        let sent = self.guards.outgoing_of_parts(&request.text, &request.blanked, spec.provider, spec.id, now).prompt;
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
