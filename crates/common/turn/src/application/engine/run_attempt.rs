//! Running one attempt: catch the model up, start it, forward its events.

use std::sync::Mutex;
use std::time::Instant;

use kael_backend::{
    self as backend, ErrorKind, Event, ProviderId, TurnError,
    TurnRequest,
};
use kael_approval::domain::auto_skip;
use kael_approval::domain::mode::{Mode, SharedMode};
use kael_approval::domain::plan_mode::plans_folder;
use kael_orchestration::domain::leave::Leave;
use kael_backend::domain::blocked_answer::{blocked_by, Evidence};
use kael_routing::domain::warm_cache as cache;
use kael_approval::application::extension_hooks as hooks;
use kael_orchestration::domain::orchestration_gate as orchestrate;
use crate::application::approve_tool::{lock_ui, EngineApprover, SharedUi, TRIES_OF_ONE_CALL};
use crate::application::cancel::Cancel;
use crate::application::kept_folder::KeptFolder;
use crate::application::ports::Ui;
use crate::domain::answer_segments;
use crate::domain::turn_check::ToolStep;
use super::attempt::{Attempt, Chosen};
use super::scout::Asked;
use super::{Engine, CATCH_UP_TOKENS};

/// The failed tool outputs kept per attempt, and the characters of each, to tell an answer its
/// environment stopped.
const KEPT_FAILED_TOOLS: usize = 20;
const KEPT_FAILED_CHARS: usize = 500;

/// Where the missed turns in full go, under the project's folder.
const HANDOFF_DIR: &str = "handoff";

/// Which step each of the provider's calls is, for calls that run at once ([`Event::Call`]).
#[derive(Default)]
struct CallsById {
    steps: std::collections::HashMap<String, usize>,
    next: Option<String>,
}

impl CallsById {
    fn started(&mut self, step: usize) {
        if let Some(id) = self.next.take() {
            self.steps.insert(id, step);
        }
    }

    /// The step of the call that was just named.
    fn named(&mut self) -> Option<usize> {
        self.steps.get(&self.next.take()?).copied()
    }
}

impl Engine {
    /// The prompt for `provider`: with the catch-up in front when its own session
    /// missed turns that ran elsewhere. This does not mark anything as delivered: the
    /// provider has only seen the catch-up once an attempt ends successfully
    /// ([`Engine::finish`] records the turn, which marks it caught up). An attempt
    /// that fails first leaves the turns missed, so the next one sends them again.
    pub(super) fn prompt_for(&mut self, provider: ProviderId, model: &str, prompt: &str) -> String {
        let prompt = &self.with_check_context(prompt);
        let snapshot = self.git_snapshot.take();
        if self.sessions.missed_turns(provider) == 0 {
            return prompt.to_string();
        }
        let git = snapshot.unwrap_or_else(|| (self.git_status)(&self.dir));
        match self.sessions.catch_up_for(provider, model, &git, CATCH_UP_TOKENS) {
            Some(text) => {
                let text = match self.handoff_file(provider, &text) {
                    Some(path) => kael_session::domain::catch_up::with_full_text(&text, &path),
                    None => text,
                };
                format!("{text}{prompt}")
            }
            None => prompt.to_string(),
        }
    }

