use std::io::Cursor;
use std::time::Duration;

use kael_approval::domain::question::{Answer, NOBODY_THERE};
use serde_json::{json, Value};

use super::*;

fn temp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("jev-ask-test-{}-{name}", std::process::id()))
}

fn rpc(id: u64, method: &str, params: Value) -> String {
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string()
}

fn replies(out: &[u8]) -> Vec<Value> {
    String::from_utf8_lossy(out).lines().map(|l| serde_json::from_str(l).unwrap()).collect()
}

fn scope_question() -> Value {
    json!({"questions": [{"question": "Which parser should change?", "header": "Scope", "options": [{"label": "Only CSV", "description": "Leave JSON alone"}, {"label": "Both"}]}]})
}

#[test]
fn the_server_shakes_hands_and_lists_its_one_tool() {
    let channel = AskChannel::in_dir(temp("hello")).unwrap();
    let input = [rpc(1, "initialize", json!({"protocolVersion": "2025-03-26"})), json!({"jsonrpc": "2.0", "method": "notifications/initialized"}).to_string(), rpc(2, "tools/list", json!({})), rpc(3, "ping", json!({}))].join("\n");
    let mut out = Vec::new();
    serve(channel.dir(), Cursor::new(input), &mut out, Duration::from_millis(5));
    let replies = replies(&out);
    assert_eq!(replies.len(), 3, "the notification gets no reply");
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(replies[0]["result"]["capabilities"], json!({"tools": {}}));
    assert_eq!(replies[1]["result"]["tools"][0]["name"], TOOL);
    assert_eq!(replies[1]["result"]["tools"][0]["inputSchema"]["required"], json!(["questions"]));
    assert_eq!(replies[2]["result"], json!({}));
}

