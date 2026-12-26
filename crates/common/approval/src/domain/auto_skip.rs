//! What auto mode does not do, skipped at once instead of asked about: a run left alone goes on
//! with the rest, the model is told why, and the person sees the list when they are back.
//!
//! What is skipped is judged by [`crate::domain::auto_guard`]. This is what a skip says: to the
//! model ([`Refusal::told`]), and to the person ([`Skipped`]).

use kael_shared::domain::text::one_line;

use crate::domain::permission_request::PermissionRequest;
use crate::domain::visible_text::visible;

/// How every refusal of auto mode begins, which is how an adapter knows one (see [`by_auto`]).
pub const SKIPPED: &str = "Kael skipped this call: ";

/// What the model reads after the reason: nobody will say yes later, so the turn goes on.
const GO_ON: &str = "Kael is in auto mode and nobody is there to allow it, so don't try it again another way and don't stop here: \
do the rest of the task, and say at the end what was left out.";

/// Added for a call of the conversation's own, which `/skipped` can run. A worker's cannot.
const LATER: &str = " The person can allow it later.";

/// The same for a worker whose call would leave its own copy: there is another way, so it is told to
/// take that one.
const GO_ON_THAT_WAY: &str = "Do the rest of the task that way and don't stop here; if a step can't be done so, leave it out and say so at the end.";

/// Told with every message in auto mode, whichever model runs: one that asks and stops waits for
/// somebody who is not there.
pub const NOTE: &str = "auto mode: nobody is there to answer. Don't ask questions or wait for a yes: pick the most sensible choice, \
go on, and say in your answer what you picked. If a call is refused, leave that step out and finish the rest.";

/// Told once after [`NOTE`], with the first message in another mode.
pub const BACK_NOTE: &str = "auto mode is off: the person is there again and answers what you ask.";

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
        let later = if self.why == Why::LeavesCopy { "" } else { LATER };
        format!("{}{later}", self.told_to_worker())
    }

    /// The reason a worker is given: nobody can run its call later.
    pub fn told_to_worker(&self) -> String {
        let instead = self.instead.as_ref().map(|i| format!(" {i}")).unwrap_or_default();
        let go_on = if self.why == Why::LeavesCopy { GO_ON_THAT_WAY } else { GO_ON };
        format!("{SKIPPED}it {}.{instead} {go_on}", self.what)
    }
}

/// Whether `reason` is a refusal of auto mode's, not a person's no.
pub fn by_auto(reason: &str) -> bool {
    reason.starts_with(SKIPPED)
}

/// What `reason`, a refusal of auto mode's, says of the call itself ("it force-pushes. Push to a
/// new branch."), without the words that every refusal has: for a message that lists several.
pub fn why_alone(reason: &str) -> &str {
    let why = reason.strip_prefix(SKIPPED).unwrap_or(reason);
    let why = why.strip_suffix(LATER).unwrap_or(why);
    why.strip_suffix(GO_ON).or_else(|| why.strip_suffix(GO_ON_THAT_WAY)).unwrap_or(why).trim()
}

/// The mark of a question for a command that ran already, stopped by a CLI's own sandbox: a yes runs
/// it again without that sandbox. The field of the input that says so.
pub const ASKED_AGAIN: &str = "asked again";

/// The model is told this when auto mode does not run a command a second time without the sandbox.
/// It is no skip: the command ran, and stopped where the sandbox stops things.
pub const SANDBOX_STOPPED: &str = "The sandbox stopped this command, and Kael does not run it a second time without the sandbox by itself: \
what it did before it stopped would be done twice. If it has to run outside the sandbox, ask for that with the command itself (escalated permissions); Kael then answers at once. \
Otherwise go on without it.";

/// A call that was skipped, for the list the person sees when they are back.
#[derive(Debug, Clone)]
pub struct Skipped {
    pub tool: String,
    /// The call in one line: the command, or the file.
    pub summary: String,
    pub why: Why,
    /// As in [`Refusal::what`].
    pub what: String,
    /// The worker that wanted it, by its title; `None` for the conversation's own turn.
    pub worker: Option<String>,
    /// What makes another call the same one: see [`Skipped::is_call`]. `None` for what is no call.
    call: Option<Call>,
}

