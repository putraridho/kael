use kael_shared::domain::kbd::{cap, text};
use std::io::Write;
use std::sync::mpsc::TryRecvError;

use crossterm::event::KeyCode;

use super::{Around, Change, McpPicker, Outcome, Said};
use crate::render::Style;
use crate::tty::terminal_guard as terminal;
use crate::views::interactive::is_cancel;
use crate::views::raw_events::{Decoder, Event, LEAVE_PASTES, MARK_PASTES};
use crate::views::raw_keys::{Block, RawKeys, Read};
use kael_backend::infrastructure::mcp_change::Stop;
use kael_backend::infrastructure::mcp_health_check::Checks;
use kael_backend::infrastructure::mcp_list::{Listed, Place, Provider};

/// What the list shows, and where its changes are made.
pub trait Servers: Sync {
    /// The servers as they are now.
    fn now(&self) -> (Vec<Listed>, Around);
    /// Ask the providers how `list` is doing.
    fn check(&self, list: &[Listed]) -> Checks;
    /// Give up on it once `stop` is set.
    fn change(&self, change: &Change, stop: &Stop) -> Vec<Said>;
}

/// What is up first. A question ends the session with its answer; from the list one comes back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Start {
    List,
    Add,
    Edit(String, Place),
    Delete(String),
}

/// How the person left.
#[derive(Debug, Default)]
pub struct Left {
    pub said: Vec<Said>,
    /// Sign in to this server with this provider's CLI.
    pub login: Option<(String, Place, Provider)>,
    /// Show this plugin.
    pub plugin: Option<String>,
}

/// Show the servers until the person picks a sign-in or leaves; the answers of the checks redraw
/// them. `None` without a terminal. What came in one read with the key that opened a question was
/// not an answer to it, and neither to what an Enter in the form brought up, but a paste is for the
/// form; what was typed during a change is dropped.
pub fn run(servers: &impl Servers, start: &Start, style: Style) -> Option<Left> {
    let keys = RawKeys::enter()?;
    let (list, around) = servers.now();
    let mut checks = (*start == Start::List).then(|| servers.check(&list));
    let mut picker = McpPicker::new(list, around);
    match start {
        Start::List => {}
        Start::Add => picker.ask_to_add(),
        Start::Edit(name, place) => picker.ask_to_edit(name, *place),
        Start::Delete(name) => picker.ask_to_delete(name),
    }
    let (mut block, mut decoder) = (Block::default(), Decoder::default());
    let _pastes = Pastes::marked();
    let size = || (terminal::width(), terminal::rows());
    let (mut drawn_at, mut stale) = (size(), true);
    let mut plugin = None;
    let login = 'keys: loop {
        while let Some(answer) = checks.as_ref().map(|checks| checks.answers.try_recv()) {
            match answer {
                Ok(answer) => {
                    picker.take_in(&answer);
                    stale = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => checks = None,
            }
        }
        if stale || drawn_at != size() {
            (drawn_at, stale) = (size(), false);
            picker.around.rows = drawn_at.1;
            let drawn = picker.draw(drawn_at.0, style);
            block.draw_with(&drawn.rows, drawn.cursor);
        }
        let events = match keys.read(Some(100)) {
            Read::Bytes(bytes) => decoder.read(&bytes),
            Read::Timeout => decoder.quiet().into_iter().collect(),
            Read::Closed => break None,
        };
        let mut opened = false;
        for event in events {
            if opened && !matches!(event, Event::Paste(_)) {
                continue;
            }
            stale = true;
            let browsing = picker.is_browsing();
            let entered = matches!(event, Event::Key(key) if key.code == KeyCode::Enter);
            match picker.take(event) {
                Outcome::Continue => {}
                Outcome::Login { server, place, provider } => break 'keys Some((server, place, provider)),
                Outcome::Plugin(name) => {
                    plugin = Some(name);
                    break 'keys None;
                }
                Outcome::Cancelled => break 'keys None,
                Outcome::Change(change) => {
                    drop(checks.take());
                    let said = carry_out(servers, &change, (&keys, &mut decoder), |asked| block.draw(&[under_way(&change, asked, drawn_at.0, style)]));
                    let (list, around) = servers.now();
                    let again = picker.changed(&change, said, list.clone(), around);
                    if !again && *start != Start::List {
                        break 'keys None;
                    }
                    checks = (*start == Start::List).then(|| servers.check(&list));
                    break;
                }
            }
            opened |= entered && picker.is_adding();
            if !browsing && picker.is_browsing() && *start != Start::List {
                break 'keys None;
            }
            if browsing && !picker.is_browsing() {
                opened = true;
                if !picker.is_adding() {
                    break;
                }
            }
        }
    };
    block.clear();
    Some(Left { said: picker.take_said(), login, plugin })
}

/// Makes the change while Ctrl-C can still stop it; `show` draws it, and whether that was asked.
fn carry_out(servers: &impl Servers, change: &Change, (keys, decoder): (&RawKeys, &mut Decoder), mut show: impl FnMut(bool)) -> Vec<Said> {
    let stop = Stop::default();
    show(false);
    std::thread::scope(|scope| {
        let change = scope.spawn(|| servers.change(change, &stop));
        while !change.is_finished() {
            let Read::Bytes(bytes) = keys.read(Some(50)) else { continue };
            let asks = |event: &Event| matches!(event, Event::Key(key) if is_cancel(key) && key.code != KeyCode::Esc);
            if decoder.read(&bytes).iter().any(asks) && !stop.swap(true, std::sync::atomic::Ordering::Relaxed) {
                show(true);
            }
        }
        while let Read::Bytes(bytes) = keys.read(Some(0)) {
            decoder.read(&bytes);
        }
        change.join().unwrap_or_default()
    })
}

fn under_way(change: &Change, asked: bool, width: usize, style: Style) -> String {
    let text = match change {
        Change::Add(add) => {
            let (doing, to) = if add.was.is_empty() { ("Adding", "to") } else { ("Changing", "in") };
            let names: Vec<&str> = add.providers.iter().map(|provider| provider.name()).collect();
            format!("{doing} {} {to} {}…", super::clean(&add.name), if names.len() > 2 { format!("{} providers", names.len()) } else { names.join(" and ") })
        }
        Change::Remove { name, .. } => format!("Deleting {}…", super::clean(name)),
    };
    let how = if asked { "stopping…" } else { text!(cap::CTRL_C, " stops it") };
    crate::render::truncate_to_width(&crate::render::look::Look::new(style).faint(&format!("{text}   {how}")), width)
}

/// The terminal marks what is pasted while this lives.
struct Pastes;

impl Pastes {
    fn marked() -> Self {
        terminal::note_pastes_marked(true);
        Self::send(MARK_PASTES);
        Self
    }

    fn send(text: &str) {
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
    }
}

impl Drop for Pastes {
    fn drop(&mut self) {
        terminal::note_pastes_marked(false);
        Self::send(LEAVE_PASTES);
    }
}
