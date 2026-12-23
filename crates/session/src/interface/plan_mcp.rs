//! The agent's tool for the plan beside the chat, `plan`, as an MCP server on stdin and stdout.
//! It is Kael's own program that serves it: a provider's CLI starts the same program again with
//! [`FLAG`], where the plan is kept and whose it is.

use std::io::{BufRead, Write};
use std::path::PathBuf;

use serde_json::{json, Value};

use kael_shared::domain::secrets;

use crate::application::ports::PlanStore;
use crate::domain::plan_text::for_agent;
use crate::domain::work_plan::{id_of, AgentChange, NewStep, Outcome, SetStep, StepState};
use crate::infrastructure::plan_configs;
use crate::infrastructure::plan_db::DbPlans;

/// The server's name: providers call the tool `mcp__kaelplan__plan` or `kaelplan/plan`.
pub const NAME: &str = "kaelplan";
/// The tool's name.
pub const TOOL: &str = "plan";
/// The program's first argument when it is started to serve the tool.
pub const FLAG: &str = "--serve-plan";

const PROTOCOL_VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

/// The arguments that make this program serve the plan of `conversation`.
pub fn arguments(state_dir: &std::path::Path, conversation: &str) -> Vec<String> {
    vec![FLAG.to_string(), state_dir.to_string_lossy().into_owned(), conversation.to_string()]
}

/// The tool for the plan of `conversation`, as a provider's CLI is given it: `program` started
/// again, with its config file in `state_dir`.
pub fn attachment(program: &std::path::Path, state_dir: &std::path::Path, conversation: &str) -> kael_backend::McpAttachment {
    kael_backend::McpAttachment {
        name: NAME.to_string(),
        command: program.to_path_buf(),
        args: arguments(state_dir, conversation),
        config_path: plan_configs::path(state_dir, conversation),
        quiet: Some(TOOL.to_string()),
    }
}

/// Serve the tool when `args` (without the program's name) ask for it, until stdin ends. False
/// when they don't: the program goes on as usual.
pub fn serve_if_asked(mut args: impl Iterator<Item = String>) -> bool {
    if args.next().as_deref() != Some(FLAG) {
        return false;
    }
    let (Some(state), Some(conversation)) = (args.next(), args.next()) else { return true };
    let plans = DbPlans::new(PathBuf::from(state));
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Some(answer) = handle(&line, &plans, &conversation) else { continue };
        if writeln!(out, "{answer}").and_then(|()| out.flush()).is_err() {
            break;
        }
    }
    true
}

/// One line in, at most one line out: a notification gets no answer.
fn handle(line: &str, plans: &dyn PlanStore, conversation: &str) -> Option<String> {
    let error = |id: &Value, code: i64, message: &str| Some(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }).to_string());
    if line.trim().is_empty() {
        return None;
    }
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return error(&Value::Null, -32700, "parse error: not valid JSON");
    };
    let id = message.get("id").filter(|i| !i.is_null())?;
    let params = &message["params"];
    let result = match message["method"].as_str()? {
        "initialize" => {
            let asked = params["protocolVersion"].as_str();
            let version = PROTOCOL_VERSIONS.into_iter().find(|v| Some(*v) == asked).unwrap_or(PROTOCOL_VERSIONS[0]);
            json!({ "protocolVersion": version, "capabilities": { "tools": {} }, "serverInfo": { "name": NAME, "version": env!("CARGO_PKG_VERSION") } })
        }
        "ping" => json!({}),
        "tools/list" => json!({ "tools": [tool()] }),
        "tools/call" if params["name"] == TOOL => call(&params["arguments"], plans, conversation),
        "tools/call" => return error(id, -32602, "no such tool"),
        other => return error(id, -32601, &format!("method not found: {other}")),
    };
    Some(json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string())
}

const DESCRIPTION: &str = "The plan the user sees beside the chat, one row per step, and edits by hand too. \
Use it when a job takes three steps or more, and change it when what the user says or what you find changes the work: add, edit or remove steps instead of starting over. \
Set a step to doing when you begin it and to done only once its work is there and checked; if it did not work, set it to failed and say why. \
Never repeat the steps in your answer: the user has them in view. Not for small asks. The user counts steps by their place (1., 2.); you name them by id (s1, s4). Returns the plan as it is.";

