//! A model or provider the person names in a message: "use claude", "review this with opus",
//! "don't use codex", "pakai gemini aja", "jangan pakai claude". It holds for that one turn,
//! or for the rest of the session when the message says so ("from now on use codex", "never
//! use claude", "mulai sekarang pakai codex"); "back to auto", "you choose" or "lupakan" hands
//! routing back. The `/model` pin is not touched.
//!
//! Prompts often only *mention* a provider ("fix the integration with claude"), so a name
//! counts only inside an instruction: a routing phrase that starts a clause, or one that
//! ends a sentence. Quoted text, code, pastes and `>` lines are never read, and a question
//! counts only when it is a polite request ("can you use codex?").

mod doubt;
mod grammar;
mod idioms;
mod shape;
mod target;
mod team;
#[cfg(test)]
mod tests;
mod vocabulary;

use kael_catalog::domain::model_table::models;
use kael_shared::ProviderId;

use crate::domain::decide::Pin;
pub use team::TeamAsk;
use grammar::{prose, read_sentence, sentences, Ask, Directive};

/// A provider, model or model family the person ruled out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Avoided {
    /// The provider, and its maker's models that another provider serves: "claude" also rules
    /// out Antigravity's Claude models.
    Provider(ProviderId),
    /// One model, and its effort variants: `claude-opus-5-5` also rules out
    /// `claude-opus-5-5-high`.
    Model(ProviderId, String),
    /// Every model of a family, any version on any provider: "opus".
    Family(String),
    /// Everything this pin cannot run: "only claude".
    AllBut(Pin),
}

impl Avoided {
    /// The same target as a pin names, ruled out.
    pub fn of(pin: &Pin) -> Option<Self> {
        match pin {
            Pin::Auto => None,
            Pin::Provider(p) => Some(Self::Provider(*p)),
            Pin::Model(p, id) => Some(Self::Model(*p, id.clone())),
        }
    }

    /// As one word without a comma: `codex`, `codex:gpt-6.1-sol`, `family=opus`, `only=claude`.
    pub(crate) fn word(&self) -> String {
        match self {
            Self::Provider(p) => p.to_string(),
            Self::Model(p, id) => format!("{p}:{id}"),
            Self::Family(family) => format!("family={family}"),
            Self::AllBut(pin) => format!("only={}", Self::of(pin).map(|a| a.word()).unwrap_or_default()),
        }
    }

    /// What [`Avoided::word`] wrote; `None` for anything else.
    pub(crate) fn from_word(word: &str) -> Option<Self> {
        if let Some(family) = word.strip_prefix("family=") {
            return Some(Self::Family(family.to_string()));
        }
        let target = word.strip_prefix("only=").unwrap_or(word);
        let pin = match target.split_once(':') {
            Some((p, id)) => Pin::Model(p.parse().ok()?, id.to_string()),
            None => Pin::Provider(target.parse().ok()?),
        };
        if word.starts_with("only=") { Some(Self::AllBut(pin)) } else { Self::of(&pin) }
    }

    /// Whether this rules out the model `id` of `provider`.
    pub fn covers(&self, provider: ProviderId, id: &str) -> bool {
        match self {
            Self::Provider(p) => *p == provider || maker(id) == Some(*p),
            Self::Model(p, model) => {
                (*p == provider && model == id)
                    || id.strip_prefix(model.as_str()).and_then(|rest| rest.strip_prefix('-')).is_some_and(|e| vocabulary::EFFORTS.contains(&e))
            }
            Self::Family(family) => id.split('-').any(|part| part == family),
            Self::AllBut(pin) => !runs(pin, provider, id),
        }
    }

    /// Whether this rules out every model `pin` could run.
    pub fn covers_pin(&self, pin: &Pin) -> bool {
        match pin {
            Pin::Auto => false,
            Pin::Model(p, id) => self.covers(*p, id),
            Pin::Provider(p) => every_model_of(*p).all(|id| self.covers(*p, id)),
        }
    }
}

impl std::fmt::Display for Avoided {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Provider(p) => write!(f, "{p}"),
            Self::Model(_, id) => f.write_str(id),
            Self::Family(family) => f.write_str(family),
            Self::AllBut(pin) => write!(f, "anything but {}", named(pin)),
        }
    }
}

