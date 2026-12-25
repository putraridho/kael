//! Building the backend of a provider: which CLI, with which environment. The only place that
//! knows every concrete backend; the choices themselves are pure functions in
//! [`kael_backend::infrastructure::select`].

use std::path::PathBuf;

use kael_backend::infrastructure::claude::claude_cli::ClaudeBackend;
use kael_backend::infrastructure::codex::codex_cli::CodexBackend;
use kael_backend::infrastructure::deepseek::deepseek_cli::DeepSeekBackend;
use kael_backend::infrastructure::gemini::gemini_cli::{Flavor, GeminiBackend};
use kael_backend::infrastructure::grok::grok_cli::GrokBackend;
use kael_backend::infrastructure::select::{choose_deepseek_flavor, choose_gemini_flavor, deepseek_env, gemini_env, DeepSeekFlavor};
use kael_backend::{Backend, ProviderId};
use kael_shared::infrastructure::env_file as envfile;

/// A fresh backend for one turn. Codex and Gemini keep per-turn parse state inside
/// the instance, so sharing one across turns would mix their output: build a new one
/// every time (construction is cheap).
pub fn backend_for(provider: ProviderId) -> Box<dyn Backend> {
    build_backend(provider, Run::Plain)
}

/// [`backend_for`] for the `kael` session: the Claude Code CLIs (Claude, DeepSeek,
/// OpenCode Go) ask the host about tool approvals and know where they run, and Grok runs over ACP
/// (`grok agent stdio`) so approvals, `Mode::Edit` / `Mode::Auto`, thinking, tool results,
/// MCP, and streaming deltas reach the host. The other CLIs are the same as in [`backend_for`]:
/// Antigravity is already ACP, and Codex's sandbox decides.
pub fn session_backend_for(provider: ProviderId) -> Box<dyn Backend> {
    build_backend(provider, Run::Session)
}

/// [`session_backend_for`] for a session whose screen can show the model's questions
/// (Claude's `AskUserQuestion`): Claude Code keeps the tool on instead of switching it off.
pub fn questioning_backend_for(provider: ProviderId) -> Box<dyn Backend> {
    build_backend(provider, Run::Questioning)
}

/// [`backend_for`] for a delegated worker: Grok runs over ACP so its shell commands and edits
/// reach the worker's approver (headless Grok denies every shell command on its own), and the
/// Claude Code CLIs (Claude, OpenCode Go, DeepSeek on Claude Code) keep stdin open so a message the person
/// types to the worker reaches its running turn, while `--allowedTools` still decides its tool
/// calls. The other CLIs are the same as in [`backend_for`]: Antigravity is already ACP and
/// Codex's app-server already takes a message mid-turn.
pub fn worker_backend_for(provider: ProviderId) -> Box<dyn Backend> {
    build_backend(provider, Run::Worker)
}

/// Grok with the key from the shell or `~/.kael.env`; when the user is also signed in,
/// under a Grok home without the login so the key is the one used (see `key_home`).
fn grok_backend() -> GrokBackend {
    use kael_backend::infrastructure::grok::grok_cli::{auth_env, key_home};
    GrokBackend::grok().with_env(key_home::with_key_home(auth_env(&envfile::lookup), &envfile::lookup))
}

/// The backends of a `kael` run: [`session_backend_for`] when someone can answer an
/// approval question (`can_ask`: a session on a terminal), else [`backend_for`]. A run nobody
/// can answer (`-p`, piped input) must not use the host prompt protocol: every question would
/// be denied, and the model would be told "Kael asks the user" when nobody will. Plain
/// `claude -p` decides with the allowed tools and the permission mode instead.
pub fn run_backends(can_ask: bool) -> fn(ProviderId) -> Box<dyn Backend> {
    if can_ask {
        session_backend_for
    } else {
        backend_for
    }
}

