//! Reading a CLI's stdout to its end and acting on what it finds.

use std::collections::VecDeque;
use std::time::Duration;

use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, BufReader};
use tokio::process::ChildStdout;
use tokio::sync::mpsc;

use super::stdin_feed::StdinFeed;
use kael_approval::domain::mode::Mode;
use kael_approval::domain::permission_request::{Decision, PermissionRequest};
use kael_approval::domain::question::{Answer, QuestionRequest};
use crate::application::ports::{Approver, Backend, Steering, NO_ONE_TO_ASK};
use crate::domain::event::{Event, Finish};
use crate::domain::elicitation::{ElicitationRequest, ElicitationAnswer};
use crate::domain::left_out::LeftOut;
use crate::domain::plan_usage::PlanUsage;

/// Both kinds share the cancellation, queueing and process-lifetime contract.
pub(super) enum Question {
    Permission(PermissionRequest),
    Elicitation(ElicitationRequest),
    /// The model's own questions to the person (`AskUserQuestion`).
    Asked(QuestionRequest),
}

enum Reply {
    Permission(Decision),
    Elicitation(ElicitationAnswer),
    Answers(Vec<Answer>),
}

impl Question {
    fn id(&self) -> &str {
        match self { Self::Permission(r) => &r.id, Self::Elicitation(r) => &r.id, Self::Asked(r) => &r.id }
    }

    fn ask<'a>(&'a self, approver: &'a dyn Approver) -> std::pin::Pin<Box<dyn std::future::Future<Output = Reply> + Send + 'a>> {
        Box::pin(async move {
            match self {
                Self::Permission(r) => Reply::Permission(approver.decide(r).await),
                Self::Elicitation(r) => Reply::Elicitation(approver.elicit(r).await),
                Self::Asked(r) => Reply::Answers(approver.questioner().ask(r).await),
            }
        })
    }

    fn withdrawn(&self, approver: &dyn Approver) {
        match self {
            Self::Permission(r) => approver.withdrawn(r),
            Self::Elicitation(r) => approver.elicitation_withdrawn(r),
            Self::Asked(r) => approver.questioner().withdrawn(r),
        }
    }
}

/// How long the CLI may stay silent after its answer before the runner stops reading and
/// reaps it (see [`Pump::next_line`]).
const AFTER_ANSWER_WAIT: Duration = Duration::from_secs(2);

/// Maximum bytes buffered for a single stdout line; excess bytes up to `\n` are drained so
/// an enormous line cannot exhaust memory.
const MAX_LINE_BYTES: usize = 16 * 1024 * 1024;

fn oversized_line_hint() -> Event {
    Event::Hint(format!("skipped an oversized output line (>{} MiB)", MAX_LINE_BYTES / (1024 * 1024)))
}

/// How the stdout stream ended.
pub enum Ended {
    Finished(Finish),
    Failed(String),
    Eof,
}

/// Marker for "no stdout line within the idle timeout".
pub struct Idle;

