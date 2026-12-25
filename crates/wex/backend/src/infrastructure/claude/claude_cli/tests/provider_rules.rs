//! A provider behind this CLI can take a last look at a failure. Run through [`crate::run_turn`]
//! against a stand-in `claude`.

use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use super::*;

#[tokio::test]
async fn a_failed_turn_comes_back_as_its_provider_settles_it() {
    fn settled(error: crate::TurnError) -> std::pin::Pin<Box<dyn std::future::Future<Output = crate::TurnError> + Send>> {
        Box::pin(async move { crate::TurnError::new(ErrorKind::PlanExcluded, format!("settled: {}", error.message)) })
    }
    let dir = kael_testkit::scratch_dir::scratch_dir("claude", "settle");
    let bin = dir.join("claude");
    std::fs::write(&bin, "#!/bin/sh\necho 'You hit a limit' >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let backend = ClaudeBackend { bin: bin.to_string_lossy().into_owned(), ..backend() }.settling_errors(settled);
    let error = crate::run_turn(&backend, &TurnRequest { dir, ..req(None) }, Duration::from_secs(10), &mut |_| {}).await.unwrap_err();
    assert_eq!(error.kind, ErrorKind::PlanExcluded);
    assert!(error.message.starts_with("settled: ") && error.message.contains("You hit a limit"), "{}", error.message);
}
