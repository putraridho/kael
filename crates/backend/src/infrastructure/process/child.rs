//! Multi-provider backend layer. A turn runs one CLI (`claude`, `codex`, ...) as a
//! child process that streams JSON lines on stdout. Everything the CLIs share, the
//! spawn, stdin hand-off, line reading, idle watchdog, stderr capture and error
//! mapping, lives once in [`run_turn`]; a [`Backend`] only says how to build its
//! command, how to read one output line, and how to classify its error text.

use std::collections::VecDeque;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::BufReader;
use tokio::process::Child;
use tokio::task::JoinHandle;

use super::output_pump::{Ended, Idle, Pump};
use super::process_group::GroupKill;
use super::stderr_tail::{collect_stderr, last_chars, STDERR_SHOWN};
use super::stdin_feed::StdinFeed;
use crate::application::ports::{Approver, Backend, NoApprover, Steering};
use crate::domain::error_kind::ErrorKind;
use crate::domain::event::Event;
use crate::domain::outcome_judge::{empty_after_denial, judge};
use crate::domain::turn_error::TurnError;
use crate::domain::turn_outcome::TurnOutcome;
use crate::domain::turn_request::TurnRequest;

/// After the CLI has answered or died, how long to wait for it to be reaped.
const REAP_WAIT: Duration = Duration::from_secs(2);

/// How much of the CLI's stdout one read takes: a Linux pipe's whole capacity, so a busy CLI
/// is drained in a few large reads rather than many 8 KiB ones.
const STDOUT_BUFFER: usize = 64 << 10;

/// Wait for the child to be reaped, killing it if it will not exit.
async fn reap(child: &mut Child) -> Option<std::process::ExitStatus> {
    match tokio::time::timeout(REAP_WAIT, child.wait()).await {
        Ok(status) => status.ok(),
        Err(_) => {
            let _ = child.start_kill();
            None
        }
    }
}

/// A stream that ended with no result: the stderr tail is the best explanation.
async fn explain_eof(child: &mut Child, stderr: JoinHandle<String>) -> String {
    let status = reap(child).await;
    let tail = tokio::time::timeout(REAP_WAIT, stderr).await.ok().and_then(Result::ok).unwrap_or_default();
    let tail = last_chars(&tail, STDERR_SHOWN);
    if !tail.is_empty() {
        return tail;
    }
    match status {
        Some(s) => format!("the CLI exited ({s}) without a result"),
        None => "the CLI ended without a result".into(),
    }
}

/// Run one turn through `backend` and return its answer or a classified error.
/// `on_event` sees `Tool`, `Text` and `Plan` events while the turn runs. The child
/// is killed if the future is dropped, and after `idle_timeout` of silence.
pub async fn run_turn(
    backend: &dyn Backend,
    req: &TurnRequest,
    idle_timeout: Duration,
    on_event: &mut (dyn FnMut(&Event) + Send),
) -> Result<TurnOutcome, TurnError> {
    run_turn_with(backend, req, idle_timeout, on_event, &NoApprover).await
}

/// [`run_turn`] with someone to answer the tool approvals of an [`Backend::interactive`]
/// CLI. For any other backend `approver` is never asked.
pub async fn run_turn_with(
    backend: &dyn Backend,
    req: &TurnRequest,
    idle_timeout: Duration,
    on_event: &mut (dyn FnMut(&Event) + Send),
    approver: &dyn Approver,
) -> Result<TurnOutcome, TurnError> {
    run_turn_steered(backend, req, idle_timeout, on_event, approver, None).await
}

/// [`run_turn_with`] that also takes messages the person types while the turn runs
/// (`steer`), for a backend that [`Backend::steerable`]. A message is written to the CLI as
/// it arrives and [`Event::Steered`] reports when the model has it. One that was not picked up
/// by the time the answer came is simply not reported: whoever sent it still has it.
pub async fn run_turn_steered(
    backend: &dyn Backend,
    req: &TurnRequest,
    idle_timeout: Duration,
    on_event: &mut (dyn FnMut(&Event) + Send),
    approver: &dyn Approver,
    steer: Option<Steering<'_>>,
) -> Result<TurnOutcome, TurnError> {
    let _cleanup = CleanupOnDrop(backend);
    run_child(backend, req, idle_timeout, on_event, approver, steer).await
}