/// Reads the CLI's stdout to its end and acts on what it finds.
///
/// Outside a question the read has the idle watchdog: `idle` of silence is a stall, unless
/// the answer already came. During a question (a [`PermissionRequest`] being decided) stdout
/// is read too, with no watchdog, so a [`Event::PermissionWithdrawn`], the result, or the CLI
/// dying reach the runner while the person is still deciding. Events that arrive then are
/// held and delivered, in order, once the question is over.
pub struct Pump<'a, R = ChildStdout> {
    pub(super) failure_log: Option<String>,
    pub(super) backend: &'a dyn Backend,
    pub(super) reader: BufReader<R>,
    /// The line being read. Kept until it is complete: a read that lost a `select!` race
    /// leaves its partial bytes here and the next read continues them.
    pub(super) raw: Vec<u8>,
    /// True while draining the remainder of an oversized line until `\n`.
    pub(super) dropping: bool,
    pub(super) idle: Duration,
    pub(super) on_event: &'a mut (dyn FnMut(&Event) + Send),
    pub(super) plan: &'a mut Option<PlanUsage>,
    pub(super) approver: &'a dyn Approver,
    pub(super) feed: &'a mut StdinFeed,
    pub(super) finished: Option<Finish>,
    /// Questions the CLI asked while another was being decided, oldest first.
    pub(super) queue: VecDeque<Question>,
    /// Messages from the person while the turn runs, to be added to it ([`Backend::steer_line`]).
    pub(super) steer: Option<Typed<'a>>,
    /// Messages written to the CLI that it has not reported picking up yet, oldest first: what
    /// the person typed, and what was sent of it.
    pub sent: VecDeque<(String, String)>,
    /// Tools denied because nobody could be asked ([`NO_ONE_TO_ASK`]), in order: an empty
    /// answer after one is that denial, not a model failure (see [`judge`]).
    pub denied_unasked: Vec<String>,
    /// The mode of the turn.
    pub(super) mode: Mode,
    /// What auto mode did not give the model, in order: calls it skipped and questions that
    /// nobody was there to answer. An empty answer after one is not a model failure either: the
    /// model is told to go on (see `run_turn_steered`).
    pub left_out: Vec<LeftOut>,
}

/// A run's use of [`Steering`]: the turn may have another run after this one.
pub(super) struct Typed<'a> {
    pub(super) rx: &'a mut mpsc::UnboundedReceiver<String>,
    pub(super) prepare: &'a (dyn Fn(&str) -> Option<String> + Send + Sync),
}

impl<'a> Typed<'a> {
    pub(super) fn of(steering: &'a mut Steering<'_>) -> Self {
        Self { rx: &mut steering.rx, prepare: steering.prepare }
    }
}

/// The next message the person typed, waiting forever when there is no sender or it is gone.
async fn next_steer(steer: Option<&mut mpsc::UnboundedReceiver<String>>) -> String {
    match steer {
        Some(rx) => match rx.recv().await {
            Some(text) => text,
            None => std::future::pending().await,
        },
        None => std::future::pending().await,
    }
}

/// The next look for questions asked beside stdout ([`Backend::side_questions`]); never, for a
/// backend that has none. A model waiting on its question prints nothing, so the look cannot
/// wait for the next line.
async fn side_tick(looks: bool) {
    if looks {
        tokio::time::sleep(crate::infrastructure::ask_mcp::POLL).await;
    } else {
        std::future::pending::<()>().await;
    }
}

/// What a line did to the wait it arrived in.
enum Signal {
    Failed(String),
    Finished,
    Withdrawn(String),
}

/// How the read of one line went.
enum Line {
    Events(Vec<Event>),
    Eof,
    Idle,
}

/// What a question did to the stream.
enum Asked {
    /// Over, answered or withdrawn: read on.
    Over,
    /// The stream ended or failed while it was waiting.
    Ended(Ended),
}

