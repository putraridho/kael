//! The worker registry's on-disk representation.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::domain::worker::{Owner, Saved};
use crate::domain::worker_part::{Part, TakeOver};

#[derive(Serialize, Deserialize)]
struct OwnerWire {
    pid: u32,
    #[serde(default)]
    start: Option<u64>,
}

impl From<Owner> for OwnerWire {
    fn from(value: Owner) -> Self {
        Self { pid: value.pid, start: value.start }
    }
}

impl From<OwnerWire> for Owner {
    fn from(value: OwnerWire) -> Self {
        Self { pid: value.pid, start: value.start }
    }
}

#[derive(Serialize, Deserialize)]
struct TakeOverWire {
    worker_id: String,
    provider: String,
    #[serde(default)]
    limit: bool,
}

/// The part a worker carries. Records written before parts were stamped read as an
/// untitled first try.
#[derive(Serialize, Deserialize, Default)]
struct PartWire {
    #[serde(default)]
    title: String,
    #[serde(default)]
    attempt: u32,
    #[serde(default)]
    took_over: Option<TakeOverWire>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    asked: Vec<String>,
}

impl From<&Part> for PartWire {
    fn from(p: &Part) -> Self {
        Self {
            title: p.title.clone(),
            attempt: p.attempt,
            took_over: p.took_over.as_ref().map(|t| TakeOverWire { worker_id: t.worker_id.clone(), provider: t.provider.clone(), limit: t.limit }),
            asked: p.asked.clone(),
        }
    }
}

impl From<PartWire> for Part {
    fn from(p: PartWire) -> Self {
        Self { title: p.title, attempt: p.attempt.max(1), took_over: p.took_over.map(|t| TakeOver { worker_id: t.worker_id, provider: t.provider, limit: t.limit }), asked: p.asked }
    }
}

#[derive(Serialize, Deserialize)]
pub struct SavedWire {
    worker_id: String,
    path: PathBuf,
    repo: PathBuf,
    provider: String,
    model: String,
    created_ms: u64,
    #[serde(default)]
    running: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    grilling: bool,
    #[serde(default)]
    shown: BTreeSet<String>,
    #[serde(default)]
    covered: BTreeMap<String, usize>,
    #[serde(default)]
    merged: BTreeSet<String>,
    #[serde(default)]
    owner: Option<OwnerWire>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conversation: Option<String>,
    #[serde(default)]
    part: PartWire,
    #[serde(default, skip_serializing_if = "is_zero")]
    brief_words: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    hinted: Vec<String>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

impl From<&Saved> for SavedWire {
    fn from(value: &Saved) -> Self {
        Self {
            worker_id: value.worker_id.clone(),
            path: value.path.clone(),
            repo: value.repo.clone(),
            provider: value.provider.clone(),
            model: value.model.clone(),
            created_ms: value.created_ms,
            running: value.running,
            grilling: value.grilling,
            shown: value.shown.clone(),
            covered: value.covered.clone(),
            merged: value.merged.clone(),
            owner: value.owner.clone().map(Into::into),
            conversation: value.conversation.clone(),
            part: PartWire::from(&value.part),
            brief_words: value.brief_words,
            hinted: value.hinted.clone(),
        }
    }
}

impl From<SavedWire> for Saved {
    fn from(value: SavedWire) -> Self {
        Self {
            worker_id: value.worker_id,
            path: value.path,
            repo: value.repo,
            provider: value.provider,
            model: value.model,
            created_ms: value.created_ms,
            running: value.running,
            grilling: value.grilling,
            shown: value.shown,
            covered: value.covered,
            merged: value.merged,
            owner: value.owner.map(Into::into),
            conversation: value.conversation,
            part: value.part.into(),
            brief_words: value.brief_words,
            hinted: value.hinted,
        }
    }
}