/// How much of the person is on the other end of a run.
#[derive(Clone, Copy)]
enum Run {
    /// Nobody: the CLI decides alone.
    Plain,
    /// Someone answers tool approvals.
    Session,
    /// Someone answers tool approvals and the model's questions.
    Questioning,
    /// A delegated worker: the CLI decides alone, and the person may add a message mid-turn.
    Worker,
}

/// [`run_backends`] for a screen that can also show the model's questions (`can_question`):
/// the full-screen terminal UI. Only where such a screen answers is the tool left on.
pub fn run_backends_with_questions(can_ask: bool, can_question: bool) -> fn(ProviderId) -> Box<dyn Backend> {
    if can_ask && can_question {
        questioning_backend_for
    } else {
        run_backends(can_ask)
    }
}

fn build_backend(provider: ProviderId, run: Run) -> Box<dyn Backend> {
    let claude_code = |backend: ClaudeBackend| -> Box<dyn Backend> {
        Box::new(match run {
            Run::Plain => backend,
            Run::Session => backend.in_session(),
            Run::Questioning => backend.asking_questions(),
            Run::Worker => backend.steering_only(),
        })
    };
    match provider {
        ProviderId::Claude => claude_code(ClaudeBackend::claude()),
        ProviderId::Codex => Box::new(CodexBackend::codex()),
        ProviderId::Grok => Box::new(match run {
            Run::Plain => grok_backend(),
            Run::Session | Run::Questioning | Run::Worker => grok_backend().over_acp(),
        }),
        ProviderId::Gemini => Box::new(match detect_gemini_flavor() {
            Flavor::GeminiCli => GeminiBackend::gemini_cli().with_env(gemini_env(&envfile::lookup)),
            Flavor::Antigravity => GeminiBackend::antigravity().with_env(gemini_env(&envfile::lookup)),
        }),
        ProviderId::DeepSeek => match detect_deepseek_flavor() {
            DeepSeekFlavor::Dsh => Box::new(DeepSeekBackend::dsh().with_env(deepseek_auth_env())),
            DeepSeekFlavor::Claude => {
                let key = envfile::lookup("DEEPSEEK_API_KEY").unwrap_or_default();
                claude_code(ClaudeBackend::with_profile(ProviderId::DeepSeek, deepseek_env(&key)))
            }
        },
        ProviderId::OpenCodeGo => claude_code(
            ClaudeBackend::with_route(provider, super::opencode_go::route::route)
                .keeping_out(super::opencode_go::route::KEPT_OUT)
                .needing_version(crate::domain::availability::opencode_go::version_rule)
                .settling_errors(super::opencode_go::usage::settle),
        ),
        ProviderId::Oathbreaker | ProviderId::NanoGpt | ProviderId::Uncensored => claude_code(ClaudeBackend::with_route(provider, super::uncensored_route::route)),
    }
}

/// The CLI behind `gemini` right now, for display: `gemini` or `agy`.
pub fn gemini_via() -> &'static str {
    match detect_gemini_flavor() {
        Flavor::GeminiCli => "gemini",
        Flavor::Antigravity => "agy",
    }
}

/// The `agy` binary, when it is what runs Gemini here and is really installed.
pub(super) fn agy_bin_in_use() -> Option<String> {
    let bin = GeminiBackend::antigravity().bin;
    (detect_gemini_flavor() == Flavor::Antigravity && crate::infrastructure::probe_host::installed_for_real(&bin)).then_some(bin)
}

fn detect_gemini_flavor() -> Flavor {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let settings = home.as_deref().and_then(|h| std::fs::read_to_string(h.join(".gemini/settings.json")).ok());
    let configured = kael_backend::infrastructure::gemini::gemini_cli::auth::is_configured(settings.as_deref(), |n| envfile::lookup(n).is_some());
    let agy_creds = home.as_deref().is_some_and(|h| {
        std::fs::metadata(h.join(".gemini/antigravity-cli/antigravity-oauth-token")).is_ok_and(|m| m.is_file() && m.len() > 0)
    });
    let installed = crate::infrastructure::probe_host::installed_for_real;
    let agy_installed = installed(&GeminiBackend::antigravity().bin);
    let gemini_installed = installed(&GeminiBackend::gemini_cli().bin);
    let agy_effective = agy_installed && (agy_creds || !(gemini_installed && configured));
    choose_gemini_flavor(agy_effective, gemini_installed, configured)
}

