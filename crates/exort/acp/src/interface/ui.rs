//! One turn shown to the editor: the route and any failover as visible message text, the
//! answer as it streams, tools as tool calls, and approvals as the editor's own questions.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kael_embed::{
    Answer, Decision, Event, Failover, Mode, NoRouteInfo, Offer, PermissionRequest, PlanUsage, ProviderId, RouteFacts, Settled, SubAgentKind,
    SubAgentStep, TurnReport, TurnStatus, Ui, PIECE_BREAK,
};

use super::peer::Peer;
use super::wire::{AskPermission, Outcome, PermissionOption, TextContent, ToolCall, ToolContent, ToolKind, ToolStatus, Update};

const ALLOW: &str = "allow";
const ALWAYS: &str = "always";
const REJECT: &str = "reject";
/// An approval quicker than this was not read by a person: the editor answered on its own.
const TOO_FAST: Duration = Duration::from_millis(400);
/// A plan window this full is said in the conversation, not only as a thought.
const NEARLY_FULL: f64 = 0.8;

/// A question sent to the editor: its tool call card, when, and what it was about.
struct Asked {
    tool_call: String,
    at: Instant,
    summary: String,
}

/// A tool call waiting for its result. Results carry no id, so they close the oldest.
struct OpenTool {
    id: String,
    /// The provider's id of the call ([`Event::Call`]).
    call: Option<String>,
    delegates: bool,
    /// The file an edit tool writes; it counts as changed only once the tool succeeds.
    writes: Option<String>,
}

pub struct AcpUi {
    peer: Peer,
    session_id: String,
    dir: PathBuf,
    open: VecDeque<OpenTool>,
    /// The call the next tool event is of.
    next_call: Option<String>,
    asked: HashMap<String, Asked>,
    /// Files the current attempt's edit tools wrote, named if it fails over.
    changed: Vec<String>,
    tools: u64,
    answered: bool,
    broke: bool,
    streamed: bool,
    told_why: bool,
    mode: Mode,
    /// A provider the editor cannot gate was already named this turn.
    warned_ungated: bool,
}

impl AcpUi {
    pub fn new(peer: Peer, session_id: String, dir: PathBuf, mode: Mode) -> Self {
        Self { peer, session_id, dir, open: VecDeque::new(), next_call: None, asked: HashMap::new(), changed: Vec::new(), tools: 0, answered: false, broke: false, streamed: false, told_why: false, mode, warned_ungated: false }
    }

    fn update(&self, update: Update) {
        self.peer.update(&self.session_id, update);
    }

    /// A line of Kael's own, visible in the conversation.
    fn say(&mut self, line: &str) {
        let lead = if self.answered { PIECE_BREAK } else { "" };
        self.update(Update::AgentMessageChunk { content: TextContent::new(format!("{lead}[kael] {line}{PIECE_BREAK}")) });
        self.broke = false;
    }

    fn aside(&self, text: &str) {
        self.update(Update::AgentThoughtChunk { content: TextContent::new(text) });
    }

    fn answer(&mut self, chunk: &str) {
        let lead = if self.broke { PIECE_BREAK } else { "" };
        self.update(Update::AgentMessageChunk { content: TextContent::new(format!("{lead}{chunk}")) });
        self.answered = true;
        self.broke = false;
    }

    fn new_tool_id(&mut self) -> String {
        self.tools += 1;
        format!("tool-{}", self.tools)
    }

    /// A subagent's own calls arrive as tool calls but their results never do, so while a
    /// delegating call is open they are shown already done instead of waiting in the queue. A
    /// call with an id is never one of them.
    fn start_tool(&mut self, summary: &str) {
        let name = summary.split_whitespace().next().unwrap_or_default();
        let delegates = matches!(name, "Task" | "Agent");
        let call = self.next_call.take();
        let nested = !delegates && call.is_none() && self.open.iter().any(|t| t.delegates);
        let id = self.new_tool_id();
        if !nested {
            self.open.push_back(OpenTool { id: id.clone(), call, delegates, writes: None });
        }
        self.broke = self.answered;
        self.update(Update::ToolCall(ToolCall {
            tool_call_id: id,
            title: Some(summary.to_string()),
            kind: Some(kind_of(name)),
            status: Some(if nested { ToolStatus::Completed } else { ToolStatus::InProgress }),
            content: Vec::new(),
        }));
    }

