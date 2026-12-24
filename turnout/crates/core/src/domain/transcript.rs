//! A session's conversation as Turnout shows it: each turn with what was sent, where it was
//! routed and why, its tool steps, the answer as it streams and how it ended.

use super::paths::in_full;

/// Where the engine sent a turn.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Route {
    /// The provider's name, as the person knows it ("Claude", "Codex").
    pub provider: String,
    /// The model the turn ran on.
    pub model: String,
    /// Why the engine picked it, in its own words.
    pub reason: String,
    /// Whether the turn moved away from the provider the session was on.
    pub switched: bool,
}

impl Route {
    /// Where the turn went, in plain words for the conversation: "Claude · claude-sonnet-5-5,
    /// picked for explaining", with `name` the provider's name as the person knows it. The
    /// engine's own reason ("task: explain (0.90) → claude …") stays in [`Route::reason`] for
    /// the details; a reason already in plain words is kept as it is.
    #[must_use]
    pub fn plain(&self, name: &str) -> String {
        let Some(rest) = self.reason.strip_prefix("task: ") else {
            return self.reason.clone();
        };
        let who = format!("{name} · {}", self.model);
        if self
            .reason
            .split("; ")
            .any(|clause| clause.starts_with("pinned "))
        {
            return format!("{who}, the one you pinned");
        }
        let task = rest.split([' ', '(']).next().unwrap_or("");
        match task_words(task) {
            Some(words) => format!("{who}, picked for {words}"),
            None => who,
        }
    }

    /// A short inline tag for why this model was picked ("front-end work", "pinned"), without
    /// repeating the provider or model name. `None` when there is nothing distinct to add.
    #[must_use]
    pub fn short_reason(&self) -> Option<String> {
        let rest = self.reason.strip_prefix("task: ")?;
        if self
            .reason
            .split("; ")
            .any(|clause| clause.starts_with("pinned "))
        {
            return Some("pinned".to_owned());
        }
        let task = rest.split([' ', '(']).next().unwrap_or("");
        task_words(task).map(str::to_owned)
    }
}

/// The engine's name for a kind of work, as words that follow "picked for". `None` for work
/// it couldn't tell.
fn task_words(task: &str) -> Option<&'static str> {
    Some(match task {
        "security" => "security work",
        "hard_debug" => "hard debugging",
        "review" => "reviewing code",
        "feature" => "building a feature",
        "frontend" => "front-end work",
        "docs" => "writing docs",
        "explain" => "explaining",
        "current_info" => "up-to-date facts",
        "simple_edit" => "a small edit",
        _ => return None,
    })
}

/// How far a tool step got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepState {
    /// Running now.
    Running,
    /// Finished well.
    Done,
    /// Finished with an error or a non-zero exit.
    Failed,
    /// Cut off when the person stopped the turn while it ran: neither done nor failed.
    Stopped,
}

/// One tool step of a turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// What the step does, as the engine names it ("Read src/lib.rs", "cargo test").
    pub label: String,
    /// How it went.
    pub state: StepState,
    /// The last lines it printed, kept short, when it failed.
    pub output: String,
    /// The file it edited, with lines added and removed.
    pub edit: Option<Edit>,
}

/// The command in a message that starts with `!` ("!git status" is "git status"): the message
/// box's bash mode. A lone `!` and a message that starts with `!!` are ordinary messages.
#[must_use]
pub fn shell_command(text: &str) -> Option<&str> {
    let rest = text.trim().strip_prefix('!')?;
    let command = rest.trim();
    (!command.is_empty() && !rest.starts_with('!')).then_some(command)
}

/// A step's label split for showing: what it does in plain words, and what it acted on.
/// The engine names a step by its tool and the tool's main input ("Bash cargo test",
/// "Read src/lib.rs"); a label that starts with no known tool comes back whole. A call to a
/// connected tool reads as "Use" and the server and tool ("linear \u{b7} list_issues"), whether
/// the provider names it `mcp__linear__list_issues` (Claude) or `call_mcp_tool linear
/// list_issues` (Antigravity). Each part is one line: a long script reads as one line, cut by
/// the view.
pub fn step_words(label: &str) -> (String, String) {
    let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let (tool, rest) = label.split_once(char::is_whitespace).unwrap_or((label, ""));
    if let Some(call) = connected_tool(tool, rest) {
        return ("Use".to_owned(), one_line(&call));
    }
    let verb = match tool {
        "Bash" | "Shell" | "shell" | "run_command" | "exec" | "exec_command" => "Run",
        "Read" | "read_file" | "NotebookRead" => "Read",
        "Edit" | "MultiEdit" | "apply_patch" | "edit_file" | "NotebookEdit" => "Edit",
        "Write" | "write_file" => "Write",
        "Grep" | "grep" | "search" => "Search for",
        "Glob" | "glob" | "LS" | "list_dir" => "Look in",
        "WebFetch" | "fetch" => "Fetch",
        "WebSearch" | "web_search" => "Search the web for",
        "Task" | "Agent" => "Hand off",
        "TodoWrite" | "update_plan" => return ("Update the plan".to_owned(), String::new()),
        _ => return (one_line(label), String::new()),
    };
    (verb.to_owned(), one_line(rest))
}

/// "linear \u{b7} list_issues" for a call to a connected (MCP) tool, and what follows it.
fn connected_tool(tool: &str, rest: &str) -> Option<String> {
    let (server, name, rest) = match tool.strip_prefix("mcp__") {
        Some(full) => {
            let (server, name) = full.split_once("__")?;
            (server, name, rest)
        }
        None if matches!(tool, "call_mcp_tool" | "mcp_tool" | "use_mcp_tool") => {
            let mut words = rest.split_whitespace();
            match (words.next(), words.next()) {
                (Some(server), Some(name)) => {
                    let after = rest.trim_start()[server.len()..].trim_start()[name.len()..].trim();
                    (server, name, after)
                }
                // An older engine names no server: say so plainly.
                _ => return Some("a connected tool".to_owned()),
            }
        }
        None => return None,
    };
    let rest = rest.trim();
    Some(if rest.is_empty() {
        format!("{server} \u{b7} {name}")
    } else {
        format!("{server} \u{b7} {name} {rest}")
    })
}

/// Whether an engine note only says that a tool call was allowed without asking
/// ("\u{2713} auto-allowed \u{2026}", "\u{2713} allowed (remembered) \u{2026}"). The step list
/// already shows the call, so the conversation leaves these out.
pub fn is_allowed_unasked(note: &str) -> bool {
    let note = note.trim_start();
    note.starts_with("\u{2713} auto-allowed ") || note.starts_with("\u{2713} allowed (")
}

/// The engine's note for a turn the person stopped; the turn's own "You stopped this turn"
/// says it once the turn shows as stopped.
const STOPPED_NOTE: &str = "[cancelled]";

