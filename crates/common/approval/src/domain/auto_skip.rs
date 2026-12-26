//! What auto mode does not do, skipped at once instead of asked about: a run left alone goes on
//! with the rest, the model is told why, and the person sees the list when they are back.
//!
//! What is skipped is judged by [`crate::domain::auto_guard`]. This is what a skip says: to the
//! model ([`Refusal::told`]), and to the person ([`Skipped`]).

use kael_shared::domain::text::one_line;

use crate::domain::permission_request::PermissionRequest;

/// How every refusal of auto mode begins, which is how an adapter knows one (see [`by_auto`]).
pub const SKIPPED: &str = "Kael skipped this call: ";

/// What the model reads after the reason: nobody will say yes later, so the turn goes on.
const GO_ON: &str = "Kael is in auto mode and nobody is there to allow it, so don't try it again another way and don't stop here: \
do the rest of the task, and say at the end what was left out. The person can allow it later.";

/// The same for a worker whose call would leave its own copy: there is another way, so it is told to
/// take that one.
const GO_ON_THAT_WAY: &str = "Do the rest of the task that way and don't stop here; if a step can't be done so, leave it out and say so at the end.";

/// Told with every message in auto mode, whichever model runs: one that asks and stops waits for
/// somebody who is not there.
pub const NOTE: &str = "auto mode: nobody is there to answer. Don't ask questions or wait for a yes: pick the most sensible choice, \
go on, and say in your answer what you picked. If a call is refused, leave that step out and finish the rest.";

/// The answer to a question of the model's in auto mode.
pub const PICK_YOURSELF: &str = "Kael is in auto mode and nobody is there to answer. Pick the most sensible choice yourself, go on, \
and say in your answer what you picked and why.";

/// Why auto mode skips a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// It would show a key, a password or a login.
    Secret,
    /// It changes a file that runs commands later or says what an AI may do.
    RunsLater,
    /// It cannot be undone.
    CannotUndo,
    /// A server asked the person for something only they can give (a form, a sign-in).
    NeedsPerson,
    /// A worker's call that would leave its own copy of the project.
    LeavesCopy,
}

/// A call that auto mode does not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub why: Why,
    /// What the call would do, for the person and the model: "force-pushes, which can overwrite
    /// other people's commits".
    pub what: String,
    /// What the model can do in its place, when there is something: a whole sentence.
    pub instead: Option<String>,
}

impl Refusal {
    pub fn new(why: Why, what: impl Into<String>) -> Self {
        Self { why, what: what.into(), instead: None }
    }

    pub fn instead(mut self, instead: impl Into<String>) -> Self {
        self.instead = Some(instead.into());
        self
    }

    /// The reason the model is given.
    pub fn told(&self) -> String {
        let instead = self.instead.as_ref().map(|i| format!(" {i}")).unwrap_or_default();
        let go_on = if self.why == Why::LeavesCopy { GO_ON_THAT_WAY } else { GO_ON };
        format!("{SKIPPED}it {}.{instead} {go_on}", self.what)
    }
}

/// Whether `reason` is a refusal of auto mode's, not a person's no.
pub fn by_auto(reason: &str) -> bool {
    reason.starts_with(SKIPPED)
}

/// A call that was skipped, for the list the person sees when they are back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub tool: String,
    /// The call in one line: the command, or the file.
    pub summary: String,
    pub why: Why,
    /// As in [`Refusal::what`].
    pub what: String,
    /// The worker that wanted it, by its title; `None` for the conversation's own turn.
    pub worker: Option<String>,
    /// What makes another call the same one: see [`Skipped::is_call`].
    call: String,
}

impl Skipped {
    pub fn of(req: &PermissionRequest, refusal: &Refusal) -> Self {
        Self { tool: req.tool.clone(), summary: one_line(&req.summary), why: refusal.why, what: refusal.what.clone(), worker: None, call: call_of(req) }
    }

    /// Something a server asked the person for: there is no call to run later.
    pub fn request(server: &str, message: &str) -> Self {
        Self { tool: server.to_string(), summary: one_line(message), why: Why::NeedsPerson, what: "needs an answer from you".into(), worker: None, call: String::new() }
    }

    pub fn by_worker(mut self, title: &str) -> Self {
        self.worker = Some(title.to_string());
        self
    }

