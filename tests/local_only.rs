//! Local-only mode in every program that could send what the person wrote: each is run with the mode
//! set in each place it can be set, against model CLIs and services that would tell if it reached them.

use std::io::Write as _;
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::process::{Command, Output, Stdio};

const PROMPT: &str = "a sentence that stays here";

struct Person {
    folder: PathBuf,
    online: TcpListener,
    set: Vec<(&'static str, &'static str)>,
}

impl Person {
    fn new(name: &str) -> Self {
        static PEOPLE: AtomicU32 = AtomicU32::new(0);
        let folder = std::env::temp_dir().join(format!("kael-local-only-{name}-{}-{}", std::process::id(), PEOPLE.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&folder);
        for part in ["home", "config/kael/profiles", "state/kael", "project/.kael"] {
            std::fs::create_dir_all(folder.join(part)).unwrap();
        }
        let online = TcpListener::bind("127.0.0.1:0").unwrap();
        online.set_nonblocking(true).unwrap();
        Self { folder, online, set: Vec::new() }
    }

    fn write(self, file: &str, text: &str) -> Self {
        std::fs::write(self.folder.join(file), text).unwrap();
        self
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        for name in std::env::vars_os().filter_map(|(name, _)| name.into_string().ok()) {
            if ["KAEL_", "JEV_", "CODE_", "ORCH_", "CLAUDE_", "ANTHROPIC_"].iter().any(|start| name.starts_with(start)) {
                command.env_remove(name);
            }
        }
        let at = |part: &str| self.folder.join(part);
        command
            .env("HOME", at("home"))
            .env("XDG_CONFIG_HOME", at("config"))
            .env("XDG_STATE_HOME", at("state"))
            .env("CLAUDE_BIN", at("no-such-claude"))
            .env("JEV_API_KEY", "ts_test")
            .env("JEV_TYPESAFE_URL", format!("http://{}/v1/systemone", self.online.local_addr().unwrap()))
            .env("JEV_DELEGATE_DAEMON", "off")
            .envs(self.set.iter().copied())
            .current_dir(at("project"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    fn run(&self, program: &str, args: &[&str], input: &str) -> Output {
        let mut child = self.command(program).args(args).spawn().unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    }

    fn asked_online(&self) -> bool {
        self.online.accept().is_ok()
    }
}

impl Drop for Person {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn said(output: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr))
}

/// The person with local-only mode set in each place it can be, and one who meant to set it.
fn everyone() -> Vec<(&'static str, Person)> {
    let mut in_shell = Person::new("shell");
    in_shell.set.push(("KAEL_LOCAL_ONLY", "1"));
    vec![
        ("the shell", in_shell),
        ("config.env", Person::new("config").write("config/kael/config.env", "KAEL_LOCAL_ONLY=on\n")),
        ("a profile", Person::new("profile").write("config/kael/config.env", "KAEL_PROFILE=work\n").write("config/kael/profiles/work.env", "KAEL_LOCAL_ONLY=1\n")),
        ("privacy.rules", Person::new("rules").write("state/kael/privacy.rules", "local-only on\n")),
        ("the project", Person::new("project").write("project/.kael/privacy.rules", "local-only on\n")),
        ("the key file", Person::new("keys").write("home/.kael.env", "KAEL_LOCAL_ONLY=1\n")),
        ("a profile whose name can't be used", Person::new("name").write("config/kael/config.env", "KAEL_PROFILE=Work\n").write("config/kael/profiles/Work.env", "KAEL_LOCAL_ONLY=1\n")),
        ("a profile with a slip above an off", Person::new("above").write("config/kael/config.env", "KAEL_LOCAL_ONLY=0\nKAEL_PROFILE=work\n").write("config/kael/profiles/work.env", "KAEL_LOCAL_ONLY: on\n")),
        ("a slip in the key file", Person::new("key-slip").write("home/.kael.env", "OTHER=1\nKAEL_LOCAL_ONLY: on\n")),
        ("a mark before the key file", Person::new("key-mark").write("home/.kael.env", "\u{feff}KAEL_LOCAL_ONLY=1\n")),
        ("a profile line with a slip under an off", Person::new("under").write("config/kael/config.env", "KAEL_LOCAL_ONLY=0\nKAEL_PROFILE: work\n").write("config/kael/profiles/work.env", "KAEL_LOCAL_ONLY=1\n")),
        ("privacy.rules in other words", Person::new("rule-slip").write("state/kael/privacy.rules", "export KAEL_LOCAL_ONLY=1\n")),
        ("a slip", Person::new("slip").write("config/kael/config.env", "KAEL_LOCAL_ONLY: on\n")),
    ]
}

#[test]
fn a_one_shot_question_stays_here_and_says_why() {
    for (place, person) in everyone() {
        let output = person.run(env!("CARGO_BIN_EXE_ask"), &["claude", "claude-sonnet-5-6", "."], PROMPT);
        let answer: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert!(output.status.success() && answer["ok"] == false, "{place}: {answer}");
        assert!(answer["error"].as_str().unwrap().starts_with("nothing was sent: local-only mode"), "{place}: {answer}");
    }
}

#[test]
fn the_chat_keeps_every_message_here() {
    for (place, person) in everyone() {
        let text = said(&person.run(env!("CARGO_BIN_EXE_chat"), &[], &format!("{PROMPT}\n{PROMPT}\n")));
        assert_eq!(text.matches("nothing was sent: local-only mode").count(), 2, "{place}: {text}");
        assert!(!text.contains("[route]") && !person.asked_online(), "{place}: {text}");
    }
}

#[test]
fn claude_code_is_not_started_through_the_gateway() {
    for (place, person) in everyone() {
        let output = person.run(env!("CARGO_BIN_EXE_gateway"), &["--may-send"], "");
        assert_eq!(output.status.code(), Some(3), "{place}: {}", said(&output));
        assert!(said(&output).contains("local-only mode"), "{place}");
    }
}

#[test]
fn a_piece_handed_to_the_delegate_tool_stays_here() {
    let call = |id: u32, tool: &str, arguments: &str| format!(r#"{{"jsonrpc":"2.0","id":{id},"method":"tools/call","params":{{"name":"{tool}","arguments":{arguments}}}}}"#);
    for (place, person) in everyone() {
        kael_testkit::git_repo::init_with_commit(&person.folder.join("project"), &[("notes.txt", "one\n")]);
        let input = format!("{}\n", call(1, "delegate", &format!(r#"{{"brief":"{PROMPT}","read_only":true}}"#)));
        let mut child = person.command(env!("CARGO_BIN_EXE_delegate_mcp")).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut lines = std::io::BufRead::lines(std::io::BufReader::new(child.stdout.take().unwrap()));
        stdin.write_all(input.as_bytes()).unwrap();
        lines.next().unwrap().unwrap();
        writeln!(stdin, "{}", call(2, "wait", r#"{"timeout_secs":30}"#)).unwrap();
        let waited = lines.next().unwrap().unwrap();
        drop(stdin);
        child.wait().unwrap();
        assert!(waited.contains("not delegated: local-only mode") && !person.asked_online(), "{place}: {waited}");
    }
}

#[test]
fn the_tools_that_measure_the_router_ask_nobody() {
    for (place, person) in everyone() {
        let person = person
            .write("project/prompts.tsv", PROMPT)
            .write("project/cases.json", &format!(r#"[{{"request":"{PROMPT}","cheap_was_fine":true}}]"#))
            .write("project/log.jsonl", &format!(r#"{{"prompt":"{PROMPT}"}}"#));
        for (program, file) in [(env!("CARGO_BIN_EXE_route"), "prompts.tsv"), (env!("CARGO_BIN_EXE_tune"), "cases.json"), (env!("CARGO_BIN_EXE_orch_tune"), "log.jsonl")] {
            let output = person.run(program, &[file], "");
            assert!(!output.status.success() && said(&output).contains("nothing was sent: local-only mode"), "{place}, {file}: {}", said(&output));
        }
        assert!(!person.asked_online(), "{place}");
    }
}

#[test]
fn one_turn_of_kael_stays_here_and_a_slip_is_named() {
    for (place, person) in everyone() {
        let text = said(&person.run(env!("CARGO_BIN_EXE_code"), &["-p", PROMPT], ""));
        assert!(!person.asked_online(), "{place}: {text}");
        if place.contains("slip") || place.contains("can't be used") {
            assert!(text.contains("local-only mode may be on") && text.contains("KAEL_LOCAL_ONLY=0"), "{place}: {text}");
        }
    }
}

#[test]
fn a_comment_about_the_mode_holds_nothing_back() {
    let comments = "# KAEL_LOCAL_ONLY=1\n#KAEL_LOCAL_ONLY=1\n# turn on local-only mode here\nKAEL_LOCAL_ONLY=   # 1 keeps all here\n";
    let person = Person::new("comments").write("home/.kael.env", comments).write("config/kael/config.env", comments).write("state/kael/privacy.rules", "# local-only on\n");
    let output = person.run(env!("CARGO_BIN_EXE_gateway"), &["--may-send"], "");
    assert!(output.status.success(), "{}", said(&output));
}

#[test]
fn a_project_that_says_off_holds_nothing_back() {
    let person = Person::new("project-off").write("project/.kael/config.env", "KAEL_LOCAL_ONLY=0\n").write("config/kael/config.env", "KAEL_LOCAL_ONLY=\"0\" # at home\n");
    assert!(person.run(env!("CARGO_BIN_EXE_gateway"), &["--may-send"], "").status.success());
}

#[test]
fn a_plain_off_in_the_shell_counts_but_not_for_the_gateway_every_terminal_shares() {
    let mut person = Person::new("off").write("config/kael/config.env", "KAEL_LOCAL_ONLY=on\n");
    person.set.push(("KAEL_LOCAL_ONLY", "0"));
    let answer = said(&person.run(env!("CARGO_BIN_EXE_ask"), &["claude", "claude-sonnet-5-6", "."], PROMPT));
    assert!(!answer.contains("nothing was sent"), "{answer}");
    assert_eq!(person.run(env!("CARGO_BIN_EXE_gateway"), &["--may-send"], "").status.code(), Some(3));
    assert!(Person::new("nobody").run(env!("CARGO_BIN_EXE_gateway"), &["--may-send"], "").status.success());
}
