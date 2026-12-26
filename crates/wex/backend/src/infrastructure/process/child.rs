//! Multi-provider backend layer. A turn runs one CLI (`claude`, `codex`, ...) as a
//! child process that streams JSON lines on stdout. Everything the CLIs share, the
//! spawn, stdin hand-off, line reading, idle watchdog, stderr capture and error
//! mapping, lives once in [`run_turn`]; a [`Backend`] only says how to build its
//! command, how to read one output line, and how to classify its error text.

use std::collections::VecDeque;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::BufReader;
use tokio::task::JoinHandle;

use super::output_pump::{Ended, Idle, Pump, Typed};
use super::process_group::RunningCli;
use super::stderr_tail::{collect_stderr, last_chars, STDERR_SHOWN};
use super::stdin_feed::StdinFeed;
use crate::application::ports::{Approver, Backend, NoApprover, Steering};
use crate::domain::error_kind::ErrorKind;
use crate::domain::event::Event;
use crate::domain::left_out::{go_on, LeftOut, WENT_ON};
use crate::domain::outcome_judge::{empty_after_denial, judge};
use crate::domain::turn_error::TurnError;
use crate::domain::turn_outcome::TurnOutcome;
use crate::domain::turn_request::TurnRequest;
use crate::infrastructure::usage_measurement::add;
use kael_shared::{Measurement, Usage};

/// After the CLI has answered or died, how long to wait for it to be reaped.
const REAP_WAIT: Duration = Duration::from_secs(2);

/// How much of the CLI's stdout one read takes: a Linux pipe's whole capacity, so a busy CLI
/// is drained in a few large reads rather than many 8 KiB ones.
const STDOUT_BUFFER: usize = 64 << 10;

/// A stream that ended with no result: the stderr tail is the best explanation.
async fn explain_eof(cli: &mut RunningCli, stderr: JoinHandle<String>) -> String {
    let status = cli.ended(REAP_WAIT).await;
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
/// is stopped if the future is dropped (see [`super::process_group::stops_ended`]), and after
/// `idle_timeout` of silence.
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
    let mut steer = steer;
    let mut run = run_child(backend, req, idle_timeout, on_event, approver, &mut steer).await;
    let mut before = Usage { measurement: Measurement::Reported, ..Usage::default() };
    for _ in 0..TOLD_TO_GO_ON {
        let (Some(session), true) = (run.session.take(), run.stopped_at_a_refusal()) else { break };
        before = add(before, run.usage());
        on_event(&Event::Hint(WENT_ON.into()));
        let again = TurnRequest { prompt: go_on(&run.left_out), session_id: Some(session), images: Vec::new(), ..req.clone() };
        let left_out = std::mem::take(&mut run.left_out);
        run = run_child(backend, &again, idle_timeout, on_event, approver, &mut steer).await;
        run.left_out.splice(0..0, left_out);
        match &mut run.result {
            Ok(outcome) => outcome.usage = add(before, outcome.usage),
            Err(error) => error.usage = error.usage.map(|usage| add(before, usage)).or(Some(before)),
        }
    }
    match run.result.map_err(|e| empty_after_denial(e, &run.denied_unasked, &run.left_out)) {
        Err(error) => Err(backend.settle_error(error).await),
        done => done,
    }
}

/// How often a CLI is started again in its own session when it ended with no answer after
/// something auto mode left out. Once: these CLIs told their model why when it happened, and a
/// model that is silent twice has nothing more to say. An ACP agent, which does not, is told to go
/// on inside its session instead (see `protocol::acp::go_on`).
const TOLD_TO_GO_ON: u32 = 1;

/// What one run of the CLI came to.
struct Run {
    result: Result<TurnOutcome, TurnError>,
    /// The session of a run that ended without a word, to go on in.
    session: Option<String>,
    denied_unasked: Vec<String>,
    left_out: Vec<LeftOut>,
}

impl Run {
    fn failed(error: TurnError) -> Self {
        Self { result: Err(error), session: None, denied_unasked: Vec::new(), left_out: Vec::new() }
    }

