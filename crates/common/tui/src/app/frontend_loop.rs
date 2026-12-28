//! The interactive loop: keys, the session's messages and a timer in, the screen out.
//!
//! The session ([`Repl`]) runs each line on a task of its own, so the screen keeps reading
//! keys while a turn works: typing queues the next message, Esc and Ctrl-C stop the turn,
//! and approvals are answered on a card. Between lines the session comes back here.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossterm::event::{Event, EventStream, KeyCode, KeyEventKind, KeyModifiers};
use futures_util::StreamExt;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::{Interval, MissedTickBehavior};

use crate::app::screen_state::{Action, App};
use crate::input::history::History;
use crate::tty::frontend_screen::Screen;
use crate::tty::title::{status_clear, status_sequence, title_sequence, Activity};
use crate::views::frontend_view as view;

use crate::console::front::FrontMsg;
use crate::input::line_editor as lineedit;
use crate::repl::session::{Flow, Repl};
use crate::render::Style;

mod actions;
pub(crate) mod agents;
mod beside;
mod call_back;
mod desk;
mod names;
mod signal;
pub(crate) mod status;
pub(super) mod tty_io;
mod turn;
#[cfg(test)]
mod tests;

use actions::carry_out;
use agents::{catch_up, read_agent_view};
use beside::Beside;
use status::{provider_chips, refresh, route_label, team_done_text, worker_chips};
use tty_io::{draw, fullscreen_wanted, keys_off, keys_on, term_env, width, KeyModes, FULLSCREEN};
use turn::{start, Done, Stops};

/// The timer while only the running workers' clocks (whole seconds) change.
const SLOW_TICK: Duration = Duration::from_millis(250);
/// How often the registry is read between turns, whatever wakes the loop (a key, a tick).
const WORKERS_IDLE_EVERY: Duration = Duration::from_millis(500);
/// How often the saved plan readings are read while a turn runs, so PLANS moves with the turn.
const PLANS_LIVE_EVERY: Duration = Duration::from_millis(1000);

/// How often an idle terminal looks at an open plan, which Turnout may change in the same
/// conversation.
const PLAN_IDLE_EVERY: Duration = Duration::from_secs(1);

/// What the loop needs besides the session.
pub struct Options {
    pub style: Style,
    /// `<state dir>/history`, when there is a state folder.
    pub history: Option<PathBuf>,
}

/// The next key or paste, or `None` while the terminal belongs to a command.
async fn next_event(events: &mut Option<EventStream>) -> Option<std::io::Result<Event>> {
    match events {
        Some(stream) => stream.next().await,
        None => std::future::pending().await,
    }
}

/// The next frame: on the frame-rate timer while something animates, else on the slow one.
async fn next_tick(fast: &mut Interval, slow: &mut Interval, animating: bool) {
    if animating {
        fast.tick().await;
    } else {
        slow.tick().await;
    }
}

/// A fresh tick timer every `period` that, after a pause, waits a period instead of replaying
/// every tick it missed.
fn timer(period: Duration) -> Interval {
    let mut t = tokio::time::interval(period);
    t.set_missed_tick_behavior(MissedTickBehavior::Skip);
    t
}

/// The running line, or never.
async fn finished(task: &mut Option<JoinHandle<Done>>) -> Option<Done> {
    match task {
        Some(handle) => {
            let done = handle.await.ok();
            *task = None;
            done
        }
        None => std::future::pending().await,
    }
}

