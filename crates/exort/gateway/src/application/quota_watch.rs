//! The latest quota Anthropic reported for the account the gateway forwards for, shared by
//! every session: each response's headers refresh it, and each routed turn records it.

use std::sync::Mutex;

use kael_shared::domain::route_note::QuotaSeen;

/// The last quota rows a response reported.
#[derive(Debug, Default)]
pub struct QuotaWatch(Mutex<Vec<QuotaSeen>>);

impl QuotaWatch {
    /// Keep `rows` as the latest reading; a response that reported none changes nothing.
    pub fn note(&self, rows: Vec<QuotaSeen>) {
        if !rows.is_empty() {
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) = rows;
        }
    }

    /// The latest reading; empty before any response reported one.
    pub fn seen(&self) -> Vec<QuotaSeen> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}
