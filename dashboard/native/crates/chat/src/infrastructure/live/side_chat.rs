//! The side chat over the user's own `claude` CLI (`jev_chat_io::aside`): the Light model, in
//! the session's folder, with read-only tools. The answer comes back as the domain's [`Answer`].

use std::path::PathBuf;
use std::sync::Arc;

use jev_usage_core::text::LocalTime;

use super::clock;
use crate::application::side_chat::{AskAside, SideAnswer};
use crate::domain::side_chat::{Answer, Cost};
use crate::domain::transcript::ClockTime;

/// Asking on the side through `claude`.
pub struct CliAside {
    runtime: tokio::runtime::Handle,
    local: Arc<dyn LocalTime>,
    bin: String,
    home: Option<PathBuf>,
}

impl CliAside {
    /// Over `runtime`, stamping questions on `local`'s clock; `home` expands a `~` folder.
    pub fn new(runtime: tokio::runtime::Handle, local: Arc<dyn LocalTime>, home: Option<PathBuf>) -> Self {
        Self { runtime, local, bin: jev_chat_io::aside::claude_bin(), home }
    }

    /// `folder` as a path on disk ("~/src/app" under the home folder).
    fn path(&self, folder: &str) -> PathBuf {
        match (folder.strip_prefix("~/"), &self.home) {
            (Some(rest), Some(home)) => home.join(rest),
            _ => PathBuf::from(folder),
        }
    }
}

impl AskAside for CliAside {
    fn now(&self) -> ClockTime {
        clock::clock_time(clock::now(&*self.local))
    }

    fn ask(&self, folder: String, snapshot: String, question: String) -> SideAnswer {
        let (bin, path) = (self.bin.clone(), self.path(&folder));
        let asked = self.runtime.spawn(async move { jev_chat_io::aside::ask_aside(&bin, &path, &snapshot, &question).await });
        Box::pin(async move {
            match asked.await {
                Ok(Ok(aside)) => Answer::Answered {
                    provider: "Claude".into(),
                    model: jev_chat_io::aside::ASIDE_MODEL_NAME.into(),
                    text: aside.text,
                    cost: Cost { new: aside.usage.new, cached: aside.usage.cached },
                },
                Ok(Err(why)) => Answer::Failed(why.into()),
                Err(_) => Answer::Failed("The question was dropped.".into()),
            }
        })
    }
}