/// Apply already-reported queue changes before a key can take a message back for editing.
/// Read the workers again, and the one being watched: its steps, and while it runs, that the
/// person is watching it and what it asks them. Both the idle loop and the timer call this, so
/// whichever reads the workers also reads the view.
fn read_workers(app: &mut App, state_dir: Option<&std::path::Path>, project: &std::path::Path, last_input: Instant) {
    app.background_pgids.retain(|b| kael_backend::process_group_alive(b.pgid));
    let (workers, collected) = worker_chips(state_dir, project, app.conversation.as_deref(), app.team_since_ms(), app.taken_up.as_ref());
    app.set_workers(workers, Instant::now());
    app.collected = collected;
    call_back::read(app, state_dir);
    desk::read(app, state_dir);
    let conversation = app.conversation.clone();
    app.plan_panel.read(conversation.as_deref());
    let running = app.worker_view.as_ref().is_some_and(|v| app.workers.iter().any(|w| w.id == v.id && w.running));
    if let (Some(view), Some(state)) = (app.worker_view.as_mut(), state_dir) {
        view.steps = kael_orchestration::infrastructure::worker_file::worker_steps(state, &view.id);
        view.question = None;
        if running {
            kael_orchestration::infrastructure::worker_pilot_file::watching(state, &view.id);
            view.question = kael_orchestration::infrastructure::worker_pilot_file::question(state, &view.id).filter(|q| app.agent_answered.get(&view.id) != Some(q));
        }
    }
    let here = last_input.elapsed() < agents::AWAY_AFTER;
    read_agent_view(app, state_dir, project, here);
}

fn key_after_updates(app: &mut App, rx: &mut mpsc::UnboundedReceiver<FrontMsg>, key: crossterm::event::KeyEvent, now: Instant) -> Vec<Action> {
    let mut actions = Vec::new();
    while let Ok(msg) = rx.try_recv() {
        actions.extend(app.on_front(msg));
    }
    actions.extend(app.on_key(key, now));
    actions
}

/// The folder's last saved session, for the welcome: its title and how long ago it was used.
fn last_session(repl: &Repl) -> Option<(String, String)> {
    let (title, saved_ms) = repl.engine.first_resumable()?;
    let ago = crate::views::status_facts::startup::human_ago(kael_shared::infrastructure::jsonl_log::now_ms().saturating_sub(saved_ms));
    Some((title, ago))
}

