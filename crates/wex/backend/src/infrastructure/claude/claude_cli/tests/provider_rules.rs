//! What a provider behind this CLI adds to a turn: which versions may run, and a last look at a
//! failure. Run through [`crate::run_turn`] against a stand-in `claude`.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::*;

/// A folder with a `claude` that prints the `version` file of the folder it runs in, and for a
/// turn leaves a `ran` file there and fails.
fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("kael-provider-rules-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("project")).unwrap();
    let script = "#!/bin/sh\nif [ \"$1\" = --version ]; then cat version; exit; fi\n: > ran\necho 'You hit a limit' >&2\nexit 1\n";
    std::fs::write(dir.join("claude"), script).unwrap();
    std::fs::write(dir.join("project/version"), "2.0.0 (Claude Code)\n").unwrap();
    std::fs::set_permissions(dir.join("claude"), std::fs::Permissions::from_mode(0o755)).unwrap();
    dir
}

async fn failure(backend: &ClaudeBackend, dir: &Path) -> crate::TurnError {
    let request = TurnRequest { dir: dir.join("project"), ..req(None) };
    crate::run_turn(backend, &request, Duration::from_secs(10), &mut |_| {}).await.unwrap_err()
}

fn backend_in(dir: &Path) -> ClaudeBackend {
    ClaudeBackend { bin: dir.join("claude").to_string_lossy().into_owned(), ..backend() }
}

fn only_two(printed: &str) -> Result<(), crate::TurnError> {
    printed.starts_with("2.0.0 ").then_some(()).ok_or_else(|| crate::TurnError::new(ErrorKind::UnusableHere, printed.trim()))
}

#[tokio::test]
async fn the_version_in_the_turns_folder_decides_before_the_turn_starts() {
    let dir = folder("version");
    let backend = backend_in(&dir).needing_version(only_two);
    assert_eq!(failure(&backend, &dir).await.kind, ErrorKind::Other, "it ran, and its own failure came back");
    assert!(dir.join("project/ran").exists());

    std::fs::remove_file(dir.join("project/ran")).unwrap();
    std::fs::write(dir.join("project/version"), "1.0.0 (Claude Code)\n").unwrap();
    let refused = failure(&backend, &dir).await;
    assert_eq!((refused.kind, refused.message.as_str()), (ErrorKind::UnusableHere, "1.0.0 (Claude Code)"));
    assert!(!dir.join("project/ran").exists(), "the CLI got no prompt");
}

#[tokio::test]
async fn a_failed_turn_comes_back_as_its_provider_settles_it() {
    fn settled(error: crate::TurnError) -> std::pin::Pin<Box<dyn std::future::Future<Output = crate::TurnError> + Send>> {
        Box::pin(async move { crate::TurnError::new(ErrorKind::PlanExcluded, format!("settled: {}", error.message)) })
    }
    let dir = folder("settle");
    let error = failure(&backend_in(&dir).settling_errors(settled), &dir).await;
    assert_eq!(error.kind, ErrorKind::PlanExcluded);
    assert!(error.message.starts_with("settled: ") && error.message.contains("You hit a limit"), "{}", error.message);
}

/// A wrapper that leaves something running with its output open (an update check, a shell's `&`).
#[tokio::test]
async fn a_wrapper_that_leaves_a_child_running_still_tells_its_version() {
    let dir = folder("wrapper");
    let script = "#!/bin/sh\nsleep 20 &\nif [ \"$1\" = --version ]; then cat version; exit; fi\n: > ran\nexit 1\n";
    std::fs::write(dir.join("claude"), script).unwrap();
    let started = std::time::Instant::now();
    let error = failure(&backend_in(&dir).needing_version(only_two), &dir).await;
    assert!(dir.join("project/ran").exists() && started.elapsed().as_secs() < 15, "{:?}: {}", started.elapsed(), error.message);
}
