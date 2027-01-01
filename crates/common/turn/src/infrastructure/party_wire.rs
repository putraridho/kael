//! The party protocol as JSON lines (NEXT.md, section 6). Unknown fields are ignored; an
//! unknown `type` or `kind` is skipped. Transport-free, so WebSocket can reuse it (R8).

use serde_json::{json, Value};

use crate::domain::party_event::{BoardQuestion, BoardSchedule, BoardTask, BoardWorker, Numbered, PartyCommand, PartyEvent, PartyLine, VERSION};
use kael_backend::{Todo, TodoState};

pub fn write_line(line: &PartyLine) -> String {
    let object = match line {
        PartyLine::Joined { task, dir, mode, first, last, terminals, epoch } => {
            let mut object = json!({
                "v": VERSION, "type": "joined", "task": task, "dir": dir, "mode": mode,
                "first": first, "last": last, "terminals": terminals,
            });
            if !epoch.is_empty() {
                object["epoch"] = json!(epoch);
            }
            object
        }
        PartyLine::Board { tasks } => json!({
            "v": VERSION,
            "type": "board",
            "tasks": tasks.iter().map(|t| {
                let mut task = json!({
                    "task": t.task,
                    "title": t.title,
                    "dir": t.dir,
                    "status": t.status,
                    "group": t.group,
                    "updated_ms": t.updated_ms,
                });
                if let Some(channel) = &t.channel {
                    task["channel"] = json!(channel);
                }
                if let Some(prompt) = &t.prompt {
                    task["prompt"] = json!(prompt);
                }
                if let Some(summary) = &t.summary {
                    task["summary"] = json!(summary);
                }
                if let Some(q) = &t.question {
                    task["question"] = json!({
                        "id": q.id,
                        "ask": q.ask,
                        "summary": q.summary,
                        "choices": q.choices,
                    });
                }
                if !t.todos.is_empty() {
                    task["todos"] = json!(t.todos.iter().map(|td| json!({
                        "text": td.text,
                        "state": todo_state(td.state),
                    })).collect::<Vec<_>>());
                }
                if !t.workers.is_empty() {
                    task["workers"] = json!(t.workers.iter().map(|w| {
                        let mut obj = json!({
                            "id": w.id,
                            "title": w.title,
                            "provider": w.provider,
                            "model": w.model,
                            "state": w.state,
                            "started_ms": w.started_ms,
                        });
                        if let Some(activity) = &w.activity {
                            obj["activity"] = json!(activity);
                        }
                        obj
                    }).collect::<Vec<_>>());
                }
                if let Some(grill) = &t.grill {
                    task["grill"] = json!(grill);
                }
                task
            }).collect::<Vec<_>>(),
        }),
        PartyLine::Schedules { schedules } => json!({
            "v": VERSION,
            "type": "schedules",
            "schedules": schedules.iter().map(|s| json!({
                "id": s.id,
                "title": s.title,
                "dir": s.dir,
                "every": s.every,
                "prompt": s.prompt,
            })).collect::<Vec<_>>(),
        }),
        PartyLine::Event(Numbered { task, n, at_ms, event }) => {
            let mut object = event_to_json(event);
            let fields = object.as_object_mut().expect("events are objects");
            fields.insert("v".into(), json!(VERSION));
            fields.insert("type".into(), json!("event"));
            fields.insert("task".into(), json!(task));
            fields.insert("n".into(), json!(n));
            fields.insert("at_ms".into(), json!(at_ms));
            object
        }
        PartyLine::Ack { id, n } => json!({ "v": VERSION, "type": "ack", "id": id, "n": n }),
        PartyLine::Refused { id, why } => json!({ "v": VERSION, "type": "refused", "id": id, "why": why }),
        PartyLine::WebLink { id, url, code } => json!({ "v": VERSION, "type": "web_link", "id": id, "url": url, "code": code }),
        PartyLine::Bye { why } => json!({ "v": VERSION, "type": "bye", "why": why }),
    };
    object.to_string()
}

pub fn parse_line(text: &str) -> Option<PartyLine> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value.get("v").and_then(Value::as_u64) != Some(VERSION) {
        return None;
    }
    match text_of(&value, "type")? {
        "joined" => Some(PartyLine::Joined {
            task: text_of(&value, "task")?.into(),
            dir: text_of(&value, "dir")?.into(),
            mode: text_of(&value, "mode")?.into(),
            first: number_of(&value, "first")?,
            last: number_of(&value, "last")?,
            terminals: number_of(&value, "terminals")? as usize,
            epoch: text_of(&value, "epoch").unwrap_or_default().into(),
        }),
        "board" => Some(PartyLine::Board { tasks: board_tasks_of(&value)? }),
        "schedules" => Some(PartyLine::Schedules { schedules: board_schedules_of(&value)? }),
        "event" => Some(PartyLine::Event(Numbered {
            task: text_of(&value, "task")?.into(),
            n: number_of(&value, "n")?,
            at_ms: number_of(&value, "at_ms")?,
            event: event_from_json(&value)?,
        })),
        "ack" => Some(PartyLine::Ack {
            id: text_of(&value, "id")?.into(),
            n: number_of(&value, "n")?,
        }),
        "refused" => Some(PartyLine::Refused {
            id: text_of(&value, "id")?.into(),
            why: text_of(&value, "why")?.into(),
        }),
        "web_link" => Some(PartyLine::WebLink {
            id: text_of(&value, "id")?.into(),
            url: text_of(&value, "url")?.into(),
            code: text_of(&value, "code")?.into(),
        }),
        "bye" => Some(PartyLine::Bye { why: text_of(&value, "why")?.into() }),
        _ => None,
    }
}