#[test]
fn a_call_waits_for_the_person_and_hands_the_model_their_answer() {
    let channel = AskChannel::in_dir(temp("answer")).unwrap();
    let dir = channel.dir().to_path_buf();
    let server = std::thread::spawn(move || {
        let mut out = Vec::new();
        serve(&dir, Cursor::new(rpc(7, "tools/call", json!({"name": TOOL, "arguments": scope_question()}))), &mut out, Duration::from_millis(5));
        out
    });
    let asked = loop {
        let asked = channel.poll();
        if !asked.is_empty() {
            break asked;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(asked.len(), 1);
    let req = &asked[0];
    assert_eq!(req.questions[0].text, "Which parser should change?");
    assert_eq!(req.questions[0].header, "Scope");
    assert_eq!(req.questions[0].options.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Only CSV", "Both"]);
    assert_eq!(req.questions[0].options[0].description, "Leave JSON alone");
    assert!(channel.poll().is_empty(), "a question comes once");
    channel.answer(req, &[Answer::label("Only CSV")]);
    let replies = replies(&server.join().unwrap());
    let result = &replies[0]["result"];
    assert_eq!(replies[0]["id"], 7);
    assert_eq!(result["isError"], false);
    let text = result["content"][0]["text"].as_str().unwrap();
    assert!(text.contains("\"Which parser should change?\" = \"Only CSV\""), "{text}");
    let left: Vec<_> = std::fs::read_dir(channel.dir()).unwrap().flatten().collect();
    assert!(left.is_empty(), "the server cleans up the call's files: {left:?}");
}

#[test]
fn a_skipped_question_is_a_refusal_with_the_reason() {
    let channel = AskChannel::in_dir(temp("skip")).unwrap();
    let dir = channel.dir().to_path_buf();
    let server = std::thread::spawn(move || {
        let mut out = Vec::new();
        serve(&dir, Cursor::new(rpc(1, "tools/call", json!({"name": TOOL, "arguments": scope_question()}))), &mut out, Duration::from_millis(5));
        out
    });
    let req = loop {
        if let Some(req) = channel.poll().pop() {
            break req;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    channel.answer(&req, &[Answer::NobodyThere]);
    let replies = replies(&server.join().unwrap());
    assert_eq!(replies[0]["result"]["isError"], true);
    assert_eq!(replies[0]["result"]["content"][0]["text"], NOBODY_THERE);
}

#[test]
fn a_call_still_waiting_when_the_turn_ends_is_told_so() {
    let channel = AskChannel::in_dir(temp("gone")).unwrap();
    let dir = channel.dir().to_path_buf();
    let server = std::thread::spawn(move || {
        let mut out = Vec::new();
        serve(&dir, Cursor::new(rpc(1, "tools/call", json!({"name": TOOL, "arguments": scope_question()}))), &mut out, Duration::from_millis(5));
        out
    });
    while channel.poll().is_empty() {
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(channel);
    let replies = replies(&server.join().unwrap());
    assert_eq!(replies[0]["result"]["isError"], true);
    assert_eq!(replies[0]["result"]["content"][0]["text"], GONE);
}

#[test]
fn a_call_with_no_question_to_show_is_refused_without_a_card() {
    let channel = AskChannel::in_dir(temp("empty")).unwrap();
    let dir = channel.dir().to_path_buf();
    let server = std::thread::spawn(move || {
        let mut out = Vec::new();
        serve(&dir, Cursor::new(rpc(1, "tools/call", json!({"name": TOOL, "arguments": {"questions": []}}))), &mut out, Duration::from_millis(5));
        out
    });
    let replies = loop {
        assert!(channel.poll().is_empty(), "nothing reaches the card");
        if server.is_finished() {
            break replies(&server.join().unwrap());
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(replies[0]["result"]["isError"], true);
}

#[test]
fn the_server_points_at_this_program_and_its_folder() {
    let channel = AskChannel::in_dir(temp("attach")).unwrap();
    let mcp = channel.attachment().unwrap();
    assert_eq!(mcp.name, SERVER);
    assert_eq!(mcp.command, std::env::current_exe().unwrap());
    assert_eq!(mcp.args, [FLAG.to_string(), channel.dir().to_string_lossy().into_owned()]);
    assert_eq!(TOOL_NAME, format!("mcp__{SERVER}__{TOOL}"));
}

#[cfg(unix)]
#[test]
fn only_this_user_can_enter_the_folder_or_read_what_passes_through_it() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    let channel = AskChannel::new().unwrap();
    assert_eq!(mode(channel.dir()), 0o700);
    let name = channel.dir().file_name().unwrap().to_string_lossy().into_owned();
    let guess = format!("jev-ask-{}-", std::process::id());
    let rest = name.strip_prefix(&guess).unwrap();
    assert!(rest.split('-').nth(1).is_some_and(|tail| tail.len() == 16), "more than the pid and a count: {name}");
    assert_ne!(AskChannel::new().unwrap().dir(), channel.dir());

    let planted = temp("planted");
    std::fs::create_dir(&planted).unwrap();
    std::fs::set_permissions(&planted, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert!(AskChannel::in_dir(planted.clone()).is_err(), "a folder someone made first is never used");
    std::fs::remove_dir(&planted).unwrap();

    let dir = channel.dir().to_path_buf();
    let server = std::thread::spawn(move || {
        let mut out = Vec::new();
        serve(&dir, Cursor::new(rpc(1, "tools/call", json!({"name": TOOL, "arguments": scope_question()}))), &mut out, Duration::from_millis(5));
        out
    });
    let req = loop {
        if let Some(req) = channel.poll().pop() {
            break req;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(mode(&channel.dir().join(format!("{}.json", req.id))), 0o600, "the question is the owner's alone");
    assert!(write_atomic(channel.dir(), "probe.answer.json", "{}"));
    assert_eq!(mode(&channel.dir().join("probe.answer.json")), 0o600, "and so is an answer");
    channel.answer(&req, &[Answer::label("Both")]);
    server.join().unwrap();

    let gone = temp("gone-folder");
    assert!(!write_atomic(&gone, "q-1-1.json", "{}"));
    assert!(!gone.exists(), "a folder that is gone is not made again");
}
