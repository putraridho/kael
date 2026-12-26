//! The daemon side of `kael party`: one task per project folder, its turns run here, every
//! event sent to every terminal. Closing a terminal stops nothing (R1). One queue and one
//! worker per task run messages one at a time, in arrival order (R6).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use kael_approval::domain::mode::Mode;
use kael_orchestration::application::ports::BoxFut;
use kael_orchestration::interface::mcp::daemon::{PartyDoor, PartyHello, PartyRead, PartyWrite};
use kael_routing::domain::decide::Pin;
use kael_session::domain::turn_status::TurnStatus;
use kael_shared::domain::audit::Surface;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, OnceCell};

use crate::application::cancel::Cancel;
use crate::application::engine::Engine;
use crate::application::party_feed::{Clock, TaskFeed};
use crate::application::party_ui::PartyUi;
use crate::application::ports::Ui;
use crate::domain::party_event::{PartyCommand, PartyEvent, PartyLine};
use crate::infrastructure::party_wire::{parse_command, write_line};

/// The engine, or a fake in tests.
pub trait TurnRunner: Send {
    fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)>;
}

impl TurnRunner for Engine {
    fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
        Box::pin(async move {
            let report = self.run_cancellable(prompt, ui, cancel).await;
            let text = if report.status == TurnStatus::Answered { report.text } else { report.message };
            (report.status, text)
        })
    }
}

pub type MakeRunner = Arc<dyn Fn(PathBuf, Mode) -> BoxFut<'static, Box<dyn TurnRunner>> + Send + Sync>;

pub fn engine_runner() -> MakeRunner {
    Arc::new(|dir, mode| {
        Box::pin(async move {
            let built = crate::infrastructure::desktop_engine::build_desktop_engine(dir, mode, false, Pin::Auto, true).await;
            Box::new(built.engine.with_surface(Surface::Party)) as Box<dyn TurnRunner>
        })
    })
}

pub fn status_word(status: TurnStatus) -> &'static str {
    match status {
        TurnStatus::Answered => "answered",
        TurnStatus::NoRoute => "no_route",
        TurnStatus::Failed => "failed",
        TurnStatus::Cancelled => "cancelled",
    }
}

struct Queued {
    id: u64,
    text: String,
    cancel: Cancel,
}