/// An engine note in plain words: its "[verify]"-style tag dropped and its first letter made a
/// capital, and the note about what switching models costs in prompt cache said simply.
/// Backticks are kept: the note line shows them as code.
#[must_use]
pub fn plain_note(note: &str) -> String {
    let note = note.trim();
    if let Some(words) = switch_cost_words(note) {
        return words;
    }
    let rest = note
        .strip_prefix('[')
        .and_then(|r| r.split_once("] "))
        .filter(|(tag, _)| {
            !tag.is_empty() && tag.chars().all(|c| c.is_ascii_lowercase() || c == ' ')
        })
        .map_or(note, |(_, rest)| rest.trim_start());
    let mut chars = rest.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Whether `note` is the routine cache-rebuild notice emitted when switching models.
#[must_use]
pub fn is_switch_cost(note: &str) -> bool {
    switch_cost_words(note.trim()).is_some()
}

/// "switching claude claude-sonnet-5-5 to deepseek deepseek-chat rebuilds ~500 tokens uncached
/// (…)" as "The next model reads about 500 tokens of this conversation again, without a cache."
fn switch_cost_words(note: &str) -> Option<String> {
    let rest = note.strip_prefix("switching ")?;
    let (_, after) = rest.split_once(" rebuilds ~")?;
    let (tokens, _) = after.split_once(" tokens uncached")?;
    Some(format!(
        "The next model reads about {tokens} tokens of this conversation again, without a cache."
    ))
}

/// A file a step changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    /// The file, relative to the folder where it can be.
    pub path: String,
    /// Lines added.
    pub added: u32,
    /// Lines removed.
    pub removed: u32,
}

/// How a turn ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnEnd {
    /// The model finished its answer.
    Done,
    /// The person stopped it.
    Stopped,
    /// It failed; the engine's words.
    Failed(String),
    /// No model could take it; the engine's words.
    NoRoute(String),
}

/// One thing the engine reports while a turn runs, in Turnout's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnEvent {
    /// The engine picked where the turn runs.
    Routed(Route),
    /// A model failed mid-turn; the engine moves on to another one or stops.
    Switched(Switch),
    /// A line from the engine about the turn (failover, verification).
    Note(String),
    /// The model is thinking; its reasoning, one block.
    Thinking(String),
    /// The provider's id of the call that the next step event is of: steps can run at once, and
    /// one that started later can be over first.
    Call(String),
    /// A tool step started.
    StepStarted(String),
    /// The running step printed more: everything it has printed so far, of which the last
    /// lines show (a `!command` run from the message box streams this way).
    StepOutput(String),
    /// The running step finished.
    StepFinished { ok: bool, output: String },
    /// The answer was stopped to go on under another setting: the step it was on didn't finish.
    Moved,
    /// A step changed a file.
    Edited(Edit),
    /// Every file that differs from before the turn, also those a shell command changed.
    Changed(Changed),
    /// Answer text, added as it streams.
    Text(String),
    /// How full the context is after the turn: tokens used and the window.
    Context { used: u64, window: u64 },
    /// What the turn spent: tokens in and out, when the provider reported them.
    Spent(Option<(u64, u64)>),
    /// The turn ended.
    Ended(TurnEnd),
}

/// A model that failed during a turn, and what the engine did next.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Switch {
    /// When, from the start of the turn, in ms.
    pub at_ms: u64,
    /// How many steps had run.
    pub at_step: usize,
    /// The provider that failed ("Codex").
    pub from: String,
    /// Its model.
    pub model: String,
    /// What went wrong, as a label ("Server error").
    pub what: String,
    /// The same as what the provider did ("hit a server error", "ran out of credit").
    pub how: String,
    /// What the provider's CLI said, cut short.
    pub said: String,
    /// The failed attempt had written text, which was dropped.
    pub dropped: bool,
    /// Whether another model is tried next.
    pub retry: bool,
    /// The model that took over, once the engine routes again.
    pub to: Option<Route>,
    /// When the provider can take turns again, when it hit a limit and said so: a time as its
    /// CLI wrote it ("5pm", "Nov 24") or seconds since the epoch.
    pub back: Option<String>,
}

/// One line for the switches of a turn: "Codex hit a server error twice. DeepSeek took over
/// at step 47."
#[must_use]
pub fn switch_summary(switches: &[Switch]) -> String {
    let Some(first) = switches.first() else {
        return String::new();
    };
    let Some(last) = switches.last() else {
        return String::new();
    };
    let same = switches
        .iter()
        .all(|s| s.from == first.from && s.how == first.how);
    let mut line = if same {
        let times = match switches.len() {
            1 => String::new(),
            2 => " twice".to_owned(),
            n => format!(" {n} times"),
        };
        format!("{} {}{times}.", first.from, first.how)
    } else {
        let names: Vec<&str> = switches.iter().map(|s| s.from.as_str()).collect();
        let mut seen: Vec<&str> = Vec::new();
        for n in names {
            if !seen.contains(&n) {
                seen.push(n);
            }
        }
        format!("{} failed.", join_and(&seen))
    };
    match (&last.to, last.retry) {
        (Some(to), _) if last.at_step > 0 => {
            line.push_str(&format!(
                " {} took over at step {}.",
                to.provider, last.at_step
            ));
        }
        (Some(to), _) => line.push_str(&format!(" {} took over.", to.provider)),
        (None, true) => line.push_str(" Trying another model."),
        (None, false) => line.push_str(" The turn ended there."),
    }
    line
}

/// A model that failed during a turn, as the "No model could finish" card lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    /// The provider ("Codex").
    pub name: String,
    /// What went wrong and how often, in sentence case: "Server error, twice".
    pub what: String,
    /// What it did, for a sentence: "hit its usage limit".
    pub how: String,
    /// When it can take turns again, as [`Switch::back`] has it.
    pub back: Option<String>,
}

/// Each model that failed during a turn, once, with what went wrong in a few words and how
/// often: Codex, "Server error, twice". In the order they first failed.
#[must_use]
pub fn failed_models(switches: &[Switch]) -> Vec<Failed> {
    let mut rows: Vec<(Failed, usize)> = Vec::new();
    for s in switches {
        match rows.iter_mut().find(|r| r.0.name == s.from) {
            Some(row) => {
                row.1 += 1;
                if s.back.is_some() {
                    row.0.back.clone_from(&s.back);
                }
            }
            None => rows.push((
                Failed {
                    name: s.from.clone(),
                    what: s.what.clone(),
                    how: s.how.clone(),
                    back: s.back.clone(),
                },
                1,
            )),
        }
    }
    rows.into_iter()
        .map(|(mut f, n)| {
            match n {
                1 => {}
                2 => f.what.push_str(", twice"),
                n => f.what.push_str(&format!(", {n} times")),
            }
            f
        })
        .collect()
}

/// The one sentence over the "No model could finish" card: who failed and how, and whether the
/// others were left out: "Claude hit its usage limit. The other AIs were skipped." `skipped`
/// counts the AIs that were not tried because they aren't ready.
#[must_use]
pub fn no_route_words(failed: &[Failed], skipped: usize) -> String {
    let mut line = match failed {
        [] => "No AI could take this turn.".to_owned(),
        [one] => format!("{} {}.", one.name, one.how),
        many => {
            let names: Vec<&str> = many.iter().map(|f| f.name.as_str()).collect();
            format!("{} failed.", join_and(&names))
        }
    };
    match skipped {
        0 => {}
        1 => line.push_str(" The other AI was skipped."),
        _ => line.push_str(" The other AIs were skipped."),
    }
    line
}