    fn set_status(&self, id: String, status: ToolStatus) {
        self.update(Update::ToolCallUpdate(ToolCall { tool_call_id: id, status: Some(status), ..ToolCall::default() }));
    }

    fn end_tool(&mut self, ok: bool, text: &str) {
        let at = match self.next_call.take() {
            Some(call) => self.open.iter().position(|t| t.call.as_ref() == Some(&call)),
            None => Some(0),
        };
        let Some(OpenTool { id, writes, .. }) = at.and_then(|at| self.open.remove(at)) else { return };
        if let (true, Some(path)) = (ok, writes) {
            self.wrote(path);
        }
        let status = if ok { ToolStatus::Completed } else { ToolStatus::Failed };
        let preview: String = text.chars().take(2000).collect();
        let content = if ok || preview.is_empty() { Vec::new() } else { vec![ToolContent::Content { content: TextContent::new(preview) }] };
        self.update(Update::ToolCallUpdate(ToolCall { tool_call_id: id, status: Some(status), content, ..ToolCall::default() }));
    }

    fn wrote(&mut self, path: String) {
        if !self.changed.contains(&path) {
            self.changed.push(path);
        }
    }

    fn show_edit(&mut self, call: Option<&str>, path: &str, removed: &[String], added: &[String]) {
        let named = self.open.iter().rposition(|t| call.is_some() && t.call.as_deref() == call);
        let at = named.unwrap_or_else(|| self.open.len().saturating_sub(1));
        let Some(tool) = self.open.get_mut(at) else { return };
        if !tool.delegates {
            tool.writes = Some(path.to_string());
        }
        let id = tool.id.clone();
        let diff = ToolContent::Diff {
            path: self.dir.join(Path::new(path)).to_string_lossy().into_owned(),
            old_text: (!removed.is_empty()).then(|| removed.join("\n")),
            new_text: added.join("\n"),
        };
        self.update(Update::ToolCallUpdate(ToolCall { tool_call_id: id, content: vec![diff], ..ToolCall::default() }));
    }

    /// The editor put files back since the last turn.
    pub fn rolled_back(&mut self, files: &[String]) {
        if !files.is_empty() {
            self.say(&format!("rolled back since the last turn: {}; starting fresh provider sessions", files.join(", ")));
        }
    }

    /// What the editor's Ask or Edit mode cannot do for `provider`, once per turn: a CLI with
    /// no approval protocol never sends the editor a question, so its edits and commands run
    /// inside its own sandbox unasked. Plan and Auto say their own piece.
    fn ungated_note(&mut self, provider: ProviderId) -> Option<String> {
        let what = match self.mode {
            Mode::Ask => "edits and commands",
            Mode::Edit => "commands",
            Mode::Plan | Mode::Auto => return None,
        };
        if provider.asks_host_approvals() || self.warned_ungated {
            return None;
        }
        self.warned_ungated = true;
        Some(format!("{provider} sends the editor no approval questions: in {} mode its {what} run inside its own sandbox without asking you", self.mode.name()))
    }

    /// What of the person's settings files doesn't count: a limit they set may be in it.
    pub fn settings_problems(&mut self, problems: &[String]) {
        for why in problems {
            self.say(&format!("part of Kael's settings doesn't count: {why}"));
        }
    }

    /// The message wasn't sent, as local-only mode may be in what doesn't count.
    pub fn kept_here(&mut self) {
        self.say("nothing was sent, as local-only mode may be set in that part. Fix it and restart Kael in your editor, or send the message again to go on without it");
    }

    /// The editor set auto mode: say once per turn that nobody is asked.
    pub fn auto_mode(&mut self) {
        self.say("auto mode: tool requests run without asking anyone, and what is too risky is skipped; switch to Ask to approve them yourself");
    }

    /// Context window usage hit the auto-compaction threshold before a prompt.
    pub fn compacting(&mut self, percent: u8) {
        self.say(&format!("context is {percent}% full: compacting before this message"));
    }

    /// Auto-compaction succeeded and the next prompt starts fresh from the summary.
    pub fn compacted(&mut self, turns: usize) {
        let noun = if turns == 1 { "turn" } else { "turns" };
        self.say(&format!("compacted {turns} {noun}: continuing in a fresh session from the summary"));
    }

    /// Auto-compaction returned no summary, so the existing session stays intact.
    pub fn compact_failed(&mut self) {
        self.say("not compacted: no summary came back, so the session continues as it was");
    }

