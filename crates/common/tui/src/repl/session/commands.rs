//! Commands that read or change the setup: `/providers`, `/doctor`, `/permissions`,
//! `/workflows`.

use crate::render::Notice;
use kael_doctor::infrastructure::gather_inputs::gather;
use kael_doctor::domain::diagnose as doctor;
use kael_approval::infrastructure::claude_settings_file;
use kael_approval::domain::listing::Listing;
use kael_approval::domain::settings_document;
use kael_approval::domain::visible_text::visible;
use crate::permissions_command::PermissionsCmd;
use kael_shared::infrastructure::jsonl_log as log;
use crate::render as uifmt;
use crate::repl::session::Repl;
use crate::views::status_facts as views;

impl Repl {
    pub(super) async fn providers(&mut self, refresh: bool) {
        let style = self.out_style();
        if refresh {
            self.console.out(&style.dim("  checking providers..."));
            self.engine.refresh_providers().await;
        }
        let rows = views::providers::avail_rows(&self.engine.runtime, self.now());
        let mut text = uifmt::providers_table(&rows, style, self.console.width());
        let mut notes: Vec<String> = self.engine.runtime.readiness_views(self.now()).into_iter().map(|view| view.line).collect();
        notes.extend(self.engine.runtime.overrides.notes.iter().map(|note| format!("override: {note}")));
        notes.push(self.uncensored_note());
        for note in &notes {
            text.push_str(&format!("\n  {}", style.dim(note)));
        }
        let picker = crate::render::provider_picker::providers_picker(&rows, notes, &crate::render::look::Look::new(style));
        self.pick_out(picker, &text);
    }

    /// `/providers <name> on|off`: let routing, the planner and workers use a provider, or leave
    /// it out until it is turned back on. Kept for the next session and the background workers.
    pub(super) fn switch_provider(&mut self, provider: kael_shared::ProviderId, on: bool) {
        use kael_providers::application::provider_registry::Switched;
        let style = self.out_style();
        let state = if on { "on" } else { "off" };
        let outcome = self.engine.runtime.switch(provider, on, self.now());
        let line = match &outcome {
            Ok(Switched::Already) => format!("  {}", style.dim(&format!("{provider} is already {state}"))),
            Ok(Switched::Changed { .. }) | Err(_) if on => format!("{} {provider} is on: routing may use it again", Notice::Done.paint(style)),
            Ok(Switched::Changed { .. }) | Err(_) => format!(
                "{} {provider} is off: routing, the planner and workers leave it out {}",
                Notice::Done.paint(style),
                style.dim(&format!("(/providers {provider} on turns it back on)"))
            ),
        };
        self.console.out(&line);
        if let Err(e) = &outcome {
            self.console.out(&format!("{} it could not be kept for the next session: {e}", Notice::Failed.paint(style)));
        }
        if matches!(outcome, Ok(Switched::Changed { none_left: true })) {
            self.console.out(&format!("{} no provider that can run is on now, so turns will fail until you turn one on", Notice::Failed.paint(style)));
        }
        if !on && self.engine.pin().provider() == Some(provider) {
            self.console.out(&format!("  {}", style.dim(&format!("your /model pin is on {provider}: pick another with /model, or /model auto"))));
        }
    }

    /// `/providers probe`: run the capability handshake again, then show the ladders. It sends
    /// no prompt, so it spends no quota.
    pub(super) async fn probe_providers(&mut self) {
        let style = self.out_style();
        self.console.out(&style.dim("  checking the CLIs (a version and help check, no prompt sent, no quota spent)..."));
        let lines = self.engine.runtime.handshake(true).await;
        for line in lines {
            self.console.out(&format!("  {line}"));
        }
        self.providers(false).await;
    }

    /// The doctor's screen for this session.
    pub async fn doctor_text(&self) -> String {
        let inputs = gather(&self.engine.runtime, self.engine.dir()).await;
        views::doctor::doctor_text(&doctor::diagnose(&inputs), self.out_style(), self.console.width())
    }

    /// The folders the project asks for that wait for a yes, when that is news.
    pub fn tell_folders(&mut self) {
        if let Some(notice) = self.engine.folder_news("") {
            self.console.out(&uifmt::notice(Notice::NeedsYou, &notice, self.out_style()));
        }
    }

    fn why_not_removed(&self, entry: &str) -> String {
        let asked = self.engine.folders_waiting().into_iter().find(|w| w.entry == entry || w.shown() == visible(entry));
        match asked {
            Some(folder) => format!("{} is not in use: it is only asked for, in {}", folder.shown(), folder.file),
            None => format!("{} is not among the project's rules or folders (see /permissions)", visible(entry)),
        }
    }

