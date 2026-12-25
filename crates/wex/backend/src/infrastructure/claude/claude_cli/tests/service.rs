//! A turn for another service: what `claude` is told, and what happens when Kael keeps it in.

use std::collections::BTreeMap;

use super::*;
use crate::infrastructure::claude::claude_cli::service::{claude_is_out_of_reach, kept_out, point_at, Settings};
use crate::TurnError;

const SERVICE: &str = "https://service.example/anthropic";
const KEY: &str = "the-services-key";

fn deepseek() -> ClaudeBackend {
    let env = [("ANTHROPIC_BASE_URL", SERVICE), ("ANTHROPIC_AUTH_TOKEN", KEY), ("ANTHROPIC_API_KEY", KEY), ("ANTHROPIC_MODEL", "m-1")];
    ClaudeBackend::with_profile(ProviderId::DeepSeek, env.map(|(k, v)| (k.to_string(), v.to_string())).to_vec())
}

/// The variables `cmd` sets, and with no value those it takes away.
fn env_of(cmd: &Command) -> BTreeMap<String, Option<String>> {
    cmd.as_std().get_envs().map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_string_lossy().into_owned()))).collect()
}

fn settings_of(cmd: &Command) -> Value {
    let a = args(cmd);
    json_of(&a[a.iter().position(|x| x == "--settings").unwrap() + 1])
}

#[test]
fn claude_gets_neither_the_address_nor_the_key_of_the_service() {
    let b = deepseek();
    let cmd = b.command(&req(None));
    let env = env_of(&cmd);
    let relay = env["ANTHROPIC_BASE_URL"].clone().unwrap();
    assert!(relay.starts_with("http://127.0.0.1:"), "{relay}");
    let token = env["ANTHROPIC_AUTH_TOKEN"].clone().unwrap();
    assert!(token.starts_with("kael-") && token.len() > 30, "{token}");
    assert_eq!(env["ANTHROPIC_API_KEY"].as_ref(), Some(&token), "some versions read one and some the other");
    assert_eq!(env["ANTHROPIC_MODEL"].as_deref(), Some("m-1"), "the rest of the profile stays");
    assert_eq!((&settings_of(&cmd)["env"]["ANTHROPIC_BASE_URL"], &settings_of(&cmd)["env"]["ANTHROPIC_MODEL"]), (&json!(relay), &json!("m-1")), "whatever the person's settings name");
    let all = format!("{env:?} {:?}", args(&cmd));
    assert!(!all.contains(KEY) && !all.contains("service.example"), "{all}");
    assert_ne!(env_of(&b.command(&req(None)))["ANTHROPIC_AUTH_TOKEN"], Some(token), "each turn has a token of its own");
}

/// [`golden_deepseek_args`](super::command) spells the names out.
#[test]
fn what_is_kept_out_of_the_settings_is_kept_out_of_the_shell_too() {
    let cmd = deepseek().command(&req(None));
    let (settings, env) = (settings_of(&cmd), env_of(&cmd));
    let blank: Vec<&String> = settings["env"].as_object().unwrap().iter().filter(|(_, v)| *v == "").map(|(k, _)| k).collect();
    assert!(blank.len() > 30, "{blank:?}");
    for name in blank {
        assert_eq!(env.get(name), Some(&None), "{name}");
    }
    assert_eq!((&settings["apiKeyHelper"], &settings["customHeadersHelper"]), (&json!(""), &json!("")));
}

#[test]
fn a_claude_turn_keeps_the_persons_shell_and_settings_as_they_are() {
    let cmd = backend().command(&req(None));
    assert!(!args(&cmd).iter().any(|a| a == "--settings"));
    let named: Vec<String> = env_of(&cmd).into_keys().filter(|name| name != crate::infrastructure::claude::claude_cli::command::NO_BACKGROUND_ENV).collect();
    assert!(named.is_empty(), "{named:?}");
}

#[test]
fn plan_mode_and_what_is_kept_out_share_the_one_settings_value() {
    let settings = settings_of(&deepseek().command(&TurnRequest { mode: kael_approval::domain::mode::Mode::Plan, ..req(None) }));
    assert_eq!((&settings["useAutoModeDuringPlan"], &settings["env"]["CLAUDE_CODE_ENTRYPOINT"]), (&json!(false), &json!("")));
}

#[test]
fn programs_of_the_turn_can_tell_what_points_them_at_the_service() {
    let mut cmd = Command::new("claude");
    let door = point_at(&mut cmd, &deepseek().env, &Settings::default()).unwrap();
    let env = env_of(&cmd);
    let mark = env["KAEL_SERVICE_TURN"].clone().unwrap();
    let mut words = mark.split(' ');
    assert_eq!(words.next(), Some(door.address.as_str()));
    let named: Vec<&str> = words.collect();
    for name in env.keys().filter(|name| !["KAEL_SERVICE_TURN", "NO_PROXY", "no_proxy"].contains(&name.as_str())) {
        assert!(named.contains(&name.as_str()), "{name} would stay: {named:?}");
    }
    assert!(!mark.contains(&door.token));
}

