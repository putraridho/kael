//! What the command line of a turn takes from this process's environment and the person's settings,
//! in a process of its own: it changes both.

use kael_approval::domain::mode::Mode;
use kael_backend::infrastructure::claude::claude_cli::ClaudeBackend;
use kael_backend::{Backend, ProviderId, TurnRequest};

fn variable(backend: &dyn Backend, name: &str, dir: &std::path::Path) -> Option<String> {
    let turn = TurnRequest { dir: dir.into(), model: "m".into(), prompt: "hi".into(), images: vec![], session_id: None, mode: Mode::Edit, trust_project_settings: false, extra_dirs: vec![] };
    let cmd = backend.command(&turn);
    let value = cmd.as_std().get_envs().find(|(set, _)| set.to_string_lossy().eq_ignore_ascii_case(name)).and_then(|(_, value)| value);
    value.map(|value| value.to_string_lossy().into_owned())
}

#[test]
fn a_turn_goes_by_the_shell_and_the_settings() {
    let home = kael_testkit::temp_folder::Dir::new();
    home.write(".claude/settings.json", r#"{"env":{"NO_PROXY":"settings.example"}}"#);
    std::env::set_var("HOME", home.path());
    std::env::remove_var("CLAUDE_CONFIG_DIR");
    std::env::set_var("no_proxy", "");
    std::env::set_var("ANTHROPIC_BASE_URL", "https://gateway.example");
    let service = ClaudeBackend::with_profile(ProviderId::DeepSeek, vec![("ANTHROPIC_BASE_URL".into(), "https://service.example".into())]);
    assert_eq!(variable(&service, "NO_PROXY", home.path()).as_deref(), Some("settings.example,127.0.0.1"));
    assert_eq!(variable(&service, "KAEL_CLAUDE_ELSEWHERE", home.path()).as_deref(), Some("1"));
    assert_eq!(service.refusal(), None);

    let worker = ClaudeBackend::claude();
    variable(&worker, "PATH", home.path());
    assert_eq!(worker.refusal(), None);
    std::env::set_var("KAEL_CLAUDE_ELSEWHERE", "1");
    variable(&worker, "PATH", home.path());
    assert!(worker.refusal().unwrap().message.contains("gateway or cloud"));
}
