//! The folder Claude Code's shell is in. It keeps it from one command to the next and does not say
//! so when it asks, so Kael follows the `cd` of each command that ran: the next one is judged, and
//! allowed from `/skipped`, in the folder it really runs in.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use kael_approval::domain::grantable::Places;
use kael_approval::domain::permission_request::PermissionRequest;
use kael_approval::domain::shell_folder::folder_after;
use kael_approval::domain::tool_input::{InputValue, ToolInput};

#[derive(Default)]
pub struct KeptFolder {
    /// The folders besides the project where the shell may stay; from any other it goes back to
    /// the project.
    others: Vec<PathBuf>,
    now: Mutex<Now>,
}

#[derive(Default)]
struct Now {
    /// `None` in the project's folder.
    folder: Option<PathBuf>,
    /// The commands that ran since. They count when the next one is asked about: only then does
    /// the disk show whether their `cd` had somewhere to go.
    ran: Vec<String>,
}

impl KeptFolder {
    pub(crate) fn new(others: Vec<PathBuf>) -> Self {
        Self { others, now: Mutex::default() }
    }

    /// `req` may run: its `cd` counts for the next one.
    pub(crate) fn runs(&self, req: &PermissionRequest) {
        if let Some(command) = req.input.str_field("command").filter(|_| req.tool == "Bash") {
            self.now.lock().unwrap_or_else(PoisonError::into_inner).ran.push(command.to_string());
        }
    }

    /// `req` with the folder it runs in, when that is not the project's.
    pub(crate) fn named(&self, req: &PermissionRequest, places: &Places) -> Option<PermissionRequest> {
        if req.tool != "Bash" || req.input.str_field("folder").is_some() {
            return None;
        }
        let mut now = self.now.lock().unwrap_or_else(PoisonError::into_inner);
        for command in std::mem::take(&mut now.ran) {
            let from = now.folder.clone().unwrap_or_else(|| places.project.clone());
            let to = folder_after(&command, &from, places.home.as_deref());
            let stays = to != places.project && std::iter::once(&places.project).chain(&self.others).any(|dir| to.starts_with(dir));
            if to != from && places.disk.0.real_path(&to).is_some() {
                now.folder = stays.then_some(to);
            }
        }
        let folder = now.folder.as_ref()?.to_string_lossy().into_owned();
        let fields = req.input.fields().map(|(name, value)| (name.to_string(), value.clone())).chain([("folder".to_string(), InputValue::Text(folder))]);
        Some(PermissionRequest { input: ToolInput::from_fields(fields.collect()), ..req.clone() })
    }
}
