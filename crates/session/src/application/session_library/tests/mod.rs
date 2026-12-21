//! Shared fixtures for the session library tests.

use super::search::Hit;
use super::*;
use kael_backend::ProviderId;
use crate::domain::saved_session::SavedSession;
use crate::domain::session::Sessions;
use kael_shared::infrastructure::private_file::write_atomic;
use crate::infrastructure::session_file::{self, DbSessions};
pub(super) use crate::infrastructure::library_fixtures::{library, put, temp, turn, NOW};
use kael_shared::infrastructure::system_host::SystemHost;

mod searching;
mod export_import;
mod disk_and_clean;

pub(super) fn titles(hits: &[Hit]) -> Vec<String> {
    hits.iter().map(|h| h.entry.title()).collect()
}
