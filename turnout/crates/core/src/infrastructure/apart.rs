//! Tests that need a home folder: what the engine reads goes by the environment, and that is the
//! whole program's.

use std::path::PathBuf;
use std::process::Command;

const HOME: &str = "TURNOUT_TEST_HOME";

/// Runs the test with the path `test` again in a program of its own, whose home is a new folder and
/// whose environment says nothing else. There, this is that folder; in the first program it is
/// `None`, once the other has passed.
pub fn home_of_its_own(test: &str) -> Option<PathBuf> {
    if let Some(home) = std::env::var_os(HOME) {
        return Some(home.into());
    }
    let name = test.rsplit("::").next().unwrap_or(test);
    let home = std::env::temp_dir().join(format!("turnout-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let made = std::fs::create_dir_all(&home);
    assert!(made.is_ok(), "{made:?}");
    let kept = ["PATH", "SYSTEMROOT", "TEMP", "TMP", "TMPDIR"];
    let ran = std::env::current_exe().and_then(|program| {
        Command::new(program)
            .args(["--exact", "--nocapture", test])
            .env_clear()
            .envs(kept.into_iter().filter_map(|name| Some((name, std::env::var_os(name)?))))
            .env("HOME", &home)
            .env(HOME, &home)
            .output()
    });
    let passed = ran.as_ref().is_ok_and(|ran| ran.status.success() && String::from_utf8_lossy(&ran.stdout).contains("1 passed"));
    let said = ran.map(|ran| [ran.stdout, ran.stderr].map(|out| String::from_utf8_lossy(&out).into_owned()).concat());
    assert!(passed, "{said:?}");
    let _ = std::fs::remove_dir_all(&home);
    None
}