/// Runs [`Backend::cleanup`] when the turn ends or its future is dropped.
struct CleanupOnDrop<'a>(&'a dyn Backend);

impl Drop for CleanupOnDrop<'_> {
    fn drop(&mut self) {
        self.0.cleanup();
    }
}

async fn run_child(
    backend: &dyn Backend,
    req: &TurnRequest,
    idle_timeout: Duration,
    on_event: &mut (dyn FnMut(&Event) + Send),
    approver: &dyn Approver,
    steer: Option<Steering<'_>>,
) -> Result<TurnOutcome, TurnError> {
    let idle_timeout = crate::longest_silence(idle_timeout, backend.persistent());
    let mut cmd = backend.command(req);
    let failure_log = super::failure_record::path_for_command(&cmd);
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let program = cmd.as_std().get_program().to_string_lossy().into_owned();
    let other = |m: String| TurnError::new(ErrorKind::Other, m);
    let mut child = cmd.spawn().map_err(|e| spawn_failure(&program, cmd.as_std().get_current_dir(), &e))?;
    let mut group = GroupKill(if cfg!(unix) { child.id() } else { None });
    let stdout = child.stdout.take().ok_or_else(|| other(format!("`{program}` gave no stdout")))?;
    let mut feed = StdinFeed::start(child.stdin.take(), backend.stdin_payload(req), backend.interactive() || backend.steerable());
    let stderr = collect_stderr(child.stderr.take());

    let mut plan = None;
    let mut pump = Pump {
        failure_log,
        backend,
        reader: BufReader::with_capacity(STDOUT_BUFFER, stdout),
        raw: Vec::new(),
        idle: idle_timeout,
        on_event,
        plan: &mut plan,
        approver,
        feed: &mut feed,
        finished: None,
        queue: VecDeque::new(),
        steer: steer.filter(|_| backend.steerable()),
        sent: VecDeque::new(),
        denied_unasked: Vec::new(),
    };
    let ended = pump.run().await;
    let not_taken = !pump.sent.is_empty();
    let denied_unasked = std::mem::take(&mut pump.denied_unasked);
    drop(pump);
    let classified = |message: String| TurnError::new(backend.classify_error(&message), message);
    let result = match ended {
        Err(Idle) => {
            let _ = child.start_kill();
            let secs = idle_timeout.as_secs_f32();
            Err(TurnError::new(ErrorKind::Stalled, format!("`{program}` printed nothing for {secs}s; stopped it")))
        }
        Ok(Ended::Failed(message)) => {
            let _ = child.start_kill();
            Err(classified(message))
        }
        Ok(Ended::Finished(finish)) if not_taken => {
            let _ = child.start_kill();
            let _ = reap(&mut child).await;
            judge(finish, plan)
        }
        Ok(Ended::Finished(finish)) => {
            if reap(&mut child).await.is_some() {
                group.disarm();
            }
            judge(finish, plan)
        }
        Ok(Ended::Eof) => Err(classified(explain_eof(&mut child, stderr).await)),
    };
    result.map_err(|e| empty_after_denial(e, &denied_unasked))
}


/// Why a CLI did not start. A working folder that no longer exists fails the spawn with the
/// same "No such file or directory" as a missing program, so it is named instead, as
/// [`ErrorKind::FolderGone`]: no other provider could start there either.
fn spawn_failure(program: &str, dir: Option<&std::path::Path>, error: &std::io::Error) -> TurnError {
    match dir {
        Some(dir) if !dir.is_dir() => TurnError::new(
            ErrorKind::FolderGone,
            format!("could not start `{program}`: the working folder {} no longer exists (it was moved or deleted)", dir.display()),
        ),
        _ => TurnError::new(ErrorKind::Other, format!("failed to run `{program}` (is it installed?): {error}")),
    }
}

#[cfg(test)]
mod tests;
