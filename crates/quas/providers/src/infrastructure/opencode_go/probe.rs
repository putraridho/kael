//! Whether Go turns can run here. A key alone does not say: OpenCode's pay-as-you-go keys look the
//! same, so OpenCode is asked. Without a key nothing is asked of anyone.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{key_mark, models, usage};
use crate::domain::availability::opencode_go::{decide_opencode_go, Claude, KeyPlan};
use crate::domain::availability::{Availability, State};
use crate::domain::opencode_go::Usage;
use crate::infrastructure::probe_host::{installed_for_real, run_capture};

/// What OpenCode last said of the key, in the state folder.
const FILE_NAME: &str = "opencode-go-key.json";

/// The answer about the key with this [`key_mark`].
#[derive(Serialize, Deserialize)]
struct LastSaid {
    key: String,
    plan: PlanWire,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum PlanWire {
    Go,
    None,
    Refused,
}

/// `bin` is the `claude` that turns run, `address` the plan's, `state` Kael's state folder.
pub async fn probe(bin: &str, key: Option<String>, address: &str, state: Option<&Path>) -> Availability {
    let Some(key) = key else { return decide_opencode_go(false, &Claude::Missing, None, false) };
    if !installed_for_real(bin) {
        return decide_opencode_go(true, &Claude::Missing, None, false);
    }
    let (version, models, usage) = tokio::join!(run_capture(bin, &["--version"]), models::still_offered(address, state), usage::fetch_from(address, &key));
    let said = plan_in(&usage);
    let plan = or_last_said(said, &key_mark(&key), state);
    let found = decide_opencode_go(true, &Claude::Printed(version.map(|v| v.text).unwrap_or_default()), plan, said.is_some());
    Availability { models: models.filter(|_| found.state == State::Ready), ..found }
}

fn plan_in(usage: &Usage) -> Option<KeyPlan> {
    match usage {
        Usage::Meters(meters) if meters.iter().any(|m| m.used_up) => Some(KeyPlan::AtLimit),
        Usage::Meters(_) => Some(KeyPlan::Go),
        Usage::NoPlan => Some(KeyPlan::NoGo),
        Usage::BadKey => Some(KeyPlan::Refused),
        Usage::Unknown => None,
    }
}

/// `plan`, remembered for the key with this `mark`, or else what OpenCode last said of that key.
fn or_last_said(plan: Option<KeyPlan>, mark: &str, state: Option<&Path>) -> Option<KeyPlan> {
    let Some(file) = state.map(|dir| dir.join(FILE_NAME)) else { return plan };
    let Some(plan) = plan else {
        let last: LastSaid = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
        return (last.key == mark).then_some(match last.plan {
            PlanWire::Go => KeyPlan::Go,
            PlanWire::None => KeyPlan::NoGo,
            PlanWire::Refused => KeyPlan::Refused,
        });
    };
    let wire = match plan {
        KeyPlan::Go | KeyPlan::AtLimit => PlanWire::Go,
        KeyPlan::NoGo => PlanWire::None,
        KeyPlan::Refused => PlanWire::Refused,
    };
    if let Ok(text) = serde_json::to_string(&LastSaid { key: mark.to_string(), plan: wire }) {
        let _ = kael_shared::infrastructure::private_file::write_atomic(&file, &text);
    }
    Some(plan)
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::answering;
    use super::*;
    use std::path::PathBuf;

    const PLAN: &str = r#"{"usage":{"rolling":{"status":"ok","percent":3,"resetsAt":null}}}"#;
    const NO_PLAN: &str = r#"{"error":{"message":"OpenCode Go subscription required."}}"#;
    const LIST: &str = r#"{"data":[{"id":"glm-5.4","go":{"training":false,"zdr":true}},{"id":"hy4","go":{"training":true,"zdr":true}}]}"#;

    /// A folder with a `claude` that runs `script`.
    fn folder(name: &str, script: &str) -> (PathBuf, String) {
        use std::os::unix::fs::PermissionsExt;
        let dir = kael_testkit::scratch_dir::scratch_dir("go-probe", name);
        let bin = dir.join("claude");
        std::fs::write(&bin, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        (dir, bin.to_string_lossy().into_owned())
    }

    fn with_key(key: &str) -> Option<String> {
        Some(key.to_string())
    }

    #[tokio::test]
    async fn without_a_key_nothing_is_asked_of_anyone() {
        let (dir, bin) = folder("no-key", ": > \"$(dirname \"$0\")/ran\"");
        let (address, got) = answering(&[]).await;
        let found = probe(&bin, None, &address, Some(&dir)).await;
        assert_eq!(found.state, State::NoKey);
        assert_eq!(*got.lock().unwrap(), Vec::<String>::new());
        assert!(!dir.join("ran").exists(), "nor is `claude` run");
    }

    #[tokio::test]
    async fn a_key_with_the_plan_is_ready_with_the_models_still_listed() {
        let (dir, bin) = folder("plan", "echo '2.1.358 (Claude Code)'");
        let (address, got) = answering(&[("/v1/usage", "200 OK", PLAN), ("/v1/models", "200 OK", LIST)]).await;
        let found = probe(&bin, with_key("oc_sk_x"), &address, Some(&dir)).await;
        assert_eq!((found.state, found.plan.as_deref(), found.models), (State::Ready, Some("go"), Some(vec!["glm-5.4".to_string()])));
        assert_eq!(got.lock().unwrap().len(), 2);
        let used_up = PLAN.replace("ok", "rate-limited");
        let (address, _) = answering(&[("/v1/usage", "200 OK", &used_up)]).await;
        let found = probe(&bin, with_key("oc_sk_x"), &address, Some(&dir)).await;
        assert_eq!((found.state, found.plan.as_deref()), (State::Ready, Some("go, at a limit")));
    }

    #[tokio::test]
    async fn an_old_claude_is_not_ready_whatever_the_key_has() {
        let (dir, bin) = folder("old", "echo '2.1.200 (Claude Code)'");
        let (address, _) = answering(&[("/v1/usage", "200 OK", PLAN), ("/v1/models", "200 OK", LIST)]).await;
        assert_eq!(probe(&bin, with_key("oc_sk_x"), &address, Some(&dir)).await.state, State::NotInstalled);
    }

    #[tokio::test]
    async fn a_claude_that_fails_is_not_called_old() {
        let (dir, bin) = folder("broken", "echo 'no space left on device' >&2; exit 1");
        let (address, _) = answering(&[("/v1/usage", "200 OK", PLAN)]).await;
        let found = probe(&bin, with_key("oc_sk_x"), &address, Some(&dir)).await;
        assert_eq!(found.state, State::Unknown);
        assert!(found.detail.contains("no space left on device") && !found.detail.contains("claude update"), "{}", found.detail);
    }

    #[tokio::test]
    async fn what_opencode_said_of_a_key_stands_while_it_cannot_be_asked() {
        let (dir, bin) = folder("last-said", "echo '2.1.358 (Claude Code)'");
        let away = "http://127.0.0.1:9";
        assert_eq!(probe(&bin, with_key("oc_sk_x"), away, Some(&dir)).await.state, State::Ready, "never asked: a turn finds out");
        for (status, body, want) in [("403 Forbidden", NO_PLAN, State::NoPlan), ("401 Unauthorized", "{}", State::NotLoggedIn), ("200 OK", PLAN, State::Ready)] {
            let (address, _) = answering(&[("/v1/usage", status, body)]).await;
            assert_eq!(probe(&bin, with_key("oc_sk_x"), &address, Some(&dir)).await.state, want, "{status}");
            let later = probe(&bin, with_key("oc_sk_x"), away, Some(&dir)).await;
            assert_eq!((later.state, later.plan.is_some(), later.verified), (want, want == State::Ready, false), "{status}");
            let other = probe(&bin, with_key("oc_sk_other"), away, Some(&dir)).await;
            assert_eq!((other.state, other.plan), (State::Ready, None), "that was about another key");
        }
        let saved = std::fs::read_to_string(dir.join(FILE_NAME)).unwrap();
        assert!(!saved.contains("oc_sk"), "{saved}");
    }
}