impl<R: AsyncRead + Unpin + Send> Pump<'_, R> {
    /// The line the last read completed, as events; `Eof` at the end of the stream.
    fn take_line(&mut self, read: std::io::Result<(usize, bool)>) -> Line {
        if matches!(read, Ok((_, true))) {
            self.raw.clear();
            return Line::Events(vec![oversized_line_hint()]);
        }
        if !matches!(read, Ok((n, false)) if n > 0) && self.raw.is_empty() {
            return Line::Eof;
        }
        let line = String::from_utf8_lossy(&self.raw);
        let events = self.backend.parse_line(&line);
        super::failure_record::note(self.failure_log.as_deref(), self.backend.provider(), &line, &events);
        for response in self.backend.take_responses() {
            self.feed.send(response);
        }
        self.raw.clear();
        Line::Events(events)
    }

    /// Complete the line from what the reader already holds, without waiting: `None` when
    /// no whole line is buffered. Most lines of a busy CLI arrive this way, so they skip the
    /// watchdog's timer and the `select!` that a read which has to wait needs.
    fn take_buffered(&mut self) -> Option<Line> {
        let buffered = self.reader.buffer();
        if buffered.is_empty() {
            return None;
        }
        if self.dropping {
            if let Some(end) = buffered.iter().position(|&b| b == b'\n') {
                std::pin::Pin::new(&mut self.reader).consume(end + 1);
                self.dropping = false;
                self.raw.clear();
                return Some(Line::Events(vec![oversized_line_hint()]));
            }
            let n = buffered.len();
            std::pin::Pin::new(&mut self.reader).consume(n);
            return None;
        }
        let end = buffered.iter().position(|&b| b == b'\n')?;
        let take = end + 1;
        if self.raw.len() + take > MAX_LINE_BYTES {
            self.raw.clear();
            std::pin::Pin::new(&mut self.reader).consume(take);
            return Some(Line::Events(vec![oversized_line_hint()]));
        }
        self.raw.extend_from_slice(&buffered[..take]);
        std::pin::Pin::new(&mut self.reader).consume(take);
        Some(self.take_line(Ok((1, false))))
    }

    /// The next line, under the idle watchdog. Once the answer is in, the CLI only has to
    /// exit: a short wait, not the full watchdog, so something it left running (a background
    /// shell, a monitor) cannot hold the session for minutes after the answer.
    async fn next_line(&mut self) -> Line {
        if let Some(line) = self.take_buffered() {
            return line;
        }
        let wait = if self.finished.is_some() { self.idle.min(AFTER_ANSWER_WAIT) } else { self.idle };
        let deadline = tokio::time::Instant::now() + wait;
        let backend = self.backend;
        loop {
            let Self { reader, raw, dropping, steer, .. } = &mut *self;
            let steer = steer.as_mut().map(|s| &mut *s.rx);
            let typed = tokio::select! {
                read = tokio::time::timeout_at(deadline, read_line_capped(reader, raw, dropping, MAX_LINE_BYTES)) => match read {
                    Ok(read) => return self.take_line(read),
                    Err(_) => return Line::Idle,
                },
                typed = next_steer(steer) => typed,
                () = side_tick(backend.has_side_questions()) => {
                    let asked = backend.side_questions();
                    if !asked.is_empty() {
                        return Line::Events(asked);
                    }
                    continue;
                }
            };
            self.steer_in(typed);
        }
    }

    /// Add a message the person typed to the running turn. Not once the answer is in: stdin is
    /// closing then, and the message stays with the person's queue to run as the next turn.
    fn steer_in(&mut self, text: String) {
        if self.finished.is_some() {
            return;
        }
        let Some(prepared) = self.steer.as_ref().and_then(|s| (s.prepare)(&text)) else { return };
        if let Some(line) = self.backend.steer_line(&prepared) {
            self.feed.send(format!("{line}\n"));
            self.sent.push_back((text, prepared));
        }
    }

    fn deliver(&mut self, event: Event) {
        if let Event::Plan(p) = &event {
            *self.plan = Some(p.clone());
        }
        (self.on_event)(&event);
    }

    /// Apply one event. Something to show goes to `held` while a question is pending and
    /// to `on_event` at once otherwise; what changes the wait comes back as a [`Signal`].
    fn absorb(&mut self, event: Event, held: Option<&mut Vec<Event>>) -> Option<Signal> {
        match event {
            Event::Finished(f) => {
                self.finished = Some(f);
                self.queue.clear();
                self.feed.close();
                Some(Signal::Finished)
            }
            Event::Failed { message } => Some(Signal::Failed(message)),
            Event::PermissionRequest(req) => {
                if self.finished.is_none() {
                    self.queue.push_back(Question::Permission(req));
                }
                None
            }
            Event::ElicitationRequest(req) => {
                if self.finished.is_none() {
                    self.queue.push_back(Question::Elicitation(req));
                }
                None
            }
            Event::QuestionRequest(req) => {
                if self.finished.is_none() {
                    self.queue.push_back(Question::Asked(req));
                }
                None
            }
            Event::PermissionWithdrawn { id } => {
                self.queue.retain(|q| q.id() != id);
                Some(Signal::Withdrawn(id))
            }
            Event::Steered(text) => {
                if let Some(at) = self.sent.iter().position(|(_, sent)| sent.trim() == text.trim()) {
                    if let Some((typed, _)) = self.sent.remove(at) {
                        match held {
                            Some(held) => held.push(Event::Steered(typed)),
                            None => self.deliver(Event::Steered(typed)),
                        }
                    }
                }
                None
            }
            shown => {
                match held {
                    Some(held) => held.push(shown),
                    None => self.deliver(shown),
                }
                None
            }
        }
    }

    /// Decide `req` while reading on. Its answer is written once, when the decision
    /// completes. A withdrawal of `req`, the result, a failure or the end of the stream
    /// drops the decision instead and tells the approver; nothing is written then. The wait
    /// is biased toward the decision, so the approver is always asked (its future polled once)
    /// before anything else the CLI printed is read: a CLI that asks and exits at once would
    /// otherwise have its question withdrawn without ever being asked.
    async fn ask(&mut self, req: Question) -> Asked {
        let approver = self.approver;
        let mut decision = req.ask(approver);
        let mut held: Vec<Event> = Vec::new();
        let mut ended: Option<Ended> = None;
        let answer = loop {
            let Self { reader, raw, dropping, steer, .. } = &mut *self;
            let steer = steer.as_mut().map(|s| &mut *s.rx);
            let line = tokio::select! {
                biased;
                d = &mut decision => break Some(d),
                read = read_line_capped(reader, raw, dropping, MAX_LINE_BYTES) => self.take_line(read),
                typed = next_steer(steer) => {
                    self.steer_in(typed);
                    continue;
                }
            };
            let Line::Events(events) = line else {
                ended = Some(Ended::Eof);
                break None;
            };
            let mut over = false;
            for event in events {
                match self.absorb(event, Some(&mut held)) {
                    Some(Signal::Failed(m)) => {
                        ended.get_or_insert(Ended::Failed(m));
                        over = true;
                    }
                    Some(Signal::Finished) => over = true,
                    Some(Signal::Withdrawn(id)) => over |= id == req.id(),
                    None => {}
                }
            }
            if over {
                break None;
            }
        };
        match answer {
            Some(d) => {
                let nobody = self.look_who_is_there();
                let line = match (&req, d) {
                    (Question::Permission(req), Reply::Permission(d)) => {
                        if matches!(&d, Decision::Deny { reason } if reason == NO_ONE_TO_ASK) {
                            self.denied_unasked.push(req.tool.clone());
                        }
                        self.left_out.extend(LeftOut::of(req, &d, nobody));
                        self.backend.permission_response(req, &d)
                    }
                    (Question::Elicitation(req), Reply::Elicitation(answer)) => {
                        if nobody && !matches!(answer, ElicitationAnswer::Accept(_)) {
                            self.left_out.push(LeftOut::question(&req.message));
                        }
                        self.backend.elicitation_response(req, &answer)
                    }
                    (Question::Asked(req), Reply::Answers(answers)) => {
                        if answers.iter().any(|a| matches!(a, Answer::PickYourself)) {
                            self.left_out.extend(req.questions.iter().map(|q| LeftOut::question(&q.text)));
                        }
                        self.backend.question_response(req, &answers)
                    }
                    _ => unreachable!("the question determines its reply type"),
                };
                if let Some(line) = line {
                    self.feed.send(format!("{line}\n"));
                }
            }
            None => {
                drop(decision);
                req.withdrawn(approver);
            }
        }
        for event in held {
            self.deliver(event);
        }
        ended.map_or(Asked::Over, Asked::Ended)
    }

    /// The answer is in while a message the CLI has not taken sits in its pipe: stop reading now,
    /// so the CLI is not given the time to start on it (see `run_child`).
    fn answer_left_a_message(&self) -> bool {
        self.finished.is_some() && !self.sent.is_empty()
    }

    /// The result of the stream so far, once it is over.
    fn conclude(&mut self) -> Ended {
        self.finished.take().map_or(Ended::Eof, Ended::Finished)
    }

    /// Whether nobody is there to answer, which the backend is told too.
    fn look_who_is_there(&self) -> bool {
        let unattended = self.approver.unattended();
        self.backend.set_unattended(unattended);
        unattended.unwrap_or(self.mode == Mode::Auto)
    }

    pub(super) async fn run(&mut self) -> Result<Ended, Idle> {
        self.look_who_is_there();
        'read: loop {
            let events = match self.next_line().await {
                Line::Events(events) => events,
                Line::Eof => break,
                Line::Idle if self.finished.is_some() => break,
                Line::Idle => return Err(Idle),
            };
            for event in events {
                if let Some(Signal::Failed(message)) = self.absorb(event, None) {
                    return Ok(Ended::Failed(message));
                }
            }
            if self.answer_left_a_message() {
                break;
            }
            while let Some(req) = self.queue.pop_front() {
                match self.ask(req).await {
                    Asked::Over if self.answer_left_a_message() => break 'read,
                    Asked::Over => {}
                    Asked::Ended(Ended::Failed(m)) => return Ok(Ended::Failed(m)),
                    Asked::Ended(_) => return Ok(self.conclude()),
                }
            }
        }
        Ok(self.conclude())
    }
}