/// "Claude, Codex and Grok".
pub(crate) fn join_and(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The files a turn changed, as the engine found them by looking before and after it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Changed {
    /// The chat's folder, which the paths of a turn's own edits may be relative to.
    pub folder: String,
    pub files: Vec<Edit>,
    /// How many more there are than `files` has.
    pub more: usize,
    /// Another chat worked in the folder meanwhile, so some may be its.
    pub shared: bool,
}

/// Git work the agent does with jev-code's own `/commit` and `/pr` prompts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Canned {
    Commit,
    PullRequest,
}

impl Canned {
    /// What the turn shows as the person's message.
    pub fn label(self) -> &'static str {
        match self {
            Self::Commit => "Commit the changes",
            Self::PullRequest => "Open a pull request",
        }
    }

    /// The same with what the person said about it.
    #[must_use]
    pub fn shown(self, words: Option<&str>) -> String {
        words.map_or_else(|| self.label().to_owned(), |words| format!("{}: {words}", self.label()))
    }
}

/// What a turn ran in place of a message, with what the person said about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ran {
    /// `/compact`, and what to keep above all.
    Compact(Option<String>),
    /// `/commit` or `/pr`.
    Git(Canned, Option<String>),
}

/// One turn: what the person sent and everything the engine did with it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Turn {
    /// What the person typed.
    pub prompt: String,
    /// The command it ran, when `prompt` only names one.
    pub ran: Option<Ran>,
    /// Files sent with it, by name.
    pub attachments: Vec<String>,
    /// Where it ran.
    pub route: Option<Route>,
    /// Models that failed during the turn, in order.
    pub switches: Vec<Switch>,
    /// The engine's notes about the turn.
    pub notes: Vec<String>,
    /// Whether the model is thinking right now.
    pub thinking: bool,
    /// What the model reasoned, its blocks apart by a blank line; shown when asked for.
    pub reasoning: String,
    /// How long the model thought before what it reasoned came in, in ms; `None` for a turn
    /// whose thinking this window didn't see.
    pub thought_ms: Option<u64>,
    /// When the engine last said something about the turn, in ms since the epoch: thinking that
    /// comes in started then.
    pub heard_ms: u64,
    /// Tool steps, in order.
    pub steps: Vec<Step>,
    /// The files it changed that no step says it edited (a shell command did), and how many more
    /// there are than fit.
    pub changed: Vec<Edit>,
    pub changed_more: usize,
    /// Whether some of them may be another chat's.
    pub changed_shared: bool,
    /// The answer so far.
    pub answer: String,
    /// How it ended; `None` while it runs.
    pub end: Option<TurnEnd>,
    /// When the person sent it, in ms since the epoch.
    pub asked_ms: u64,
    /// How long it took, once it ended.
    pub took_ms: Option<u64>,
    /// Where it was typed, when that was another program with the session open.
    pub typed_in: Option<super::elsewhere::Place>,
    /// How much of `answer` was there when the model now answering started: what a failed
    /// attempt wrote after it is dropped with the attempt.
    pub attempt_from: usize,
    /// The steps whose result hasn't come yet, oldest first, each with its provider's id of the
    /// call when it gives one.
    pub waiting: Vec<(Option<String>, usize)>,
    /// The call the next step event is of.
    pub next_call: Option<String>,
    /// The tokens its provider reported, in and out; `None` when it reported none.
    pub tokens: Option<(u64, u64)>,
    /// The context it filled when it ended and the window, when its provider said.
    pub context: Option<(u64, u64)>,
}

/// What a turn says when it may list files of another chat.
const SHARED_FOLDER: &str = "Another chat worked in this folder at the same time, so some of the files that commands changed may be its.";

/// How the message opens that Kael sends by itself once its helpers are done.
const HELPERS_DONE: &str = "[workers] Every task";

/// Whether `prompt` is Kael's own, which the terminal doesn't count as a message.
pub fn is_kaels(prompt: &str) -> bool {
    prompt.rsplit("\n\n---\n\n").next().is_some_and(|p| p.starts_with(HELPERS_DONE))
}

/// Saved turns as the person asked them: the engine saves each failed attempt of a turn (one
/// model failed, the next took over) on its own, so a failed one followed by another attempt
/// of the same turn is folded into it, its steps first, and what it wrote when it didn't fail but
/// moved on to another setting. Attempts of one turn share the time it
/// was asked; a turn saved before times were kept matches by its prompt instead.
pub fn one_per_ask(turns: Vec<Turn>) -> Vec<Turn> {
    let mut out: Vec<Turn> = Vec::with_capacity(turns.len());
    for mut turn in turns {
        if out.last().is_some_and(|last| goes_on(last, &turn)) {
            if let Some(first) = out.pop() {
                turn.goes_on_from(first);
            }
        }
        out.push(turn);
    }
    out
}

/// Whether `next` is another attempt at `turn`, which failed: see [`one_per_ask`].
pub(super) fn goes_on(turn: &Turn, next: &Turn) -> bool {
    matches!(turn.end, Some(TurnEnd::Failed(_) | TurnEnd::NoRoute(_)))
        && if turn.asked_ms > 0 {
            turn.asked_ms == next.asked_ms
        } else {
            next.asked_ms == 0 && turn.prompt == next.prompt
        }
}

/// The lines of output kept for a step.
const OUTPUT_LINES: usize = 12;

/// The same for a step of a `!command`, whose output is what the person asked for.
const SHELL_OUTPUT_LINES: usize = 60;

impl Step {
    /// What the step changed: nothing when it failed, was refused or was stopped.
    pub fn changed(&self) -> Option<&Edit> {
        let ended_badly = matches!(self.state, StepState::Failed | StepState::Stopped);
        self.edit.as_ref().filter(|_| !ended_badly)
    }
}

impl Turn {
    /// A new turn for `prompt`, sent at `asked_ms`.
    pub fn new(prompt: impl Into<String>, attachments: Vec<String>, asked_ms: u64) -> Self {
        Self {
            prompt: prompt.into(),
            attachments,
            asked_ms,
            heard_ms: asked_ms,
            ..Self::default()
        }
    }

    /// Takes in the attempt before this one: its steps, and what of its answer stays.
    pub(super) fn goes_on_from(&mut self, mut before: Self) {
        before.steps.append(&mut self.steps);
        std::mem::swap(&mut self.steps, &mut before.steps);
        before.answer.truncate(before.attempt_from);
        before.answer = before.answer.trim_end().to_owned();
        if !self.answer.is_empty() {
            before.next_paragraph();
        }
        self.attempt_from += before.answer.len();
        self.answer.insert_str(0, &before.answer);
    }

    /// Whether the turn is still running.
    pub fn running(&self) -> bool {
        self.end.is_none()
    }

    /// Whether it only sums up the chat (`/compact`), which is no turn of it.
    pub fn sums_up(&self) -> bool {
        matches!(self.ran, Some(Ran::Compact(_)))
    }