    /// When the catch-up for `provider` had to be shrunk, the missed turns in full in
    /// `<project>/.kael/handoff/<provider>.md` (`.jev/` in a project from before the rename) (secrets blanked as in a prompt), and that path
    /// as the model should name it. Not written when `JEV_DIGEST=off`, when the privacy policy
    /// would keep the full text from `provider`, or when nothing was left out.
    fn handoff_file(&self, provider: ProviderId, catch_up: &str) -> Option<String> {
        let off = self.host.env("JEV_DIGEST").is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "off" | "0" | "false" | "no"));
        if off || self.sessions.missed_chars(provider) <= catch_up.chars().count() {
            return None;
        }
        let full = self.sessions.missed_transcript(provider)?;
        if !self.guards.text_permitted(&self.dir, &full, provider) {
            return None;
        }
        let full = self.guards.blank_secrets(&full);
        let folder = kael_shared::domain::kael_names::project_folder_name_with(&self.dir, &|p| self.host.exists(p));
        let dirs = [folder, HANDOFF_DIR];
        self.host.write_private_under(&self.dir, &dirs, ".gitignore", "*\n").ok()?;
        let name = format!("{provider}.md");
        self.host.write_private_under(&self.dir, &dirs, &name, &full).ok()?;
        Some(format!("{folder}/{HANDOFF_DIR}/{name}"))
    }

    /// The chat of its own app that `provider` copies to go on with this session, which was opened
    /// from it. That copy has all the chat has, so when it went on in the app since it was opened,
    /// or when this CLI can't copy one, the provider gets what the person sees, as text. With its
    /// id comes its size.
    fn own_chat_to_copy(&mut self, provider: ProviderId, backend: &mut dyn kael_backend::Backend, ui: &mut dyn Ui) -> Option<(String, usize)> {
        if let Some(app) = self.sessions.reads_from().filter(|_| self.sessions.own_chat_of(provider).is_none()) {
            let why = self.kept_from_own.take().map(|why| format!("{why}, so ")).unwrap_or_default();
            ui.note(&format!("[chat] {why}{provider} gets the chat as text; the one in {app} stays as it is"));
        }
        let chat = self.sessions.own_chat_of(provider)?.clone();
        let app = chat.app();
        let why = match self.session_store.own_chat_now(&chat, &self.dir) {
            Some(now) if !chat.is_as_opened(self.sessions.log(), &now.turns) => format!("the chat went on in {app} since you opened it, and this one goes on from what you see here"),
            None => format!("the chat can't be read in {app} any more"),
            Some(now) if backend.copy_session(now.started_in.as_deref()) => {
                self.sessions.also_had(provider, &now.files);
                return Some((chat.thread, now.bytes()));
            }
            Some(_) => kael_backend::CANT_COPY.to_string(),
        };
        self.sessions.start_anew(provider);
        ui.note(&format!("[chat] {provider} gets it as text: {why}"));
        None
    }

    pub(super) async fn run_attempt(&mut self, chosen: Chosen, prompt: &str, asked: Asked<'_>, ui: &mut dyn Ui, cancel: &Cancel, may_escalate: bool) -> Attempt {
        self.turn_route = Some(chosen.route.clone());
        let provider = chosen.spec.provider;
        let named_mcp = self.named_mcp.clone();
        let mut backend = (self.backend_factory)(provider);
        let to_copy = self.own_chat_to_copy(provider, &mut *backend, ui);
        let copies = to_copy.is_some();
        let sent = self.prompt_for(provider, chosen.spec.id, prompt);
        let mut sent = match self.open_work.as_ref().filter(|_| self.calling_back.is_none()).and_then(|read| read()) {
            Some(work) => format!("{}{}{sent}", work.note(chosen.mcp.is_some()), kael_session::domain::turn_record::NOTES_END),
            None => sent,
        };
        let watch = self.mount_plan(provider, &mut *backend, &mut sent);
        let mut sent = self.guards.outgoing(&sent, provider, chosen.spec.id, (self.now)()).prompt;
        if let Some((_, bytes)) = to_copy {
            self.guards.audit_copied(bytes, provider, chosen.spec.id, (self.now)());
        }
        if let (Some(warm), Some(est)) = (self.routing.warm.as_ref(), cache::switch_estimate(self.routing.warm.as_ref(), provider,
                    chosen.spec.id, (self.now)())) {
            ui.switch_cost(&cache::switch_note(&est, warm, &format!("{provider} {}", chosen.spec.id)));
        }
        let effort = self.effort.resolve(&chosen.effort);
        if let Some(effort) = effort {
            backend.set_effort(effort);
        }
        self.last_effort = effort;
        if let Some(on) = self.persistent {
            backend.set_persistent(on);
        }
        if let Some(on) = self.show_thinking {
            backend.set_show_thinking(on);
        }
        backend.set_streaming(self.stream_text);
        let is_party = self.surface == kael_shared::domain::audit::Surface::Party;
        let mut party_tools_attached = false;
        if let Some(mcp) = chosen.mcp.as_ref().filter(|_| backend.capabilities().mcp.is_supported()) {
            let mcp = if is_party { orchestrate::with_party(mcp.clone()) } else { mcp.clone() };
            match (self.write_mcp)(&mcp) {
                Ok(()) => {
                    backend.attach_mcp(&mcp);
                    party_tools_attached = is_party;
                    if let Some(note) = &chosen.planner_note {
                        sent = format!("{note}\n\n{sent}");
                    }
                }
                Err(e) => ui.note(&format!("[orchestrate] could not write {}: {e}; running without workers", mcp.config_path.display())),
            }
        } else if is_party && backend.capabilities().mcp.is_supported() {
            if let Some(conv) = self.conversation_key() {
                if let Some(mcp) = self.orch_setup.as_ref().and_then(|s| s.party_attachment(&self.dir, &conv, self.host.process_id(), self.mode == Mode::Plan)) {
                    match (self.write_mcp)(&mcp) {
                        Ok(()) => {
                            backend.attach_mcp(&mcp);
                            party_tools_attached = true;
                        }
                        Err(e) => ui.note(&format!("[party] could not write {}: {e}; running without cross-chat tools", mcp.config_path.display())),
                    }
                }
            }
        }
        if party_tools_attached {
            let note = if self.mode == Mode::Plan {
                orchestrate::PARTY_PLAN_NOTE
            } else {
                match self.coordinator() {
                    Some(key) if crate::domain::party_event::is_channel(&key) => orchestrate::PARTY_CHANNEL_NOTE,
                    Some(_) => orchestrate::PARTY_EVERYTHING_NOTE,
                    None => orchestrate::PARTY_ORCHESTRATE_NOTE,
                }
            };
            sent = format!("{note}\n\n{sent}");
        }
        let called_back = chosen.mcp.as_ref().is_some_and(orchestrate::calls_back);
        if !matches!(provider, ProviderId::Claude | ProviderId::DeepSeek | ProviderId::OpenCodeGo) {
            sent = kael_shared::domain::background::with_note(&sent);
            if called_back {
                sent = format!("{sent}\n\n{}", orchestrate::CALL_BACK_NOTE);
            }
        } else if called_back {
            sent = format!("{}\n\n{sent}", orchestrate::CALL_BACK_NOTE);
        }
        if self.persons_mode() == Mode::Auto {
            sent = format!("{sent}\n\n(kael: {})", auto_skip::NOTE);
            if !self.told_alone.contains(&provider) {
                self.told_alone.push(provider);
            }
        } else if let Some(at) = self.told_alone.iter().position(|told| *told == provider) {
            self.told_alone.remove(at);
            sent = format!("{sent}\n\n(kael: {})", auto_skip::BACK_NOTE);
        }
        let extra_dirs = self.next_folders.take().unwrap_or_else(|| self.extra_dirs());
        let req = TurnRequest {
            dir: self.dir.clone(),
            model: chosen.spec.id.to_string(),
            prompt: sent,
            images: self.images.clone(),
            session_id: to_copy.map(|(thread, _)| thread).or_else(|| self.sessions.session_id(provider).map(String::from)),
            mode: self.mode,
            trust_project_settings: hooks::trust::project_settings_trusted(&self.dir),
            extra_dirs,
        };
        let mut tools: Vec<String> = Vec::new();
        let mut seen = kael_session::domain::turn_record::TurnShown::default();
        let mut calls = CallsById::default();
        let mut steps: Vec<ToolStep> = Vec::new();
        let mut tool_errors = 0u32;
        let mut thrashing = crate::domain::thrashing::Thrashing::default();
        let mut skips_heard = 0;
        let thrash_signal = tokio::sync::Notify::new();
        let thrashed = std::sync::atomic::AtomicBool::new(false);
        let mut failed_tools: Vec<String> = Vec::new();
        let mut steered: Vec<String> = Vec::new();
        let mut swap: Option<backend::ModelSwap> = None;
        let mut copied: Option<String> = None;
        let copy_note = self.sessions.own_chat_of(provider).map(|chat| format!("[chat] goes on in a copy; the one in {} stays as it is", chat.app()));
        let (store, state_dir) = (self.session_store.clone(), self.state_dir().map(std::path::Path::to_path_buf));
        let (mut background_results, mut background_noticed, mut background_groups) = (0usize, false, 0usize);
        let steer_rx = if backend.steerable() { ui.steering() } else { None };
        let steer_wanted = if steer_rx.is_some() { ui.steer_wanted() } else { None };
        let mut held: Vec<Event> = Vec::new();
        let mut streamed_any = false;
        let idle = self.idle_timeout;
        let stream = self.stream_text;
        let started = Instant::now();
        let places = self.places();
        let plans_setting = self.remembered_rules.plans_directory(&places.project, places.home.as_deref());
        let plans = plans_folder(plans_setting.as_deref(), &places.project, self.host.env("CLAUDE_CONFIG_DIR"), self.host.home());
        let (mode, persons_mode) = (SharedMode::new(self.mode), SharedMode::new(self.persons_mode()));
        self.so_far.start_attempt();
        let scout = self.scout(asked, &chosen, effort, backend.capabilities().effort.is_supported(), backend.interactive());
        let in_claude_code = match provider {
            ProviderId::Codex | ProviderId::Gemini | ProviderId::Grok => false,
            ProviderId::DeepSeek => backend.steerable(),
            _ => true,
        };
        let shell = in_claude_code.then(|| KeptFolder::new(req.extra_dirs.clone()));
        let mut moved = false;
        let (told, host) = (self.workers_mode_file(), self.host.clone());
        let runtime = &mut self.runtime;
        let (saved_rule, said_no, skipped);
        let result = {
            let shared_ui: SharedUi = Mutex::new(&mut *ui);
            let workers_wait = || told.as_ref().and_then(|file| host.read_text(file).ok()).is_some_and(|mode| Leave::of_mode(&mode) == Leave::Asks);
            let approver = EngineApprover { asks_about_reads: provider == ProviderId::Codex, workers_wait: &workers_wait, ui: &shared_ui, cancel, dir: &self.dir, mode: &mode, persons_mode: &persons_mode, hooks: &self.hooks, allowed_tools: &self.allowed_tools, auto_guard: self.auto_guard, rules: &*self.remembered_rules, places, plans, plan: watch.as_ref(), saved_rule: Default::default(), said_no: Default::default(), skipped: Default::default(), skips_made: Default::default(), skips: &self.skips, shell, repeats: Default::default(), gets_nowhere: Default::default(), open: Default::default() };
            let (hooks, so_far) = (&self.hooks, &self.so_far);
            let (guards, now, dir, model) = (&self.guards, &self.now, &self.dir, chosen.spec.id);
            let prepare = move |text: &str| {
                if steer_wanted.as_ref().is_some_and(|wanted| !wanted(text)) {
                    return None;
                }
                guards.steer_text(dir, text, provider, model, now())
            };
            let steering = steer_rx.map(|rx| backend::Steering { rx, prepare: &prepare });
            let mut pass_on = |e: &Event| match e {
                Event::Text(text) => {
                    if stream {
                        lock_ui(&shared_ui).event(e);
                    }
                    so_far.said(text);
                    held.push(e.clone());
                }
                Event::TextDelta(bit) => {
                    so_far.saying(bit);
                    if stream {
                        lock_ui(&shared_ui).event(e);
                        streamed_any = true;
                    }
                }
                Event::ModelSwap(swapped) => swap = Some(swapped.clone()),
                Event::Copied(id) => {
                    if let Some(state) = &state_dir {
                        _ = store.note_thread(state, id);
                    }
                    if let Some(note) = &copy_note {
                        lock_ui(&shared_ui).note(note);
                    }
                    copied = Some(id.clone());
                }
                other => {
                    lock_ui(&shared_ui).event(other);
                    match other {
                        Event::Thinking(chunk) => seen.think(chunk),
                        Event::Call(id) => calls.next = Some(id.clone()),
                        Event::Tool(_) => {
                            calls.started(seen.steps.len());
                            seen.call();
                        }
                        Event::ToolResult { ok, text, .. } => seen.result(calls.named(), *ok, text),
                        Event::Edit { path, removed, added } => seen.edit(calls.named(), path, removed, added),
                        _ => {}
                    }
                    match other {
                        Event::Tool(summary) => {
                            steps.push(ToolStep::Call(summary.clone()));
                            thrashing.call(summary);
                        }
                        Event::ToolResult { ok, .. } => {
                            steps.push(ToolStep::Result { ok: *ok });
                            let skips = approver.skips_made();
                            if std::mem::replace(&mut skips_heard, skips) != skips {
                                thrashing.not_run();
                            } else if thrashing.result(*ok) && may_escalate && !approver.said_no.load(std::sync::atomic::Ordering::SeqCst) {
                                thrashed.store(true, std::sync::atomic::Ordering::SeqCst);
                                thrash_signal.notify_one();
                            }
                        }
                        _ => {}
                    }
                    match other {
                        Event::Tool(summary) => {
                            tools.push(summary.clone());
                            so_far.tool(summary);
                            let name = summary.split_whitespace().next();
                            hooks::runner::fire(hooks, hooks::Event::PostTool, name, Some(summary));
                        }
                        Event::Plan(plan) => runtime.note_plan(provider, plan.clone()),
                        Event::Steered(text) => {
                            so_far.took(text);
                            steered.push(text.clone());
                        }
                        Event::ToolResult { ok: false, text, .. } => {
                            tool_errors += 1;
                            if failed_tools.len() < KEPT_FAILED_TOOLS {
                                failed_tools.push(text.chars().take(KEPT_FAILED_CHARS).collect());
                            }
                        }
                        Event::ToolResult { text, .. } if kael_shared::domain::background::result_reports_background(text) => background_results += 1,
                        Event::Hint(t) if t.starts_with(kael_shared::domain::background::NOTICE_PREFIX) => background_noticed = true,
                        Event::BackgroundGroup { .. } => background_groups += 1,
                        _ => {}
                    }
                }
            };
            let mut on_event = |e: &Event| match &watch {
                Some(watch) => watch.hear(e, &shared_ui, &mut pass_on),
                None => pass_on(e),
            };
            let mut result = tokio::select! {
                biased;
                _ = cancel.cancelled() => None,
                () = Box::pin(async {
                    match scout {
                        Some(scout) => scout.left_behind(&mode, &persons_mode, |text| lock_ui(&shared_ui).note(text)).await,
                        None => std::future::pending().await,
                    }
                }) => {
                    moved = true;
                    Some(Err(TurnError::new(ErrorKind::Other, "the person changed the settings; another attempt goes on from here")))
                }
                _ = thrash_signal.notified() => Some(Err(TurnError::new(ErrorKind::Other, "repeated failed edits or project checks; handing the partial work to a stronger model"))),
                _ = approver.gets_nowhere.notified() => {
                    let call = approver.tried_too_often().unwrap_or_default();
                    Some(Err(TurnError::new(ErrorKind::Other, format!("tried the same refused call {TRIES_OF_ONE_CALL} times, so Kael stopped it there: {call}"))))
                }
                r = backend::run_turn_steered(&*backend, &req, idle, &mut on_event, &approver, steering) => Some(r),
            }
            .filter(|_| !cancel.is_cancelled());
            if moved {
                approver.take_down();
            }
            if let Some(watch) = &watch {
                let answer = result.as_mut().and_then(|r| r.as_mut().ok()).map(|out| &mut out.text);
                watch.close(answer, &shared_ui, &mut pass_on);
            }
            saved_rule = approver.saved_rule.load(std::sync::atomic::Ordering::SeqCst);
            said_no = approver.said_no.load(std::sync::atomic::Ordering::SeqCst);
            skipped = approver.take_skipped();
            result
        };
        if !matches!(result, Some(Ok(_))) {
            backend::stops_ended().await;
        }
        let failed_to_copy = copies && copied.is_none();
        if let Some(copy) = copied {
            self.sessions.set_session_id(provider, copy);
        }
        let runtime = &mut self.runtime;
        let cancelled = result.is_none();
        runtime.after_turn(provider);
        let mut result = result.unwrap_or_else(|| Err(TurnError::new(ErrorKind::Other, "cancelled by the user")));
        let thrashing = thrashed.load(std::sync::atomic::Ordering::SeqCst);
        if thrashing {
            result = Err(TurnError::new(if said_no { ErrorKind::ToolDenied } else { ErrorKind::Other }, format!("repeated failed edits or project checks; partial changes remain in the working tree\n{}", failed_tools.join("\n"))));
        }
        if let Ok(out) = &result {
            if skipped.is_empty() && crate::domain::mcp_access::access_refusal_for(&out.text, &named_mcp) {
                result = Err(TurnError::new(ErrorKind::Other, out.text.clone()).with_usage(out.usage));
            }
        }
        let blocked = match &result {
            Ok(out) if !said_no && skipped.is_empty() => blocked_by(&Evidence { answer: &out.text, failed_tools: &failed_tools, plan_mode: self.mode == Mode::Plan }),
            _ => None,
        };
        for one in skipped {
            if !self.turn_skipped.contains(&one) {
                self.turn_skipped.push(one);
            }
        }
        let discarded = result.is_err() && (!held.is_empty() || streamed_any);
        let mut unshown: Vec<Event> = Vec::new();
        let mut last_piece = None;
        if let Ok(out) = &mut result {
            let pieces: Vec<&str> = held.iter().filter_map(|e| if let Event::Text(s) = e { Some(s.as_str()) } else { None }).collect();
            let rejoined = answer_segments::rejoin(&out.text, &pieces);
            let streamed = rejoined.is_some() || pieces.iter().any(|s| s.trim() == out.text.trim());
            if let Some(text) = rejoined {
                last_piece = answer_segments::last_piece(&pieces);
                out.text = text;
            }
            let answer = out.text.trim();
            let missing = !answer.is_empty() && !streamed;
            if !stream {
                unshown.extend(held.iter().cloned());
            }
            if missing {
                unshown.push(Event::Text(answer.to_string()));
            }
        }
        if let Some(watch) = watch.as_ref().filter(|_| blocked.is_none() && result.is_ok()) {
            watch.heard();
        }
        if blocked.is_none() {
            for e in unshown.drain(..) {
                ui.event(&e);
            }
        }
        let spawned = kael_shared::domain::background::spawned(&tools);
        if background_groups > spawned + background_results {
            background_results = background_groups - spawned;
        }
        let shown_live = stream && (!held.is_empty() || streamed_any);
        Attempt { chosen, tools, seen, steps, tool_errors, steered, failed_to_copy, wall_ms: started.elapsed().as_millis() as u64, result, discarded, cancelled, moved, thrashing: thrashing && !said_no, tool_denied: said_no, background_results, background_noticed, saved_rule, swap, blocked, unshown, shown_live, kept_answer: None, last_piece }
    }
}

#[cfg(test)]
mod tests {
    use super::CallsById;

    #[test]
    fn a_result_finds_its_call_past_a_sub_agents_unnamed_ones() {
        let mut calls = CallsById { next: Some("agent".into()), ..CallsById::default() };
        calls.started(0);
        calls.started(1);
        calls.next = Some("edit".into());
        calls.started(2);
        calls.next = Some("edit".into());
        assert_eq!((calls.named(), calls.named()), (Some(2), None));
        calls.started(3);
        calls.next = Some("agent".into());
        assert_eq!(calls.named(), Some(0));
    }
}
