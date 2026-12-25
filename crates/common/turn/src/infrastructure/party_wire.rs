//! The JSON form of the party protocol (NEXT.md, section 6): one object per line, every
//! object with `"v": 1`, lines and commands tagged by `type`, events tagged by `kind`,
//! names in `snake_case`. Unknown fields are ignored. An unknown `type` or `kind` is
//! skipped, never an error. The same objects must be able to travel over a WebSocket
//! unchanged (R8), so nothing here mentions the connection.

use serde_json::{json, Value};

use crate::domain::party_event::{Numbered, PartyCommand, PartyEvent, PartyLine, VERSION};
use kael_backend::{Todo, TodoState};

// ---------- daemon to terminal ----------

/// The JSON text of one line the daemon sends a terminal, without its newline.
pub fn write_line(line: &PartyLine) -> String {
    let object = match line {
        PartyLine::Joined { task, dir, mode, first, last, terminals } => json!({
            "v": VERSION, "type": "joined", "task": task, "dir": dir, "mode": mode,
            "first": first, "last": last, "terminals": terminals,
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
    };
    object.to_string()
}

/// The line in one JSON text; `None` for a version that is not 1, or a `type` or `kind`
/// this program does not know (skipped, never an error).
pub fn parse_line(text: &str) -> Option<PartyLine> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value.get("v").is_some_and(|v| v.as_u64() != Some(VERSION)) {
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
        }),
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
        _ => None,
    }
}

// ---------- terminal to daemon ----------

/// The JSON text of one line a terminal sends the daemon, without its newline.
pub fn write_command(command: &PartyCommand) -> String {
    match command {
        PartyCommand::Send { id, text } => json!({ "v": VERSION, "type": "send", "id": id, "text": text }).to_string(),
        PartyCommand::Stop { id } => json!({ "v": VERSION, "type": "stop", "id": id }).to_string(),
    }
}

/// The command in one JSON text; `None` for a `type` this program does not know.
pub fn parse_command(text: &str) -> Option<PartyCommand> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value.get("v").is_some_and(|v| v.as_u64() != Some(VERSION)) {
        return None;
    }
    match text_of(&value, "type")? {
        "send" => Some(PartyCommand::Send { id: text_of(&value, "id")?.into(), text: text_of(&value, "text")?.into() }),
        "stop" => Some(PartyCommand::Stop { id: text_of(&value, "id")?.into() }),
        _ => None,
    }
}

// ---------- events ----------

/// The JSON object for `event`, tagged by `kind`, without `"v"` (the line adds it).
fn event_to_json(event: &PartyEvent) -> Value {
    let mut object = match event {
        PartyEvent::User { text } => json!({ "kind": "user", "text": text }),
        PartyEvent::TurnStarted { turn } => json!({ "kind": "turn_started", "turn": turn }),
        PartyEvent::Route { text } => json!({ "kind": "route", "text": text }),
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
        PartyEvent::Failover { text, will_retry } => json!({ "kind": "failover", "text": text, "will_retry": will_retry }),
        PartyEvent::Todos { items } => json!({
            "kind": "todos",
            "items": items.iter().map(|t| json!({ "text": t.text, "state": todo_state(t.state) })).collect::<Vec<_>>(),
        }),
        PartyEvent::Steered { text } => json!({ "kind": "steered", "text": text }),
        PartyEvent::TurnEnded { turn, status, text } => json!({ "kind": "turn_ended", "turn": turn, "status": status, "text": text }),
        PartyEvent::Terminals { count } => json!({ "kind": "terminals", "count": count }),
    };
    // The plan's protocol has no field order; keep `kind` first anyway, so a line read
    // by a person starts with what it is.
    let fields = object.as_object_mut().expect("events are objects");
    let kind = fields.remove("kind").expect("every event has a kind");
    fields.insert("kind".into(), kind);
    object
}

/// The event of a `kind`-tagged object; `None` for an unknown kind or a missing field.
fn event_from_json(value: &Value) -> Option<PartyEvent> {
    Some(match text_of(value, "kind")? {
        "user" => PartyEvent::User { text: text_of(value, "text")?.into() },
        "turn_started" => PartyEvent::TurnStarted { turn: number_of(value, "turn")? },
        "route" => PartyEvent::Route { text: text_of(value, "text")?.into() },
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
            exit: value.get("exit").and_then(Value::as_i64).map(|exit| exit as i32),
        },
        "hint" => PartyEvent::Hint { text: text_of(value, "text")?.into() },
        "note" => PartyEvent::Note { text: text_of(value, "text")?.into() },
        "failover" => PartyEvent::Failover {
            text: text_of(value, "text")?.into(),
            will_retry: value.get("will_retry").and_then(Value::as_bool)?,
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

fn todos_of(value: &Value) -> Option<Vec<Todo>> {
    let items = value.get("items")?.as_array()?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::party_event::Numbered;

    /// One of every kind, as the plan's table (6.3) lists them.
    fn every_event() -> Vec<PartyEvent> {
        vec![
            PartyEvent::User { text: "add dark mode".into() },
            PartyEvent::TurnStarted { turn: 1 },
            PartyEvent::Route { text: "task: explain".into() },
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
            PartyEvent::Failover { text: "claude is out".into(), will_retry: true },
            PartyEvent::Todos { items: vec![Todo { text: "one".into(), state: TodoState::Open }, Todo { text: "two".into(), state: TodoState::Doing }, Todo { text: "three".into(), state: TodoState::Done }] },
            PartyEvent::Steered { text: "also this".into() },
            PartyEvent::TurnEnded { turn: 2, status: "answered".into(), text: "Done.".into() },
            PartyEvent::Terminals { count: 2 },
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
            PartyLine::Joined { task: "t1".into(), dir: "/p".into(), mode: "ask".into(), first: 1, last: 41, terminals: 2 },
            PartyLine::Event(Numbered { task: "t1".into(), n: 1, at_ms: 7, event: PartyEvent::Terminals { count: 3 } }),
            PartyLine::Ack { id: "c7".into(), n: 43 },
            PartyLine::Refused { id: "c8".into(), why: "already answered".into() },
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
            PartyCommand::Stop { id: "c8".into() },
        ];
        for command in commands {
            let text = write_command(&command);
            assert_eq!(parse_command(&text), Some(command.clone()), "command did not come back: {text}");
        }
    }

    #[test]
    fn an_unknown_type_or_kind_is_skipped_not_an_error_and_unknown_fields_are_ignored() {
        assert_eq!(parse_line(r#"{"v":1,"type":"later","x":1}"#), None);
        assert_eq!(
            parse_line(r#"{"v":1,"type":"event","task":"t1","n":1,"at_ms":1,"kind":"shimmer","text":"x"}"#),
            None
        );
        // An unknown extra field changes nothing, and a call left out stays None.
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
}