    /// What the running turn is doing, in one word, the same in the conversation header and the
    /// session list: "Working" while a step runs, "Writing" while its answer comes in, "Thinking"
    /// before it has shown anything, and "Working" between steps.
    pub fn activity(&self) -> &'static str {
        if self.steps.iter().any(|s| s.state == StepState::Running) {
            "Working"
        } else if !self.answer.is_empty() {
            "Writing"
        } else if self.steps.is_empty() {
            "Thinking"
        } else {
            "Working"
        }
    }

    /// Takes in one event.
    pub fn apply(&mut self, event: TurnEvent, now_ms: u64) {
        let heard_ms = self.heard_ms;
        // A bare "thinking" mark says it goes on, not that something came in.
        if !matches!(&event, TurnEvent::Thinking(text) if text.trim().is_empty()) {
            self.heard_ms = now_ms;
        }
        match event {
            TurnEvent::Routed(route) => {
                if let Some(last) = self.switches.last_mut() {
                    if last.retry && last.to.is_none() {
                        last.to = Some(route.clone());
                    }
                }
                self.route = Some(route);
                self.attempt_from = self.answer.len();
            }
            TurnEvent::Switched(mut switch) => {
                switch.at_ms = now_ms.saturating_sub(self.asked_ms);
                switch.at_step = self.steps.len();
                // The engine dropped what the failed model wrote, so the answer does too: the
                // next model's answer starts where this one's did.
                if switch.dropped {
                    let from = self.attempt_from.min(self.answer.len());
                    if self.answer.is_char_boundary(from) {
                        self.answer.truncate(from);
                    }
                }
                self.stop_running();
                self.switches.push(switch);
            }
            TurnEvent::Note(note) if is_allowed_unasked(&note) => {}
            TurnEvent::Note(note)
                if note.starts_with(STOPPED_NOTE) && self.end == Some(TurnEnd::Stopped) => {}
            TurnEvent::Note(note) => self.notes.push(note),
            TurnEvent::Thinking(text) => {
                self.thinking = true;
                let text = text.trim();
                if !text.is_empty() {
                    let took = now_ms.saturating_sub(heard_ms);
                    self.thought_ms = Some(self.thought_ms.unwrap_or(0).saturating_add(took));
                    if !self.reasoning.is_empty() {
                        self.reasoning.push_str("\n\n");
                    }
                    self.reasoning.push_str(text);
                }
            }
            TurnEvent::Call(id) => self.next_call = Some(id),
            TurnEvent::StepStarted(label) => {
                self.thinking = false;
                self.next_paragraph();
                let call = self.next_call.take();
                self.finish_unnamed();
                self.waiting.push((call, self.steps.len()));
                self.steps.push(Step {
                    label,
                    state: StepState::Running,
                    output: String::new(),
                    edit: None,
                });
            }
            TurnEvent::StepOutput(output) => {
                let limit = self.output_lines();
                if let Some(step) = self.steps.iter_mut().rev().find(|s| s.state == StepState::Running) {
                    step.output = tail_lines(&output, limit);
                }
            }
            TurnEvent::StepFinished { ok, output } => self.finish_step(ok, &output),
            TurnEvent::Moved => {
                self.stop_running();
                self.next_paragraph();
            }
            TurnEvent::Edited(edit) => self.record_edit(edit),
            TurnEvent::Changed(Changed { folder, mut files, more, shared }) => {
                let named = self.steps.iter().filter_map(Step::changed);
                let named: Vec<_> = named.map(|e| in_full(&folder, &e.path)).collect();
                files.retain(|f| !named.contains(&in_full(&folder, &f.path)));
                self.changed_shared = shared && !files.is_empty();
                if self.changed_shared {
                    self.notes.push(SHARED_FOLDER.into());
                }
                (self.changed, self.changed_more) = (files, more);
            }
            TurnEvent::Text(text) => {
                self.thinking = false;
                self.answer.push_str(&text);
            }
            TurnEvent::Context { used, window } => self.context = Some((used, window)),
            TurnEvent::Spent(tokens) => self.tokens = tokens,
            TurnEvent::Ended(end) => {
                self.thinking = false;
                let kept = self.answer.trim_end().len();
                self.answer.truncate(kept);
                if end == TurnEnd::Stopped {
                    self.stop_running();
                } else {
                    let state = if matches!(end, TurnEnd::Failed(_)) { StepState::Failed } else { StepState::Done };
                    for step in self.steps.iter_mut().filter(|s| s.state == StepState::Running) {
                        step.state = state;
                    }
                    self.waiting.clear();
                }
                self.took_ms = Some(now_ms.saturating_sub(self.asked_ms));
                if end == TurnEnd::Stopped {
                    self.notes.retain(|n| !n.starts_with(STOPPED_NOTE));
                }
                self.end = Some(end);
            }
        }
    }

    /// Marks the newest step done, when it still runs and its provider gives calls no name: such
    /// a one may never say how it went.
    fn finish_unnamed(&mut self) {
        let Some((None, at)) = self.waiting.last() else { return };
        if let Some(step) = self.steps.get_mut(*at).filter(|s| s.state == StepState::Running) {
            step.state = StepState::Done;
        }
    }

    /// Where in `waiting` the call that was just named is; the oldest one when none was.
    fn named(&mut self) -> Option<usize> {
        match self.next_call.take() {
            Some(call) => self.waiting.iter().position(|(id, _)| id.as_ref() == Some(&call)),
            None => (!self.waiting.is_empty()).then_some(0),
        }
    }

    /// A step's result came.
    fn finish_step(&mut self, ok: bool, output: &str) {
        let limit = self.output_lines();
        let at = self.named().map(|at| self.waiting.remove(at).1);
        if let Some(step) = at.and_then(|at| self.steps.get_mut(at)) {
            step.state = if ok { StepState::Done } else { StepState::Failed };
            step.output = tail_lines(output, limit);
        }
    }

    /// How many of a step's last output lines are kept.
    fn output_lines(&self) -> usize {
        if shell_command(&self.prompt).is_some() {
            SHELL_OUTPUT_LINES
        } else {
            OUTPUT_LINES
        }
    }

    /// What the AI says after a step is a new paragraph, as in the saved answer and the terminal,
    /// not glued onto the sentence before the step.
    fn next_paragraph(&mut self) {
        if !self.answer.is_empty() && !self.answer.ends_with('\n') {
            self.answer.push_str("\n\n");
        }
    }

    /// Marks the steps still running as stopped: the person ended the turn before they finished.
    /// An edit always says how it went, so one that didn't is among them.
    fn stop_running(&mut self) {
        for (_, at) in std::mem::take(&mut self.waiting) {
            if let Some(step) = self.steps.get_mut(at).filter(|s| s.state == StepState::Running || s.edit.is_some()) {
                step.state = StepState::Stopped;
            }
        }
        self.next_call = None;
    }

    fn record_edit(&mut self, edit: Edit) {
        let own = if self.next_call.is_some() { self.named() } else { None };
        let own = own.and_then(|at| self.waiting.get(at)).map(|(_, at)| *at);
        let newest = || self.steps.iter().rposition(|s| s.edit.is_none());
        let at = own.filter(|at| self.steps.get(*at).is_some_and(|s| s.edit.is_none())).or_else(newest);
        match at.and_then(|at| self.steps.get_mut(at)) {
            Some(step) => step.edit = Some(edit),
            None => self.steps.push(Step {
                label: format!("Edit {}", edit.path),
                state: StepState::Done,
                output: String::new(),
                edit: Some(edit),
            }),
        }
    }

    /// The files this turn changed, each once, with its lines added and removed summed.
    pub fn files(&self) -> Vec<Edit> {
        let mut files: Vec<Edit> = Vec::new();
        for edit in self.steps.iter().filter_map(Step::changed).chain(&self.changed) {
            match files.iter_mut().find(|f| f.path == edit.path) {
                Some(file) => {
                    file.added = file.added.saturating_add(edit.added);
                    file.removed = file.removed.saturating_add(edit.removed);
                }
                None => files.push(edit.clone()),
            }
        }
        files
    }

    /// Whether putting its files back leaves the work of other chats alone, as far as is known.
    pub fn can_put_back(&self) -> bool {
        !self.changed_shared && !self.files().is_empty() || self.steps.iter().any(|s| s.changed().is_some())
    }

    /// Whether the turn moved past a failed step: a later step finished. Its output then
    /// says less than it did while the turn was stuck on it.
    pub fn moved_past(&self, index: usize) -> bool {
        self.steps
            .get(index + 1..)
            .is_some_and(|later| later.iter().any(|s| s.state == StepState::Done))
    }

    /// The steps that failed.
    pub fn failed_steps(&self) -> usize {
        self.steps
            .iter()
            .filter(|s| s.state == StepState::Failed)
            .count()
    }

    /// The AI's own plan from its last plan update ("TodoWrite 2/5 Running the tests"): items
    /// done, items in all, and the one it is on. `None` when it shared no plan.
    pub fn plan(&self) -> Option<(usize, usize, String)> {
        self.steps.iter().rev().find_map(|s| {
            let rest = s
                .label
                .strip_prefix("TodoWrite ")
                .or_else(|| s.label.strip_prefix("update_plan "))?;
            let (count, now) = rest.split_once(' ').unwrap_or((rest, ""));
            let (done, all) = count.split_once('/')?;
            Some((done.parse().ok()?, all.parse().ok()?, now.to_owned()))
        })
    }
}