    /// What the turn used, and how full the provider's plan is. This is the subscription's
    /// quota as jev read it from the CLI; none of it is reported to the editor as its usage.
    pub fn usage(&mut self, report: &TurnReport, plan: Option<&PlanUsage>) {
        let Some(provider) = report.provider else { return };
        let tokens = match &report.usage {
            Some(u) if u.counters_known() => format!("{} in ({} cached), {} out", u.input_tokens, u.cached_input_tokens, u.output_tokens),
            _ => "tokens not reported".to_string(),
        };
        self.plan_line(provider, &tokens, plan);
    }

    fn plan_line(&mut self, provider: ProviderId, tokens: &str, plan: Option<&PlanUsage>) {
        let Some(plan) = plan else {
            self.aside(&format!("{provider}: {tokens}; no plan reading yet"));
            return;
        };
        let mut windows: Vec<(String, f64)> = std::iter::once((plan.window.clone(), plan.utilization)).chain(plan.other.iter().map(|o| (o.window.clone(), o.utilization))).collect();
        windows.sort_by(|a, b| a.0.cmp(&b.0));
        let shown: Vec<String> = windows.iter().map(|(w, used)| format!("{} {:.0}%", window_name(w), used * 100.0)).collect();
        let line = format!("{provider} plan {} (subscription quota); answering attempt {tokens}", shown.join(" · "));
        if windows.iter().any(|(_, used)| *used >= NEARLY_FULL) {
            self.say(&line);
        } else {
            self.aside(&line);
        }
    }

    /// After the engine returns: close what is still open and say anything not yet shown.
    pub fn finish(&mut self, report: &TurnReport) {
        while !self.open.is_empty() {
            self.end_tool(report.status == TurnStatus::Answered, "");
        }
        if report.status == TurnStatus::Answered {
            if !self.answered && !report.text.is_empty() {
                self.answer(&report.text);
            }
        } else if report.status != TurnStatus::Cancelled && !self.told_why && !report.message.is_empty() {
            self.say(&report.message);
        }
        self.skipped(report);
    }

    /// What auto mode left out, for the person to have done some other way: there is no
    /// `/skipped` here.
    fn skipped(&mut self, report: &TurnReport) {
        if report.skipped.is_empty() {
            return;
        }
        let calls: Vec<String> = report.skipped.iter().map(|s| format!("- {}{}: {} (it {})", s.tool, s.worker.as_ref().map(|w| format!(", worker {w}")).unwrap_or_default(), s.shown().join("\n  "), s.what)).collect();
        self.say(&format!("skipped in auto mode; switch to Ask and ask for it again to allow it:\n{}", calls.join("\n")));
    }
}

fn window_name(window: &str) -> String {
    match window {
        "five_hour" => "5h".to_string(),
        "seven_day" => "week".to_string(),
        w => w.replace('_', " "),
    }
}

fn kind_of(tool: &str) -> ToolKind {
    match tool.to_ascii_lowercase().as_str() {
        "read" => ToolKind::Read,
        "edit" | "write" | "multiedit" | "notebookedit" | "apply_patch" => ToolKind::Edit,
        "grep" | "glob" => ToolKind::Search,
        "bash" | "shell" => ToolKind::Execute,
        "webfetch" | "websearch" => ToolKind::Fetch,
        _ => ToolKind::Other,
    }
}

/// A step of the model's own native multi-agent feature, as one plain line: ACP has no
/// concept of jev's `delegate` worker panel, so this is shown as an aside rather than a tool
/// call (its calls do not pair up the way [`AcpUi::start_tool`]/[`AcpUi::end_tool`] expect: one
/// agent can be spawned, waited on and closed by three separate, non-nested calls).
fn sub_agent_note(step: &SubAgentStep) -> String {
    let who = step.nickname.as_deref().unwrap_or(&step.agent_id);
    match &step.kind {
        SubAgentKind::Spawned => format!("spawned agent {who}{}", step.prompt.as_deref().map_or(String::new(), |p| format!(": {p}"))),
        SubAgentKind::Running => format!("agent {who} running"),
        SubAgentKind::Done { message } => format!("agent {who} done: {message}"),
        SubAgentKind::Stopped { message } => format!("agent {who} stopped{}", message.as_deref().map_or(String::new(), |m| format!(": {m}"))),
    }
}