/// The same call by the same worker, whatever was said about it. What is no call is known by its
/// words.
impl PartialEq for Skipped {
    fn eq(&self, other: &Self) -> bool {
        self.worker == other.worker && self.call == other.call && (self.call.is_some() || (&self.tool, &self.summary, &self.what) == (&other.tool, &other.summary, &other.what))
    }
}

impl Eq for Skipped {}

impl Skipped {
    pub fn of(req: &PermissionRequest, refusal: &Refusal) -> Self {
        let call = Call::of(req);
        let summary = one_line(&if call.any_content { call.files.join(", ") } else { req.summary.clone() });
        Self { tool: req.tool.clone(), summary, why: refusal.why, what: refusal.what.clone(), worker: None, call: Some(call) }
    }

    /// Something a server asked the person for: there is no call to run later.
    pub fn request(server: &str, message: &str) -> Self {
        Self { tool: server.to_string(), summary: one_line(message), why: Why::NeedsPerson, what: "needs an answer from you".into(), worker: None, call: None }
    }

    pub fn by_worker(mut self, title: &str) -> Self {
        self.worker = Some(title.to_string());
        self
    }

    /// Whether the person can allow it now: a call of the conversation's own that was skipped.
    pub fn can_run(&self) -> bool {
        self.worker.is_none() && self.call.is_some()
    }

    /// Whether `req` is this very call: the same command in the same folder, the same change of the
    /// same files, or for another tool the same input.
    pub fn is_call(&self, req: &PermissionRequest) -> bool {
        self.can_run() && self.call.as_ref() == Some(&Call::of(req))
    }

    /// What the person says yes to with `/skipped`, all of it and safe to print (see
    /// [`visible`]): the command line by line, what else the call says that changes what it does,
    /// and the folder it runs in; or the files; or a tool's whole input. For something that is no
    /// call, its summary.
    ///
    /// [`visible`]: crate::domain::visible_text::visible
    pub fn shown(&self) -> Vec<String> {
        let Some(call) = &self.call else { return vec![visible(&self.summary)] };
        let mut lines: Vec<String> = call.lines().iter().flat_map(|line| line.split('\n')).map(visible).collect();
        if call.any_content {
            lines.push("(whatever the model writes there this time)".to_string());
        }
        lines
    }

    /// The message that has the model run it, once the person allowed it.
    pub fn go_ahead(&self) -> String {
        let call = self.call.as_ref().map_or_else(|| self.summary.clone(), |call| call.lines().join("\n"));
        let there = if self.call.as_ref().is_some_and(|call| !call.folder.is_empty()) { " Run it in the folder it names: go there first, with a call of its own." } else { "" };
        format!("You may do this now, which auto mode skipped before. Make exactly this call once, then go on with what waited for it.{there}\n\n{call}")
    }
}

/// What a call does, without what an agent only says about it: Antigravity sends a new `toolSummary`
/// with the same command.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Call {
    /// A command, as it is.
    command: String,
    /// What is done to which file, one of each: `Write .envrc`, `Delete a`.
    files: Vec<String>,
    /// The other fields that change what it does, as `name: value`.
    more: Vec<String>,
    /// The folder a command runs in, when it is not the project's.
    folder: String,
    /// It writes files, and is known by them alone: the model may write something else there when it
    /// makes the call again.
    any_content: bool,
}

const COMMANDS: &[&str] = &["command", "CommandLine"];
const FOLDERS: &[&str] = &["folder", "cwd", "Cwd", "workdir"];
const FILES: &[&str] = &["file_path", "notebook_path", "TargetFile", "path"];

/// What an agent says about a call, or how long it waits for one.
const REMARKS: &[&str] =
    &["description", "toolSummary", "toolAction", "explanation", "justification", "reason", ASKED_AGAIN, "asked by", "timeout", "timeout_ms", "WaitMsBeforeAsync", "SafeToAutoRun"];

/// Tools that write the file they name. Which of them a model takes depends on its CLI, and on
/// whether the file is there yet.
const WRITERS: &[&str] = &["Write", "Edit", "MultiEdit", "NotebookEdit", "write_to_file", "replace_file_content", "multi_replace_file_content"];

/// A patch of several files, with the kind of each.
const PATCH: &str = "codex_apply_patch";

