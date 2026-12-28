//! Runs a finished worker's tests in its own worktree, so jev can merge the work without the
//! planner reading the diff: work that passes the project's own tests and applies cleanly
//! lands on its own, and anything else goes back to the planner for review.
//!
//! The command comes from [`crate::infrastructure::project_kind`] (`cargo test`, `npm test`, `go test ./...`,
//! pytest); a folder that is several kinds of project runs every one of them. It runs with
//! `sh -c` in the worktree, stdin closed, `CI=true` so test runners do not wait in watch mode,
//! and in its own process group so a timeout or a cancel kills the test binaries the command
//! started, not only the shell.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::application::ports::{CheckRun, Checks, QuickChecks};

/// How long a worker's tests may run before the work goes to review instead.
pub const TEST_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// How much of the end of a failed run's output goes back to the planner.
pub const OUTPUT_TAIL_CHARS: usize = 3_000;
/// How often a running check looks at the clock, the cancel flag and whether it ended.
const POLL: Duration = Duration::from_millis(200);
/// The first look comes this soon, and each gap doubles up to [`POLL`], so a quick check
/// is seen ending within a few milliseconds rather than at the first 200 ms look.
const FIRST_LOOK: Duration = Duration::from_millis(2);

/// The project's own test commands, run for real.
pub struct ProjectChecks {
    pub timeout: Duration,
}

impl Default for ProjectChecks {
    fn default() -> Self {
        Self { timeout: TEST_TIMEOUT }
    }
}

/// Every test command `dir` has, joined so all must pass, or `None` when it has none.
pub fn detected_test_command(dir: &Path) -> Option<String> {
    let commands: Vec<String> = crate::infrastructure::project_kind::detect(dir).into_iter().filter_map(|p| p.test).collect();
    (!commands.is_empty()).then(|| commands.join(" && "))
}

/// The cheap check of the first detected project that has one, or `None`.
pub fn detected_quick_command(dir: &Path) -> Option<String> {
    crate::infrastructure::project_kind::detect(dir).into_iter().find_map(|p| p.quick)
}

impl QuickChecks for ProjectChecks {
    fn quick_command(&self, dir: &Path) -> Option<String> {
        detected_quick_command(dir)
    }
}

impl Checks for ProjectChecks {
    fn test_command(&self, dir: &Path) -> Option<String> {
        detected_test_command(dir)
    }

    fn run(&self, dir: &Path, command: &str, stop: &dyn Fn() -> bool) -> CheckRun {
        run_with_timeout(dir, command, self.timeout, stop)
    }
}

/// A file for the run's output outside the worktree: inside, it would show up in the diff.
fn output_file() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!("jev-check-{}-{}.log", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)))
}

fn spawn(dir: &Path, command: &str, out: &File) -> std::io::Result<Child> {
    let mut cmd = kael_shared::infrastructure::platform::shell(command);
    cmd.current_dir(dir).env("CI", "true").stdin(Stdio::null()).stdout(out.try_clone()?).stderr(out.try_clone()?);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        cmd.process_group(0);
    }
    cmd.spawn()
}

/// Kill the whole process group (the process tree, on Windows) the shell leads, then reap the shell.
fn kill_group(child: &mut Child) {
    kael_shared::infrastructure::platform::kill_tree(child.id());
    let _ = child.kill();
    let _ = child.wait();
}

/// The last `max` characters of the file, with a note when the start was cut.
fn tail(file: &mut File, max: usize) -> String {
    let keep = (max * 4) as u64;
    let len = file.metadata().map_or(0, |m| m.len());
    let from = len.saturating_sub(keep);
    let mut bytes = Vec::new();
    if file.seek(SeekFrom::Start(from)).is_err() || file.read_to_end(&mut bytes).is_err() {
        return String::new();
    }
    let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
    let chars: Vec<char> = text.chars().collect();
    let cut = chars.len().saturating_sub(max);
    let kept: String = chars[cut..].iter().collect();
    if from > 0 || cut > 0 {
        format!("[earlier output not shown]\n{}", kept.trim_end())
    } else {
        kept.trim_end().to_string()
    }
}

/// The shell's exit code for a command it could not find: the check never ran, so it says
/// nothing about the work.
const NOT_FOUND: i32 = if cfg!(windows) { 9009 } else { 127 };

/// A non-empty line of `text`, to name what was missing (Windows cmd prints `<prog> is not
/// recognized as an internal or external command,` before a second line; Unix sh prints it last).
fn missing_line(text: &str) -> &str {
    if cfg!(windows) {
        text.lines()
            .rev()
            .map(str::trim)
            .find(|l| l.contains("is not recognized"))
            .or_else(|| text.lines().rev().map(str::trim).find(|l| !l.is_empty()))
            .unwrap_or("command not found")
    } else {
        text.lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or("command not found")
    }
}

