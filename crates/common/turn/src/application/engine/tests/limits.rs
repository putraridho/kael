//! Limits set in the settings files, or in the chat, while something of it runs: whatever leaves
//! after that goes by them.

use super::persistence::{persisting, StateDir};
use super::*;
use kael_approval::domain::mode::Mode;
use kael_session::infrastructure::session_file;
use crate::application::engine::Setup;

/// A window whose person types a second message while the first one's turn runs.
struct Typing { rx: Option<tokio::sync::mpsc::UnboundedReceiver<String>>, tx: Option<tokio::sync::mpsc::UnboundedSender<String>>, rules: PathBuf, steered: Vec<String> }

impl Ui for Typing {
    fn route(&mut self, _: &str) {}
    fn note(&mut self, _: &str) {}
    fn event(&mut self, e: &Event) {
        match e {
            Event::Tool(_) => {
                std::fs::write(&self.rules, "local-only on\n").unwrap();
                if let Some(tx) = &self.tx { tx.send("the next message, private".into()).unwrap(); }
            }
            Event::Steered(t) => self.steered.push(t.clone()),
            _ => {}
        }
    }
    fn steering(&mut self) -> Option<tokio::sync::mpsc::UnboundedReceiver<String>> { self.rx.take() }
}

#[tokio::test]
async fn a_message_typed_while_a_turn_runs_obeys_local_only_set_before_it() {
    let (repo, state) = (Repo::new("limits-steer", false), StateDir::new("limits-steer"));
    let mut r = persisting(&repo, &state, &[Claude]);
    std::fs::create_dir_all(&state.0).unwrap();
    r.engine = r.engine.with_idle_timeout(Duration::from_millis(800)).with_backend_factory(Box::new(|p| Box::new(ScriptedCli::new(p,
        "echo 'TOOL:Edit a.rs'; while read l; do case \"$l\" in MSG:*) break;; esac; done; echo \"ECHO:${l#MSG:}\"; echo FIN:done").steering())));
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut ui = Typing { rx: Some(rx), tx: Some(tx), rules: state.0.join("privacy.rules"), steered: vec![] };
    r.engine.run_judged("one", Judged::Providers(Some(want(TaskType::Feature))), &mut ui).await;
    assert_eq!(ui.steered, Vec::<String>::new(), "sent online although local-only was on when it was typed");
}

#[tokio::test]
async fn naming_obeys_local_only_set_while_the_turn_ran() {
    let (repo, state) = (Repo::new("limits-name", false), StateDir::new("limits-name"));
    let mut r = persisting(&repo, &state, &[Claude]);
    r.turn("fix the parser", want(TaskType::Feature)).await;
    std::fs::write(state.0.join("privacy.rules"), "local-only on\n").unwrap();
    let before = r.started().len();
    let _ = r.engine.name_session().await;
    assert_eq!(r.started().len(), before, "asked {:?}", r.started().last().map(|s| s.provider));
}

#[tokio::test]
async fn failover_obeys_local_only_set_while_the_turn_ran() {
    let (repo, state) = (Repo::new("limits-fo", false), StateDir::new("limits-fo"));
    let mut r = persisting(&repo, &state, &[Claude, Codex]);
    let a = first_choice(TaskType::Feature, &[Claude, Codex]);
    std::fs::create_dir_all(&state.0).unwrap();
    let s: &'static str = Box::leak(format!("echo 'local-only on' > '{}/privacy.rules'; printf 'FAIL:usage limit reached|1794853451\\n'", state.0.display()).into_boxed_str());
    r.script(a, s);
    r.turn("one", want(TaskType::Feature)).await;
    assert_eq!(r.started().len(), 1);
}

/// `/privacy local-only on` in the chat; then privacy.rules can't be read for one message.
#[test]
fn local_only_turned_on_here_survives_a_file_that_says_so_too_for_a_while() {
    use crate::application::guards::Guards;
    use crate::infrastructure::privacy_audit::FilePrivacyAudit;
    let host = kael_shared::infrastructure::system_host::SystemHost;
    let state = StateDir::new("limits-blip");
    std::fs::create_dir_all(&state.0).unwrap();
    let rules = state.0.join("privacy.rules");
    std::fs::write(&rules, "block a/** from grok\n").unwrap();
    let mut g = Guards::load(&host, Arc::new(FilePrivacyAudit), Some(&state.0), &state.0);
    g.privacy.set_local_only(true).unwrap();
    std::fs::write(&rules, [0xff]).unwrap();
    g.refresh(&host, Some(&state.0), &state.0);
    std::fs::write(&rules, "block a/** from grok\nblock b/** from grok\n").unwrap();
    g.refresh(&host, Some(&state.0), &state.0);
    assert!(g.privacy.local_only(), "the person never turned it off here");
}