pub fn write_command(command: &PartyCommand) -> String {
    match command {
        PartyCommand::Send { id, text } => json!({ "v": VERSION, "type": "send", "id": id, "text": text }).to_string(),
        PartyCommand::SendTask { id, task, text } => json!({ "v": VERSION, "type": "send_task", "id": id, "task": task, "text": text }).to_string(),
        PartyCommand::Stop { id } => json!({ "v": VERSION, "type": "stop", "id": id }).to_string(),
        PartyCommand::Answer { id, question, choice } => json!({ "v": VERSION, "type": "answer", "id": id, "question": question, "choice": choice }).to_string(),
        PartyCommand::AnswerTask { id, task, question, choice } => json!({ "v": VERSION, "type": "answer_task", "id": id, "task": task, "question": question, "choice": choice }).to_string(),
        PartyCommand::NewTask { id, dir, text } => json!({ "v": VERSION, "type": "new_task", "id": id, "dir": dir, "text": text }).to_string(),
        PartyCommand::Open { id, task } => json!({ "v": VERSION, "type": "open", "id": id, "task": task }).to_string(),
        PartyCommand::Resolve { id, task } => json!({ "v": VERSION, "type": "resolve", "id": id, "task": task }).to_string(),
        PartyCommand::Reopen { id, task } => json!({ "v": VERSION, "type": "reopen", "id": id, "task": task }).to_string(),
        PartyCommand::Delete { id, task } => json!({ "v": VERSION, "type": "delete", "id": id, "task": task }).to_string(),
        PartyCommand::Accept { id, task } => json!({ "v": VERSION, "type": "accept", "id": id, "task": task }).to_string(),
        PartyCommand::Dismiss { id, task } => json!({ "v": VERSION, "type": "dismiss", "id": id, "task": task }).to_string(),
        PartyCommand::WebLink { id } => json!({ "v": VERSION, "type": "web_link", "id": id }).to_string(),
        PartyCommand::SetMode { id, task, mode } => json!({ "v": VERSION, "type": "set_mode", "id": id, "task": task, "mode": mode }).to_string(),
        PartyCommand::Rename { id, task, title } => {
            let mut obj = json!({ "v": VERSION, "type": "rename", "id": id, "task": task });
            if let Some(title) = title {
                obj["title"] = json!(title);
            }
            obj.to_string()
        }
    }
}

pub fn parse_command(text: &str) -> Option<PartyCommand> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value.get("v").and_then(Value::as_u64) != Some(VERSION) {
        return None;
    }
    match text_of(&value, "type")? {
        "send" => Some(PartyCommand::Send { id: text_of(&value, "id")?.into(), text: text_of(&value, "text")?.into() }),
        "send_task" => Some(PartyCommand::SendTask {
            id: text_of(&value, "id")?.into(),
            task: text_of(&value, "task")?.into(),
            text: text_of(&value, "text")?.into(),
        }),
        "stop" => Some(PartyCommand::Stop { id: text_of(&value, "id")?.into() }),
        "answer" => Some(PartyCommand::Answer {
            id: text_of(&value, "id")?.into(),
            question: non_empty_text(&value, "question")?.into(),
            choice: non_empty_text(&value, "choice")?.into(),
        }),
        "answer_task" => Some(PartyCommand::AnswerTask {
            id: text_of(&value, "id")?.into(),
            task: text_of(&value, "task")?.into(),
            question: non_empty_text(&value, "question")?.into(),
            choice: non_empty_text(&value, "choice")?.into(),
        }),
        "new_task" => Some(PartyCommand::NewTask {
            id: text_of(&value, "id")?.into(),
            dir: text_of(&value, "dir")?.into(),
            text: text_of(&value, "text")?.into(),
        }),
        "open" => Some(PartyCommand::Open { id: text_of(&value, "id")?.into(), task: text_of(&value, "task")?.into() }),
        "resolve" => Some(PartyCommand::Resolve { id: text_of(&value, "id")?.into(), task: text_of(&value, "task")?.into() }),
        "reopen" => Some(PartyCommand::Reopen { id: text_of(&value, "id")?.into(), task: text_of(&value, "task")?.into() }),
        "delete" => Some(PartyCommand::Delete { id: text_of(&value, "id")?.into(), task: non_empty_text(&value, "task")?.into() }),
        "accept" => Some(PartyCommand::Accept { id: text_of(&value, "id")?.into(), task: text_of(&value, "task")?.into() }),
        "dismiss" => Some(PartyCommand::Dismiss { id: text_of(&value, "id")?.into(), task: text_of(&value, "task")?.into() }),
        "web_link" => Some(PartyCommand::WebLink { id: non_empty_text(&value, "id")?.into() }),
        "set_mode" => Some(PartyCommand::SetMode {
            id: text_of(&value, "id")?.into(),
            task: text_of(&value, "task")?.into(),
            mode: non_empty_text(&value, "mode")?.into(),
        }),
        "rename" => Some(PartyCommand::Rename {
            id: text_of(&value, "id")?.into(),
            task: non_empty_text(&value, "task")?.into(),
            title: match value.get("title") {
                None | Some(Value::Null) => None,
                Some(v) => Some(v.as_str()?.into()),
            },
        }),
        _ => None,
    }
}

const COMMANDS: &[&str] = &["send", "send_task", "stop", "answer", "answer_task", "new_task", "open", "resolve", "reopen", "delete", "accept", "dismiss", "web_link", "set_mode", "rename"];

