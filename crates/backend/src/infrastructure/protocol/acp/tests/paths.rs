//! Antigravity's file tools refuse relative paths, so its prompt names the folder to start them with.

use super::*;

/// The text of the `session/prompt` an agent is sent for `req`, and the folder its session was opened in.
fn prompted(agent: Agent, req: &TurnRequest) -> (String, String) {
    let mut acp = Acp::for_agent(agent);
    acp.start(req);
    let modes = json!([{"id":"default"},{"id":"accept-edits"},{"id":"plan"}]);
    let (mut cwd, mut text) = (None, None);
    let mut answers = vec![json!({"id":1,"result":{"protocolVersion":1}})];
    while let Some(answer) = answers.pop() {
        assert!(acp.parse(&answer).is_empty(), "{agent:?}");
        for line in acp.drain() {
            let sent: Value = serde_json::from_str(&line).unwrap();
            let params = &sent["params"];
            match sent["method"].as_str() {
                Some("session/prompt") => text = params["prompt"][0]["text"].as_str().map(String::from),
                method => {
                    if matches!(method, Some("session/new" | "session/load")) {
                        cwd = params["cwd"].as_str().map(String::from);
                    }
                    answers.push(json!({"id":sent["id"],"result":{"sessionId":"s","modes":{"availableModes":modes}}}));
                }
            }
        }
    }
    (text.unwrap(), cwd.unwrap())
}

fn in_folder(dir: &str, mode: Mode, session: Option<&str>) -> TurnRequest {
    TurnRequest { dir: dir.into(), ..request(mode, session) }
}

#[test]
fn antigravity_is_told_the_folder_its_session_runs_in_on_every_turn() {
    for dir in ["/home/u/app", "/home/u/.local/state/kael/worktrees/w1", "/home/u/my app"] {
        for mode in Mode::ALL {
            for session in [None, Some("s")] {
                let (text, cwd) = prompted(Agent::Antigravity, &in_folder(dir, mode, session));
                assert_eq!(cwd, dir);
                assert!(text.starts_with("explain\n\n(kael: "), "the person's words come first: {text}");
                assert!(text.contains("refuse relative paths") && text.contains(&format!("You work in `{dir}`")), "{text}");
                assert!(text.contains(&format!("`{dir}/src/main.rs`")), "{text}");
            }
        }
    }
}

#[test]
fn the_note_comes_with_extra_folders_too_and_names_the_sessions_own() {
    let mut acp = Acp::for_agent(Agent::Antigravity);
    let req = TurnRequest { extra_dirs: vec!["/src/jev-sync".into()], ..in_folder("/state/worktrees/w1", Mode::Auto, None) };
    acp.start(&req);
    let text = acp.prompt_blocks(&req)[0]["text"].as_str().unwrap().to_string();
    assert!(text.contains("`/state/worktrees/w1/src/main.rs`") && !text.contains("jev-sync"), "{text}");
}

#[test]
fn shell_commands_are_told_to_stay_relative_since_a_worker_may_not_name_a_full_path_in_one() {
    use kael_approval::domain::worker_command::worker_may_run;
    assert!(worker_may_run("grep -rn foo src") && !worker_may_run("grep -rn foo /state/worktrees/w1/src"));
    assert!(absolute_paths_note("/state/worktrees/w1".as_ref()).ends_with("keep relative paths there."));
}

#[test]
fn grok_and_deepseek_are_sent_the_prompt_alone() {
    for agent in [Agent::Grok, Agent::DeepSeek] {
        let (text, _) = prompted(agent, &in_folder("/home/u/app", Mode::Edit, None));
        assert_eq!(text, "explain", "{agent:?}");
    }
}

#[test]
fn the_note_stays_short_since_every_turn_carries_it() {
    let note = absolute_paths_note("/p".as_ref());
    assert!(note.len() < 280 && !note.contains('\n'), "{} {note}", note.len());
}