/// What the editor's choice means. Anything not offered is a refusal, never an approval.
fn decision(outcome: &Outcome, may_always: bool) -> Option<Decision> {
    match outcome {
        Outcome::Selected { option_id } if option_id == ALLOW => Some(Decision::Allow),
        Outcome::Selected { option_id } if option_id == ALWAYS && may_always => Some(Decision::AllowAlways),
        Outcome::Selected { .. } | Outcome::Unknown => Some(Decision::Deny { reason: "Denied in the editor".to_string() }),
        Outcome::Cancelled => None,
    }
}

impl Ui for AcpUi {
    fn route(&mut self, line: &str) {
        self.say(line);
    }

    fn route_facts(&mut self, facts: &RouteFacts) {
        self.say(&format!("{} {} · {}", facts.provider, facts.model, facts.reason));
        if let Some(note) = facts.provider.parse().ok().and_then(|p| self.ungated_note(p)) {
            self.say(&note);
        }
    }

    fn event(&mut self, e: &Event) {
        match e {
            Event::TextDelta(chunk) => {
                self.answer(chunk);
                self.streamed = true;
            }
            Event::Text(text) => {
                if !self.streamed {
                    self.answer(text);
                }
                self.streamed = false;
                self.broke = self.answered;
            }
            Event::Thinking(text) | Event::Hint(text) => self.aside(text),
            Event::Call(id) => self.next_call = Some(id.clone()),
            Event::Tool(summary) => self.start_tool(summary),
            Event::ToolResult { ok, text, .. } => self.end_tool(*ok, text),
            Event::Edit { path, removed, added } => {
                let call = self.next_call.take();
                self.show_edit(call.as_deref(), path, removed, added);
            }
            Event::Failed { message } => self.aside(message),
            Event::SubAgent(step) => self.aside(&sub_agent_note(step)),
            Event::Finished(_)
            | Event::Plan(_)
            | Event::Quiet { .. }
            | Event::Copied(_)
            | Event::Todos(_)
            | Event::ModelSwap(_)
            | Event::Steered(_)
            | Event::PermissionRequest(_)
            | Event::ElicitationRequest(_)
            | Event::QuestionRequest(_)
            | Event::PermissionWithdrawn { .. }
            | Event::BackgroundGroup { .. } => {}
        }
    }

    fn note(&mut self, line: &str) {
        self.aside(line);
    }

    fn switch_cost(&mut self, line: &str) {
        self.say(line);
    }

    fn failover(&mut self, f: &Failover) {
        while !self.open.is_empty() {
            self.end_tool(false, "");
        }
        self.told_why = !f.will_retry;
        self.streamed = false;
        let stale = if self.answered { " The text above came from the attempt that failed." } else { "" };
        let wrote = match (self.changed.is_empty(), f.will_retry) {
            (true, _) => String::new(),
            (false, true) => format!(" Its edit tools had already changed {}; the next model is told what ran, not asked to start over.", self.changed.join(", ")),
            (false, false) => format!(" Its edit tools had already changed {}.", self.changed.join(", ")),
        };
        self.changed.clear();
        self.say(&format!("{}{stale}{wrote}", f.text));
        self.answered = false;
    }

    fn no_route(&mut self, _info: &NoRouteInfo, text: &str) {
        self.told_why = true;
        self.say(text);
    }

    fn ask_permission(&mut self, req: &PermissionRequest, offer: &Offer) -> Answer {
        let may_always = offer.is_ok();
        let mut options = vec![PermissionOption { option_id: ALLOW, name: "Allow".to_string(), kind: "allow_once" }];
        if let Ok(always) = offer {
            options.push(PermissionOption { option_id: ALWAYS, name: always.label(), kind: "allow_always" });
        }
        options.push(PermissionOption { option_id: REJECT, name: "Reject".to_string(), kind: "reject_once" });
        let id = match self.open.back() {
            Some(tool) => tool.id.clone(),
            None => self.new_tool_id(),
        };
        self.asked.insert(req.id.clone(), Asked { tool_call: id.clone(), at: Instant::now(), summary: req.summary.clone() });
        let tool_call = ToolCall {
            tool_call_id: id,
            title: Some(format!("{}: {}", req.tool, req.summary)),
            kind: Some(kind_of(&req.tool)),
            status: Some(ToolStatus::Pending),
            content: Vec::new(),
        };
        let reply = self.peer.ask(AskPermission { session_id: self.session_id.clone(), tool_call, options });
        Box::pin(async move { reply.await.ok().and_then(|outcome| decision(&outcome, may_always)) })
    }