/// The refusal for a version-1 line [`parse_command`] could not read, when it carries an `id`
/// to answer: every command gets exactly one `ack` or `refused`. `None`: skip the line.
pub fn command_refusal(text: &str) -> Option<(String, &'static str)> {
    if parse_command(text).is_some() {
        return None;
    }
    let value: Value = serde_json::from_str(text).ok()?;
    if value.get("v").and_then(Value::as_u64) != Some(VERSION) {
        return None;
    }
    let id = text_of(&value, "id")?.to_string();
    let known = text_of(&value, "type").is_some_and(|kind| COMMANDS.contains(&kind));
    Some((id, if known { "malformed command" } else { "unknown command" }))
}

fn event_to_json(event: &PartyEvent) -> Value {
    match event {
        PartyEvent::User { text } => json!({ "kind": "user", "text": text }),
        PartyEvent::TurnStarted { turn } => json!({ "kind": "turn_started", "turn": turn }),
        PartyEvent::Route { text, provider, model } => {
            let mut object = json!({ "kind": "route", "text": text });
            if let Some(provider) = provider {
                object["provider"] = json!(provider);
            }
            if let Some(model) = model {
                object["model"] = json!(model);
            }
            object
        }
        PartyEvent::TextDelta { answer, text } => json!({ "kind": "text_delta", "answer": answer, "text": text }),
        PartyEvent::Text { answer, text } => json!({ "kind": "text", "answer": answer, "text": text }),
        PartyEvent::Thinking { text } => json!({ "kind": "thinking", "text": text }),
        PartyEvent::Tool { call, text } => {
            let mut object = json!({ "kind": "tool", "text": text });
            if let Some(call) = call {
                object["call"] = json!(call);
            }
            object
        }
        PartyEvent::Edit { call, path, removed, added } => {
            let mut object = json!({ "kind": "edit", "path": path, "removed": removed, "added": added });
            if let Some(call) = call {
                object["call"] = json!(call);
            }
            object
        }
        PartyEvent::ToolResult { call, ok, text, exit } => {
            let mut object = json!({ "kind": "tool_result", "ok": ok, "text": text });
            if let Some(call) = call {
                object["call"] = json!(call);
            }
            if let Some(exit) = exit {
                object["exit"] = json!(exit);
            }
            object
        }
        PartyEvent::Hint { text } => json!({ "kind": "hint", "text": text }),
        PartyEvent::Note { text } => json!({ "kind": "note", "text": text }),
        PartyEvent::Failover { text, will_retry, discarded, answer, provider, model } => {
            let mut object = json!({ "kind": "failover", "text": text, "will_retry": will_retry, "discarded": discarded });
            if let Some(answer) = answer {
                object["answer"] = json!(answer);
            }
            if let Some(provider) = provider {
                object["provider"] = json!(provider);
            }
            if let Some(model) = model {
                object["model"] = json!(model);
            }
            object
        }
        PartyEvent::Moved { text, dropped } => {
            let mut object = json!({ "kind": "moved", "text": text });
            if let Some(dropped) = dropped {
                object["dropped"] = json!(dropped);
            }
            object
        }
        PartyEvent::SubAgent { agent_id, nickname, model, prompt, state, message } => {
            let mut object = json!({ "kind": "sub_agent", "agent_id": agent_id, "state": state });
            if let Some(nickname) = nickname {
                object["nickname"] = json!(nickname);
            }
            if let Some(model) = model {
                object["model"] = json!(model);
            }
            if let Some(prompt) = prompt {
                object["prompt"] = json!(prompt);
            }
            if let Some(message) = message {
                object["message"] = json!(message);
            }
            object
        }
        PartyEvent::BackgroundGroup { pgid, command } => json!({ "kind": "background_group", "pgid": pgid, "command": command }),
        PartyEvent::Todos { items } => json!({
            "kind": "todos",
            "items": items.iter().map(|t| json!({ "text": t.text, "state": todo_state(t.state) })).collect::<Vec<_>>(),
        }),
        PartyEvent::Steered { text } => json!({ "kind": "steered", "text": text }),
        PartyEvent::TurnEnded { turn, status, text } => json!({ "kind": "turn_ended", "turn": turn, "status": status, "text": text }),
        PartyEvent::Terminals { count } => json!({ "kind": "terminals", "count": count }),
        PartyEvent::Mode { mode } => json!({ "kind": "mode", "mode": mode }),
        PartyEvent::Status { status } => json!({ "kind": "status", "status": status }),
        PartyEvent::Question { id, ask, summary, choices } => json!({
            "kind": "question", "id": id, "ask": ask, "summary": summary, "choices": choices,
        }),
        PartyEvent::Answered { id, choice, by } => json!({ "kind": "answered", "id": id, "choice": choice, "by": by }),
        PartyEvent::QuestionWithdrawn { id } => json!({ "kind": "question_withdrawn", "id": id }),
    }
}