struct PartyTask {
    key: String,
    dir: PathBuf,
    mode: Mode,
    feed: Arc<TaskFeed>,
    /// Held while the user event is pushed and queued, so feed order matches run order.
    queue: Mutex<mpsc::UnboundedSender<Queued>>,
    pending: Mutex<Vec<(u64, Cancel)>>,
    queued: AtomicU64,
    /// Turns queued or running; keeps the daemon up.
    working: AtomicUsize,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl PartyTask {
    fn start(key: String, dir: PathBuf, mode: Mode, clock: Clock, runner: Box<dyn TurnRunner>) -> Arc<Self> {
        let (tx, rx) = mpsc::unbounded_channel();
        let feed = Arc::new(TaskFeed::new(key.clone(), clock));
        let task = Arc::new(Self { key, dir, mode, feed, queue: Mutex::new(tx), pending: Mutex::default(), queued: AtomicU64::new(0), working: AtomicUsize::new(0) });
        tokio::spawn(work(task.clone(), runner, rx));
        task
    }

    fn send(&self, text: String) -> u64 {
        let queue = lock(&self.queue);
        let n = self.feed.push(PartyEvent::User { text: text.clone() });
        let (id, cancel) = (self.queued.fetch_add(1, Ordering::SeqCst), Cancel::new());
        lock(&self.pending).push((id, cancel.clone()));
        self.working.fetch_add(1, Ordering::SeqCst);
        if queue.send(Queued { id, text, cancel }).is_err() {
            self.forget(id);
            self.working.fetch_sub(1, Ordering::SeqCst);
        }
        n
    }

    /// Stops the running turn and the queued ones.
    fn stop(&self) -> bool {
        let pending = lock(&self.pending);
        for (_, cancel) in pending.iter() {
            cancel.cancel();
        }
        !pending.is_empty()
    }

    fn forget(&self, id: u64) {
        lock(&self.pending).retain(|(at, _)| *at != id);
    }

    fn joined_line(&self, first: u64, last: u64) -> PartyLine {
        PartyLine::Joined { task: self.key.clone(), dir: self.dir.display().to_string(), mode: self.mode.name().into(), first, last, terminals: self.feed.terminals() }
    }
}

async fn work(task: Arc<PartyTask>, mut runner: Box<dyn TurnRunner>, mut queue: mpsc::UnboundedReceiver<Queued>) {
    let answers = Arc::new(AtomicU64::new(0));
    let mut turns = 0;
    while let Some(Queued { id, text, cancel }) = queue.recv().await {
        /// Counts the turn back and takes it out of the pending ones however it ends,
        /// even if the runner panics: a dead turn must not keep the daemon up for ever.
        struct Done<'a>(&'a PartyTask, u64);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.0.forget(self.1);
                self.0.working.fetch_sub(1, Ordering::SeqCst);
            }
        }
        let done = Done(&task, id);
        if cancel.is_cancelled() {
            task.feed.push(PartyEvent::Note { text: "Stopped before it started.".into() });
        } else {
            turns += 1;
            task.feed.push(PartyEvent::TurnStarted { turn: turns });
            let mut ui = PartyUi::new(task.feed.clone(), answers.clone());
            let (status, said) = runner.run(&text, &mut ui, &cancel).await;
            task.feed.push(PartyEvent::TurnEnded { turn: turns, status: status_word(status).into(), text: said });
        }
        drop(done);
    }
}

/// Clones share the tasks.
#[derive(Clone)]
pub struct PartyHost {
    inner: Arc<HostInner>,
}

struct HostInner {
    make: MakeRunner,
    clock: Clock,
    tasks: Mutex<HashMap<PathBuf, Arc<OnceCell<Arc<PartyTask>>>>>,
    next: AtomicU64,
}

impl PartyHost {
    pub fn new(make: MakeRunner, clock: Clock) -> Self {
        Self { inner: Arc::new(HostInner { make, clock, tasks: Mutex::default(), next: AtomicU64::new(1) }) }
    }

    pub fn real() -> Self {
        let clock: Clock = Arc::new(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64));
        Self::new(engine_runner(), clock)
    }

    /// Two terminals that ask at once share one task.
    async fn task_for(&self, dir: PathBuf, asked: Option<String>, mode: Mode) -> Arc<PartyTask> {
        let inner = &self.inner;
        let cell = lock(&inner.tasks).entry(dir.clone()).or_default().clone();
        cell.get_or_init(|| async {
            let key = asked.unwrap_or_else(|| format!("party-{}-{}", std::process::id(), inner.next.fetch_add(1, Ordering::SeqCst)));
            let runner = (inner.make)(dir.clone(), mode).await;
            PartyTask::start(key, dir, mode, inner.clock.clone(), runner)
        })
        .await
        .clone()
    }

    fn all(&self) -> Vec<Arc<PartyTask>> {
        lock(&self.inner.tasks).values().filter_map(|cell| cell.get().cloned()).collect()
    }
}

impl PartyDoor for PartyHost {
    fn serve(&self, dir: PathBuf, task: Option<String>, hello: PartyHello, read: PartyRead, write: PartyWrite) -> BoxFut<'static, ()> {
        let host = self.clone();
        Box::pin(async move { host.serve_terminal(dir, task, hello, read, write).await })
    }

    fn busy(&self) -> usize {
        self.all().iter().map(|t| t.working.load(Ordering::SeqCst)).sum()
    }
}