    /// `/permissions`: the rules of this project, and changing them. Claude Code reads the
    /// file itself, so a change counts from the next tool call.
    pub(super) fn permissions(&mut self, cmd: PermissionsCmd) {
        let style = self.out_style();
        let dir = self.engine.dir().to_path_buf();
        let home = self.home.as_deref().map(std::path::Path::new);
        let done = |what: &str| format!("{} {what}", Notice::Done.paint(style));
        let saved = |what: &str| format!("{} {what} ({})", Notice::Done.paint(style), settings_document::LOCAL_SETTINGS);
        let outcome: Result<Option<String>, String> = match cmd {
            PermissionsCmd::List => Ok(None),
            PermissionsCmd::Allow(rule) => claude_settings_file::add_allow_rule(&dir, &rule)
                .map(|added| Some(if added { saved(&format!("allowed {rule}")) } else { format!("  {}", style.dim(&format!("{rule} is already allowed"))) }))
                .map_err(|e| e.to_string()),
            PermissionsCmd::Remove(entry) => match claude_settings_file::remove_directory(&dir, &entry) {
                Ok(true) => Ok(Some(done(&format!("removed folder {}", visible(&entry))))),
                Ok(false) => claude_settings_file::remove_allow_rule(&dir, &entry)
                    .map(|removed| Some(if removed { saved(&format!("removed {entry}")) } else { format!("  {}", style.dim(&self.why_not_removed(&entry))) }))
                    .map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            },
            PermissionsCmd::Dir(arg) => claude_settings_file::resolve_dir(&arg, &dir, home).and_then(|path| {
                claude_settings_file::add_directory(&dir, &path)
                    .map(|added| Some(if added { done(&format!("added folder {} · the model may read and edit it from your next message", visible(&path.display().to_string()))) } else { format!("  {}", style.dim(&format!("{} is already there", path.display()))) }))
                    .map_err(|e| e.to_string())
            }),
        };
        match outcome {
            Ok(Some(line)) => self.console.out(&line),
            Ok(None) => {
                let listing = Listing { waiting: self.engine.folders_waiting(), ..claude_settings_file::listing(&dir, home) };
                let mode = self.engine.mode().name();
                let text = uifmt::permissions_text(&listing, mode, style, self.console.width(), &dir);
                self.pick_out(crate::render::permissions::permissions_picker(&listing, mode, &dir, &crate::render::look::Look::new(style)), &text);
            }
            Err(message) => self.console.out(&format!("{} {message}", Notice::Failed.paint(style))),
        }
    }

    /// `/workflows`: orchestration in this project, from the worker registry (this
    /// conversation's workers) and the log.
    pub(super) fn workflows_text(&self) -> String {
        let now = self.now();
        let dir = self.engine.dir().to_path_buf();
        let conversation = self.engine.conversation_key();
        let open = self
            .state_dir
            .as_deref()
            .zip(conversation.as_deref())
            .map(|(s, conversation)| kael_orchestration::infrastructure::worker_file::open_workers(s, &dir, conversation))
            .unwrap_or_default()
            .into_iter()
            .map(|w| uifmt::OpenWorkerRow { id: w.worker_id, provider: w.provider, model: w.model, age_ms: now.saturating_sub(w.created_ms), running: w.running, shown: w.shown, merged: w.merged })
            .collect();
        let log = log::path_from_env("JEV_DELEGATE_LOG", "orchestration.jsonl");
        let rows = log.map(|p| kael_orchestration::infrastructure::delegation_log::recent_delegations(std::path::Path::new(&p), &dir, 200)).unwrap_or_default();
        let day_ago = now.saturating_sub(24 * 60 * 60 * 1000);
        let today: Vec<_> = rows.iter().filter(|d| d.ts_ms >= day_ago).collect();
        let day = (today.len(), today.iter().filter(|d| d.ok).count(), today.iter().map(|d| d.wall_ms).sum());
        let skip = rows.len().saturating_sub(10);
        let recent = rows
            .into_iter()
            .skip(skip)
            .map(|d| uifmt::DelegationRow {
                ago: views::startup::human_ago(now.saturating_sub(d.ts_ms)),
                id: d.worker_id.unwrap_or_else(|| "-".into()),
                task: d.task.unwrap_or_else(|| "-".into()),
                provider: d.provider,
                model: d.model,
                ok: d.ok,
                error_kind: d.error_kind,
                wall_ms: d.wall_ms,
                files: d.files_changed.len(),
                tools: d.tool_calls.len(),
                attempt: d.attempt.unwrap_or(1),
            })
            .collect();
        let facts = uifmt::WorkflowFacts { orchestrate: self.engine.orchestrate(), open, recent, day };
        uifmt::workflows_text(&facts, self.out_style(), self.console.width())
    }
}