fn event_from_json(value: &Value) -> Option<PartyEvent> {
    Some(match text_of(value, "kind")? {
        "user" => PartyEvent::User { text: text_of(value, "text")?.into() },
        "turn_started" => PartyEvent::TurnStarted { turn: number_of(value, "turn")? },
        "route" => PartyEvent::Route {
            text: text_of(value, "text")?.into(),
            provider: optional_text(value, "provider"),
            model: optional_text(value, "model"),
        },
        "text_delta" => PartyEvent::TextDelta { answer: number_of(value, "answer")?, text: text_of(value, "text")?.into() },
        "text" => PartyEvent::Text { answer: number_of(value, "answer")?, text: text_of(value, "text")?.into() },
        "thinking" => PartyEvent::Thinking { text: text_of(value, "text")?.into() },
        "tool" => PartyEvent::Tool { call: optional_text(value, "call"), text: text_of(value, "text")?.into() },
        "edit" => PartyEvent::Edit {
            call: optional_text(value, "call"),
            path: text_of(value, "path")?.into(),
            removed: strings_of(value, "removed")?,
            added: strings_of(value, "added")?,
        },
        "tool_result" => PartyEvent::ToolResult {
            call: optional_text(value, "call"),
            ok: value.get("ok").and_then(Value::as_bool)?,
            text: text_of(value, "text")?.into(),
            exit: value.get("exit").and_then(Value::as_i64).and_then(|exit| i32::try_from(exit).ok()),
        },
        "hint" => PartyEvent::Hint { text: text_of(value, "text")?.into() },
        "note" => PartyEvent::Note { text: text_of(value, "text")?.into() },
        "failover" => PartyEvent::Failover {
            text: text_of(value, "text")?.into(),
            will_retry: value.get("will_retry").and_then(Value::as_bool)?,
            discarded: value.get("discarded").and_then(Value::as_bool)?,
            answer: number_of(value, "answer"),
            provider: optional_text(value, "provider"),
            model: optional_text(value, "model"),
        },
        "moved" => PartyEvent::Moved {
            text: text_of(value, "text")?.into(),
            dropped: number_of(value, "dropped"),
        },
        "sub_agent" => PartyEvent::SubAgent {
            agent_id: text_of(value, "agent_id")?.into(),
            nickname: optional_text(value, "nickname"),
            model: optional_text(value, "model"),
            prompt: optional_text(value, "prompt"),
            state: match text_of(value, "state")? {
                "spawned" | "running" | "done" | "stopped" => text_of(value, "state")?.into(),
                _ => return None,
            },
            message: optional_text(value, "message"),
        },
        "background_group" => PartyEvent::BackgroundGroup {
            pgid: number_of(value, "pgid")? as u32,
            command: text_of(value, "command")?.into(),
        },
        "todos" => PartyEvent::Todos {
            items: todos_of(value)?,
        },
        "steered" => PartyEvent::Steered { text: text_of(value, "text")?.into() },
        "turn_ended" => PartyEvent::TurnEnded {
            turn: number_of(value, "turn")?,
            status: text_of(value, "status")?.into(),
            text: text_of(value, "text")?.into(),
        },
        "terminals" => PartyEvent::Terminals { count: number_of(value, "count")? as usize },
        "mode" => PartyEvent::Mode { mode: non_empty_text(value, "mode")?.into() },
        "status" => PartyEvent::Status { status: text_of(value, "status")?.into() },
        "question" => PartyEvent::Question {
            id: non_empty_text(value, "id")?.into(),
            ask: text_of(value, "ask")?.into(),
            summary: text_of(value, "summary")?.into(),
            choices: strings_of(value, "choices")?,
        },
        "answered" => PartyEvent::Answered {
            id: non_empty_text(value, "id")?.into(),
            choice: text_of(value, "choice")?.into(),
            by: text_of(value, "by")?.into(),
        },
        "question_withdrawn" => PartyEvent::QuestionWithdrawn { id: non_empty_text(value, "id")?.into() },
        _ => return None,
    })
}

fn todo_state(state: TodoState) -> &'static str {
    match state {
        TodoState::Open => "open",
        TodoState::Doing => "doing",
        TodoState::Done => "done",
    }
}

fn text_of<'a>(value: &'a Value, field: &str) -> Option<&'a str> {
    value.get(field).and_then(Value::as_str)
}

fn non_empty_text<'a>(value: &'a Value, field: &str) -> Option<&'a str> {
    text_of(value, field).filter(|s| !s.trim().is_empty())
}

fn optional_text(value: &Value, field: &str) -> Option<String> {
    text_of(value, field).map(str::to_string)
}

fn number_of(value: &Value, field: &str) -> Option<u64> {
    value.get(field).and_then(Value::as_u64)
}

fn strings_of(value: &Value, field: &str) -> Option<Vec<String>> {
    let items = value.get(field)?.as_array()?;
    let mut strings = Vec::with_capacity(items.len());
    for item in items {
        strings.push(item.as_str()?.to_string());
    }
    Some(strings)
}

fn todos_from_array(items: &[Value]) -> Option<Vec<Todo>> {
    let mut todos = Vec::with_capacity(items.len());
    for item in items {
        todos.push(Todo {
            text: text_of(item, "text")?.into(),
            state: match text_of(item, "state")? {
                "open" => TodoState::Open,
                "doing" => TodoState::Doing,
                "done" => TodoState::Done,
                _ => return None,
            },
        });
    }
    Some(todos)
}

fn todos_of(value: &Value) -> Option<Vec<Todo>> {
    todos_from_array(value.get("items")?.as_array()?)
}

fn board_question_of(value: &Value) -> Option<BoardQuestion> {
    Some(BoardQuestion {
        id: non_empty_text(value, "id")?.into(),
        ask: text_of(value, "ask")?.into(),
        summary: text_of(value, "summary")?.into(),
        choices: strings_of(value, "choices")?,
    })
}

fn board_workers_of(items: &[Value]) -> Option<Vec<BoardWorker>> {
    let mut workers = Vec::with_capacity(items.len());
    for item in items {
        workers.push(BoardWorker {
            id: text_of(item, "id")?.into(),
            title: text_of(item, "title")?.into(),
            provider: text_of(item, "provider")?.into(),
            model: text_of(item, "model")?.into(),
            state: text_of(item, "state")?.into(),
            activity: text_of(item, "activity").map(String::from),
            started_ms: number_of(item, "started_ms")?,
        });
    }
    Some(workers)
}