    fn stopped_at_a_refusal(&self) -> bool {
        !self.left_out.is_empty() && self.denied_unasked.is_empty() && matches!(&self.result, Err(e) if e.kind == ErrorKind::Empty)
    }

    fn usage(&self) -> Usage {
        match &self.result {
            Ok(outcome) => outcome.usage,
            Err(error) => error.usage.unwrap_or_default(),
        }
    }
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
    steer: &mut Option<Steering<'_>>,
) -> Run {
    let idle_timeout = crate::longest_silence(idle_timeout, backend.persistent());
    let mut cmd = backend.command(req);
    if let Some(why) = backend.refusal() {
        crate::domain::event::hints(&why.message).iter().for_each(on_event);
        return Run::failed(why);
    }
    let (mark, since) = (super::left_running::new_mark(), std::time::SystemTime::now());
    cmd.env(super::left_running::MARK_VAR, &mark);
    let failure_log = super::failure_record::path_for_command(&cmd);
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let program = cmd.as_std().get_program().to_string_lossy().into_owned();
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => return Run::failed(spawn_failure(&program, cmd.as_std().get_current_dir(), &e)),
    };
    let Some(stdout) = child.stdout.take() else { return Run::failed(TurnError::new(ErrorKind::Other, format!("`{program}` gave no stdout"))) };
    let mut feed = StdinFeed::start(child.stdin.take(), backend.stdin_payload(req), backend.asks_host(req.mode) || backend.steerable());
    let stderr = collect_stderr(child.stderr.take());
    let mut cli = RunningCli::new(child, &stdout);

    let mut plan = None;
    let mut backgrounded = false;
    let mut watch = |e: &Event| {
        if let Event::Tool(summary) = e {
            backgrounded |= kael_shared::domain::background::spawned(std::slice::from_ref(summary)) > 0;
        }
        on_event(e);
    };
    let mut pump = Pump {
        failure_log,
        backend,
        reader: BufReader::with_capacity(STDOUT_BUFFER, stdout),
        raw: Vec::new(),
        dropping: false,
        idle: idle_timeout,
        on_event: &mut watch,
        plan: &mut plan,
        approver,
        feed: &mut feed,
        finished: None,
        queue: VecDeque::new(),
        steer: steer.as_mut().filter(|_| backend.steerable()).map(Typed::of),
        sent: VecDeque::new(),
        denied_unasked: Vec::new(),
        mode: req.mode,
        left_out: Vec::new(),
    };
    let ended = pump.run().await;
    let not_taken = !pump.sent.is_empty();
    let (denied_unasked, left_out) = (std::mem::take(&mut pump.denied_unasked), std::mem::take(&mut pump.left_out));
    drop(pump);
    let mut session = None;
    let classified = |message: String| TurnError::new(backend.classify_error(&message), message);
    let result = match ended {
        Err(Idle) => {
            let secs = idle_timeout.as_secs_f32();
            Err(TurnError::new(ErrorKind::Stalled, format!("`{program}` printed nothing for {secs}s; stopped it")))
        }
        Ok(Ended::Failed(message)) => Err(classified(message)),
        Ok(Ended::Finished(finish)) => {
            if !not_taken {
                match cli.ended(REAP_WAIT).await {
                    Some(_) => {
                        cli.let_go();
                        for left in super::left_running::left_after_exit(&mark, since, backgrounded).await {
                            on_event(&Event::BackgroundGroup { pgid: left.pgid, command: left.command });
                        }
                    }
                    None => drop(cli.stop_in_background()),
                }
            }
            session.clone_from(&finish.session_id);
            judge(finish, plan)
        }
        Ok(Ended::Eof) => Err(classified(explain_eof(&mut cli, stderr).await)),
    };
    cli.stop().await;
    if let Some(said) = backend.afterwards() {
        on_event(&Event::Hint(said));
    }
    let result = result.map_err(|error| match backend.consumed() {
        Some(usage) if error.usage.is_none() => error.with_usage(usage),
        _ => error,
    });
    Run { result, session, denied_unasked, left_out }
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