/// The last `n` lines of `text`.
fn tail_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.trim_end().lines().collect();
    let start = lines.len().saturating_sub(n);
    lines.get(start..).unwrap_or_default().join("\n")
}

/// How a turn's steps are shown: a long run folds into one line, with the latest few open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepFold {
    /// How many steps the summary line stands for.
    pub folded: usize,
    /// The indices of the steps shown in full.
    pub shown: Vec<usize>,
}

/// Steps shown in full when the list is folded.
pub const OPEN_STEPS: usize = 3;

/// Folds `steps` so 20 or 120 steps read as one line plus the latest [`OPEN_STEPS`]; a failed
/// step always stays in view. `open` shows them all.
pub fn fold_steps(steps: &[Step], open: bool) -> StepFold {
    let total = steps.len();
    if open || total <= OPEN_STEPS.saturating_add(1) {
        return StepFold {
            folded: 0,
            shown: (0..total).collect(),
        };
    }
    let cut = total.saturating_sub(OPEN_STEPS);
    let mut shown: Vec<usize> = (0..cut)
        .filter(|&i| steps.get(i).is_some_and(|s| s.state == StepState::Failed))
        .collect();
    let folded = cut.saturating_sub(shown.len());
    shown.extend(cut..total);
    StepFold { folded, shown }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_labels_read_as_plain_words() {
        assert_eq!(
            step_words("Bash cargo test -p parser"),
            ("Run".to_owned(), "cargo test -p parser".to_owned())
        );
        assert_eq!(
            step_words("Read src/lib.rs"),
            ("Read".to_owned(), "src/lib.rs".to_owned())
        );
        assert_eq!(
            step_words("Add tests for blank input"),
            ("Add tests for blank input".to_owned(), String::new())
        );
        assert_eq!(
            step_words("TodoWrite"),
            ("Update the plan".to_owned(), String::new())
        );
    }

    #[test]
    fn a_script_reads_as_one_line() {
        assert_eq!(
            step_words("Bash python3 -c '\nimport json\n    print(1)'"),
            (
                "Run".to_owned(),
                "python3 -c ' import json print(1)'".to_owned()
            )
        );
    }

    #[test]
    fn connected_tools_name_their_server_and_tool() {
        let used = |arg: &str| ("Use".to_owned(), arg.to_owned());
        assert_eq!(
            step_words("call_mcp_tool linear list_issues"),
            used("linear \u{b7} list_issues")
        );
        assert_eq!(
            step_words("mcp__linear__list_issues"),
            used("linear \u{b7} list_issues")
        );
        assert_eq!(
            step_words("mcp__github__get_file src/lib.rs"),
            used("github \u{b7} get_file src/lib.rs")
        );
        assert_eq!(step_words("call_mcp_tool"), used("a connected tool"));
    }

    #[test]
    fn a_failed_step_is_moved_past_once_a_later_one_finishes() {
        let mut turn = Turn::new("hi", vec![], 0);
        turn.apply(TurnEvent::StepStarted("Bash python3 -c x".into()), 0);
        turn.apply(
            TurnEvent::StepFinished {
                ok: false,
                output: "SyntaxError".into(),
            },
            0,
        );
        assert!(!turn.moved_past(0));
        turn.apply(TurnEvent::StepStarted("Bash python3 -c y".into()), 0);
        assert!(!turn.moved_past(0), "still running");
        turn.apply(
            TurnEvent::StepFinished {
                ok: true,
                output: String::new(),
            },
            0,
        );
        assert!(turn.moved_past(0));
    }

    #[test]
    fn a_message_starting_with_a_bang_is_a_shell_command() {
        assert_eq!(shell_command("!git status"), Some("git status"));
        assert_eq!(shell_command("  ! ls -la "), Some("ls -la"));
        for plain in ["!", "!  ", "!!important", "hello !x", ""] {
            assert_eq!(shell_command(plain), None, "{plain:?}");
        }
    }

    #[test]
    fn a_running_step_shows_what_it_has_printed_so_far() {
        let mut turn = Turn::new("!sleep", vec![], 0);
        turn.apply(TurnEvent::StepStarted("Bash sleep 1".into()), 0);
        turn.apply(TurnEvent::StepOutput("a\nb".into()), 0);
        assert_eq!(turn.steps[0].output, "a\nb");
        assert_eq!(turn.steps[0].state, StepState::Running);
        turn.apply(TurnEvent::StepFinished { ok: true, output: "a\nb\nc".into() }, 0);
        assert_eq!(turn.steps[0].output, "a\nb\nc");
    }

    #[test]
    fn text_after_a_step_starts_a_new_paragraph() {
        let mut turn = Turn::new("hi", vec![], 0);
        turn.apply(TurnEvent::Text("I'll read it first.".into()), 0);
        turn.apply(TurnEvent::StepStarted("Read a.rs".into()), 0);
        turn.apply(
            TurnEvent::StepFinished {
                ok: true,
                output: String::new(),
            },
            0,
        );
        turn.apply(TurnEvent::StepStarted("Read b.rs".into()), 0);
        turn.apply(TurnEvent::Text("Eleven tests is thin.".into()), 0);
        assert_eq!(turn.answer, "I'll read it first.\n\nEleven tests is thin.");
        turn.apply(TurnEvent::StepStarted("Bash cargo test".into()), 0);
        turn.apply(TurnEvent::Ended(TurnEnd::Done), 0);
        assert_eq!(
            turn.answer, "I'll read it first.\n\nEleven tests is thin.",
            "no break left at the end"
        );
    }

    #[test]
    fn the_stop_note_goes_once_the_turn_shows_as_stopped() {
        let mut turn = Turn::new("hi", vec![], 0);
        turn.apply(
            TurnEvent::Note("[cancelled] stopped by the user; the turn was not retried".into()),
            0,
        );
        assert_eq!(turn.notes.len(), 1);
        turn.apply(TurnEvent::Ended(TurnEnd::Stopped), 0);
        assert!(turn.notes.is_empty());
        turn.apply(TurnEvent::Note("[cancelled] late".into()), 0);
        assert!(turn.notes.is_empty());
    }

    #[test]
    fn notes_read_in_plain_words() {
        assert_eq!(plain_note("[verify] the check passed"), "The check passed");
        assert_eq!(plain_note("[verify] running `cargo test`"), "Running `cargo test`");
        assert_eq!(plain_note("[error] Nothing was sent"), "Nothing was sent");
        assert_eq!(plain_note("[quality retry] go on"), "Go on");
        assert_eq!(plain_note("Verified: tests pass"), "Verified: tests pass");
        assert_eq!(plain_note("[Note] kept as it is"), "[Note] kept as it is");
        assert_eq!(
            plain_note("switching claude claude-sonnet-5-5 to deepseek deepseek-chat rebuilds ~500 tokens uncached (about 450 tokens of extra input cost, assuming a cached read costs 10%)"),
            "The next model reads about 500 tokens of this conversation again, without a cache."
        );
        assert_eq!(plain_note(""), "");
    }

    #[test]
    fn notes_that_a_call_was_allowed_are_left_out() {
        let mut turn = Turn::new("hi", vec![], 0);
        for note in [
            "\u{2713} auto-allowed Arguments={} ServerName=linear ToolName=whoami",
            "\u{2713} allowed (remembered) cargo test",
            "\u{2713} allowed (CODE_ALLOWED_TOOLS) ls",
            "Verified: tests pass",
        ] {
            turn.apply(TurnEvent::Note(note.into()), 0);
        }
        assert_eq!(turn.notes, vec!["Verified: tests pass".to_owned()]);
    }

    #[test]
    fn each_failed_model_is_listed_once_with_how_often() {
        let fail = |from: &str, what: &str| Switch {
            from: from.into(),
            what: what.into(),
            ..Switch::default()
        };
        let switches = [
            fail("Codex", "Server error"),
            fail("DeepSeek", "Server error"),
            fail("Codex", "Server error"),
            Switch {
                back: Some("1794853451".into()),
                ..fail("Claude", "Usage limit")
            },
        ];
        let rows: Vec<(String, String, Option<String>)> = failed_models(&switches)
            .into_iter()
            .map(|f| (f.name, f.what, f.back))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("Codex".to_owned(), "Server error, twice".to_owned(), None),
                ("DeepSeek".to_owned(), "Server error".to_owned(), None),
                (
                    "Claude".to_owned(),
                    "Usage limit".to_owned(),
                    Some("1794853451".to_owned())
                ),
            ]
        );
        assert!(failed_models(&[]).is_empty());
    }

    #[test]
    fn the_no_route_card_says_who_failed_once_and_that_the_rest_were_skipped() {
        let claude = Failed {
            name: "Claude".into(),
            what: "Usage limit".into(),
            how: "hit its usage limit".into(),
            back: None,
        };
        assert_eq!(
            no_route_words(std::slice::from_ref(&claude), 6),
            "Claude hit its usage limit. The other AIs were skipped."
        );
        assert_eq!(
            no_route_words(std::slice::from_ref(&claude), 0),
            "Claude hit its usage limit."
        );
        let codex = Failed {
            name: "Codex".into(),
            ..claude.clone()
        };
        assert_eq!(
            no_route_words(&[claude, codex], 1),
            "Claude and Codex failed. The other AI was skipped."
        );
        assert!(!no_route_words(&[], 3).contains("failed"));
    }

    #[test]
    fn a_route_reads_as_plain_words_and_keeps_the_engine_reason() {
        let route = |reason: &str| Route {
            provider: "claude".into(),
            model: "claude-sonnet-5-5".into(),
            reason: reason.into(),
            switched: false,
        };
        let engine = "task: explain (0.90) → claude claude-sonnet-5-5; first turn; best measured \
                      for explain: Intelligence Index 55";
        let r = route(engine);
        assert_eq!(
            r.plain("Claude"),
            "Claude · claude-sonnet-5-5, picked for explaining"
        );
        assert_eq!(r.reason, engine);
        assert_eq!(
            route("task: hard_debug (security rule) → claude x; first turn").plain("Claude"),
            "Claude · claude-sonnet-5-5, picked for hard debugging"
        );
        assert_eq!(
            route("task: unclear (0.31) → claude x; first turn").plain("Claude"),
            "Claude · claude-sonnet-5-5"
        );
        assert_eq!(
            route("task: docs (0.8) → claude x; pinned provider claude").plain("Claude"),
            "Claude · claude-sonnet-5-5, the one you pinned"
        );
        let said = "Codex is handling this because Claude is past 80% of its limit.";
        assert_eq!(route(said).plain("Codex"), said);
    }

    #[test]
    fn the_last_plan_update_gives_the_plan() {
        let mut turn = turn_with_steps(2);
        assert_eq!(turn.plan(), None);
        turn.apply(
            TurnEvent::StepStarted("TodoWrite 1/4 Adding tests".into()),
            1,
        );
        turn.apply(TurnEvent::StepStarted("Bash cargo test".into()), 1);
        assert_eq!(turn.plan(), Some((1, 4, "Adding tests".to_owned())));
        turn.apply(TurnEvent::StepStarted("update_plan 4/4".into()), 1);
        assert_eq!(turn.plan(), Some((4, 4, String::new())));
    }

    fn attempt(prompt: &str, asked_ms: u64, step: &str, end: TurnEnd) -> Turn {
        let mut t = Turn::new(prompt, vec![], asked_ms);
        t.steps.push(Step {
            label: step.into(),
            state: StepState::Done,
            output: String::new(),
            edit: None,
        });
        t.end = Some(end);
        t
    }

    #[test]
    fn the_attempts_of_one_turn_reopen_as_one_turn() {
        let failed = |why: &str| TurnEnd::Failed(why.into());
        let turns = vec![
            attempt("fail now", 5, "Read a", failed("first error")),
            attempt("fail now", 5, "Read b", failed("segmentation fault")),
            attempt("fix it", 9, "Edit c", failed("server error")),
            attempt("fix it", 9, "Edit d", TurnEnd::Done),
            attempt("fix it", 20, "Edit e", TurnEnd::Done),
            attempt("old", 0, "Read f", failed("x")),
            attempt("old", 0, "Read g", failed("y")),
            attempt("other", 0, "Read h", TurnEnd::Done),
        ];
        let folded = one_per_ask(turns);
        let shown: Vec<(&str, Option<&TurnEnd>, Vec<&str>)> = folded
            .iter()
            .map(|t| {
                (
                    t.prompt.as_str(),
                    t.end.as_ref(),
                    t.steps.iter().map(|s| s.label.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            [
                (
                    "fail now",
                    Some(&failed("segmentation fault")),
                    vec!["Read a", "Read b"]
                ),
                ("fix it", Some(&TurnEnd::Done), vec!["Edit c", "Edit d"]),
                ("fix it", Some(&TurnEnd::Done), vec!["Edit e"]),
                ("old", Some(&failed("y")), vec!["Read f", "Read g"]),
                ("other", Some(&TurnEnd::Done), vec!["Read h"]),
            ]
        );
        let again = vec![
            attempt("retry", 5, "a", failed("e")),
            attempt("retry", 6, "b", failed("e")),
        ];
        assert_eq!(
            one_per_ask(again).len(),
            2,
            "asked again later is another turn"
        );
    }

    fn turn_with_steps(n: usize) -> Turn {
        let mut turn = Turn::new("fix it", vec![], 0);
        for i in 0..n {
            turn.apply(TurnEvent::StepStarted(format!("step {i}")), 1);
        }
        turn
    }

    #[test]
    fn stopping_a_turn_marks_its_running_step_stopped_not_done() {
        let mut turn = turn_with_steps(2);
        turn.apply(TurnEvent::Ended(TurnEnd::Stopped), 3);
        assert_eq!(turn.steps.first().map(|s| s.state), Some(StepState::Done));
        assert_eq!(turn.steps.get(1).map(|s| s.state), Some(StepState::Stopped));
        assert_eq!(turn.failed_steps(), 0);
    }

    #[test]
    fn a_running_turn_names_what_it_is_doing() {
        let mut turn = Turn::new("fix it", vec![], 0);
        assert_eq!(turn.activity(), "Thinking");
        turn.apply(TurnEvent::Thinking("hmm".into()), 1);
        assert_eq!(turn.activity(), "Thinking");
        turn.apply(TurnEvent::StepStarted("Read a.rs".into()), 1);
        assert_eq!(turn.activity(), "Working");
        turn.apply(TurnEvent::StepFinished { ok: true, output: String::new() }, 1);
        assert_eq!(turn.activity(), "Working");
        turn.apply(TurnEvent::Text("It reads".into()), 1);
        assert_eq!(turn.activity(), "Writing");
    }

    #[test]
    fn a_turn_that_ends_well_finishes_its_running_step() {
        let mut turn = turn_with_steps(1);
        turn.apply(TurnEvent::Ended(TurnEnd::Done), 3);
        assert_eq!(turn.steps.first().map(|s| s.state), Some(StepState::Done));
    }

    #[test]
    fn a_new_step_finishes_the_one_before_it() {
        let turn = turn_with_steps(2);
        assert_eq!(turn.steps.first().map(|s| s.state), Some(StepState::Done));
        assert_eq!(turn.steps.get(1).map(|s| s.state), Some(StepState::Running));
    }

    #[test]
    fn a_failed_step_keeps_the_end_of_its_output() {
        let mut turn = turn_with_steps(1);
        let output: String = (0..30).map(|i| format!("line {i}\n")).collect();
        turn.apply(TurnEvent::StepFinished { ok: false, output }, 2);
        let step = turn.steps.first().cloned().unwrap_or_else(|| Step {
            label: String::new(),
            state: StepState::Done,
            output: String::new(),
            edit: None,
        });
        assert_eq!(step.state, StepState::Failed);
        assert_eq!(step.output.lines().count(), OUTPUT_LINES);
        assert!(step.output.ends_with("line 29"));
        assert_eq!(turn.failed_steps(), 1);
    }

    #[test]
    fn a_result_finds_its_step_when_several_run_at_once() {
        let call = |turn: &mut Turn, id: &str| turn.apply(TurnEvent::Call(id.into()), 1);
        let edit = |path: &str| Edit { path: path.into(), added: 1, removed: 0 };
        let mut turn = Turn::new("go", vec![], 0);
        call(&mut turn, "agent");
        turn.apply(TurnEvent::StepStarted("Agent look".into()), 1);
        // A sub-agent's own steps have no name, and no result comes for them.
        turn.apply(TurnEvent::StepStarted("Read a.rs".into()), 1);
        for path in ["no.rs", "yes.rs", "stopped.rs"] {
            call(&mut turn, path);
            turn.apply(TurnEvent::StepStarted(format!("Write {path}")), 1);
            call(&mut turn, path);
            turn.apply(TurnEvent::Edited(edit(path)), 1);
        }
        for (id, ok) in [("yes.rs", true), ("no.rs", false), ("agent", true)] {
            call(&mut turn, id);
            turn.apply(TurnEvent::StepFinished { ok, output: String::new() }, 2);
        }
        assert_eq!(turn.steps[4].state, StepState::Running);
        turn.apply(TurnEvent::Ended(TurnEnd::Stopped), 3);
        let states: Vec<_> = turn.steps.iter().map(|s| s.state).collect();
        assert_eq!(states, [StepState::Done, StepState::Done, StepState::Failed, StepState::Done, StepState::Stopped]);
        assert_eq!(turn.files(), [edit("yes.rs")]);
    }

    #[test]
    fn an_answer_that_moves_on_stops_its_step_and_starts_a_new_paragraph() {
        let mut turn = Turn::new("go", vec![], 0);
        turn.apply(TurnEvent::Text("I run it".into()), 1);
        turn.apply(TurnEvent::StepStarted("Bash sleep 5".into()), 2);
        turn.apply(TurnEvent::Text("Mean".into()), 3);
        turn.apply(TurnEvent::Moved, 4);
        turn.apply(TurnEvent::Text("Again.".into()), 5);
        assert_eq!(turn.steps[0].state, StepState::Stopped, "it didn't finish");
        assert_eq!(turn.answer, "I run it\n\nMean\n\nAgain.");
    }

    #[test]
    fn a_step_that_was_refused_or_stopped_changed_no_file() {
        let edit = |path: &str| Edit { path: path.into(), added: 1, removed: 0 };
        let mut turn = Turn::new("go", vec![], 0);
        for (path, ok) in [("no.rs", false), ("yes.rs", true)] {
            turn.apply(TurnEvent::StepStarted(format!("Write {path}")), 1);
            turn.apply(TurnEvent::Edited(edit(path)), 1);
            turn.apply(TurnEvent::StepFinished { ok, output: String::new() }, 2);
        }
        // Several at once: the results come in the order the steps started.
        for path in ["also-no.rs", "also-yes.rs", "asked.rs", "waits.rs"] {
            turn.apply(TurnEvent::StepStarted(format!("Write {path}")), 3);
            turn.apply(TurnEvent::Edited(edit(path)), 3);
        }
        for ok in [false, true] {
            turn.apply(TurnEvent::StepFinished { ok, output: String::new() }, 4);
        }
        turn.apply(TurnEvent::Ended(TurnEnd::Stopped), 5);
        assert_eq!(turn.files(), [edit("yes.rs"), edit("also-yes.rs")]);
    }

    #[test]
    fn an_edit_lands_on_its_step_and_files_sum_per_path() {
        let mut turn = turn_with_steps(1);
        turn.apply(
            TurnEvent::Edited(Edit {
                path: "a.rs".into(),
                added: 3,
                removed: 1,
            }),
            2,
        );
        turn.apply(
            TurnEvent::Edited(Edit {
                path: "a.rs".into(),
                added: 2,
                removed: 0,
            }),
            2,
        );
        assert_eq!(
            turn.files(),
            vec![Edit {
                path: "a.rs".into(),
                added: 5,
                removed: 1
            }]
        );
    }

    #[test]
    fn ending_records_how_long_it_took_and_stops_thinking() {
        let mut turn = Turn::new("hi", vec![], 1_000);
        turn.apply(TurnEvent::Thinking("Blank input first.".into()), 1_100);
        turn.apply(TurnEvent::Thinking("Then spaces.".into()), 1_150);
        assert_eq!(turn.reasoning, "Blank input first.\n\nThen spaces.");
        turn.apply(TurnEvent::Text("Hello".into()), 1_200);
        turn.apply(TurnEvent::Ended(TurnEnd::Done), 4_000);
        assert!(!turn.running());
        assert!(!turn.thinking);
        assert_eq!(turn.took_ms, Some(3_000));
        assert_eq!(turn.answer, "Hello");
    }

    #[test]
    fn thinking_time_leaves_out_the_steps_and_the_writing() {
        let mut turn = Turn::new("hi", vec![], 1_000);
        assert_eq!(turn.thought_ms, None);
        turn.apply(TurnEvent::Thinking(String::new()), 2_000);
        turn.apply(TurnEvent::Thinking("First.".into()), 5_000);
        turn.apply(TurnEvent::StepStarted("Read a.rs".into()), 5_000);
        turn.apply(
            TurnEvent::StepFinished {
                ok: true,
                output: "one".into(),
            },
            9_000,
        );
        turn.apply(TurnEvent::Thinking("Then.".into()), 11_000);
        assert_eq!(turn.thought_ms, Some(6_000));
        assert_eq!(turn.steps[0].output, "one", "kept to show when opened");
    }

    #[test]
    fn a_hundred_steps_fold_into_one_line_and_the_latest_three() {
        let turn = turn_with_steps(100);
        let fold = fold_steps(&turn.steps, false);
        assert_eq!(fold.folded, 97);
        assert_eq!(fold.shown, vec![97, 98, 99]);
        assert_eq!(fold_steps(&turn.steps, true).shown.len(), 100);
    }

    #[test]
    fn a_failed_step_stays_in_view_when_folded() {
        let mut turn = turn_with_steps(10);
        if let Some(step) = turn.steps.get_mut(2) {
            step.state = StepState::Failed;
        }
        let fold = fold_steps(&turn.steps, false);
        assert_eq!(fold.shown, vec![2, 7, 8, 9]);
        assert_eq!(fold.folded, 6);
    }

    #[test]
    fn four_steps_are_never_folded() {
        assert_eq!(fold_steps(&turn_with_steps(4).steps, false).folded, 0);
    }

    fn failed(from: &str, how: &str, to: Option<&str>, at_step: usize) -> Switch {
        Switch {
            from: from.into(),
            how: how.into(),
            retry: true,
            at_step,
            to: to.map(|p| Route {
                provider: p.into(),
                ..Route::default()
            }),
            ..Switch::default()
        }
    }

    #[test]
    fn switches_read_as_one_line() {
        let twice = [
            failed("Codex", "hit a server error", None, 47),
            failed("Codex", "hit a server error", Some("DeepSeek"), 47),
        ];
        assert_eq!(
            switch_summary(&twice),
            "Codex hit a server error twice. DeepSeek took over at step 47."
        );
        let mixed = [
            failed("Claude", "hit its usage limit", None, 0),
            failed("Codex", "hit a server error", Some("DeepSeek"), 0),
        ];
        assert_eq!(
            switch_summary(&mixed),
            "Claude and Codex failed. DeepSeek took over."
        );
        let mut last = failed("DeepSeek", "ran out of credit", None, 3);
        last.retry = false;
        assert_eq!(
            switch_summary(&[last]),
            "DeepSeek ran out of credit. The turn ended there."
        );
    }

    #[test]
    fn a_dropped_attempt_leaves_no_text_in_the_answer() {
        let route = |p: &str| {
            TurnEvent::Routed(Route {
                provider: p.into(),
                ..Route::default()
            })
        };
        let mut turn = Turn::new("go", vec![], 0);
        turn.apply(route("Claude"), 1);
        turn.apply(TurnEvent::Text("Partial text from the fir".into()), 2);
        let mut dropped = failed("Claude", "hit a server error", None, 0);
        dropped.dropped = true;
        turn.apply(TurnEvent::Switched(dropped.clone()), 3);
        assert_eq!(turn.answer, "", "the switch says the text was dropped");
        turn.apply(route("Codex"), 4);
        turn.apply(TurnEvent::Text("Café, ".into()), 5);
        turn.apply(TurnEvent::StepStarted("Read a.rs".into()), 6);
        turn.apply(TurnEvent::Text("whole answer".into()), 7);
        // A second model fails after the first kept its text: only its own text goes.
        let mut kept = failed("Codex", "hit a server error", None, 1);
        kept.dropped = false;
        turn.apply(TurnEvent::Switched(kept), 8);
        assert_eq!(turn.answer, "Café, \n\nwhole answer");
        turn.apply(route("DeepSeek"), 9);
        turn.apply(TurnEvent::Text(" and more".into()), 10);
        turn.apply(TurnEvent::Switched(dropped), 11);
        assert_eq!(turn.answer, "Café, \n\nwhole answer");
        assert_eq!(turn.steps.len(), 1, "steps that ran stay");
    }

    #[test]
    fn the_next_route_is_who_took_over() {
        let mut turn = Turn::new("go", vec![], 1_000);
        turn.apply(
            TurnEvent::Switched(failed("Codex", "hit a server error", None, 0)),
            39_000,
        );
        turn.apply(
            TurnEvent::Routed(Route {
                provider: "DeepSeek".into(),
                ..Route::default()
            }),
            39_500,
        );
        let s = &turn.switches[0];
        assert_eq!(s.at_ms, 38_000);
        assert_eq!(s.to.as_ref().map(|r| r.provider.as_str()), Some("DeepSeek"));
    }

    #[test]
    fn a_turn_counts_the_files_that_no_step_named_once() {
        let edit = |path: &str| Edit { path: path.into(), added: 1, removed: 0 };
        let mut turn = Turn::new("go", vec![], 1);
        for (path, ok) in [("src/a.rs", true), ("/w/b.rs", true), ("c.rs", false)] {
            turn.apply(TurnEvent::StepStarted(format!("Edit {path}")), 2);
            turn.apply(TurnEvent::Edited(edit(path)), 2);
            turn.apply(TurnEvent::StepFinished { ok, output: String::new() }, 2);
        }
        let files = ["/w/src/a.rs", "/w/b.rs", "/w/c.rs", "/w/a.rs"].map(edit).to_vec();
        turn.apply(TurnEvent::Changed(Changed { folder: "/w".into(), files, more: 4, shared: true }), 3);
        let paths: Vec<String> = turn.files().into_iter().map(|e| e.path).collect();
        assert_eq!(paths, ["src/a.rs", "/w/b.rs", "/w/c.rs", "/w/a.rs"], "an edit that failed names nothing");
        assert_eq!((turn.changed_more, turn.changed_shared, turn.notes.len()), (4, true, 1));
        assert!(turn.can_put_back(), "it has edits of its own");
        turn.steps.clear();
        assert!(!turn.can_put_back());
        let none = Changed { folder: "/w".into(), files: vec![], more: 0, shared: true };
        let mut alone = Turn::default();
        alone.apply(TurnEvent::Changed(none), 4);
        assert!(!alone.changed_shared && alone.notes.is_empty(), "nothing is listed");
        turn.changed_shared = false;
        assert!(turn.can_put_back());
    }
}