fn board_tasks_of(value: &Value) -> Option<Vec<BoardTask>> {
    let items = value.get("tasks")?.as_array()?;
    let mut tasks = Vec::with_capacity(items.len());
    for item in items {
        let question = match item.get("question") {
            None | Some(Value::Null) => None,
            Some(q) => Some(board_question_of(q)?),
        };
        let todos = match item.get("todos") {
            None | Some(Value::Null) => Vec::new(),
            Some(arr) => todos_from_array(arr.as_array()?)?,
        };
        let workers = match item.get("workers") {
            None | Some(Value::Null) => Vec::new(),
            Some(arr) => board_workers_of(arr.as_array()?)?,
        };
        tasks.push(BoardTask {
            task: text_of(item, "task")?.into(),
            title: text_of(item, "title")?.into(),
            dir: text_of(item, "dir")?.into(),
            status: text_of(item, "status")?.into(),
            group: text_of(item, "group")?.into(),
            updated_ms: number_of(item, "updated_ms")?,
            channel: text_of(item, "channel").map(String::from),
            prompt: text_of(item, "prompt").map(String::from),
            summary: text_of(item, "summary").map(String::from),
            question,
            todos,
            workers,
            grill: text_of(item, "grill").map(String::from),
        });
    }
    Some(tasks)
}