impl PartyHost {
    async fn serve_terminal(&self, dir: PathBuf, asked: Option<String>, hello: PartyHello, read: PartyRead, mut write: PartyWrite) {
        let mode = hello.mode.parse().unwrap_or(Mode::Ask);
        let task = self.task_for(dir, asked, mode).await;
        let mut joined = task.feed.join(hello.after);
        // One exit path, so a terminal that leaves early is still counted out.
        let mut ok = send(&mut write, &task.joined_line(joined.first, joined.last)).await.is_ok();
        for missed in std::mem::take(&mut joined.missed) {
            if !ok {
                break;
            }
            ok = send(&mut write, &PartyLine::Event(missed)).await.is_ok();
        }
        if ok {
            task.feed.push(PartyEvent::Terminals { count: task.feed.terminals() });
            let mut lines = read.lines();
            loop {
                tokio::select! {
                    event = joined.live.recv() => match event {
                        Some(event) => if send(&mut write, &PartyLine::Event(event)).await.is_err() { break },
                        None => break,
                    },
                    line = lines.next_line() => match line {
                        Ok(Some(line)) => {
                            let Some(answer) = handle(&task, &line) else { continue };
                            if send(&mut write, &answer).await.is_err() {
                                break;
                            }
                        }
                        _ => break,
                    },
                }
            }
        }
        drop(joined);
        task.feed.push(PartyEvent::Terminals { count: task.feed.terminals() });
    }
}

fn handle(task: &PartyTask, line: &str) -> Option<PartyLine> {
    Some(match parse_command(line)? {
        PartyCommand::Send { id, text } if text.trim().is_empty() => PartyLine::Refused { id, why: "the message is empty".into() },
        PartyCommand::Send { id, text } => PartyLine::Ack { id, n: task.send(text) },
        PartyCommand::Stop { id } if task.stop() => PartyLine::Ack { id, n: task.feed.last() },
        PartyCommand::Stop { id } => PartyLine::Refused { id, why: "nothing is running".into() },
    })
}