/// Run the interactive session until the person quits. Returns the exit code.
pub async fn run(repl: Repl, mut rx: mpsc::UnboundedReceiver<FrontMsg>, opts: Options) -> i32 {
    let style = opts.style;
    FULLSCREEN.store(fullscreen_wanted(), std::sync::atomic::Ordering::SeqCst);
    let _modes = match keys_on() {
        Ok(()) => KeyModes,
        Err(e) => {
            repl.console.err(&format!("kael: cannot read keys from this terminal: {e}"));
            return 1;
        }
    };
    let mut repl = repl;
    let workers_outlive_turns = kael_orchestration::interface::mcp::compose::daemon_on(kael_shared::infrastructure::env_file::lookup("JEV_DELEGATE_DAEMON").as_deref());
    repl.engine.set_calls_back(workers_outlive_turns);
    let console = repl.console.clone();
    let project = repl.engine.dir().to_path_buf();
    let state_dir = repl.state_dir().map(std::path::Path::to_path_buf);
    let mut workers_read: Option<Instant> = None;
    let mut plans_read: Option<Instant> = None;
    let tracked = lineedit::completion::tracked_files(&project);
    let mut app = App::new(project.clone(), History::load(opts.history.as_deref()), repl.engine.mode(), route_label(&repl), tracked);
    app.fullscreen = FULLSCREEN.load(std::sync::atomic::Ordering::SeqCst);
    app.workers_outlive_turns = workers_outlive_turns;
    app.opened_ms = kael_shared::infrastructure::jsonl_log::now_ms();
    app.motion = crate::render::motion::Motion::for_style(style);
    refresh(&mut app, &repl);
    app.last_session = last_session(&repl);
    let (keymap, problems) = crate::input::keymap::load();
    app.keymap = keymap;

    app.plan_panel.store = repl.engine.plan_store();

    let mut screen = Screen::new(std::io::stdout(), style.enabled);
    for problem in &problems {
        report_problem(&mut screen, &mut app, problem, style);
    }
    let mut events = Some(EventStream::new());
    let (stop_tx, stop_rx) = mpsc::unbounded_channel();
    let mut idle: Option<(Repl, Stops)> = Some((repl, Stops(stop_rx)));
    let mut task: Option<JoinHandle<Done>> = None;
    let mut beside = Beside::default();
    let mut calling_back = false;
    let mut cut_off = false;
    let mut late = Vec::new();
    let mut tick = timer(term_env().tick(crate::render::motion::FRAME));
    let mut slow_tick = timer(SLOW_TICK);
    let mut last_width = width();
    let mut answer_seen: Option<String> = idle.as_ref().and_then(|(r, _)| r.engine.last_answer()).map(String::from);
    app.last_answer.clone_from(&answer_seen);

    let mut title: Option<String> = None;
    let mut status: Option<String> = None;
    let mut seen_waits = signal::Seen::default();
    let mut last_input = Instant::now();
    let mut hooks = idle.as_ref().map(|(r, _)| r.engine.hooks().clone());
    let mut was_working = false;
    let code = loop {
        if beside.is_open() {
            if let Some((repl, _)) = idle.as_mut() {
                settle(&mut beside, &mut app, repl);
            } else {
                beside.settle_mode(&mut app, Instant::now());
            }
        }
        if let Some((repl, _)) = idle.as_mut().filter(|_| !beside.is_open()) {
            beside.take_names(&mut app, repl);
            repl.engine.runtime.absorb_late();
            repl.console.flush_notices();
            repl.announce();
            hooks = Some(repl.engine.hooks().clone());
            app.providers = provider_chips(repl);
            let conversation = repl.engine.conversation_key();
            if let Some(text) = call_back::left_behind(&mut app, state_dir.as_deref(), conversation.as_deref()) {
                say(&mut screen, &mut app, &text, style);
            }
            if app.conversation.is_some() && app.conversation != conversation {
                app.agent_view = None;
            }
            app.conversation = conversation;
            if let Some(key) = app.conversation.clone().filter(|k| !app.has_taken_up(k)) {
                let left = repl.engine.session_path().and_then(status::modified_ms);
                app.take_up(&key, kael_shared::infrastructure::jsonl_log::now_ms(), left);
            }
            if workers_read.is_none_or(|at| at.elapsed() >= WORKERS_IDLE_EVERY) || !app.plan_panel.is_of(app.conversation.as_deref()) {
                workers_read = Some(Instant::now());
                read_workers(&mut app, state_dir.as_deref(), &project, last_input);
                if let Some((state, conversation)) = state_dir.as_deref().zip(app.conversation.as_deref()) {
                    repl.add_skipped(kael_orchestration::infrastructure::grill_desk_file::take_skipped(state, conversation));
                }
            }
            app.mode_picked = None;
            if app.mode != repl.engine.mode() {
                app.mode = repl.adopt_mode(app.mode);
            }
        } else if plans_read.is_none_or(|at| at.elapsed() >= PLANS_LIVE_EVERY) {
            plans_read = Some(Instant::now());
            status::live_plans(&mut app);
            beside.follow_mode(&mut app);
        }
        for news in std::mem::take(&mut app.desk.news) {
            say(&mut screen, &mut app, &news, style);
        }
        if task.is_none() && !app.suspended && !beside.is_open() {
            let next = if app.quit_after_turn { None } else { app.after_stop.pop_front().or_else(|| app.queue.pop_front()) };
            if let Some(line) = next {
                if let Some(started) = start(&mut idle, &mut beside, &line, true, style, &mut screen, &mut app) {
                    task = Some(started);
                }
            } else if !app.quit_after_turn && app.waiting_since().is_none() && rx.is_empty() {
                let blocked = idle.as_ref().and_then(|(r, _)| call_back::blocked(&r.engine, &app));
                match call_back::next(&mut app, state_dir.as_deref(), blocked) {
                    call_back::Next::Nothing => {
                        if app.open_tasks.as_ref().is_none_or(|o| o.running == 0 && !o.ready()) {
                            if let Some(line) = app.advance_plan_auto() {
                                if let Some((repl, _)) = idle.as_mut().filter(|(r, _)| app.mode != r.engine.mode()) {
                                    app.mode = repl.adopt_mode(app.mode);
                                }
                                if let Some(started) = start(&mut idle, &mut beside, &line, false, style, &mut screen, &mut app) {
                                    task = Some(started);
                                }
                            }
                        }
                    }
                    call_back::Next::Held { ended, why } => say(&mut screen, &mut app, &call_back::held(ended, &why), style),
                    call_back::Next::GivenUp(text) => say(&mut screen, &mut app, &text, style),
                    call_back::Next::Lost { running, kept } => say(&mut screen, &mut app, &call_back::lost(running, kept), style),
                    call_back::Next::CallBack(open) => {
                        say(&mut screen, &mut app, &call_back::collecting(open.ended, open.cut_off), style);
                        calling_back = true;
                        task = turn::start_call_back(&mut idle, &mut beside, open);
                    }
                }
            }
        }
        catch_up(&mut app, state_dir.as_deref(), &project);
        app.note_question(Instant::now());
        app.plan_panel.note_mode(app.mode, Instant::now());
        app.checking = beside.checks();
        app.drop_withdrawn_cards();
        if !app.suspended {
            let waits = signal::waits(&app);
            let news = seen_waits.news(&waits);
            if !news.is_empty() && signal::rings(last_input.elapsed(), kael_shared::infrastructure::env_file::lookup("JEV_BELL").as_deref()) {
                screen.raw("\x07");
            }
            if let Some(hooks) = &hooks {
                for wait in news {
                    kael_approval::application::extension_hooks::runner::fire(hooks, kael_approval::application::extension_hooks::Event::NeedsYou, wait.tool.as_deref(), Some(&wait.summary));
                }
            }
            let activity = if !waits.is_empty() {
                Activity::Waiting
            } else if app.working.is_some() {
                Activity::Running
            } else if was_working {
                Activity::Done
            } else {
                Activity::Idle
            };
            was_working = app.working.is_some() || (was_working && app.approval.is_some());
            let name = app.session_name.clone().unwrap_or_default();
            let sequence = title_sequence(activity, &name);
            if title.as_deref() != Some(sequence.as_str()) {
                screen.raw(&sequence);
                title = Some(sequence);
            }
            let report = status_sequence(activity, waits.first().map(|w| w.kind), &name);
            if status.as_deref() != Some(report.as_str()) {
                screen.raw(&report);
                status = Some(report);
            }
            draw(&mut screen, &mut app, style);
        }

        let mut actions = tokio::select! {
            ev = next_event(&mut events) => match ev {
                Some(Ok(Event::Key(k))) if k.code == KeyCode::Char('v')
                    && k.modifiers == KeyModifiers::CONTROL
                    && k.kind != KeyEventKind::Release
                    && app.approval.is_none() && app.confirm.is_none()
                    && app.keymap.action(&k).is_none() => {
                    last_input = Instant::now();
                    match crate::app::host::clipboard::paste_from_clipboard(state_dir.as_deref()).await {
                        Ok(text) => { app.on_paste(&text); Vec::new() }
                        Err(error) => vec![problem_action(&mut app, &error, style)],
                    }
                }
                Some(Ok(Event::Key(k))) => {
                    last_input = Instant::now();
                    key_after_updates(&mut app, &mut rx, k, Instant::now())
                }
                Some(Ok(Event::Paste(text))) => {
                    last_input = Instant::now();
                    if text.is_empty() && app.approval.is_none() && app.confirm.is_none() {
                        if let Ok(clip) = crate::app::host::clipboard::paste_from_clipboard(state_dir.as_deref()).await {
                            if !clip.is_empty() {
                                app.on_paste(&clip);
                            }
                        }
                        Vec::new()
                    } else {
                        let pasted = crate::tty::terminal_environment::sanitize_paste(&text);
                        app.on_paste(&pasted.text);
                        if pasted.truncated {
                            vec![problem_action(&mut app, "the paste was too long: only the first 256 KiB was kept", style)]
                        } else {
                            Vec::new()
                        }
                    }
                }
                Some(Ok(Event::Resize(0, _))) => Vec::new(),
                Some(Ok(Event::Resize(w, _))) => {
                    let w = usize::from(w);
                    if app.fullscreen {
                        screen.forget();
                    } else if w < last_width {
                        screen.resized();
                    }
                    last_width = w;
                    Vec::new()
                }
                Some(Ok(Event::Mouse(m))) => {
                    last_input = Instant::now();
                    app.on_mouse(m, Instant::now())
                }
                Some(Ok(_)) => Vec::new(),
                Some(Err(_)) | None => vec![Action::Quit],
            },
            msg = rx.recv() => match msg {
                Some(m) => app.on_front(m),
                None => Vec::new(),
            },
            () = tokio::time::sleep(PLAN_IDLE_EVERY), if app.plan_panel.is_open() && !app.needs_ticks() => Vec::new(),
            _ = next_tick(&mut tick, &mut slow_tick, app.animating(Instant::now())), if app.needs_ticks() => {
                app.expire(Instant::now());
                app.step_scroll();
                app.poll_view();
                if workers_read.is_none_or(|at| at.elapsed() >= Duration::from_secs(1)) {
                    workers_read = Some(Instant::now());
                    read_workers(&mut app, state_dir.as_deref(), &project, last_input);
                }
                Vec::new()
            }
            ended = beside.ended() => {
                beside.take(ended, &mut app, idle.as_mut().map(|(repl, _)| repl));
                Vec::new()
            }
            done = finished(&mut task) => {
                let mut after = Vec::new();
                while let Ok(msg) = rx.try_recv() {
                    after.extend(app.on_front(msg));
                }
                match done {
                    Some((mut repl, stops, flow)) => {
                        let flow_code = match flow {
                            Flow::Continue => None,
                            Flow::Quit => Some(0),
                            Flow::Aborted => Some(130),
                        };
                        settle(&mut beside, &mut app, &mut repl);
                        app.ending = false;
                        if std::mem::take(&mut app.stopping_all) {
                            app.notice = None;
                        }
                        if repl.take_rename_asked() {
                            beside.names.rename(&repl);
                        }
                        if repl.take_naming_due() && !app.quit_after_turn && flow_code.is_none() {
                            beside.names.name(&repl);
                        }
                        workers_read = None;
                        read_workers(&mut app, state_dir.as_deref(), &project, last_input);
                        let since = app.turn_started_ms.take();
                        let (turn_ran, answered) = (since.is_some(), matches!(flow, Flow::Continue) && repl.last_turn_answered());
                        app.note_plan_auto_turn(turn_ran, answered, repl.last_turn_stopped());
                        let quitting = app.quit_after_turn || flow_code.is_some();
                        cut_off = calling_back && quitting && !answered;
                        let collecting = std::mem::take(&mut calling_back);
                        if collecting && !cut_off {
                            let how = call_back::Ended::of(answered, repl.last_turn_stopped(), repl.engine.held_by_plan());
                            if call_back::goes_on_later(&app, how) {
                                call_back::failed(&mut app, state_dir.as_deref());
                            }
                            let blocked = call_back::blocked(&repl.engine, &app);
                            let ended = call_back::call_ended(&mut app, state_dir.as_deref(), how, blocked).filter(|_| !quitting);
                            after.extend(ended.map(|text| Action::Print(said(&text, style))));
                        } else if !cut_off && turn_ran && answered {
                            call_back::person_was_answered(&app, state_dir.as_deref());
                        }
                        if turn_ran && !quitting {
                            after.extend(call_back::left_running(&mut app).map(|text| Action::Print(said(&text, style))));
                        }
                        let elapsed = app.last_turn.as_ref().map_or(0, |t| t.elapsed_ms);
                        if let Some(team) = since.and_then(|began| call_back::team_done(&mut app, began, elapsed, answered, collecting)) {
                            let width = if app.fullscreen { crate::views::frontend_view::chat_width(width()) } else { width() };
                            after.extend(team_done_text(&app, team, &project, width, style).map(Action::Print));
                        }
                        let answer = repl.engine.last_answer();
                        if answer != answer_seen.as_deref() {
                            app.suggestion = answer.and_then(crate::input::suggest::next_prompt);
                            answer_seen = answer.map(String::from);
                        }
                        app.last_answer.clone_from(&answer_seen);
                        idle = Some((repl, stops));
                        let leave = flow_code.or(app.quit_after_turn.then_some(0));
                        if let Some(c) = leave {
                            late.extend(after.into_iter().filter_map(|action| if let Action::Print(text) = action { Some(text) } else { None }));
                            break c;
                        }
                    }
                    None => break 1,
                }
                after
            }
        };
        while let Ok(msg) = rx.try_recv() {
            actions.extend(app.on_front(msg));
        }
        let next = carry_out(actions, &mut app, &mut screen, &mut events, &stop_tx, &mut idle, &mut beside, style, &console, state_dir.as_deref());
        if let Some(started) = next.start {
            task = Some(started);
        }
        if let Some(c) = next.exit {
            break c;
        }
    };

    let unnamed = beside.end().await;
    if status.is_some() {
        screen.raw(&status_clear());
    }

    while let Ok(FrontMsg::Print(text)) = rx.try_recv() {
        late.push(text);
    }
    if app.fullscreen {
        drop(events);
        keys_off();
        for text in late {
            println!("{}", crate::render::printable(&text));
        }
    } else {
        for text in late {
            screen.print_above(&text, &view::Frame { rows: Vec::new(), cursor: None, panes: Vec::new(), question: Default::default() });
        }
        screen.erase();
        drop(events);
        keys_off();
    }
    if let Some(text) = call_back::on_quit(&app, state_dir.as_deref(), cut_off) {
        eprintln!("  {text}");
    }
    if unnamed {
        eprintln!("  Kael quit before the new name came, so the chat keeps its name.");
    }
    if let Some((mut repl, _)) = idle {
        if app.mode != repl.engine.mode() {
            app.mode = repl.adopt_mode(app.mode);
        }
        if let Err(e) = repl.engine.save_between_turns() {
            eprintln!("  could not save the session: {e}");
        }
    }
    if let Some(dir) = &state_dir {
        kael_turn::infrastructure::presence::leave(dir);
    }
    code
}