fn board_schedules_of(value: &Value) -> Option<Vec<BoardSchedule>> {
    let items = value.get("schedules")?.as_array()?;
    let mut schedules = Vec::with_capacity(items.len());
    for item in items {
        schedules.push(BoardSchedule {
            id: text_of(item, "id")?.into(),
            title: text_of(item, "title")?.into(),
            dir: text_of(item, "dir")?.into(),
            every: text_of(item, "every")?.into(),
            prompt: text_of(item, "prompt")?.into(),
        });
    }
    Some(schedules)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::party_event::Numbered;

    fn every_event() -> Vec<PartyEvent> {
        vec![
            PartyEvent::User { text: "add dark mode".into() },
            PartyEvent::TurnStarted { turn: 1 },
            PartyEvent::Route { text: "task: explain".into(), provider: None, model: None },
            PartyEvent::Route { text: "task: explain".into(), provider: Some("claude".into()), model: Some("claude sonnet-5-5".into()) },
            PartyEvent::TextDelta { answer: 3, text: "Hel".into() },
            PartyEvent::Text { answer: 3, text: "Hello".into() },
            PartyEvent::Thinking { text: "why".into() },
            PartyEvent::Tool { call: Some("c1".into()), text: "Bash ls".into() },
            PartyEvent::Tool { call: None, text: "Bash ls".into() },
            PartyEvent::Edit { call: Some("c2".into()), path: "a.rs".into(), removed: vec!["old".into()], added: vec!["new".into(), "two".into()] },
            PartyEvent::Edit { call: None, path: "a.rs".into(), removed: vec![], added: vec!["all".into()] },
            PartyEvent::ToolResult { call: None, ok: true, text: "a\nb".into(), exit: Some(0) },
            PartyEvent::ToolResult { call: Some("c3".into()), ok: false, text: "no".into(), exit: None },
            PartyEvent::Hint { text: "denied".into() },
            PartyEvent::Note { text: "[failover] next".into() },
            PartyEvent::Failover { text: "claude is out".into(), will_retry: true, discarded: false, answer: None, provider: None, model: None },
            PartyEvent::Failover { text: "claude is out".into(), will_retry: true, discarded: true, answer: Some(2), provider: Some("claude".into()), model: Some("claude sonnet-5-5".into()) },
            PartyEvent::Moved { text: "the mode changed".into(), dropped: None },
            PartyEvent::Moved { text: "the mode changed".into(), dropped: Some(4) },
            PartyEvent::SubAgent { agent_id: "t7".into(), nickname: None, model: None, prompt: None, state: "spawned".into(), message: None },
            PartyEvent::SubAgent { agent_id: "t7".into(), nickname: Some("scout".into()), model: Some("gpt-5".into()), prompt: Some("look".into()), state: "done".into(), message: Some("found it".into()) },
            PartyEvent::BackgroundGroup { pgid: 42, command: "npm run dev".into() },
            PartyEvent::Todos { items: vec![Todo { text: "one".into(), state: TodoState::Open }, Todo { text: "two".into(), state: TodoState::Doing }, Todo { text: "three".into(), state: TodoState::Done }] },
            PartyEvent::Steered { text: "also this".into() },
            PartyEvent::TurnEnded { turn: 2, status: "answered".into(), text: "Done.".into() },
            PartyEvent::Terminals { count: 2 },
            PartyEvent::Mode { mode: "auto".into() },
            PartyEvent::Status { status: "working".into() },
            PartyEvent::Question { id: "q1".into(), ask: "Bash".into(), summary: "rm -rf x".into(), choices: vec!["allow".into(), "always".into(), "deny".into()] },
            PartyEvent::Question { id: "q2".into(), ask: "questions".into(), summary: "Release as 1.41.0?".into(), choices: vec!["decline".into()] },
            PartyEvent::Answered { id: "q1".into(), choice: "allow".into(), by: "terminal".into() },
            PartyEvent::QuestionWithdrawn { id: "q2".into() },
        ]
    }

    #[test]
    fn every_kind_survives_json_and_back() {
        for event in every_event() {
            let text = event_to_json(&event).to_string();
            let back: PartyEvent = event_from_json(&serde_json::from_str(&text).expect("the wire wrote valid json")).expect("every kind comes back");
            assert_eq!(back, event, "kind did not survive: {text}");
        }
    }

    #[test]
    fn a_text_delta_event_line_is_the_json_of_the_plan() {
        let numbered = Numbered { task: "t1".into(), n: 42, at_ms: 1_798_250_000_000, event: PartyEvent::TextDelta { answer: 3, text: "Hel".into() } };
        let written: Value = serde_json::from_str(&write_line(&PartyLine::Event(numbered))).unwrap();
        assert_eq!(
            written,
            json!({ "v": 1, "type": "event", "task": "t1", "n": 42, "at_ms": 1_798_250_000_000i64, "kind": "text_delta", "answer": 3, "text": "Hel" })
        );
    }

    #[test]
    fn every_line_survives_json_and_back() {
        let lines = [
            PartyLine::Joined { task: "t1".into(), dir: "/p".into(), mode: "ask".into(), first: 1, last: 41, terminals: 2, epoch: String::new() },
            PartyLine::Board {
                tasks: vec![BoardTask {
                    task: "t1".into(),
                    title: "add dark mode".into(),
                    dir: "/p".into(),
                    status: "working".into(),
                    group: "important".into(),
                    updated_ms: 0,
                    prompt: None,
                    summary: Some("cargo test".into()),
                    question: Some(BoardQuestion {
                        id: "q1".into(),
                        ask: "Bash".into(),
                        summary: "Run cargo test?".into(),
                        choices: vec!["allow".into(), "deny".into()],
                    }),
                    todos: vec![
                        Todo { text: "Parse".into(), state: TodoState::Done },
                        Todo { text: "Render".into(), state: TodoState::Doing },
                    ],
                    workers: vec![BoardWorker {
                        id: "w1".into(),
                        title: "Audit backend".into(),
                        provider: "codex".into(),
                        model: "gpt-5.4".into(),
                        state: "running".into(),
                        activity: Some("cargo test".into()),
                        started_ms: 123,
                    }],
                    grill: Some("grill on".into()),
                    channel: None,
                }, BoardTask {
                    task: "s1".into(),
                    title: "weekly deps".into(),
                    dir: "/p".into(),
                    status: "suggested".into(),
                    group: "suggested".into(),
                    updated_ms: 5,
                    prompt: Some("Update the dependencies.".into()),
                    summary: Some("Update the dependencies.".into()),
                    question: None,
                    todos: Vec::new(),
                    workers: Vec::new(),
                    grill: None,
                    channel: None,
                }],
            },
            PartyLine::Schedules {
                schedules: vec![BoardSchedule {
                    id: "deps".into(),
                    title: "Weekly deps".into(),
                    dir: "/p".into(),
                    every: "0 9 * * 1".into(),
                    prompt: "Update the dependencies.".into(),
                }],
            },
            PartyLine::Event(Numbered { task: "t1".into(), n: 1, at_ms: 7, event: PartyEvent::Terminals { count: 3 } }),
            PartyLine::Ack { id: "c7".into(), n: 43 },
            PartyLine::Refused { id: "c8".into(), why: "already answered".into() },
            PartyLine::WebLink { id: "w1".into(), url: "http://127.0.0.1:9/approvals/a1".into(), code: "4321".into() },
            PartyLine::Bye { why: "the daemon is shutting down".into() },
        ];
        for line in lines {
            let text = write_line(&line);
            let back = parse_line(&text).unwrap_or_else(|| panic!("line did not come back: {text}"));
            assert_eq!(back, line, "line did not come back: {text}");
        }
    }

    #[test]
    fn every_command_survives_json_and_back() {
        let commands = [
            PartyCommand::Send { id: "c7".into(), text: "add dark mode".into() },
            PartyCommand::SendTask { id: "c7b".into(), task: "t1".into(), text: "follow up".into() },
            PartyCommand::Stop { id: "c8".into() },
            PartyCommand::Answer { id: "c9".into(), question: "q4".into(), choice: "allow".into() },
            PartyCommand::AnswerTask { id: "c9b".into(), task: "t1".into(), question: "q4".into(), choice: "allow".into() },
            PartyCommand::NewTask { id: "c10".into(), dir: "/p".into(), text: "add dark mode".into() },
            PartyCommand::Open { id: "c11".into(), task: "t1".into() },
            PartyCommand::Resolve { id: "c12".into(), task: "t1".into() },
            PartyCommand::Reopen { id: "c13".into(), task: "t1".into() },
            PartyCommand::Delete { id: "c20".into(), task: "t1".into() },
            PartyCommand::Accept { id: "c14".into(), task: "s1".into() },
            PartyCommand::Dismiss { id: "c15".into(), task: "s1".into() },
            PartyCommand::WebLink { id: "c16".into() },
            PartyCommand::SetMode { id: "c17".into(), task: "t1".into(), mode: "auto".into() },
            PartyCommand::Rename { id: "c18".into(), task: "t1".into(), title: Some("Fix parser".into()) },
            PartyCommand::Rename { id: "c19".into(), task: "t1".into(), title: None },
        ];
        for command in commands {
            let text = write_command(&command);
            assert_eq!(parse_command(&text), Some(command.clone()), "command did not come back: {text}");
        }
    }

    #[test]
    fn slice_two_wire_shapes_match_the_spec() {
        let board = PartyLine::Board {
            tasks: vec![BoardTask {
                task: "k1".into(),
                title: "fix bug".into(),
                dir: "/p".into(),
                status: "working".into(),
                group: "important".into(),
                updated_ms: 0,
                prompt: None,
                summary: None,
                question: None,
                todos: Vec::new(),
                workers: Vec::new(),
                grill: None,
                channel: None,
            }],
        };
        assert_eq!(
            serde_json::from_str::<Value>(&write_line(&board)).unwrap(),
            json!({"v":1,"type":"board","tasks":[{"task":"k1","title":"fix bug","dir":"/p","status":"working","group":"important","updated_ms":0}]})
        );
        assert_eq!(
            event_to_json(&PartyEvent::Status { status: "waiting".into() }),
            json!({"kind":"status","status":"waiting"})
        );
        assert_eq!(
            serde_json::from_str::<Value>(&write_command(&PartyCommand::NewTask { id: "c10".into(), dir: "/p".into(), text: "add dark mode".into() })).unwrap(),
            json!({"v":1,"type":"new_task","id":"c10","dir":"/p","text":"add dark mode"})
        );
        assert_eq!(
            serde_json::from_str::<Value>(&write_command(&PartyCommand::Open { id: "c11".into(), task: "k1".into() })).unwrap(),
            json!({"v":1,"type":"open","id":"c11","task":"k1"})
        );
        assert_eq!(
            serde_json::from_str::<Value>(&write_command(&PartyCommand::Resolve { id: "c12".into(), task: "k1".into() })).unwrap(),
            json!({"v":1,"type":"resolve","id":"c12","task":"k1"})
        );
        assert_eq!(
            serde_json::from_str::<Value>(&write_command(&PartyCommand::Reopen { id: "c13".into(), task: "k1".into() })).unwrap(),
            json!({"v":1,"type":"reopen","id":"c13","task":"k1"})
        );
        assert_eq!(
            serde_json::from_str::<Value>(&write_command(&PartyCommand::Delete { id: "c20".into(), task: "k1".into() })).unwrap(),
            json!({"v":1,"type":"delete","id":"c20","task":"k1"})
        );
        assert_eq!(command_refusal(r#"{"v":1,"type":"delete","id":"c20","task":""}"#).map(|(_, why)| why), Some("malformed command"));
    }

    #[test]
    fn slice_five_wire_shapes_match_the_spec() {
        assert_eq!(
            serde_json::from_str::<Value>(&write_command(&PartyCommand::Accept { id: "c14".into(), task: "s1".into() })).unwrap(),
            json!({"v":1,"type":"accept","id":"c14","task":"s1"})
        );
        assert_eq!(
            serde_json::from_str::<Value>(&write_command(&PartyCommand::Dismiss { id: "c15".into(), task: "s1".into() })).unwrap(),
            json!({"v":1,"type":"dismiss","id":"c15","task":"s1"})
        );
        let old = r#"{"v":1,"type":"board","tasks":[{"task":"k1","title":"t","dir":"/p","status":"working","group":"important","updated_ms":0}]}"#;
        let Some(PartyLine::Board { tasks }) = parse_line(old) else { panic!("a board without prompts still parses") };
        assert_eq!(tasks[0].prompt, None);
    }

    #[test]
    fn the_epoch_rides_on_joined_and_the_hello_and_is_left_out_when_unknown() {
        let joined = |epoch: &str| PartyLine::Joined { task: "t".into(), dir: "/p".into(), mode: "ask".into(), first: 1, last: 2, terminals: 1, epoch: epoch.into() };
        let line = write_line(&joined("00ff00ff00ff00ff"));
        assert_eq!(serde_json::from_str::<Value>(&line).unwrap()["epoch"], json!("00ff00ff00ff00ff"));
        assert_eq!(parse_line(&line), Some(joined("00ff00ff00ff00ff")));
        let old = write_line(&joined(""));
        assert!(!old.contains("epoch"), "an empty epoch is left out: {old}");
        assert_eq!(parse_line(&old), Some(joined("")), "a joined from an older daemon reads as no epoch");

        use kael_orchestration::interface::mcp::daemon::PartyHello;
        let hello = PartyHello { after: 3, mode: "ask".into(), ..Default::default() };
        assert!(!serde_json::to_string(&hello).unwrap().contains("epoch"));
        let read: PartyHello = serde_json::from_str(r#"{"after":3,"mode":"ask"}"#).unwrap();
        assert_eq!(read, hello, "a hello from an older terminal has no epoch");
    }

    #[test]
    fn slice_three_wire_shapes_match_the_spec() {
        assert_eq!(
            event_to_json(&PartyEvent::Question { id: "q1".into(), ask: "Bash".into(), summary: "rm -rf x".into(), choices: vec!["allow".into(), "always".into(), "deny".into()] }),
            json!({"kind":"question","id":"q1","ask":"Bash","summary":"rm -rf x","choices":["allow","always","deny"]})
        );
        assert_eq!(
            event_to_json(&PartyEvent::Answered { id: "q1".into(), choice: "allow".into(), by: "terminal".into() }),
            json!({"kind":"answered","id":"q1","choice":"allow","by":"terminal"})
        );
        assert_eq!(
            event_to_json(&PartyEvent::QuestionWithdrawn { id: "q1".into() }),
            json!({"kind":"question_withdrawn","id":"q1"})
        );
        assert_eq!(
            serde_json::from_str::<Value>(&write_command(&PartyCommand::Answer { id: "c9".into(), question: "q4".into(), choice: "allow".into() })).unwrap(),
            json!({"v":1,"type":"answer","id":"c9","question":"q4","choice":"allow"})
        );
        assert_eq!(parse_line(r#"{"type":"ack","id":"c1","n":1}"#), None);
        assert_eq!(parse_command(r#"{"type":"answer","id":"c9","question":"q1","choice":"allow"}"#), None);
        assert_eq!(parse_command(r#"{"v":1,"type":"answer","id":"c9","question":"q1","choice":""}"#), None);
        assert_eq!(parse_command(r#"{"v":1,"type":"answer","id":"c9","question":"","choice":"allow"}"#), None);
        assert_eq!(parse_line(r#"{"v":1,"type":"event","task":"t","n":1,"at_ms":0,"kind":"question","id":"","ask":"a","summary":"s","choices":[]}"#), None);
        assert_eq!(parse_line(r#"{"v":1,"type":"event","task":"t","n":1,"at_ms":0,"kind":"question","id":"q1","ask":"a","summary":"s"}"#), None);
        assert_eq!(parse_line(r#"{"v":1,"type":"event","task":"t","n":1,"at_ms":0,"kind":"answered","id":"q1","choice":"allow"}"#), None);
    }

    #[test]
    fn slice_six_a_wire_shapes_match_the_spec() {
        assert_eq!(
            serde_json::from_str::<Value>(&write_line(&PartyLine::WebLink { id: "w1".into(), url: "http://127.0.0.1:9/approvals/a1".into(), code: "4321".into() })).unwrap(),
            json!({"v":1,"type":"web_link","id":"w1","url":"http://127.0.0.1:9/approvals/a1","code":"4321"})
        );
        assert_eq!(
            serde_json::from_str::<Value>(&write_line(&PartyLine::Bye { why: "shutting down".into() })).unwrap(),
            json!({"v":1,"type":"bye","why":"shutting down"})
        );
        assert_eq!(
            serde_json::from_str::<Value>(&write_command(&PartyCommand::WebLink { id: "c16".into() })).unwrap(),
            json!({"v":1,"type":"web_link","id":"c16"})
        );
        assert_eq!(parse_line(r#"{"v":1,"type":"web_link","id":"w1","url":"http://x"}"#), None, "a web_link without its code does not parse");
        assert_eq!(parse_command(r#"{"v":1,"type":"web_link","id":""}"#), None, "an empty id does not parse");
        assert_eq!(command_refusal(r#"{"v":1,"type":"web_link","id":"c16"}"#), None, "a well formed web_link is not refused");
        assert_eq!(
            command_refusal(r#"{"v":1,"type":"web_link","id":"  "}"#).map(|(_, why)| why),
            Some("malformed command"),
            "a web_link with an empty id is malformed, not unknown"
        );
        assert_eq!(
            command_refusal(r#"{"v":1,"type":"web_join","id":"c16"}"#).map(|(_, why)| why),
            Some("unknown command"),
            "a type the protocol never had is unknown"
        );
    }

    #[test]
    fn an_unknown_type_or_kind_is_skipped_not_an_error_and_unknown_fields_are_ignored() {
        assert_eq!(parse_line(r#"{"v":1,"type":"later","x":1}"#), None);
        assert_eq!(
            parse_line(r#"{"v":1,"type":"event","task":"t1","n":1,"at_ms":1,"kind":"shimmer","text":"x"}"#),
            None
        );
        let line = PartyLine::Event(Numbered {
            task: "t1".into(),
            n: 5,
            at_ms: 1,
            event: PartyEvent::Tool { call: None, text: "Bash ls".into() },
        });
        let with_extra = write_line(&line).trim_end_matches('}').to_string() + r#","surprise":1}"#;
        assert_eq!(parse_line(&with_extra), Some(line));
    }

    #[test]
    fn a_version_that_is_not_one_is_skipped() {
        assert_eq!(parse_line(r#"{"v":2,"type":"ack","id":"c1","n":1}"#), None);
        assert_eq!(parse_command(r#"{"v":2,"type":"send","id":"c1","text":"hi"}"#), None);
    }

    #[test]
    fn rich_board_fields_schedules_and_task_commands_round_trip_with_backward_compat() {
        let rich = PartyLine::Board {
            tasks: vec![BoardTask {
                task: "t1".into(),
                title: "Fix tests".into(),
                dir: "/p".into(),
                status: "waiting for you".into(),
                group: "important".into(),
                updated_ms: 42,
                prompt: None,
                summary: Some("Run cargo test?".into()),
                question: Some(BoardQuestion {
                    id: "q1".into(),
                    ask: "Bash".into(),
                    summary: "Run cargo test?".into(),
                    choices: vec!["allow".into(), "always".into(), "deny".into()],
                }),
                todos: vec![
                    Todo { text: "Wire types".into(), state: TodoState::Done },
                    Todo { text: "Board UI".into(), state: TodoState::Doing },
                    Todo { text: "Tests".into(), state: TodoState::Open },
                ],
                workers: Vec::new(),
                grill: None,
                channel: None,
            }],
        };
        let encoded = write_line(&rich);
        assert_eq!(parse_line(&encoded), Some(rich));

        let legacy = r#"{"v":1,"type":"board","tasks":[{"task":"t1","title":"Old","dir":"/p","status":"working","group":"important","updated_ms":10}]}"#;
        assert_eq!(
            parse_line(legacy),
            Some(PartyLine::Board {
                tasks: vec![BoardTask {
                    task: "t1".into(),
                    title: "Old".into(),
                    dir: "/p".into(),
                    status: "working".into(),
                    group: "important".into(),
                    updated_ms: 10,
                    prompt: None,
                    summary: None,
                    question: None,
                    todos: Vec::new(),
                    workers: Vec::new(),
                    grill: None,
                    channel: None,
                }],
            })
        );

        let scheds = PartyLine::Schedules {
            schedules: vec![BoardSchedule {
                id: "deps".into(),
                title: "Weekly deps".into(),
                dir: "/p".into(),
                every: "0 9 * * 1".into(),
                prompt: "Update deps".into(),
            }],
        };
        assert_eq!(parse_line(&write_line(&scheds)), Some(scheds));

        let send_task = PartyCommand::SendTask { id: "s1".into(), task: "t1".into(), text: "check clippy".into() };
        assert_eq!(parse_command(&write_command(&send_task)), Some(send_task));

        let answer_task = PartyCommand::AnswerTask {
            id: "a1".into(),
            task: "t1".into(),
            question: "q1".into(),
            choice: "allow".into(),
        };
        assert_eq!(parse_command(&write_command(&answer_task)), Some(answer_task));
        assert_eq!(command_refusal(r#"{"v":1,"type":"answer_task","id":"a1","task":"t1","question":"","choice":"allow"}"#).map(|(_, why)| why), Some("malformed command"));
        assert_eq!(command_refusal(r#"{"v":1,"type":"send_task","id":"s1","task":"t1"}"#).map(|(_, why)| why), Some("malformed command"));
    }
}