/// Read up to `\n` (or EOF) into `raw`, capping buffered bytes at `cap`. When a single line
/// exceeds `cap`, `raw` is cleared, excess bytes are drained until the next `\n`, and the
/// returned flag is `true` so callers can emit a diagnostic hint.
async fn read_line_capped<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    raw: &mut Vec<u8>,
    dropping: &mut bool,
    cap: usize,
) -> std::io::Result<(usize, bool)> {
    let mut total_read = 0usize;
    loop {
        let buf = reader.fill_buf().await?;
        if buf.is_empty() {
            let dropped = *dropping;
            if dropped {
                *dropping = false;
                raw.clear();
            }
            return Ok((total_read, dropped));
        }
        if *dropping {
            if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                let consumed = pos + 1;
                std::pin::Pin::new(&mut *reader).consume(consumed);
                *dropping = false;
                raw.clear();
                return Ok((total_read + consumed, true));
            }
            let n = buf.len();
            std::pin::Pin::new(&mut *reader).consume(n);
            total_read += n;
            continue;
        }
        let newline = buf.iter().position(|&b| b == b'\n');
        let take = newline.map_or(buf.len(), |pos| pos + 1);
        if raw.len() + take > cap {
            raw.clear();
            std::pin::Pin::new(&mut *reader).consume(take);
            if newline.is_some() {
                return Ok((total_read + take, true));
            }
            *dropping = true;
            total_read += take;
            continue;
        }
        raw.extend_from_slice(&buf[..take]);
        std::pin::Pin::new(&mut *reader).consume(take);
        total_read += take;
        if newline.is_some() {
            return Ok((total_read, false));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn oversized_line_is_drained_and_subsequent_lines_still_read() {
        let mut data = b"ok1\n".to_vec();
        data.extend(std::iter::repeat_n(b'x', 100));
        data.push(b'\n');
        data.extend_from_slice(b"ok2\n");
        let mut reader = BufReader::with_capacity(16, std::io::Cursor::new(data));
        let (mut raw, mut dropping) = (Vec::new(), false);

        let (n, dropped) = read_line_capped(&mut reader, &mut raw, &mut dropping, 32).await.unwrap();
        assert_eq!((n, dropped), (4, false));
        assert_eq!(raw, b"ok1\n");
        raw.clear();

        let (n, dropped) = read_line_capped(&mut reader, &mut raw, &mut dropping, 32).await.unwrap();
        assert_eq!((n, dropped), (101, true));
        assert!(raw.is_empty());
        assert!(!dropping);

        let (n, dropped) = read_line_capped(&mut reader, &mut raw, &mut dropping, 32).await.unwrap();
        assert_eq!((n, dropped), (4, false));
        assert_eq!(raw, b"ok2\n");
        raw.clear();

        let (n, dropped) = read_line_capped(&mut reader, &mut raw, &mut dropping, 32).await.unwrap();
        assert_eq!((n, dropped), (0, false));
        assert!(raw.is_empty());
    }

    #[tokio::test]
    async fn oversized_line_at_eof_without_newline_resets_dropping_cleanly() {
        let data = vec![b'x'; 100];
        let mut reader = BufReader::with_capacity(16, std::io::Cursor::new(data));
        let (mut raw, mut dropping) = (Vec::new(), false);
        let (n, dropped) = read_line_capped(&mut reader, &mut raw, &mut dropping, 32).await.unwrap();
        assert_eq!((n, dropped), (100, true));
        assert!(raw.is_empty());
        assert!(!dropping);
    }

    struct EchoBackend;

    impl Backend for EchoBackend {
        fn provider(&self) -> crate::ProviderId {
            crate::ProviderId::Claude
        }

        fn command(&self, _req: &crate::TurnRequest) -> tokio::process::Command {
            tokio::process::Command::new("true")
        }

        fn parse_line(&self, line: &str) -> Vec<Event> {
            let trimmed = line.trim();
            if trimmed.is_empty() { vec![] } else { vec![Event::Text(trimmed.to_string())] }
        }

        fn classify_error(&self, _message: &str) -> crate::ErrorKind {
            crate::ErrorKind::Other
        }
    }

    #[tokio::test]
    async fn pump_emits_hint_when_oversized_line_is_skipped() {
        for buf_cap in [4096, MAX_LINE_BYTES + 1024] {
            let mut data = b"before\n".to_vec();
            data.extend(std::iter::repeat_n(b'x', MAX_LINE_BYTES + 64));
            data.push(b'\n');
            data.extend_from_slice(b"after\n");

            let backend = EchoBackend;
            let approver = crate::application::ports::NoApprover;
            let mut events = Vec::new();
            let mut on_event = |e: &Event| events.push(e.clone());
            let mut plan = None;
            let mut feed = StdinFeed::start(None, None, false);
            let mut pump = Pump {
                failure_log: None,
                backend: &backend,
                reader: BufReader::with_capacity(buf_cap, std::io::Cursor::new(data)),
                raw: Vec::new(),
                dropping: false,
                idle: Duration::from_secs(5),
                on_event: &mut on_event,
                plan: &mut plan,
                approver: &approver,
                feed: &mut feed,
                finished: None,
                queue: VecDeque::new(),
                steer: None,
                sent: VecDeque::new(),
                denied_unasked: Vec::new(),
                mode: Mode::Edit,
                left_out: Vec::new(),
            };
            let ended = pump.run().await;
            assert!(matches!(ended, Ok(Ended::Eof)));
            assert!(events.iter().any(|e| matches!(e, Event::Text(t) if t == "before")));
            assert!(events.iter().any(|e| matches!(e, Event::Text(t) if t == "after")));
            assert!(
                events.iter().any(|e| matches!(e, Event::Hint(h) if h.contains("oversized") && h.contains("16 MiB"))),
                "expected diagnostic Hint for oversized line (buf_cap={buf_cap}), got {events:?}"
            );
        }
    }
}
