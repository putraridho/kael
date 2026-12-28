//! A turn for another service: what `claude` is told, and what happens when Kael keeps it in.

use std::collections::BTreeMap;

use super::*;
use crate::infrastructure::claude::claude_cli::service::{claude_is_out_of_reach, kept_out, network, point_at, Settings};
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
    let mut named: Vec<String> = env_of(&cmd).into_keys().filter(|name| name != crate::infrastructure::claude::claude_cli::command::NO_BACKGROUND_ENV).collect();
    named.sort();
    assert_eq!(named, ["CLAUDE_CODE_ENTRYPOINT"], "what ran Kael does not run this");
    assert_eq!(env_of(&cmd)["CLAUDE_CODE_ENTRYPOINT"], None);
}

#[test]
fn plan_mode_and_what_is_kept_out_share_the_one_settings_value() {
    let settings = settings_of(&deepseek().command(&TurnRequest { mode: kael_approval::domain::mode::Mode::Plan, ..req(None) }));
    assert_eq!((&settings["useAutoModeDuringPlan"], &settings["env"]["CLAUDE_CODE_ENTRYPOINT"]), (&json!(false), &json!("")));
}

#[test]
fn programs_of_the_turn_can_tell_what_points_them_at_the_service() {
    let mut cmd = Command::new("claude");
    let door = point_at(&mut cmd, &deepseek().env, &Settings::default(), &|_| None).unwrap();
    let env = env_of(&cmd);
    let mark = env["KAEL_SERVICE_TURN"].clone().unwrap();
    let mut words = mark.split(' ');
    assert_eq!(words.next(), Some(door.address.as_str()));
    let named: Vec<&str> = words.collect();
    for name in env.keys().filter(|name| !["KAEL_SERVICE_TURN", "KAEL_CLAUDE_ELSEWHERE", "NO_PROXY", "no_proxy"].contains(&name.as_str())) {
        assert!(named.contains(&name.as_str()), "{name} would stay: {named:?}");
    }
    assert!(!mark.contains(&door.token));
}

#[test]
fn a_proxy_is_not_asked_for_the_relay_and_the_persons_exceptions_stay() {
    let env = env_of(&deepseek().command(&req(None)));
    let lookup_env = |map: &BTreeMap<String, Option<String>>, name: &str| -> Option<String> {
        if cfg!(windows) {
            map.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).and_then(|(_, v)| v.clone())
        } else {
            map.get(name).and_then(Clone::clone)
        }
    };
    for name in ["NO_PROXY", "no_proxy"] {
        let val = lookup_env(&env, name).unwrap();
        assert!(val.split(',').any(|host| host == "127.0.0.1"), "{env:?}");
    }
    let proxy_settings = |own: Vec<Value>, shell: &'static str| {
        let lookup = move |name: &str| (name == "NO_PROXY").then(|| shell.to_string());
        let settings = Settings { own, company: vec![] };
        let mut cmd = Command::new("claude");
        point_at(&mut cmd, &deepseek().env, &settings, &lookup).unwrap();
        let (env, value) = (env_of(&cmd), json_of(&kept_out(None, "http://127.0.0.1:1", &settings, &[], &lookup)));
        let hosts = lookup_env(&env, "NO_PROXY").unwrap();
        assert!(lookup_env(&env, "no_proxy").as_ref() == Some(&hosts) && value["env"]["NO_PROXY"] == hosts && value["env"]["no_proxy"] == hosts, "one value for whatever reads it: {env:?} {value}");
        hosts
    };
    let own = |name: &str, hosts: &str| json!({"env": {name: hosts, "PATH": "/x"}});
    assert_eq!(proxy_settings(vec![], "corp.example"), "corp.example,127.0.0.1");
    assert_eq!(proxy_settings(vec![own("NO_PROXY", "first.example"), own("NO_PROXY", "last.example")], "corp.example"), "last.example,127.0.0.1");
    assert_eq!(proxy_settings(vec![own("no_proxy", "*")], "corp.example"), "*");
    assert_eq!(proxy_settings(vec![json!([])], "a.example 127.0.0.1"), "a.example 127.0.0.1");
}