impl Call {
    fn of(req: &PermissionRequest) -> Self {
        let field = |names: &[&str]| names.iter().find_map(|name| req.input.str_field(name)).unwrap_or_default().trim().to_string();
        if let Some(files) = written(req, &field(FILES)) {
            return Self { command: String::new(), files, more: vec![], folder: String::new(), any_content: true };
        }
        let command = field(COMMANDS);
        let told_apart = |name: &str| !REMARKS.contains(&name) && (command.is_empty() || !(COMMANDS.contains(&name) || FOLDERS.contains(&name)));
        let mut more: Vec<String> = req
            .input
            .fields()
            .filter(|(name, value)| told_apart(name) && !matches!(value.text().as_str(), "false" | "null" | ""))
            .map(|(name, value)| format!("{name}: {}", value.text()))
            .collect();
        if command.is_empty() {
            let bare = more.is_empty().then(|| if req.input.raw().is_empty() { req.summary.clone() } else { req.input.raw().to_string() });
            more.splice(0..0, [Some(req.tool.clone()), bare].into_iter().flatten());
        } else if req.tool != "Bash" {
            more.push(format!("with {}", req.tool));
        }
        let folder = if command.is_empty() { String::new() } else { field(FOLDERS) };
        Self { command, files: vec![], more, folder, any_content: false }
    }

    fn lines(&self) -> Vec<String> {
        let command = Some(self.command.clone()).filter(|c| !c.is_empty());
        let folder = Some(format!("in {}", self.folder)).filter(|_| !self.folder.is_empty());
        command.into_iter().chain(self.files.clone()).chain(self.more.clone()).chain(folder).collect()
    }
}

/// What `req` does to which files, in order, if it is a tool that writes: a patch says for each what
/// it is (`changes`), and to take a file away is not to write it.
fn written(req: &PermissionRequest, file: &str) -> Option<Vec<String>> {
    if req.tool != PATCH && (file.is_empty() || !WRITERS.contains(&req.tool.as_str())) {
        return None;
    }
    let changes = req.input.get("changes").map(crate::domain::tool_input::InputValue::items).unwrap_or_default();
    let mut files: Vec<String> = changes
        .iter()
        .filter_map(|change| {
            let path = change.str_field("path")?;
            Some(match (change.str_field("kind"), change.str_field("move_path")) {
                (Some("delete"), _) => format!("Delete {path}"),
                (_, Some(to)) => format!("Move {path} to {to}"),
                _ => format!("Write {path}"),
            })
        })
        .collect();
    if files.is_empty() && req.tool != PATCH {
        files.push(format!("Write {file}"));
    }
    files.sort();
    files.dedup();
    (!files.is_empty()).then_some(files)
}