fn tool() -> Value {
    let words: Vec<&str> = StepState::ALL.into_iter().map(StepState::word).collect();
    json!({
        "name": TOOL,
        "description": DESCRIPTION,
        "annotations": { "title": "Plan", "readOnlyHint": true, "destructiveHint": false, "openWorldHint": false },
        "inputSchema": {
            "type": "object",
            "properties": {
                "start": { "type": "string", "description": "Begin a new plan with this short title. Only when there is none or the user moved on to another job: the old steps go." },
                "remove": { "type": "array", "items": { "type": "string" }, "description": "Ids of steps to take out, as in s4." },
                "edit": { "type": "array", "items": { "type": "object", "properties": { "id": { "type": "string" }, "text": { "type": "string" } }, "required": ["id", "text"] } },
                "add": { "type": "array", "items": { "type": "string" }, "description": "New steps, one short line each, in the order of the work." },
                "after": { "type": "string", "description": "Add them after the step with this id instead of at the end; \"start\" puts them first." },
                "set": { "type": "array", "items": { "type": "object", "properties": {
                    "id": { "type": "string" },
                    "state": { "type": "string", "enum": words },
                    "note": { "type": "string", "description": "Why, for failed and skipped." }
                }, "required": ["id", "state"] } },
                "user_asked": { "type": "boolean", "description": "The user's message asks for this change, so it may touch what they changed by hand." }
            }
        }
    })
}

fn call(arguments: &Value, plans: &dyn PlanStore, conversation: &str) -> Value {
    let answer = |text: String, failed: bool| json!({ "content": [{ "type": "text", "text": text }], "isError": failed });
    let change = match parse(arguments) {
        Ok(change) => change,
        Err(why) => return answer(format!("Nothing changed: {why}"), true),
    };
    let (mut outcome, mut untold) = (Outcome::default(), Vec::new());
    let plan = plans.change(conversation, &mut |plan| {
        outcome = plan.change_by_agent(&change);
        untold = plan.tell();
    });
    match plan {
        Ok(plan) => {
            let mut lines = vec![for_agent(&plan)];
            lines.extend(untold.iter().map(|what| format!("By hand, the user {what}.")));
            lines.extend(outcome.refused.iter().map(|why| format!("Not done: {why}")));
            answer(secrets::redact(&lines.join("\n")).text, !outcome.changed && !outcome.refused.is_empty())
        }
        Err(e) => answer(format!("The plan could not be saved ({e}). Go on without it."), true),
    }
}