/// A pin in the person's words: the provider, or the model's id.
pub fn named(pin: &Pin) -> String {
    match pin {
        Pin::Auto => "auto".into(),
        Pin::Provider(p) => p.to_string(),
        Pin::Model(_, id) => id.clone(),
    }
}

/// Whether `pin` would run the model `id` of `provider`.
pub fn runs(pin: &Pin, provider: ProviderId, id: &str) -> bool {
    match pin {
        Pin::Auto => true,
        Pin::Provider(p) => provider.is_or_hosts(*p),
        Pin::Model(p, model) => *p == provider && model == id,
    }
}

/// The routed models of `provider`, or for one the catalog lists none of (uncensored turns), the
/// provider itself as one nameless model, so "all of them" is never true of nothing.
pub(crate) fn every_model_of(provider: ProviderId) -> impl Iterator<Item = &'static str> {
    let ids: Vec<&'static str> = models().iter().filter(|m| m.provider == provider).map(|m| m.id).collect();
    let ids = if ids.is_empty() { vec![""] } else { ids };
    ids.into_iter()
}

/// Whose model `id` is, from its name: `claude-opus-5-5-high` is Claude's whoever serves it.
fn maker(id: &str) -> Option<ProviderId> {
    match id.split('-').next()? {
        "gpt" => Some(ProviderId::Codex),
        first => first.parse().ok(),
    }
}

/// What the person asked of routing for a span of turns.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asks {
    /// The provider or model asked for.
    pub want: Option<Pin>,
    /// What is ruled out.
    pub avoid: Vec<Avoided>,
}

impl Asks {
    pub fn is_empty(&self) -> bool {
        self.want.is_none() && self.avoid.is_empty()
    }

    /// Whether an avoid rules this model out.
    pub fn rules_out(&self, provider: ProviderId, id: &str) -> bool {
        self.avoid.iter().any(|a| a.covers(provider, id))
    }
}

/// What one message asks of routing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PromptRoute {
    /// What holds for this turn only.
    pub turn: Asks,
    /// What holds from now on, for the rest of the session.
    pub lasting: Asks,
    /// Different targets asked for at once; none of them is taken.
    pub unclear: Vec<Pin>,
    /// The message hands routing back ("back to auto", "you choose", "lupakan"): what the
    /// session asked before is dropped.
    pub clears: bool,
}

impl PromptRoute {
    /// Reading messages is on unless `JEV_PROMPT_ROUTE` turns it off.
    pub fn enabled(setting: Option<&str>) -> bool {
        !setting.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "off" | "0" | "false" | "no"))
    }

    pub fn read(message: &str) -> Self {
        let mut found: Vec<Directive> = Vec::new();
        let mut clears = false;
        for (at, sentence) in sentences(&prose(message)).iter().enumerate() {
            let reading = read_sentence(sentence);
            if reading.clears {
                found.clear();
                clears = true;
            }
            for directive in reading.directives.into_iter().map(|d| Directive { sentence: at, ..d }) {
                found.retain(|earlier| !directive.overrides(earlier));
                found.push(directive);
            }
        }
        let mut route = Self { clears, ..Self::default() };
        let mut unclear = Vec::new();
        for lasting in [false, true] {
            let span: Vec<&Directive> = found.iter().filter(|d| d.lasting == lasting).collect();
            let asks = if lasting { &mut route.lasting } else { &mut route.turn };
            let wanted: Vec<Pin> = span.iter().filter_map(|d| d.ask.wanted().cloned()).collect();
            let narrowed: Vec<Pin> = wanted
                .iter()
                .filter(|p| !matches!(p, Pin::Provider(only) if wanted.iter().any(|o| matches!(o, Pin::Model(q, _) if q == only))))
                .cloned()
                .collect();
            match narrowed.as_slice() {
                [] => {}
                [one] => asks.want = Some(one.clone()),
                _ => unclear.extend(narrowed),
            }
            for directive in span {
                let avoided = match &directive.ask {
                    Ask::Avoid(a) => Some(a.clone()),
                    Ask::Only(pin) if asks.want.as_ref() == Some(pin) => Some(Avoided::AllBut(pin.clone())),
                    _ => None,
                };
                asks.avoid.extend(avoided);
            }
        }
        route.unclear = unclear;
        route
    }

    pub fn is_empty(&self) -> bool {
        self.turn.is_empty() && self.lasting.is_empty() && self.unclear.is_empty() && !self.clears
    }
}