async fn send(write: &mut PartyWrite, line: &PartyLine) -> std::io::Result<()> {
    let mut text = write_line(line);
    text.push('\n');
    write.write_all(text.as_bytes()).await?;
    write.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    use kael_backend::Event;
    use serde_json::Value;
    use tokio::io::BufReader;
    use tokio::net::{TcpListener, TcpStream};

    use crate::domain::party_event::Numbered;
    use crate::infrastructure::party_wire::{parse_line, write_command};

    struct Pieces {
        gap: Duration,
        runs: Arc<AtomicUsize>,
    }

    impl TurnRunner for Pieces {
        fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
            Box::pin(async move {
                self.runs.fetch_add(1, Ordering::SeqCst);
                if prompt == "boom" {
                    panic!("the provider died");
                }
                let answer = format!("You said: {prompt}.");
                let pieces: Vec<String> = answer.split_inclusive(' ').map(String::from).collect();
                for piece in pieces {
                    tokio::select! {
                        _ = tokio::time::sleep(self.gap) => {}
                        _ = cancel.cancelled() => return (TurnStatus::Cancelled, "Stopped.".into()),
                    }
                    ui.event(&Event::TextDelta(piece));
                }
                ui.event(&Event::Text(answer.clone()));
                (TurnStatus::Answered, answer)
            })
        }
    }

    struct Daemon {
        host: PartyHost,
        port: u16,
        runs: Arc<AtomicUsize>,
    }

    async fn daemon(gap: Duration) -> Daemon {
        let runs = Arc::new(AtomicUsize::new(0));
        let made = runs.clone();
        let make: MakeRunner = Arc::new(move |_, _| {
            let runs = made.clone();
            Box::pin(async move { Box::new(Pieces { gap, runs }) as Box<dyn TurnRunner> })
        });
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::new(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let door = host.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (read, write) = stream.into_split();
                tokio::spawn(door.serve(PathBuf::from("/repo"), None, PartyHello { after: 0, mode: "auto".into() }, BufReader::new(read), write));
            }
        });
        Daemon { host, port, runs }
    }

    struct Terminal {
        write: tokio::net::tcp::OwnedWriteHalf,
        lines: tokio::io::Lines<BufReader<tokio::net::tcp::OwnedReadHalf>>,
        seen: Vec<PartyLine>,
    }

    impl Terminal {
        async fn open(port: u16) -> Self {
            let (read, write) = TcpStream::connect(("127.0.0.1", port)).await.unwrap().into_split();
            let mut terminal = Self { write, lines: BufReader::new(read).lines(), seen: Vec::new() };
            terminal.next().await;
            terminal
        }

        async fn send(&mut self, command: &PartyCommand) {
            self.write.write_all(format!("{}\n", write_command(command)).as_bytes()).await.unwrap();
        }

        async fn next(&mut self) -> PartyLine {
            let text = tokio::time::timeout(Duration::from_secs(5), self.lines.next_line()).await.expect("a line in time").unwrap().expect("the daemon stays");
            let line = parse_line(&text).unwrap_or_else(|| panic!("not a party line: {text}"));
            self.seen.push(line.clone());
            line
        }

        async fn until_turn_ended(&mut self, turn: u64) {
            loop {
                if let PartyLine::Event(Numbered { event: PartyEvent::TurnEnded { turn: t, .. }, .. }) = self.next().await {
                    if t == turn {
                        return;
                    }
                }
            }
        }

        /// Without terminal counts: they differ by when each joined.
        fn events(&self) -> Vec<Numbered> {
            self.seen.iter().filter_map(|l| match l { PartyLine::Event(e) if !matches!(e.event, PartyEvent::Terminals { .. }) => Some(e.clone()), _ => None }).collect()
        }

        fn drawn(&self) -> String {
            let mut answers: Vec<(u64, String)> = Vec::new();
            for e in self.events() {
                match e.event {
                    PartyEvent::TextDelta { answer, text } => match answers.iter_mut().find(|(a, _)| *a == answer) {
                        Some((_, drawn)) => drawn.push_str(&text),
                        None => answers.push((answer, text)),
                    },
                    PartyEvent::Text { answer, text } => match answers.iter_mut().find(|(a, _)| *a == answer) {
                        Some((_, drawn)) => *drawn = text,
                        None => answers.push((answer, text)),
                    },
                    _ => {}
                }
            }
            answers.into_iter().map(|(_, t)| t).collect::<Vec<_>>().join("\n")
        }
    }

    #[tokio::test]
    async fn two_terminals_get_one_turn_with_the_same_events_and_the_same_numbers() {
        let d = daemon(Duration::from_millis(5)).await;
        let (mut a, mut b) = (Terminal::open(d.port).await, Terminal::open(d.port).await);
        a.send(&PartyCommand::Send { id: "c1".into(), text: "hello there".into() }).await;
        a.until_turn_ended(1).await;
        b.until_turn_ended(1).await;
        assert!(a.seen.iter().any(|l| matches!(l, PartyLine::Ack { id, .. } if id == "c1")), "the sender got its ack");
        assert!(!b.seen.iter().any(|l| matches!(l, PartyLine::Ack { .. })), "an ack goes to the sender only");
        assert_eq!(a.events(), b.events(), "the same events, numbers and times");
        let numbers: Vec<u64> = a.events().iter().map(|e| e.n).collect();
        assert!(numbers.windows(2).all(|w| w[0] < w[1]), "in number order: {numbers:?}");
        assert!(a.events().iter().filter(|e| matches!(e.event, PartyEvent::TextDelta { .. })).count() >= 3, "it streamed in pieces");
        assert_eq!(a.drawn(), "You said: hello there.");
        assert_eq!(b.drawn(), a.drawn());
    }

    #[tokio::test]
    async fn a_terminal_that_joins_halfway_ends_with_the_same_text_nothing_missing_nothing_twice() {
        let d = daemon(Duration::from_millis(30)).await;
        let mut a = Terminal::open(d.port).await;
        a.send(&PartyCommand::Send { id: "c1".into(), text: "one two three four five six".into() }).await;
        loop {
            if let PartyLine::Event(Numbered { event: PartyEvent::TextDelta { .. }, .. }) = a.next().await {
                break;
            }
        }
        let mut late = Terminal::open(d.port).await;
        a.until_turn_ended(1).await;
        late.until_turn_ended(1).await;
        let numbers: Vec<u64> = late.events().iter().map(|e| e.n).collect();
        let mut unique = numbers.clone();
        unique.dedup();
        assert_eq!(numbers, unique, "no event twice");
        assert!(numbers.windows(2).all(|w| w[0] < w[1]), "in order: {numbers:?}");
        assert_eq!(late.drawn(), a.drawn(), "the late terminal ends with the same text");
        assert_eq!(late.drawn(), "You said: one two three four five six.");
    }

    #[tokio::test]
    async fn closing_a_terminal_mid_answer_stops_nothing_and_the_other_gets_to_the_end() {
        let d = daemon(Duration::from_millis(30)).await;
        let (mut a, mut b) = (Terminal::open(d.port).await, Terminal::open(d.port).await);
        a.send(&PartyCommand::Send { id: "c1".into(), text: "keep going without me".into() }).await;
        loop {
            if let PartyLine::Event(Numbered { event: PartyEvent::TextDelta { .. }, .. }) = a.next().await {
                break;
            }
        }
        drop(a);
        b.until_turn_ended(1).await;
        assert_eq!(b.drawn(), "You said: keep going without me.");
        assert!(b.events().iter().any(|e| matches!(&e.event, PartyEvent::TurnEnded { status, .. } if status == "answered")));
    }

    #[tokio::test]
    async fn messages_from_two_terminals_run_one_turn_at_a_time_in_the_order_they_arrived() {
        let d = daemon(Duration::from_millis(5)).await;
        let (mut a, mut b) = (Terminal::open(d.port).await, Terminal::open(d.port).await);
        a.send(&PartyCommand::Send { id: "a1".into(), text: "first".into() }).await;
        a.next().await;
        b.send(&PartyCommand::Send { id: "b1".into(), text: "second".into() }).await;
        a.until_turn_ended(2).await;
        let order: Vec<String> = a.events().into_iter().filter_map(|e| match e.event {
            PartyEvent::User { text } => Some(format!("user:{text}")),
            PartyEvent::TurnStarted { turn } => Some(format!("start:{turn}")),
            PartyEvent::TurnEnded { turn, .. } => Some(format!("end:{turn}")),
            _ => None,
        }).collect();
        let at = |what: &str| order.iter().position(|o| o == what).unwrap_or_else(|| panic!("no {what} in {order:?}"));
        assert!(at("user:first") < at("user:second"), "messages in the order they arrived: {order:?}");
        assert!(at("user:first") < at("start:1") && at("start:1") < at("end:1") && at("end:1") < at("start:2") && at("start:2") < at("end:2"), "one turn at a time: {order:?}");
        assert_eq!(a.drawn(), "You said: first.\nYou said: second.");
        assert_eq!(d.runs.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn stop_ends_the_running_turn_and_the_queued_one_and_nothing_running_is_refused() {
        let d = daemon(Duration::from_millis(50)).await;
        let mut a = Terminal::open(d.port).await;
        a.send(&PartyCommand::Send { id: "c1".into(), text: "a long one with many many words".into() }).await;
        a.send(&PartyCommand::Send { id: "c2".into(), text: "queued".into() }).await;
        loop {
            if let PartyLine::Event(Numbered { event: PartyEvent::TextDelta { .. }, .. }) = a.next().await {
                break;
            }
        }
        a.send(&PartyCommand::Stop { id: "s1".into() }).await;
        a.until_turn_ended(1).await;
        let ended = a.events().into_iter().find_map(|e| match e.event { PartyEvent::TurnEnded { status, .. } => Some(status), _ => None });
        assert_eq!(ended.as_deref(), Some("cancelled"));
        loop {
            if let PartyLine::Event(Numbered { event: PartyEvent::Note { text }, .. }) = a.next().await {
                assert_eq!(text, "Stopped before it started.");
                break;
            }
        }
        assert_eq!(d.runs.load(Ordering::SeqCst), 1, "the queued message never ran");
        for _ in 0..100 {
            if PartyDoor::busy(&d.host) == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(PartyDoor::busy(&d.host), 0, "nothing keeps the daemon up any more");
        a.send(&PartyCommand::Stop { id: "s2".into() }).await;
        loop {
            if let PartyLine::Refused { id, why } = a.next().await {
                assert_eq!((id.as_str(), why.as_str()), ("s2", "nothing is running"));
                break;
            }
        }
    }

    #[tokio::test]
    async fn a_panicking_turn_is_counted_back_and_does_not_wedge_the_task() {
        let d = daemon(Duration::from_millis(5)).await;
        let mut a = Terminal::open(d.port).await;
        a.send(&PartyCommand::Send { id: "c1".into(), text: "boom".into() }).await;
        loop {
            if let PartyLine::Event(Numbered { event: PartyEvent::TurnStarted { .. }, .. }) = a.next().await {
                break;
            }
        }
        for _ in 0..100 {
            if PartyDoor::busy(&d.host) == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(PartyDoor::busy(&d.host), 0, "the panicked turn no longer keeps the daemon up");
        // A later stop finds nothing running, instead of acking a ghost for ever.
        a.send(&PartyCommand::Stop { id: "s1".into() }).await;
        loop {
            if let PartyLine::Refused { id, why } = a.next().await {
                assert_eq!((id.as_str(), why.as_str()), ("s1", "nothing is running"));
                break;
            }
        }
    }

    #[tokio::test]
    async fn the_host_is_busy_while_a_turn_runs_and_an_empty_message_is_refused() {
        let d = daemon(Duration::from_millis(40)).await;
        let mut a = Terminal::open(d.port).await;
        a.send(&PartyCommand::Send { id: "e".into(), text: "   ".into() }).await;
        loop {
            match a.next().await {
                PartyLine::Refused { id, why } => {
                    assert_eq!((id.as_str(), why.as_str()), ("e", "the message is empty"));
                    break;
                }
                PartyLine::Ack { .. } => panic!("an empty message was accepted"),
                _ => {}
            }
        }
        a.send(&PartyCommand::Send { id: "c1".into(), text: "work".into() }).await;
        while !matches!(a.next().await, PartyLine::Ack { .. }) {}
        assert_eq!(PartyDoor::busy(&d.host), 1);
        a.until_turn_ended(1).await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(PartyDoor::busy(&d.host), 0);
    }

    #[tokio::test]
    async fn the_joined_line_names_the_task_folder_and_mode_and_a_line_that_is_no_command_is_skipped() {
        let d = daemon(Duration::from_millis(1)).await;
        let (read, mut write) = TcpStream::connect(("127.0.0.1", d.port)).await.unwrap().into_split();
        let mut lines = BufReader::new(read).lines();
        let first: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!((first["type"].as_str(), first["dir"].as_str(), first["mode"].as_str()), (Some("joined"), Some("/repo"), Some("auto")));
        assert!(first["task"].as_str().is_some_and(|t| t.starts_with("party-")));
        write.write_all(b"not json\n{\"v\":1,\"type\":\"later\"}\n").await.unwrap();
        write.write_all(format!("{}\n", write_command(&PartyCommand::Stop { id: "s".into() })).as_bytes()).await.unwrap();
        loop {
            let line = parse_line(&lines.next_line().await.unwrap().unwrap()).unwrap();
            if let PartyLine::Refused { id, .. } = line {
                assert_eq!(id, "s", "the junk lines were skipped, the stop after them answered");
                break;
            }
        }
    }
}