/// The call's arguments; `Err` says what is wrong with them.
fn parse(arguments: &Value) -> Result<AgentChange, String> {
    if !arguments.is_object() && !arguments.is_null() {
        return Err("the arguments must be an object".to_string());
    }
    let list = |key: &str| match arguments.get(key) {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => items.clone(),
        Some(one) => vec![one.clone()],
    };
    let text = |item: &Value, key: &str| item[key].as_str().map(String::from).ok_or(format!("`{key}` must be a text"));
    let id = |item: &Value| item["id"].as_str().and_then(id_of).ok_or("`id` must be a step's id, as in s4".to_string());
    let set = |item: &Value| {
        let word = item["state"].as_str().unwrap_or_default();
        let state = StepState::from_word(word).ok_or(format!("`{word}` is no state: todo, doing, done, failed or skipped"))?;
        Ok(SetStep { id: id(item)?, state, note: item["note"].as_str().map(String::from) })
    };
    let add = |item: &Value| match item.as_str().or_else(|| item["text"].as_str()) {
        Some(text) => Ok(NewStep { text: text.to_string(), state: item["state"].as_str().and_then(StepState::from_word).unwrap_or_default() }),
        None => Err("each new step must be a text".to_string()),
    };
    let after = match arguments["after"].as_str() {
        None => None,
        Some("start") => Some(0),
        Some(word) => Some(id_of(word).ok_or("`after` must be a step's id, as in s4, or \"start\"")?),
    };
    Ok(AgentChange {
        start: arguments["start"].as_str().map(String::from),
        remove: list("remove").iter().map(|n| n.as_str().and_then(id_of).ok_or("`remove` takes the ids of steps, as in s4".to_string())).collect::<Result<_, _>>()?,
        edit: list("edit").iter().map(|e| Ok((id(e)?, text(e, "text")?))).collect::<Result<_, String>>()?,
        add: list("add").iter().map(add).collect::<Result<_, _>>()?,
        after,
        set: list("set").iter().map(set).collect::<Result<_, String>>()?,
        user_asked: arguments["user_asked"].as_bool().unwrap_or(false),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::work_plan::{PersonChange, WorkPlan};
    use std::sync::Mutex;

    #[derive(Default)]
    struct OnePlan(Mutex<WorkPlan>);

    impl PlanStore for OnePlan {
        fn load(&self, _conversation: &str) -> std::io::Result<Option<WorkPlan>> {
            Ok(Some(self.0.lock().unwrap().clone()))
        }

        fn change(&self, _conversation: &str, edit: &mut dyn FnMut(&mut WorkPlan)) -> std::io::Result<WorkPlan> {
            let mut plan = self.0.lock().unwrap();
            edit(&mut plan);
            Ok(plan.clone())
        }

        fn note_turn(&self, _conversation: &str, _asked_ms: u64) -> std::io::Result<()> {
            Ok(())
        }

        fn at_turn(&self, _conversation: &str, _asked_ms: u64) -> std::io::Result<Option<WorkPlan>> {
            Ok(None)
        }

        fn copy_turns(&self, _conversation: &str, _copy: &str, _until_ms: Option<u64>) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn ask(plans: &OnePlan, method: &str, params: Value) -> Value {
        let line = json!({ "jsonrpc": "2.0", "id": 7, "method": method, "params": params }).to_string();
        serde_json::from_str(&handle(&line, plans, "c").unwrap()).unwrap()
    }

    fn change(plans: &OnePlan, arguments: Value) -> (String, bool) {
        let result = ask(plans, "tools/call", json!({ "name": TOOL, "arguments": arguments }))["result"].clone();
        (result["content"][0]["text"].as_str().unwrap().to_string(), result["isError"] == true)
    }

    #[test]
    fn a_plan_is_made_and_then_changed_in_place() {
        let plans = OnePlan::default();
        let (text, failed) = change(&plans, json!({ "start": "Split the parser", "add": ["read it", "move the types", "test"] }));
        assert_eq!((text.as_str(), failed), ("Plan \"Split the parser\", 0 of 3 done:\n1. s1 [todo] read it\n2. s2 [todo] move the types\n3. s3 [todo] test", false));
        plans.0.lock().unwrap().change_by_person(&PersonChange::Edit { id: 3, text: "test on Linux".into() }).unwrap();
        let (text, failed) = change(&plans, json!({ "remove": ["s2"], "edit": [{ "id": "s3", "text": "test" }], "set": [{ "id": "s1", "state": "done" }] }));
        assert!(!failed, "part of it was done: {text}");
        assert!(text.starts_with("Plan \"Split the parser\", 1 of 2 done:\n1. s1 [done] read it\n2. s3 [todo, the user's words] test on Linux\n"), "{text}");
        assert!(text.contains("By hand, the user changed step s3 to: test on Linux."), "{text}");
        assert!(text.contains("Not done: step s3 keeps its text"), "{text}");
    }

    #[test]
    fn a_call_that_did_nothing_is_an_error() {
        let plans = OnePlan::default();
        assert!(change(&plans, json!({ "set": [{ "id": "s9", "state": "done" }] })).1);
        for wrong in [json!({ "set": [{ "id": "s1", "state": "finished" }] }), json!({ "remove": [2] }), json!({ "edit": [{ "id": "s1" }] }), json!({ "after": "2" }), json!({ "add": [4] }), json!("start")] {
            let (text, failed) = change(&plans, wrong);
            assert!(failed && text.starts_with("Nothing changed: "), "{text}");
        }
        assert_eq!(change(&plans, json!({})), ("The plan is empty.".to_string(), false), "asking for the plan is fine");
    }

    #[test]
    fn it_speaks_enough_of_the_protocol() {
        let plans = OnePlan::default();
        assert_eq!(ask(&plans, "initialize", json!({ "protocolVersion": "2025-03-26" }))["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(ask(&plans, "initialize", json!({ "protocolVersion": "1999" }))["result"]["protocolVersion"], "2025-06-18");
        let tools = ask(&plans, "tools/list", Value::Null);
        assert_eq!(tools["result"]["tools"][0]["name"], "plan");
        assert!(tools.to_string().len() < 2600, "its description goes with every message: {}", tools.to_string().len());
        assert_eq!(ask(&plans, "resources/list", Value::Null)["error"]["code"], -32601);
        assert_eq!(handle(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, &plans, "c"), None);
        assert_eq!(handle("", &plans, "c"), None);
        assert!(handle("{", &plans, "c").unwrap().contains("-32700"));
    }

    #[test]
    fn the_program_only_serves_when_asked() {
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>().into_iter();
        assert!(!serve_if_asked(args(&[])));
        assert!(!serve_if_asked(args(&["-p", FLAG])));
        assert_eq!(arguments(std::path::Path::new("/s"), "1-2"), [FLAG, "/s", "1-2"]);
    }

    #[test]
    fn a_step_unticked_meanwhile_stays_until_the_agent_has_heard() {
        let plans = OnePlan::default();
        change(&plans, json!({ "start": "T", "add": ["one"] }));
        let done = json!({ "set": [{ "id": "s1", "state": "done" }] });
        change(&plans, done.clone());
        plans.0.lock().unwrap().change_by_person(&PersonChange::Set { id: 1, state: StepState::Todo }).unwrap();
        let (text, _) = change(&plans, done.clone());
        assert!(text.contains("s1 [todo]") && text.contains("Not done: step s1 stays todo") && text.contains("By hand, the user set step s1 to todo"), "{text}");
        assert!(change(&plans, done).0.contains("s1 [done]"), "now it has");
    }
}