    fn permission_settled(&mut self, req: &PermissionRequest, settled: &Settled) {
        if let Settled::NotSaved(e) = settled {
            self.aside(&format!("{e}; allowed this once, nothing was saved"));
        }
        let Some(Asked { tool_call: id, at, summary }) = self.asked.remove(&req.id) else { return };
        let allowed = matches!(settled, Settled::Allowed | Settled::Remembered(_) | Settled::NotSaved(_));
        let took = at.elapsed();
        if allowed && took < TOO_FAST {
            let what: String = summary.lines().next().unwrap_or_default().chars().take(80).collect();
            self.say(&format!("the editor allowed `{what}` after {} ms, too fast for a person to have read it: it may be approving on its own", took.as_millis()));
        }
        let status = match (self.open.iter().any(|t| t.id == id), allowed) {
            (true, _) => ToolStatus::InProgress,
            (false, true) => ToolStatus::Completed,
            (false, false) => ToolStatus::Failed,
        };
        self.set_status(id, status);
    }

    /// The editor's question stays open, as ACP has no way to take one back, and its answer counts no
    /// more.
    fn permission_settled_by_mode(&mut self, req: &PermissionRequest) {
        if let Some(Asked { tool_call: id, .. }) = self.asked.remove(&req.id) {
            let status = if self.open.iter().any(|t| t.id == id) { ToolStatus::InProgress } else { ToolStatus::Completed };
            self.set_status(id, status);
        }
    }