#[test]
fn the_settings_of_a_turn_are_read_in_their_order() {
    let dir = kael_testkit::temp_folder::Dir::new();
    dir.write("repo/.git/HEAD", "");
    dir.write("repo/.claude/settings.local.json", r#"{"a":"root"}"#);
    dir.write("repo/sub/.claude/settings.json", r#"{"a":"project"}"#);
    dir.write("repo/sub/.claude/settings.local.json", r#"{"a":"local"}"#);
    dir.write("managed.json", r#"{"a":"company"}"#);
    dir.write("managed.d/20.json", r#"{"a":"20"}"#);
    dir.write("managed.d/10.json", r#"{"a":"10"}"#);
    dir.write("managed.d/.hidden.json", r#"{"a":"no"}"#);
    dir.write("managed.d/notes.txt", r#"{"a":"no"}"#);
    let read = |sources| Settings::read(sources, &dir.path().join("repo/sub"), &dir.path().join("managed.json"));
    let names = |files: Vec<Value>| files.iter().map(|file| file["a"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(names(read("project,local").own), ["project", "root", "local"]);
    assert_eq!(names(read("project").company), ["company", "10", "20"]);
    dir.write("repo/sub/.claude/settings.local.json", "not json");
    assert_eq!(names(read("local").own), ["root"]);
}

/// Claude Code goes by a company's settings whatever else it is told.
#[test]
fn settings_that_lead_past_the_relay_keep_the_turn_from_starting() {
    let proxy = |hosts: &str| json!({"env": {"HTTPS_PROXY": "http://proxy.example:1", "no_proxy": hosts}});
    let open = |own: Value, company: Value| {
        let mut cmd = Command::new("claude");
        let door = point_at(&mut cmd, &deepseek().env, &Settings { own: vec![own], company: vec![company] }, &|_| None);
        (door.err().unwrap_or_default(), env_of(&cmd))
    };
    for (own, company, why) in [
        (json!({}), json!({"env": {"ANTHROPIC_BASE_URL": "https://gateway.example"}}), "decide where"),
        (json!({}), json!({"env": {"ANTHROPIC_BASE_URL": "https://api.anthropic.com"}}), "decide where"),
        (json!({}), json!({"env": {"ANTHROPIC_BASE_URL": ""}}), "decide where"),
        (json!({}), json!({"env": {"CLAUDE_CODE_USE_BEDROCK": 1}}), "decide where"),
        (json!({}), proxy("corp.example"), "127.0.0.1 in no_proxy"),
        (json!({"env": {"ANTHROPIC_API_KEY": ""}}), json!({"env": {"ANTHROPIC_AUTH_TOKEN": "t"}}), "both"),
    ] {
        let (said, env) = open(own, company);
        assert!(said.contains(why) && said.contains("did not start"), "{why}: {said}");
        assert_eq!(env["ANTHROPIC_BASE_URL"].as_deref(), Some("http://127.0.0.1:9"), "nowhere, should it start after all");
        assert_eq!(env["ANTHROPIC_API_KEY"].as_deref(), Some("no-key"));
    }
    for (own, company) in [
        (json!({"env": {"ANTHROPIC_BASE_URL": "https://gateway.example", "ANTHROPIC_AUTH_TOKEN": "t"}}), json!({})),
        #[cfg(not(windows))]
        (json!({}), json!({"env": {"HTTPS_PROXY": "http://proxy.example:1", "NO_PROXY": "corp.example"}})),
        (proxy("corp.example"), json!({})),
        (json!({}), proxy("corp.example, 127.0.0.1")),
        (json!({}), json!({"env": {"no_proxy": "corp.example"}})),
    ] {
        assert_eq!(open(own, company).0, "");
    }
}

/// A worker would go to Anthropic, or show the saved Claude login to the gateway.
#[test]
fn what_only_the_shell_holds_for_claude_keeps_a_worker_from_starting() {
    const GATEWAY: (&str, &str) = ("ANTHROPIC_BASE_URL", "https://gateway.example");
    const KEY: (&str, &str) = ("ANTHROPIC_AUTH_TOKEN", "k");
    let told = |own: Value, held: &'static [(&'static str, &'static str)]| {
        let mut cmd = Command::new("claude");
        let shell = move |name: &str| held.iter().find(|(n, _)| *n == name).map(|(_, v)| v.to_string());
        point_at(&mut cmd, &deepseek().env, &Settings { own: vec![own], company: vec![] }, &shell).unwrap();
        env_of(&cmd)["KAEL_CLAUDE_ELSEWHERE"].is_some()
    };
    let gateway = json!({"env": {"ANTHROPIC_BASE_URL": GATEWAY.1}});
    assert!(told(json!({}), &[GATEWAY]));
    assert!(told(gateway.clone(), &[GATEWAY, KEY]) && told(gateway.clone(), &[KEY]) && told(gateway.clone(), &[("ANTHROPIC_CUSTOM_HEADERS", "x: k")]), "the key is only in the shell");
    assert!(!told(json!({}), &[KEY]) && !told(json!({}), &[]), "Claude is at Anthropic");
    assert!(!told(gateway.clone(), &[]), "as in any other Claude turn");
    assert!(!told(json!({"env": {"ANTHROPIC_BASE_URL": GATEWAY.1, "ANTHROPIC_API_KEY": "k"}}), &[GATEWAY, KEY]));
    assert!(!told(json!({"env": {"ANTHROPIC_BASE_URL": GATEWAY.1}, "apiKeyHelper": "run"}), &[KEY]));
    assert!(!told(json!({"env": {"CLAUDE_CODE_USE_BEDROCK": "1"}}), &[KEY]));
    assert!(!told(json!({"env": {"ANTHROPIC_BASE_URL": "https://api.anthropic.com"}}), &[GATEWAY]), "the settings count more");
    let lookup = |set: bool| move |name: &str| (set && name == "KAEL_CLAUDE_ELSEWHERE").then(|| "1".to_string());
    assert!(claude_is_out_of_reach(&lookup(true)).unwrap().contains("Claude Code's settings"));
    assert_eq!(claude_is_out_of_reach(&lookup(false)), None);
}

#[test]
fn the_relay_leaves_this_machine_as_claude_code_would() {
    let of = |own: Value, shell: &'static [(&'static str, &'static str)]| {
        network(&Settings { own: vec![own], company: vec![] }, &|name| shell.iter().find(|(n, _)| *n == name).map(|(_, v)| v.to_string()))
    };
    let both = Settings { own: vec![json!({"env": {"HTTPS_PROXY": "own"}})], company: vec![json!({"env": {"HTTPS_PROXY": "company"}})] };
    assert_eq!(network(&both, &|_| None).proxy.as_deref(), Some("company"));
    let proxy = |own: Value, shell| of(own, shell).proxy.unwrap_or_default();
    assert_eq!(proxy(json!({}), &[("HTTP_PROXY", "http"), ("HTTPS_PROXY", "https"), ("ALL_PROXY", "all")]), "https");
    assert_eq!(proxy(json!({"env": {"HTTPS_PROXY": "settings"}}), &[("HTTPS_PROXY", "shell")]), "settings");
    assert_eq!(proxy(json!({"env": {"HTTPS_PROXY": ""}}), &[("HTTPS_PROXY", "shell"), ("HTTP_PROXY", "http")]), "http", "switched off in the settings");
    assert_eq!(proxy(json!({}), &[("ALL_PROXY", "http://all")]), "http://all");
    assert_eq!(proxy(json!({}), &[("ALL_PROXY", "socks5://all")]), "", "which Claude Code passes over");
    let all = of(json!({"env": {"NODE_EXTRA_CA_CERTS": "/ca.pem"}}), &[("NO_PROXY", "a.example")]);
    assert_eq!((all.not_by_proxy.as_str(), all.extra_certificates.as_deref()), ("a.example", Some(std::path::Path::new("/ca.pem"))));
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