fn loads(files: &[(&str, &str)]) -> crate::application::guards::Guards {
    use crate::infrastructure::privacy_audit::FilePrivacyAudit;
    let host = kael_shared::infrastructure::system_host::SystemHost;
    static N: AtomicU64 = AtomicU64::new(0);
    let state = StateDir::new(&format!("limits-files-{}", N.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&state.0).unwrap();
    for (f, t) in files { std::fs::write(state.0.join(f), t).unwrap(); }
    crate::application::guards::Guards::load(&host, Arc::new(FilePrivacyAudit), Some(&state.0), &state.0)
}

#[test]
fn malformed_files_never_silently_loosen() {
    let mut bad = vec![];
    for t in ["local-only on\n", "local-only on\r\n", "\u{feff}local-only on\n", "local-only On\n", "local-only: on\n", "local-only true\n", "Local-only on", "local-only on;", "local-only=on", "local-only", "local_only on", "local only on", "- local-only on", "KAEL_LOCAL_ONLY=1", "export KAEL_LOCAL_ONLY=1", "localonly on", "local\u{2013}only on"] {
        let g = loads(&[("privacy.rules", t)]);
        if !g.privacy.local_only() { bad.push(format!("privacy {t:?} problems={:?}", g.problems)); }
    }
    assert_eq!(loads(&[("privacy.rules", "\u{feff}block a/** from grok\n")]).privacy.rule_count(), 1);
    assert_eq!(loads(&[("failover", "\u{feff}failover-policy 2\nmax-attempts 6\n")]).failover.max_attempts, Some(6));
    for t in ["paid-fallback off", "paid-fallback off\r\n", "\u{feff}paid-fallback off", " paid-fallback off", "paid-fallback Off", "paid-fallback=off", "paid-fallback: off", "paid-fallback off # x", "paid-fallback", "Paid-Fallback off"] {
        let g = loads(&[("failover", t)]);
        if g.failover.paid_fallback { bad.push(format!("failover {t:?} problems={:?}", g.problems)); }
    }
    for t in ["only claude\r\n", "\u{feff}only claude\n"] {
        let g = loads(&[("routing.rules", t)]);
        if g.rules.is_empty() { bad.push(format!("routing {t:?} problems={:?}", g.problems)); }
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

#[cfg(unix)]
#[test]
fn a_link_whose_target_is_gone_lifts_nothing_in_an_open_chat() {
    use crate::application::guards::Guards;
    use crate::infrastructure::privacy_audit::FilePrivacyAudit;
    let host = kael_shared::infrastructure::system_host::SystemHost;
    let state = StateDir::new("limits-link");
    let dots = state.0.join("dotfiles");
    std::fs::create_dir_all(&dots).unwrap();
    std::fs::write(dots.join("p"), "local-only on\n").unwrap();
    std::fs::write(dots.join("f"), "paid-fallback off\n").unwrap();
    std::os::unix::fs::symlink(dots.join("p"), state.0.join("privacy.rules")).unwrap();
    std::os::unix::fs::symlink(dots.join("f"), state.0.join("failover")).unwrap();
    let mut g = Guards::load(&host, Arc::new(FilePrivacyAudit), Some(&state.0), &state.0);
    assert!(g.privacy.local_only() && !g.failover.paid_fallback);
    std::fs::rename(&dots, state.0.join("unmounted")).unwrap();
    g.refresh(&host, Some(&state.0), &state.0);
    assert!(g.privacy.local_only() && !g.failover.paid_fallback, "local-only {} paid {} problems {:?}", g.privacy.local_only(), g.failover.paid_fallback, g.problems);
}

/// `/privacy local-only on` typed in this chat while the turn runs, then the next message.
struct TypingAfterPrivacy { rx: Option<tokio::sync::mpsc::UnboundedReceiver<String>>, tx: tokio::sync::mpsc::UnboundedSender<String>, news: tokio::sync::watch::Sender<crate::application::engine::Settings>, set: crate::application::engine::Settings, steered: Vec<String> }

impl Ui for TypingAfterPrivacy {
    fn route(&mut self, _: &str) {}
    fn note(&mut self, _: &str) {}
    fn event(&mut self, e: &Event) {
        match e {
            Event::Tool(_) => {
                self.news.send_replace(self.set.clone());
                let tx = self.tx.clone();
                tokio::spawn(async move { tokio::time::sleep(Duration::from_millis(200)).await; let _ = tx.send("the next message, private".into()); });
            }
            Event::Steered(t) => self.steered.push(t.clone()),
            _ => {}
        }
    }
    fn steering(&mut self) -> Option<tokio::sync::mpsc::UnboundedReceiver<String>> { self.rx.take() }
}

#[tokio::test]
async fn slash_privacy_local_only_on_holds_for_the_next_message_typed_in_the_same_turn() {
    let mut r = rig(&[Claude]);
    r.engine = r.engine.with_idle_timeout(Duration::from_millis(1500)).with_backend_factory(Box::new(|p| Box::new(ScriptedCli::new(p,
        "echo 'TOOL:Edit a.rs'; while read l; do case \"$l\" in MSG:*) break;; esac; done; echo \"ECHO:${l#MSG:}\"; echo FIN:done").steering())));
    let mut beside = r.engine.beside();
    let (news, heard) = tokio::sync::watch::channel(beside.settings());
    r.engine.follow_settings(Some(heard));
    beside.guards.privacy.set_local_only(true).unwrap();
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut ui = TypingAfterPrivacy { rx: Some(rx), tx, news, set: beside.settings(), steered: vec![] };
    r.engine.run_judged("one", Judged::Providers(Some(want(TaskType::Feature))), &mut ui).await;
    assert_eq!(ui.steered, Vec::<String>::new());
}

#[tokio::test]
async fn quitting_does_not_put_the_workers_back_in_full_auto() {
    let (repo, state) = (Repo::new("limits-quit", false), StateDir::new("limits-quit"));
    let setup = || Setup { bin: None, config_dir: state.0.clone(), gate: Default::default(), call_back: false, grill: Default::default(), asked: Vec::new() };
    let mut terminal = persisting(&repo, &state, &[Claude]);
    terminal.engine = terminal.engine.with_mode(Mode::Auto).with_saved_mode().with_orch_setup(Some(setup()));
    terminal.turn("one", want(TaskType::Feature)).await;
    let key = terminal.engine.session_path().unwrap().to_path_buf();
    let file = kael_orchestration::domain::leave::mode_file(&state.0, &terminal.engine.conversation_key().unwrap());
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "auto").unwrap();
    terminal.engine.claim_workers();

    let mut turnout = persisting(&repo, &state, &[Claude]);
    turnout.engine = turnout.engine.with_saved_mode().with_orch_setup(Some(setup()));
    turnout.engine.resume_from(&key).unwrap();
    turnout.engine.set_mode(Mode::Ask);
    turnout.turn("two", want(TaskType::Feature)).await;
    let told = || std::fs::read_to_string(&file).unwrap();
    assert_eq!(told(), "ask");
    terminal.engine.save_between_turns().unwrap();
    assert_eq!(session_file::left_in(&key), Some(Mode::Ask));
    assert_eq!(told(), "ask", "the chat is on Ask, its workers must not go back to Full auto");
}

fn open_with(state: &StateDir, files: &[(&str, &str)]) -> crate::application::guards::Guards {
    std::fs::create_dir_all(&state.0).unwrap();
    for (f, t) in files { std::fs::write(state.0.join(f), t).unwrap(); }
    crate::application::guards::Guards::load(&kael_shared::infrastructure::system_host::SystemHost, Arc::new(crate::infrastructure::privacy_audit::FilePrivacyAudit), Some(&state.0), &state.0)
}

/// Terminal 1: `/failover paid-fallback on`. Terminal 2: `/failover paid-fallback off`. Next message in 1.
#[test]
fn a_limit_put_back_elsewhere_counts() {
    let host = kael_shared::infrastructure::system_host::SystemHost;
    let state = StateDir::new("limits-aba");
    let mut one = open_with(&state, &[("failover", "failover-policy 2\nmax-attempts all\npaid-fallback off")]);
    one.refresh(&host, Some(&state.0), &state.0);
    one.failover.set("paid-fallback", "on").unwrap();
    crate::application::guard_store::save_failover(&host, &one.failover, &state.0).unwrap();
    let mut two = open_with(&state, &[]);
    two.failover.set("paid-fallback", "off").unwrap();
    crate::application::guard_store::save_failover(&host, &two.failover, &state.0).unwrap();
    one.refresh(&host, Some(&state.0), &state.0);
    assert!(!one.failover.paid_fallback, "the file says off, the chat pays on");
}

