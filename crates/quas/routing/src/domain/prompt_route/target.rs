//! The provider or model a phrase names: `codex`, `gpt sol`, `opus 5.5`, `antigravity neon
//! low`, `claude:claude-opus-5-5`.

use kael_catalog::domain::model_table::{find, models, ModelSpec, MODEL_CHEAP, MODEL_MID, MODEL_STRONG, MODEL_TOP};
use kael_shared::ProviderId;

use super::grammar::after;
use super::vocabulary::{ALIASES, EFFORTS, TOOL_WORDS};
use crate::domain::decide::Pin;

/// What a phrase names: the pin, and the model family when it was named by family alone
/// ("opus"), so ruling it out covers every version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Named {
    pub(super) pin: Pin,
    pub(super) family: Option<String>,
}

/// The provider or model named at the start of `words`, and what follows it.
pub(super) fn target<'a, 'w>(words: &'a [&'w str]) -> Option<(Named, &'a [&'w str])> {
    let words = after(words, "the").unwrap_or(words);
    let words = after(words, "model").unwrap_or(words);
    let (first, mut rest) = words.split_first()?;
    let mut family = None;
    let pin = if let Some(provider) = provider_named(first) {
        rest = TOOL_WORDS.iter().find_map(|tool| after(rest, tool)).unwrap_or(rest);
        match rest.split_first() {
            Some((next, more)) if find(provider, next).is_some() => {
                rest = more;
                model(find(provider, next)?)
            }
            Some((next, more)) if in_family(provider, next).is_some() => {
                let (spec, after_version) = versioned(provider, next, more)?;
                family = (after_version.len() == more.len()).then(|| (*next).to_string());
                rest = after_version;
                model(spec)
            }
            Some((next, more)) if is_version(next) => {
                let (spec, after_version) = by_version(provider, next, more)?;
                rest = after_version;
                model(spec)
            }
            _ => Pin::Provider(provider),
        }
    } else if let Some(spec) = models().iter().find(|m| m.id == *first) {
        model(spec)
    } else if first.contains(':') {
        Pin::parse(first).ok()?
    } else {
        let (spec, after_version) = versioned(ProviderId::Claude, first, rest)?;
        family = (after_version.len() == rest.len()).then(|| (*first).to_string());
        rest = after_version;
        model(spec)
    };
    let (pin, after_effort) = with_effort(pin, rest);
    if after_effort.len() != rest.len() {
        family = None;
    }
    let rest = after_effort;
    let rest = ["model", "provider"].iter().find_map(|noun| after(rest, noun)).unwrap_or(rest);
    Some((Named { pin, family }, rest))
}

fn model(spec: &ModelSpec) -> Pin {
    Pin::Model(spec.provider, spec.id.to_string())
}

fn provider_named(word: &str) -> Option<ProviderId> {
    ALIASES.iter().find(|(alias, _)| *alias == word).map(|(_, p)| *p).or_else(|| word.parse().ok())
}

fn is_version(word: &str) -> bool {
    word.starts_with(|c: char| c.is_ascii_digit())
}

/// Whether the model id has this version: `5.5` in `claude-opus-5-5`, `4.6` in `grok-4.6`.
fn has_version(id: &str, version: &str) -> bool {
    [version.to_string(), version.replace('.', "-")].iter().any(|v| id.contains(&format!("-{v}-")) || id.ends_with(&format!("-{v}")))
}

/// The provider's current model of this family: `sol` in `gpt-6.2-sol`, the first the catalog
/// lists. Claude's are the ones `kael-claude` switches between, which `/model opus` also means.
fn in_family(provider: ProviderId, family: &str) -> Option<&'static ModelSpec> {
    if family == "claude" || family == "gpt" || !family.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let current = [MODEL_CHEAP, MODEL_MID, MODEL_STRONG, MODEL_TOP].into_iter().filter_map(|id| find(ProviderId::Claude, id));
    current.chain(models()).find(|m| m.provider == provider && m.id.split('-').any(|part| part == family))
}

/// A family and the version that may follow it ("opus 4.8"): the current model without a
/// version, else that version's model. `None` when the catalog has no such version:
/// another model must not answer for it.
fn versioned<'a, 'w>(provider: ProviderId, family: &str, rest: &'a [&'w str]) -> Option<(&'static ModelSpec, &'a [&'w str])> {
    let current = in_family(provider, family)?;
    match rest.split_first() {
        Some((v, more)) if is_version(v) => models()
            .iter()
            .find(|m| m.provider == provider && m.id.split('-').any(|part| part == family) && has_version(m.id, v))
            .map(|spec| (spec, more)),
        _ => Some((current, rest)),
    }
}

/// A provider and a version ("grok 4.6", "gpt 6.1 sol"): the one model it names, narrowed
/// by a family word after it. `None` when it names none or several.
fn by_version<'a, 'w>(provider: ProviderId, version: &str, rest: &'a [&'w str]) -> Option<(&'static ModelSpec, &'a [&'w str])> {
    let matching: Vec<&'static ModelSpec> = models().iter().filter(|m| m.provider == provider && has_version(m.id, version)).collect();
    if let Some((family, more)) = rest.split_first() {
        if let Some(spec) = matching.iter().find(|m| m.id.split('-').any(|part| part == *family)) {
            return Some((spec, more));
        }
    }
    match matching.as_slice() {
        [one] => Some((one, rest)),
        _ => None,
    }
}

/// An effort word after a model ("neon low") picks that variant when the provider has it.
fn with_effort<'a, 'w>(pin: Pin, rest: &'a [&'w str]) -> (Pin, &'a [&'w str]) {
    let Pin::Model(provider, id) = &pin else { return (pin, rest) };
    let Some((effort, more)) = rest.split_first().filter(|(w, _)| EFFORTS.contains(w)) else { return (pin, rest) };
    let base = EFFORTS.iter().find_map(|e| id.strip_suffix(&format!("-{e}"))).unwrap_or(id);
    match find(*provider, &format!("{base}-{effort}")) {
        Some(spec) => (model(spec), more),
        None => (pin, more),
    }
}