/// The dim line under a call that was skipped, with nothing in it that a screen hides or reorders.
pub fn skipped_line(skipped: &Skipped) -> String {
    format!("\u{2717} skipped, auto mode goes on: {} \u{2014} it {}", visible(&skipped.summary), visible(&skipped.what))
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
        assert_eq!(why_alone(&told), "it force-pushes. Push to a new branch.");
        assert_eq!(why_alone("no"), "no");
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
        assert!(skipped.go_ahead().ends_with("git push -f\nwith run_command\nin /p"));
    }

    #[test]
    fn what_the_person_allows_is_shown_whole_and_cannot_hide_anything() {
        let skipped = Skipped::of(&request("Bash", &[("command", "git push -f\nrm -rf x \u{1b}[2K\u{200b}y"), ("cwd", "/p")]), &refusal());
        assert_eq!(skipped.shown(), ["git push -f", "rm -rf x \u{241b}[2K\u{2039}U+200B\u{203a}y", "in /p"]);
        let hook = Skipped::of(&request("Write", &[("file_path", ".git/hooks/pre-commit"), ("content", "x")]), &Refusal::new(Why::RunsLater, "changes a git hook"));
        assert_eq!(hook.shown(), ["Write .git/hooks/pre-commit", "(whatever the model writes there this time)"]);
        assert_eq!(Skipped::of(&request("Read", &[("file_path", "/h/.ssh/id")]), &Refusal::new(Why::Secret, "shows a key")).shown(), ["Read", "file_path: /h/.ssh/id"]);
        assert_eq!(Skipped::request("linear", "Sign in").shown(), ["Sign in"]);
    }

    fn wire(tool: &str, input: serde_json::Value) -> PermissionRequest {
        let input = crate::infrastructure::tool_input_wire::tool_input_from_json(&input);
        PermissionRequest { id: "1".into(), tool: tool.into(), summary: crate::domain::review::describe(tool, &input), input, blocked_path: None }
    }

    #[test]
    fn a_yes_covers_what_is_shown_and_nothing_else() {
        use serde_json::json;
        for (tool, shown, other) in [
            ("mcp__ssh__exec", json!({"command": "npm publish", "host": "staging"}), json!({"command": "npm publish", "host": "prod"})),
            ("mcp__fs__delete_file", json!({"path": "/h/docs", "recursive": false}), json!({"path": "/h/docs", "recursive": true})),
            ("Bash", json!({"command": "npm publish"}), json!({"command": "npm publish", "dangerouslyDisableSandbox": true})),
            ("Bash", json!({"command": "npm publish", "folder": "/a"}), json!({"command": "npm publish", "folder": "/b"})),
            ("Edit", json!({"file_path": "/p/.envrc", "changes": [{"path": "/p/.envrc", "kind": "update", "diff": "+a"}]}), json!({"file_path": "/p/.envrc", "changes": [{"path": "/p/.envrc", "kind": "delete", "diff": ""}]})),
            ("codex_apply_patch", json!({"changes": [{"path": "/p/.envrc", "kind": "update"}, {"path": "/p/b", "kind": "add"}]}), json!({"changes": [{"path": "/p/.envrc", "kind": "update"}, {"path": "/p/c", "kind": "add"}]})),
        ] {
            let skipped = Skipped::of(&wire(tool, shown.clone()), &refusal());
            assert!(skipped.is_call(&wire(tool, shown.clone())), "{shown}");
            assert!(!skipped.is_call(&wire(tool, other.clone())), "{other}");
            assert_ne!(skipped.shown(), Skipped::of(&wire(tool, other.clone()), &refusal()).shown(), "{other}");
        }
        let exec = Skipped::of(&wire("mcp__ssh__exec", json!({"command": "npm publish", "host": "prod"})), &refusal());
        assert_eq!(exec.shown(), ["npm publish", "host: prod", "with mcp__ssh__exec"]);
        assert!(exec.go_ahead().ends_with("npm publish\nhost: prod\nwith mcp__ssh__exec"));
    }

    #[test]
    fn a_file_that_is_written_is_one_call_whatever_is_written_and_with_which_tool() {
        use serde_json::json;
        let edit = |text: &str| wire("Edit", json!({"file_path": "/p/.envrc", "old_string": "", "new_string": text}));
        let skipped = Skipped::of(&edit("a"), &refusal());
        assert_eq!(skipped, Skipped::of(&edit("b"), &refusal()));
        assert!(skipped.is_call(&wire("Write", json!({"file_path": "/p/.envrc", "content": "x"}))));
        assert_eq!(skipped.summary, "Write /p/.envrc");
        let patch = |diff: &str, reason: &str| wire("codex_apply_patch", json!({"paths": ["/p/.envrc", "/p/b"], "reason": reason, "changes": [{"path": "/p/.envrc", "kind": "update", "diff": diff}, {"path": "/p/b", "kind": "delete"}]}));
        let skipped = Skipped::of(&patch("+a", "x"), &refusal());
        assert!(skipped.is_call(&patch("+b", "y")));
        assert_eq!(skipped.shown(), ["Delete /p/b", "Write /p/.envrc", "(whatever the model writes there this time)"]);
        assert_eq!(Skipped::of(&wire("codex_apply_patch", json!({"paths": []})), &refusal()).shown()[0], "codex_apply_patch", "one that names no file is shown whole");
    }

    #[test]
    fn the_line_about_a_skip_hides_and_reorders_nothing() {
        let line = skipped_line(&Skipped::request("linear", "Sign \u{202e}in\u{200b}"));
        assert!(!line.contains(['\u{202e}', '\u{200b}']) && line.contains("U+202E"), "{line}");
    }

    #[test]
    fn a_worker_is_not_told_that_the_person_can_allow_it_later() {
        let told = refusal().told_to_worker();
        assert!(by_auto(&told) && !told.contains("later") && refusal().told().contains("allow it later"), "{told}");
        assert_eq!(why_alone(&told), why_alone(&refusal().told()));
    }

    #[test]
    fn a_workers_call_and_a_servers_request_cannot_be_run_from_the_list() {
        let req = request("Bash", &[("command", "npm publish")]);
        assert!(!Skipped::of(&req, &refusal()).by_worker("Release").is_call(&req));
        assert!(!Skipped::request("linear", "Sign in").can_run());
    }
}