fn run_with_timeout(dir: &Path, command: &str, timeout: Duration, stop: &dyn Fn() -> bool) -> CheckRun {
    let path = output_file();
    let result = (|| {
        let mut out = File::options().create(true).truncate(true).read(true).write(true).open(&path).map_err(|e| e.to_string())?;
        let mut child = spawn(dir, command, &out).map_err(|e| e.to_string())?;
        let started = Instant::now();
        let mut gap = FIRST_LOOK;
        let ended = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) => {}
                Err(e) => {
                    kill_group(&mut child);
                    return Err(e.to_string());
                }
            }
            if stop() {
                kill_group(&mut child);
                return Ok(CheckRun::Stopped);
            }
            if started.elapsed() >= timeout {
                kill_group(&mut child);
                break None;
            }
            std::thread::sleep(gap);
            gap = (gap * 2).min(POLL);
        };
        Ok(match ended {
            None => CheckRun::TimedOut { after: timeout },
            Some(status) if status.success() => CheckRun::Passed,
            Some(status) => {
                let output = tail(&mut out, OUTPUT_TAIL_CHARS);
                if status.code() == Some(NOT_FOUND) || (cfg!(windows) && output.contains("is not recognized as an internal or external command")) {
                    CheckRun::CouldNotStart { error: format!("a program it needs is not installed or not on PATH ({})", missing_line(&output)) }
                } else {
                    CheckRun::Failed { output }
                }
            }
        })
    })();
    let _ = std::fs::remove_file(&path);
    result.unwrap_or_else(|error| CheckRun::CouldNotStart { error })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_testkit::temp_folder::Dir;

    fn never() -> bool {
        false
    }

    #[test]
    fn a_passing_command_passes_and_a_failing_one_returns_its_output() {
        let d = Dir::new();
        let ok = if cfg!(windows) { "exit 0" } else { "true" };
        assert_eq!(run_with_timeout(d.path(), ok, Duration::from_secs(10), &never), CheckRun::Passed);
        let fail = if cfg!(windows) { "echo first&echo boom>&2&exit 3" } else { "echo first; echo boom >&2; exit 3" };
        let failed = run_with_timeout(d.path(), fail, Duration::from_secs(10), &never);
        assert_eq!(failed, CheckRun::Failed { output: "first\nboom".into() }, "stdout and stderr both, in order");
    }

    #[test]
    fn a_missing_program_is_not_a_failure_of_the_work() {
        let d = Dir::new();
        let run = run_with_timeout(d.path(), "no-such-program-jev test", Duration::from_secs(10), &never);
        let CheckRun::CouldNotStart { error } = run else { panic!("{run:?}") };
        assert!(error.contains("not installed") && error.contains("no-such-program-jev"), "{error}");
    }

    #[test]
    fn it_runs_in_the_given_folder_with_ci_set_and_leaves_nothing_there() {
        let d = Dir::new();
        d.write("marker", "");
        let cmd = if cfg!(windows) { "if exist marker (if \"%CI%\"==\"true\" (exit 0) else (exit 1)) else (exit 1)" } else { "test -f marker && test \"$CI\" = true" };
        assert_eq!(run_with_timeout(d.path(), cmd, Duration::from_secs(10), &never), CheckRun::Passed);
        let names: Vec<_> = std::fs::read_dir(d.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["marker"], "the output file lives outside the worktree");
    }

    #[test]
    fn a_run_past_the_timeout_is_killed_with_its_children() {
        let d = Dir::new();
        let started = Instant::now();
        let run = run_with_timeout(d.path(), "(sleep 1; touch survived) & sleep 30", Duration::from_millis(300), &never);
        assert_eq!(run, CheckRun::TimedOut { after: Duration::from_millis(300) });
        assert!(started.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1300));
        assert!(!d.path().join("survived").exists(), "the whole process group was killed");
    }

    #[test]
    fn a_cancel_stops_the_run() {
        let d = Dir::new();
        let started = Instant::now();
        assert_eq!(run_with_timeout(d.path(), "sleep 30", Duration::from_secs(60), &|| started.elapsed() > Duration::from_millis(300)), CheckRun::Stopped);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_long_output_keeps_only_its_end() {
        let d = Dir::new();
        let cmd = if cfg!(windows) {
            "(for /L %i in (0,1,1999) do @echo line%i) & exit 1"
        } else {
            "i=0; while [ $i -lt 2000 ]; do echo line$i; i=$((i+1)); done; exit 1"
        };
        let run = run_with_timeout(d.path(), cmd, Duration::from_secs(20), &never);
        let CheckRun::Failed { output } = run else { panic!("{run:?}") };
        assert!(output.starts_with("[earlier output not shown]") && output.ends_with("line1999"), "{output}");
        assert!(output.chars().count() <= OUTPUT_TAIL_CHARS + 40);
    }

    #[test]
    fn every_project_kind_in_the_folder_is_tested() {
        let d = Dir::new();
        assert_eq!(detected_test_command(d.path()), None);
        d.write("Cargo.toml", "");
        d.write("go.mod", "");
        assert_eq!(detected_test_command(d.path()).as_deref(), Some("cargo test && go test ./..."));
    }

    /// Timing harness: how long a check that ends at once, or after a short while, takes to be
    /// seen as ended. `cargo test --release -p kael-orchestration check_latency -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn check_latency() {
        let d = Dir::new();
        for command in ["true", "sleep 0.05", "sleep 0.3", "sleep 1"] {
            let best = (0..5)
                .map(|_| {
                    let started = Instant::now();
                    assert_eq!(run_with_timeout(d.path(), command, Duration::from_secs(10), &never), CheckRun::Passed);
                    started.elapsed()
                })
                .min()
                .unwrap();
            eprintln!("{command:>12}: best of 5 {best:?}");
        }
    }
}
