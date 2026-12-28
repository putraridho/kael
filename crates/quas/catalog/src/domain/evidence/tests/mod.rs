use super::*;
use crate::domain::model_table::{default_chain, find, models, ModelSpec, TaskType, Tier};
use kael_shared::ProviderId::{Claude, Codex, Gemini, Grok};

mod data;
mod ranking;
mod seating;
mod standing;

fn spec(id: &str) -> &'static ModelSpec {
    models().iter().find(|m| m.id == id).unwrap_or_else(|| panic!("unknown model {id}"))
}

fn ids(list: &[&'static ModelSpec]) -> Vec<&'static str> {
    list.iter().map(|s| s.id).collect()
}

fn score(id: &str, basis: Basis) -> f64 {
    measured(spec(id), basis).unwrap_or_else(|| panic!("{id} is unmeasured")).score
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.05
}