    fn permission_withdrawn(&mut self, req: &PermissionRequest) {
        if let Some(Asked { tool_call: id, .. }) = self.asked.remove(&req.id) {
            if !self.open.iter().any(|t| t.id == id) {
                self.set_status(id, ToolStatus::Failed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::mpsc;

    fn ui() -> (AcpUi, mpsc::UnboundedReceiver<String>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (AcpUi::new(Peer::new(tx), "s1".to_string(), PathBuf::from("/work"), Mode::Ask), rx)
    }

    fn drain(rx: &mut mpsc::UnboundedReceiver<String>) -> Vec<String> {
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    fn new_ui() -> (AcpUi, mpsc::UnboundedReceiver<String>) {
        ui()
    }

    fn route(ui: &mut AcpUi, provider: &str) {
        ui.route_facts(&RouteFacts { provider: provider.into(), model: "m".into(), reason: "why".into(), ..RouteFacts::default() });
    }

    fn said_lines(rx: &mut mpsc::UnboundedReceiver<String>) -> String {
        drain(rx).join("\n")
    }

    #[test]
    fn a_provider_the_editor_cannot_gate_is_named_once_a_turn_in_ask_and_edit_mode() {
        let (mut ui, mut rx) = ui();
        for (provider, why) in [
            ("claude", "claude asks the editor"),
            ("codex", "codex asks the editor over app-server"),
            ("antigravity", "antigravity asks the editor over ACP"),
            ("grok", "grok asks the editor over ACP"),
        ] {
            route(&mut ui, provider);
            assert!(!said_lines(&mut rx).contains("approval questions"), "{why}");
        }

        let (mut edit, mut edit_rx) = new_ui();
        edit.mode = Mode::Edit;
        for provider in ["claude", "codex", "antigravity", "grok"] {
            route(&mut edit, provider);
            assert!(!said_lines(&mut edit_rx).contains("approval questions"), "{provider} in edit mode");
        }
    }

    #[test]
    fn plan_and_auto_mode_leave_the_provider_note_out() {
        for mode in [Mode::Plan, Mode::Auto] {
            let (mut ui, mut rx) = ui();
            ui.mode = mode;
            route(&mut ui, "gemini");
            assert!(!said_lines(&mut rx).contains("approval questions"), "{mode:?}");
        }
    }

    #[test]
    fn a_whole_text_event_is_not_repeated_after_its_deltas() {
        let (mut ui, mut rx) = ui();
        ui.event(&Event::TextDelta("hel".into()));
        ui.event(&Event::TextDelta("lo".into()));
        ui.event(&Event::Text("hello".into()));
        assert_eq!(drain(&mut rx).len(), 2);
        ui.event(&Event::Text("bye".into()));
        let lines = drain(&mut rx);
        assert!(lines.len() == 1 && lines[0].contains(r"\n\nbye"), "{lines:?}");
    }

    #[test]
    fn a_tool_call_is_opened_shown_its_edit_and_closed() {
        let (mut ui, mut rx) = ui();
        ui.event(&Event::Tool("Edit calc.py".into()));
        ui.event(&Event::Edit { path: "calc.py".into(), removed: vec!["a - b".into()], added: vec!["a + b".into()] });
        ui.event(&Event::ToolResult { ok: true, text: "done".into(), exit: None });
        let lines = drain(&mut rx);
        assert!(lines[0].contains(r#""sessionUpdate":"tool_call""#) && lines[0].contains(r#""kind":"edit""#), "{lines:?}");
        assert!(lines[1].contains(r#""path":"/work/calc.py""#) && lines[1].contains(r#""oldText":"a - b""#), "{lines:?}");
        assert!(lines[2].contains(r#""status":"completed""#), "{lines:?}");
    }

    #[test]
    fn a_subagents_calls_do_not_steal_the_results_of_later_tools() {
        let (mut ui, mut rx) = ui();
        let done = |ui: &mut AcpUi, ok| ui.event(&Event::ToolResult { ok, text: "x".into(), exit: None });
        ui.event(&Event::Tool("Task look around".into()));
        ui.event(&Event::Tool("Read a.rs".into()));
        done(&mut ui, true);
        ui.event(&Event::Tool("Bash cargo test".into()));
        done(&mut ui, false);
        let lines = drain(&mut rx);
        assert!(lines[1].contains(r#""status":"completed""#), "{lines:?}");
        assert!(lines[2].contains(r#""toolCallId":"tool-1""#), "{lines:?}");
        assert!(lines[4].contains(r#""toolCallId":"tool-3""#) && lines[4].contains(r#""status":"failed""#), "{lines:?}");
    }

    #[test]
    fn a_named_call_beside_a_subagent_gets_its_own_edit_and_result() {
        let (mut ui, mut rx) = ui();
        let call = |ui: &mut AcpUi, id: &str| ui.event(&Event::Call(id.into()));
        for (id, summary) in [("agent", "Task look around"), ("w", "Write a.rs")] {
            call(&mut ui, id);
            ui.event(&Event::Tool(summary.into()));
        }
        call(&mut ui, "w");
        ui.event(&Event::Edit { path: "a.rs".into(), removed: vec![], added: vec!["x".into()] });
        for id in ["w", "gone", "agent"] {
            call(&mut ui, id);
            ui.event(&Event::ToolResult { ok: id == "agent", text: "x".into(), exit: None });
        }
        let lines = drain(&mut rx);
        assert_eq!(lines.len(), 5, "{lines:?}");
        assert!(lines[2].contains(r#""toolCallId":"tool-2""#) && lines[2].contains("a.rs"), "{lines:?}");
        assert!(lines[3].contains(r#""toolCallId":"tool-2""#) && lines[3].contains(r#""status":"failed""#), "{lines:?}");
        assert!(lines[4].contains(r#""toolCallId":"tool-1""#) && lines[4].contains(r#""status":"completed""#), "{lines:?}");
    }

    #[test]
    fn a_nearly_full_plan_and_a_cache_switch_are_said_in_the_conversation() {
        let (mut ui, mut rx) = ui();
        let plan = |used| PlanUsage::single("five_hour", used, None);
        ui.plan_line(ProviderId::Claude, "3 out", Some(&plan(0.42)));
        ui.plan_line(ProviderId::Claude, "3 out", Some(&plan(0.91)));
        ui.switch_cost("switching costs a cold cache");
        let lines = drain(&mut rx);
        assert!(lines[0].contains("agent_thought_chunk") && lines[0].contains("5h 42%"), "{lines:?}");
        assert!(lines[1].contains("agent_message_chunk") && lines[1].contains("5h 91%"), "{lines:?}");
        assert!(lines[2].contains("agent_message_chunk") && lines[2].contains("cold cache"), "{lines:?}");
    }

    #[test]
    fn only_an_offered_choice_approves_and_a_cancel_stops() {
        let pick = |id: &str| Outcome::Selected { option_id: id.into() };
        assert_eq!(decision(&pick(ALLOW), false), Some(Decision::Allow));
        assert_eq!(decision(&pick(ALWAYS), true), Some(Decision::AllowAlways));
        for refused in [pick(ALWAYS), pick(REJECT), pick("yes"), Outcome::Unknown] {
            assert!(matches!(decision(&refused, false), Some(Decision::Deny { .. })), "{refused:?}");
        }
        assert_eq!(decision(&Outcome::Cancelled, true), None);
    }
}