/// The session is back: it takes in what the person set while it worked, and the screen shows it.
fn settle(beside: &mut Beside, app: &mut App, repl: &mut Repl) {
    if beside.close(repl) {
        if app.mode_picked.is_none() {
            app.mode = repl.engine.mode();
        }
        refresh(app, repl);
    }
}

/// A line of Kael's own about the workers, as the chat shows it.
fn said(text: &str, style: Style) -> String {
    crate::render::notice::notice(crate::render::notice::Notice::NeedsYou, text, style)
}

/// [`said`], shown at once.
fn say(screen: &mut Screen<std::io::Stdout>, app: &mut App, text: &str, style: Style) {
    tty_io::show(screen, app, &said(text, style), style);
}

/// A problem the person must not miss (a keybinding line, the clipboard, a cut paste, a link
/// that cannot open): the footer says it for a moment and the conversation keeps it, so a
/// slow reader or a screen reader still finds it.
pub(super) fn problem_action(app: &mut App, text: &str, style: Style) -> Action {
    app.notice = Some((text.to_string(), Instant::now()));
    Action::Print(crate::render::notice::notice(crate::render::notice::Notice::Failed, &crate::render::clean(text), style))
}

/// [`problem_action`], shown at once.
pub(super) fn report_problem(screen: &mut Screen<std::io::Stdout>, app: &mut App, text: &str, style: Style) {
    if let Action::Print(line) = problem_action(app, text, style) {
        tty_io::show(screen, app, &line, style);
    }
}