fn detect_deepseek_flavor() -> DeepSeekFlavor {
    let installed = crate::infrastructure::probe_host::installed_for_real;
    choose_deepseek_flavor(installed(&DeepSeekBackend::dsh().bin))
}

/// The `DEEPSEEK_API_KEY` from the environment or `~/.kael.env`, for `dsh`.
fn deepseek_auth_env() -> Vec<(String, String)> {
    kael_backend::infrastructure::deepseek::deepseek_cli::auth_env(&envfile::lookup)
}

/// The CLI behind `deepseek` right now, for display: `dsh` or `claude`.
pub fn deepseek_via() -> &'static str {
    match detect_deepseek_flavor() {
        DeepSeekFlavor::Dsh => "dsh",
        DeepSeekFlavor::Claude => "claude",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ProviderId::Claude;

    #[test]
    fn a_run_nobody_can_answer_never_uses_the_host_prompt_protocol() {
        let req = kael_backend::TurnRequest { dir: "/tmp".into(), model: "m".into(), prompt: "hi".into(), images: vec![], session_id: None, mode: Default::default(), trust_project_settings: false, extra_dirs: vec![] };
        let args = |b: &dyn Backend| -> Vec<String> { b.command(&req).as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect() };
        let plain = run_backends(false)(Claude);
        let a = args(&*plain);
        assert!(!plain.interactive(), "{Claude}");
        assert!(!a.iter().any(|x| x == "--permission-prompt-tool" || x == kael_backend::infrastructure::claude::claude_cli::SESSION_NOTE), "{Claude}: {a:?}");
        assert!(a.iter().any(|x| x == "--permission-mode"), "{Claude}: {a:?}");
        let asking = run_backends(true)(Claude);
        let a = args(&*asking);
        assert!(asking.interactive(), "{Claude}");
        assert!(a.iter().any(|x| x == "--permission-prompt-tool") && a.iter().any(|x| x == kael_backend::infrastructure::claude::claude_cli::SESSION_NOTE), "{Claude}: {a:?}");
    }

    #[test]
    fn ask_user_question_stays_off_unless_the_screen_can_show_it() {
        let req = kael_backend::TurnRequest { dir: "/tmp".into(), model: "m".into(), prompt: "hi".into(), images: vec![], session_id: None, mode: Default::default(), trust_project_settings: false, extra_dirs: vec![] };
        let off = |b: Box<dyn Backend>| -> bool {
            let a: Vec<String> = b.command(&req).as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect();
            a.windows(2).any(|w| w == ["--disallowedTools", "AskUserQuestion"])
        };
        assert!(off(session_backend_for(Claude)), "a session without a question screen");
        assert!(off(run_backends_with_questions(true, false)(Claude)), "classic terminal");
        assert!(!off(run_backends_with_questions(true, true)(Claude)), "the full-screen UI");
        assert!(!run_backends_with_questions(false, true)(Claude).interactive(), "nobody can answer: plain -p");
        assert!(!off(run_backends_with_questions(false, true)(Claude)), "plain -p never gets the host protocol, so no flag either");
    }

    #[tokio::test]
    async fn every_kind_of_go_run_checks_the_claude_version_and_reads_its_failures() {
        for build in [backend_for, session_backend_for, questioning_backend_for, worker_backend_for] {
            let go = build(ProviderId::OpenCodeGo);
            let rule = go.version_rule().expect("a rule");
            assert!(rule("2.1.259 (Claude Code)").is_err() && rule("2.1.260 (Claude Code)").is_ok());
            let refused = kael_backend::TurnError::new(kael_backend::ErrorKind::Denied, "403 OpenCode Go subscription required.");
            assert_eq!(go.settle_error(refused).await.kind, kael_backend::ErrorKind::PlanExcluded);
            assert!(build(Claude).version_rule().is_none());
        }
    }

    #[test]
    fn deepseek_prefers_dsh_and_dsh_is_acp() {
        assert_eq!(choose_deepseek_flavor(true), DeepSeekFlavor::Dsh);
        assert_eq!(choose_deepseek_flavor(false), DeepSeekFlavor::Claude);
        let req = kael_backend::TurnRequest { dir: "/tmp".into(), model: "deepseek-v4-pro".into(), prompt: "hi".into(), images: vec![], session_id: None, mode: Default::default(), trust_project_settings: false, extra_dirs: vec![] };
        let backend = DeepSeekBackend::dsh();
        let args: Vec<String> = backend.command(&req).as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(backend.interactive());
        assert!(backend.supports_mcp(), "a dsh planner must be able to mount the delegate tool");
        assert_eq!(args, ["--profile", "acp"]);
    }

    #[test]
    fn interactive_and_worker_grok_run_over_acp_while_plain_stays_headless() {
        let req = kael_backend::TurnRequest { dir: "/tmp".into(), model: "grok-4.7".into(), prompt: "hi".into(), images: vec![], session_id: None, mode: Default::default(), trust_project_settings: false, extra_dirs: vec![] };
        let args = |b: &dyn Backend| -> Vec<String> { b.command(&req).as_std().get_args().map(|a| a.to_string_lossy().into_owned()).collect() };
        for acp in [
            worker_backend_for(ProviderId::Grok),
            session_backend_for(ProviderId::Grok),
            questioning_backend_for(ProviderId::Grok),
            run_backends(true)(ProviderId::Grok),
            run_backends_with_questions(true, false)(ProviderId::Grok),
            run_backends_with_questions(true, true)(ProviderId::Grok),
        ] {
            assert!(acp.interactive());
            assert!(acp.supports_mcp());
            assert_eq!(args(&*acp), ["agent", "stdio"]);
        }
        for plain in [
            backend_for(ProviderId::Grok),
            run_backends(false)(ProviderId::Grok),
            run_backends_with_questions(false, true)(ProviderId::Grok),
        ] {
            assert!(!plain.interactive());
            assert!(!plain.supports_mcp());
            assert!(args(&*plain).iter().any(|a| a.starts_with("--single=")), "{:?}", args(&*plain));
        }
    }

    #[test]
    fn agy_wins_whenever_installed_and_gemini_cli_needs_both_binary_and_auth() {
        for gemini in [true, false] {
            for configured in [true, false] {
                assert_eq!(choose_gemini_flavor(true, gemini, configured), Flavor::Antigravity, "gemini {gemini}, configured {configured}");
            }
        }
        assert_eq!(choose_gemini_flavor(false, true, true), Flavor::GeminiCli);
        assert_eq!(choose_gemini_flavor(false, true, false), Flavor::Antigravity);
        assert_eq!(choose_gemini_flavor(false, false, true), Flavor::Antigravity);
        assert_eq!(choose_gemini_flavor(false, false, false), Flavor::Antigravity);
    }

    #[test]
    fn deepseek_env_points_at_deepseek_with_the_key_twice() {
        let env = deepseek_env("sk-test");
        assert!(env.contains(&("ANTHROPIC_BASE_URL".to_string(), "https://api.deepseek.com/anthropic".to_string())));
        assert!(env.contains(&("ANTHROPIC_AUTH_TOKEN".to_string(), "sk-test".to_string())));
        assert!(env.contains(&("ANTHROPIC_API_KEY".to_string(), "sk-test".to_string())));
        assert_eq!(env.len(), 3);
    }

    #[test]
    fn gemini_env_picks_up_keys_from_either_source() {
        let lookup = |n: &str| (n == "GEMINI_API_KEY").then(|| "from-file".to_string());
        assert_eq!(gemini_env(&lookup), vec![("GEMINI_API_KEY".to_string(), "from-file".to_string())]);
        assert!(gemini_env(&|_| None).is_empty());
    }
}