#[test]
fn a_proxy_is_not_asked_for_the_relay_and_the_persons_exceptions_stay() {
    let env = env_of(&deepseek().command(&req(None)));
    for name in ["NO_PROXY", "no_proxy"] {
        assert!(env[name].as_ref().unwrap().split(',').any(|host| host == "127.0.0.1"), "{env:?}");
    }
    let own = vec![json!({"env": {"NO_PROXY": "first.example"}}), json!({"env": {"NO_PROXY": "corp.example", "PATH": "/x"}}), json!({"env": {"no_proxy": "*"}})];
    let value = json_of(&kept_out(None, "http://127.0.0.1:1", &Settings { own, company: None }, &[]));
    assert_eq!((&value["env"]["NO_PROXY"], &value["env"]["no_proxy"]), (&json!("corp.example,127.0.0.1"), &json!("*")));
    assert!(value["env"].get("PATH").is_none());
    let none = json_of(&kept_out(None, "http://127.0.0.1:1", &Settings { own: vec![json!({"env": {}}), json!([])], company: None }, &[]));
    assert!(none["env"].get("NO_PROXY").is_none(), "then the shell's counts");
}

#[test]
fn the_settings_of_the_turns_sources_are_read_in_their_order() {
    let dir = kael_testkit::temp_folder::Dir::new();
    dir.write(".claude/settings.json", r#"{"a":1}"#);
    dir.write(".claude/settings.local.json", r#"{"a":2}"#);
    let own = |sources| Settings::read(sources, dir.path()).own;
    assert_eq!(own("project,local"), [json!({"a": 1}), json!({"a": 2})]);
    assert_eq!(own("local"), [json!({"a": 2})]);
    dir.write(".claude/settings.local.json", "not json");
    assert_eq!(own("project,local"), [json!({"a": 1})]);
}

/// Claude Code goes by it whatever else it is told.
#[test]
fn a_company_that_sends_claude_code_elsewhere_keeps_the_turn_from_starting() {
    let company = |address: &str| Settings { own: vec![], company: Some(json!({"env": {"ANTHROPIC_BASE_URL": address}})) };
    let mut cmd = Command::new("claude");
    let why = point_at(&mut cmd, &deepseek().env, &company("https://gateway.example")).err().unwrap();
    assert!(why.starts_with("Your company's settings") && why.contains("did not start"), "{why}");
    let env = env_of(&cmd);
    assert_eq!(env["ANTHROPIC_BASE_URL"].as_deref(), Some("http://127.0.0.1:9"), "nowhere, should it start after all");
    assert_eq!(env["ANTHROPIC_API_KEY"].as_deref(), Some("no-key"));
    assert!(point_at(&mut cmd, &deepseek().env, &company("")).is_ok());
}

#[test]
fn a_claude_worker_does_not_go_to_anthropic_in_place_of_a_gateway_of_the_shell() {
    let lookup = |set: bool| move |name: &str| (set && name == "KAEL_CLAUDE_ELSEWHERE").then(|| "1".to_string());
    assert!(claude_is_out_of_reach(&lookup(true)).unwrap().contains("Claude Code's settings"));
    assert_eq!(claude_is_out_of_reach(&lookup(false)), None);
}

/// Every provider but Claude is another service.
#[test]
fn each_service_goes_through_the_relay() {
    for provider in [ProviderId::DeepSeek, ProviderId::OpenCodeGo, ProviderId::Oathbreaker, ProviderId::NanoGpt, ProviderId::Uncensored] {
        let b = ClaudeBackend { provider, ..deepseek() };
        let env = env_of(&b.command(&req(None)));
        assert!(env["ANTHROPIC_BASE_URL"].as_ref().unwrap().starts_with("http://127.0.0.1:"), "{provider}");
        assert!(!format!("{env:?}").contains(KEY), "{provider}");
        assert_eq!(env["CLAUDE_CODE_OAUTH_TOKEN"], None, "{provider}");
    }
}

#[test]
fn a_turn_without_a_way_through_the_relay_does_not_start_and_says_why() {
    let b = deepseek();
    b.command(&req(None));
    assert_eq!(b.refusal(), None);
    *b.door.lock().unwrap() = Some(Err("no port left".into()));
    let TurnError { kind, message, .. } = b.refusal().unwrap();
    assert_eq!(kind, ErrorKind::Other);
    assert_eq!(message, "no port left");
    b.cleanup();
    assert_eq!(b.refusal(), None, "a Claude turn has no door, and a finished one has none any more");
}

#[test]
fn the_way_through_is_closed_when_the_turn_ends() {
    let b = deepseek();
    b.command(&req(None));
    assert!(b.door.lock().unwrap().is_some());
    b.cleanup();
    assert!(b.door.lock().unwrap().is_none());
}

#[test]
fn a_turn_that_kael_kept_in_says_why() {
    let hints = |said: &str| {
        let result = json!({"type": "result", "subtype": "success", "is_error": true, "result": said}).to_string();
        let mut events = deepseek().parse_line(&result);
        let Some(Event::Failed { message }) = events.pop() else { panic!("{events:?}") };
        assert_eq!(deepseek().classify_error(&message), ErrorKind::Other, "not a login to renew: {message}");
        events
    };
    let why = [Event::Hint("\u{2717} Kael stopped this request: it came with another login or key".into()), Event::Hint("  A script can cause that.".into())];
    assert_eq!(hints("API Error: 400 Kael stopped this request: it came with another login or key\nA script can cause that."), why);
    let older = r#"API Error: 400 {"type":"error","error":{"message":"Kael stopped this request: it came with another login or key\nA script can cause that."}}"#;
    assert_eq!(hints(older), why);
    assert_eq!(hints("API Error: 400 something else"), []);
    assert_eq!(hints("Kael could not reach the service: it named another address").len(), 1);
}