    /// Whether the person can allow it now: a call of the conversation's own that was skipped.
    pub fn can_run(&self) -> bool {
        self.worker.is_none() && !self.call.is_empty()
    }

    /// Whether `req` is this very call: the same command (in the same folder), or for another
    /// tool the same input.
    pub fn is_call(&self, req: &PermissionRequest) -> bool {
        self.can_run() && self.tool == req.tool && self.call == call_of(req)
    }

    /// The message that has the model run it, once the person allowed it.
    pub fn go_ahead(&self) -> String {
        format!("You may do this now, which auto mode skipped before. Make exactly this call once, then go on with what waited for it:\n\n{}", self.call_text())
    }

    fn call_text(&self) -> &str {
        self.call.split_once('\u{0}').map_or(self.summary.as_str(), |(command, _)| command)
    }
}

/// The call without what an agent only says about it: Antigravity sends a new `toolSummary` with
/// the same command.
fn call_of(req: &PermissionRequest) -> String {
    let field = |names: &[&str]| names.iter().find_map(|name| req.input.str_field(name)).unwrap_or_default().trim().to_string();
    let command = field(&["command", "CommandLine"]);
    if !command.is_empty() {
        return format!("{command}\u{0}{}", field(&["folder", "cwd", "Cwd", "workdir"]));
    }
    let file = field(&["file_path", "notebook_path", "TargetFile", "AbsolutePath", "path"]);
    if !file.is_empty() {
        return format!("{} {file}\u{0}", req.tool);
    }
    let raw = if req.input.raw().is_empty() { &req.summary } else { req.input.raw() };
    format!("{} {raw}\u{0}", req.tool)
}

/// The dim line under a call that was skipped.
pub fn skipped_line(skipped: &Skipped) -> String {
    format!("\u{2717} skipped, auto mode goes on: {} \u{2014} it {}", skipped.summary, skipped.what)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::tool_input::{InputValue, ToolInput};

    fn request(tool: &str, fields: &[(&str, &str)]) -> PermissionRequest {
        let input = ToolInput::from_fields(fields.iter().map(|(k, v)| (k.to_string(), InputValue::Text(v.to_string()))).collect());
        PermissionRequest { id: "1".into(), tool: tool.into(), summary: fields[0].1.into(), input, blocked_path: None }
    }

    fn refusal() -> Refusal {
        Refusal::new(Why::CannotUndo, "force-pushes").instead("Push to a new branch.")
    }

    #[test]
    fn the_model_is_told_why_and_to_go_on() {
        let told = refusal().told();
        assert!(by_auto(&told));
        assert!(told.starts_with("Kael skipped this call: it force-pushes. Push to a new branch. "), "{told}");
        assert!(told.contains("do the rest of the task"), "{told}");
        assert!(!by_auto("no one to ask") && !by_auto("the user said no"));
    }

    #[test]
    fn a_worker_that_would_leave_its_copy_is_told_to_go_on_the_other_way() {
        let told = Refusal::new(Why::LeavesCopy, "commits").instead("Leave the changes uncommitted.").told();
        assert!(by_auto(&told) && told.contains("Leave the changes uncommitted. Do the rest of the task that way"), "{told}");
        assert!(!told.contains("another way") && !told.contains("can allow it later"), "{told}");
    }

    #[test]
    fn the_same_command_is_the_same_call_whatever_is_said_about_it() {
        let first = request("run_command", &[("CommandLine", "git push -f"), ("Cwd", "/p"), ("toolSummary", "Pushing")]);
        let skipped = Skipped::of(&first, &refusal());
        assert!(skipped.is_call(&request("run_command", &[("CommandLine", "git push -f"), ("Cwd", "/p"), ("toolSummary", "Again")])));
        assert!(!skipped.is_call(&request("run_command", &[("CommandLine", "git push -f"), ("Cwd", "/other")])));
        assert!(!skipped.is_call(&request("run_command", &[("CommandLine", "git push -f origin main"), ("Cwd", "/p")])));
        assert!(skipped.go_ahead().ends_with("git push -f"));
    }

    #[test]
    fn a_workers_call_and_a_servers_request_cannot_be_run_from_the_list() {
        let req = request("Bash", &[("command", "npm publish")]);
        assert!(!Skipped::of(&req, &refusal()).by_worker("Release").is_call(&req));
        assert!(!Skipped::request("linear", "Sign in").can_run());
    }
}
