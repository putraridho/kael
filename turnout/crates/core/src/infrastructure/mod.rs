//! Adapters onto jev-code: its engine and its saved sessions.

pub mod allowed;
#[cfg(test)]
mod apart;
pub mod connections;
pub mod diff;
pub mod engine;
pub mod export;
pub mod forms;
pub mod history;
pub mod keys;
mod masked;
pub mod plan;
mod mode_news;
mod plainly;
pub mod prefs;
pub mod quoted;
mod ready;
pub mod rules;
pub mod shell;
pub mod spending;
#[cfg(all(test, unix))]
mod stand_in;
pub mod system_motion;
pub mod team;
mod waiting;
