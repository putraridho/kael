//! The whole window, tried on a computer with no screen: pressed, typed into and scrolled as a
//! person would, with a store and engines the test holds. What the parts do on their own is
//! tested where they are; here is what only shows once they work together.

mod chats;
mod commands;
mod details;
mod forks;
mod keeps;
mod keyboard;
mod looks;
mod palette;
mod panel;
mod plan;
mod platform;
mod safety;
mod unsent;
mod slash;
mod steer;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use gpui::{
    point, prelude::*, px, Application, ApplicationHandle, Context, Focusable, KeyDownEvent,
    KeyUpEvent, Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    Pixels, PlatformInput, Point, Result, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase,
    Window, WindowHandle, WindowOptions,
};
use tokio::sync::mpsc::UnboundedSender;
use turnout_core::application::{
    BackTo, Command, EnginePort, ForkEnd, HistoryPort, OlderRead, Opened, Update,
};
use turnout_core::domain::motion::Motion;
use turnout_core::domain::session::{Conversation, Mode, SessionMark, SessionRow, Spent};
use turnout_core::domain::palette::find::{Hit, Said};
use turnout_core::domain::palette::Row;
use turnout_core::domain::transcript::{Turn, TurnEnd};
use turnout_core::domain::turns::{Older, Turns};
use turnout_core::infrastructure::engine::now_ms;
use turnout_core::infrastructure::history::Sought;

use crate::theme::Type;
use crate::window::Workspace;
use platform::{Computer, Dispatcher, Screen, TALL, WIDE};

/// How many turns of a chat the store reads at first.
const NEWEST: usize = 20;

/// A saved chat.
#[derive(Clone)]
struct Chat {
    row: SessionRow,
    archived: bool,
    turns: Vec<Turn>,
    mode: Option<Mode>,
}

/// A chat titled `title` in `folder`, saved `minutes` ago under its title.
fn chat(title: &str, folder: &str, minutes: u64, turns: Vec<Turn>) -> Chat {
    Chat {
        row: SessionRow {
            key: title.into(),
            title: title.into(),
            folder: folder.into(),
            saved_ms: now_ms() - minutes * 60_000,
            turns: turns.len(),
            pinned: false,
            tags: Vec::new(),
            also_open: None,
            runs_in: None,
        },
        archived: false,
        turns,
        mode: None,
    }
}

/// `n` finished turns, the prompts numbered from 0.
fn turns(n: usize, answer: &str) -> Vec<Turn> {
    let turn = |i: usize| Turn {
        prompt: format!("question {i}"),
        answer: answer.to_owned(),
        end: Some(TurnEnd::Done),
        asked_ms: 1_000 + i as u64,
        took_ms: Some(10),
        ..Turn::default()
    };
    (0..n).map(turn).collect()
}

/// The store: what is in it, and which chats were asked to change, in order.
#[derive(Default)]
struct Saved(Mutex<Vec<Chat>>);

impl Saved {
    fn chats(&self) -> MutexGuard<'_, Vec<Chat>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn rows(&self, archived: bool) -> Vec<SessionRow> {
        let chats = self.chats();
        let mut rows: Vec<SessionRow> = chats
            .iter()
            .filter(|c| c.archived == archived)
            .map(|c| c.row.clone())
            .collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.saved_ms));
        rows
    }

    /// Whether the chat called `title` is archived; none when it isn't there.
    fn archived(&self, title: &str) -> Option<bool> {
        let chats = self.chats();
        chats.iter().find(|c| c.row.title == title).map(|c| c.archived)
    }
}

impl HistoryPort for Saved {
    fn sessions(&self, _: usize) -> Vec<SessionRow> {
        self.rows(false)
    }

    fn archived(&self, limit: usize) -> Vec<SessionRow> {
        self.rows(true).into_iter().take(limit).collect()
    }

    fn mark(&self, keys: &[String], mark: SessionMark) -> Result<(), String> {
        for chat in self.chats().iter_mut().filter(|c| keys.contains(&c.row.key)) {
            match &mark {
                SessionMark::Pin(on) => chat.row.pinned = *on,
                SessionMark::Archive(on) => chat.archived = *on,
                _ => {}
            }
        }
        Ok(())
    }

    fn restore(&self, key: &str) -> Result<bool, String> {
        let was = self.rows(true).iter().any(|r| r.key == key);
        self.mark(&[key.to_owned()], SessionMark::Archive(false))?;
        Ok(was)
    }

    fn rename(&self, key: &str, name: &str) -> Result<(), String> {
        for chat in self.chats().iter_mut().filter(|c| c.row.key == key) {
            chat.row.title = name.to_owned();
        }
        Ok(())
    }

    /// Under the chat's key and " (fork)".
    fn fork(&self, key: &str, end: ForkEnd) -> Result<String, String> {
        let mut chats = self.chats();
        let from = chats.iter().find(|c| c.row.key == key);
        let mut copy = from.cloned().ok_or("no saved session has that key")?;
        copy.turns.retain(|t| end.until_ms.is_none_or(|until| t.asked_ms < until));
        copy.row.key = format!("{key} (fork)");
        copy.row.title.clone_from(&copy.row.key);
        copy.row.turns = copy.turns.len();
        copy.row.saved_ms = now_ms();
        let key = copy.row.key.clone();
        chats.push(copy);
        Ok(key)
    }

    fn deleted(&self, key: &str) -> bool {
        self.chats().iter().all(|c| c.row.key != key)
    }

    fn delete(&self, keys: &[String]) -> Result<usize, String> {
        self.chats().retain(|c| !keys.contains(&c.row.key));
        Ok(keys.len())
    }

    /// Finds one word, in the prompts and the answers.
    fn search(&self, query: &str, _: usize) -> Vec<Hit> {
        let words = Sought::of(query);
        let hit = |chat: &Chat| {
            let text = |t: &Turn| format!("{} {}", t.prompt, t.answer);
            let at = chat.turns.iter().rposition(|t| !words.marks(&text(t)).is_empty())?;
            let turn = &chat.turns[at];
            Some(Hit {
                row: chat.row.clone(),
                said: Some(Said {
                    marks: words.marks(&turn.prompt),
                    text: turn.prompt.clone(),
                    asked_ms: turn.asked_ms,
                    from_end: chat.turns.len() - at,
                }),
            })
        };
        self.chats().iter().filter(|c| !c.archived).filter_map(hit).collect()
    }

    fn open(&self, key: &str, back_to: Option<BackTo>) -> Option<Opened> {
        let chat = self.chats().iter().find(|c| c.row.key == key)?.clone();
        let n = chat.turns.len();
        let back = match back_to {
            Some(BackTo::Asked(ms)) => {
                n - chat.turns.iter().position(|t| t.asked_ms == ms).unwrap_or(0)
            }
            Some(BackTo::Last(turns)) => turns,
            None => 0,
        };
        let before = n.saturating_sub(back.max(NEWEST));
        let (older, newest) = chat.turns.split_at(before);
        let older = older.to_vec();
        Some(Opened {
            conversation: Conversation {
                title: chat.row.title,
                folder: chat.row.folder,
                turns: match before {
                    0 => newest.to_vec().into(),
                    _ => Turns::newest(before, newest.to_vec()),
                },
                started_ms: 1_000,
                context: None,
                logged: n,
                plan: Default::default(),
                mode: chat.mode,
            },
            older: (before > 0).then(|| -> Box<dyn FnOnce() -> OlderRead + Send> {
                Box::new(move || OlderRead {
                    spent: Spent::of_saved(&older),
                    turns: Older::new(older),
                    context: None,
                })
            }),
        })
    }
}

/// An engine that keeps what it was told, and says what the test has it say.
struct Engine {
    told: Vec<Command>,
    tell: UnboundedSender<Update>,
}

type Engines = Rc<RefCell<Vec<Engine>>>;

struct Port(Engines, usize);

impl EnginePort for Port {
    fn send(&self, command: Command) {
        if let Some(engine) = self.0.borrow_mut().get_mut(self.1) {
            engine.told.push(command);
        }
    }
}

/// The window, open, and all that is around it.
struct Tried {
    app: ApplicationHandle,
    window: WindowHandle<Workspace>,
    screen: Screen,
    time: Arc<Dispatcher>,
    saved: Arc<Saved>,
    engines: Engines,
}

impl Tried {
    /// Opens the window on a new chat in `/w/repo`, with `chats` in the store. What moves does so
    /// at once, or it would take as long as it does in the app.
    fn with(chats: Vec<Chat>) -> Result<Self> {
        Self::moving(chats, Motion::Reduced)
    }

    /// [`Self::with`], with what moves moving as `motion` says.
    fn moving(chats: Vec<Chat>, motion: Motion) -> Result<Self> {
        let (time, screen) = (Arc::new(Dispatcher::default()), Screen::default());
        let saved = Arc::new(Saved(Mutex::new(chats)));
        let engines = Engines::default();
        let started = engines.clone();
        let start: crate::chats::StartEngine = Rc::new(move || {
            let (tell, updates) = tokio::sync::mpsc::unbounded_channel();
            let mut engines = started.borrow_mut();
            engines.push(Engine {
                told: Vec::new(),
                tell,
            });
            (Box::new(Port(started.clone(), engines.len() - 1)), updates)
        });
        let opened: Rc<RefCell<Option<WindowHandle<Workspace>>>> = Rc::default();
        let (into, history) = (opened.clone(), saved.clone());
        let computer = Rc::new(Computer::new(time.clone(), screen.clone()));
        let app = Application::with_platform(computer).run_embedded(move |cx| {
            cx.set_global(Type {
                motion,
                ..Type::default()
            });
            crate::input::bind_keys(cx);
            crate::window::bind_keys(cx);
            crate::focus::bind_keys(cx);
            let window = cx.open_window(WindowOptions::default(), |window, cx| {
                cx.new(|cx| Workspace::new("/w/repo".into(), start, history, window, cx))
            });
            cx.spawn(async move |_| *into.borrow_mut() = window.await.ok()).detach();
        });
        time.run();
        let window = opened.borrow_mut().take();
        let window = window.ok_or_else(|| std::io::Error::other("the window didn't open"))?;
        let tried = Self {
            app,
            window,
            screen,
            time,
            saved,
            engines,
        };
        tried.pass(400);
        Ok(tried)
    }

    /// Lets everything that waits happen, and the window draw what came of it.
    fn settle(&self) {
        for _ in 0..4 {
            self.time.run();
            self.screen.frame();
        }
    }

    /// The same, with `ms` going by.
    fn pass(&self, ms: u64) {
        for _ in 0..ms.div_ceil(50) {
            self.time.wait(Duration::from_millis(50));
            self.settle();
        }
    }

    /// Lets what moves come to rest: that goes by the real clock.
    fn rest(&self) {
        for _ in 0..120 {
            std::thread::sleep(Duration::from_millis(8));
            self.settle();
        }
    }

    fn look<R>(&self, f: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) -> R) -> Result<R> {
        self.app.update(|cx| self.window.update(cx, f))
    }

    /// Presses the keys in `keys`, one after the other: "ctrl-n", "down".
    fn keys(&self, keys: &'static str) -> Result<()> {
        for key in keys.split(' ') {
            self.key(Keystroke::parse(key)?);
        }
        Ok(())
    }

    fn key(&self, keystroke: Keystroke) {
        let typed = keystroke.key_char.clone();
        let left = self.screen.input(PlatformInput::KeyDown(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        }));
        self.settle();
        if let Some(typed) = typed.filter(|_| left) {
            self.screen.typed(&typed);
        }
        self.screen
            .input(PlatformInput::KeyUp(KeyUpEvent { keystroke }));
        self.settle();
    }

    /// Has `keystroke` go down, or come again from a key that is held.
    fn holds(&self, keystroke: Keystroke) {
        self.screen.input(PlatformInput::KeyDown(KeyDownEvent {
            keystroke,
            is_held: false,
            prefer_character_input: false,
        }));
        self.settle();
    }

    fn lets_go(&self, keystroke: Keystroke) {
        self.screen
            .input(PlatformInput::KeyUp(KeyUpEvent { keystroke }));
        self.settle();
    }

    /// Types `text`, letter by letter.
    fn types(&self, text: &str) {
        for letter in text.chars() {
            let key = if letter == ' ' {
                "space".to_owned()
            } else {
                letter.to_lowercase().to_string()
            };
            self.key(Keystroke {
                modifiers: Modifiers::default(),
                key,
                key_char: Some(letter.to_string()),
            });
        }
    }

    fn moves_to(&self, position: Point<Pixels>) {
        self.screen.input(PlatformInput::MouseMove(MouseMoveEvent {
            position,
            ..MouseMoveEvent::default()
        }));
        self.settle();
    }

    fn press(&self, position: Point<Pixels>, button: MouseButton, modifiers: Modifiers) {
        self.moves_to(position);
        self.screen.input(PlatformInput::MouseDown(MouseDownEvent {
            button,
            position,
            modifiers,
            click_count: 1,
            first_mouse: false,
        }));
        self.settle();
        self.screen.input(PlatformInput::MouseUp(MouseUpEvent {
            button,
            position,
            modifiers,
            click_count: 1,
        }));
        self.settle();
    }

    fn click(&self, position: Point<Pixels>) {
        self.press(position, MouseButton::Left, Modifiers::default());
    }

    /// Presses at `from` and lets go at `to`.
    fn drags(&self, from: Point<Pixels>, to: Point<Pixels>) {
        self.holds_down(from);
        self.screen.input(PlatformInput::MouseMove(MouseMoveEvent {
            position: to,
            pressed_button: Some(MouseButton::Left),
            modifiers: Modifiers::default(),
        }));
        self.settle();
        self.lets_up(to);
    }

    /// Presses the button at `position` and keeps it down.
    fn holds_down(&self, position: Point<Pixels>) {
        self.moves_to(position);
        self.screen.input(PlatformInput::MouseDown(MouseDownEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
            first_mouse: false,
        }));
        self.settle();
    }

    /// Lets it go there.
    fn lets_up(&self, position: Point<Pixels>) {
        self.screen.input(PlatformInput::MouseUp(MouseUpEvent {
            button: MouseButton::Left,
            position,
            modifiers: Modifiers::default(),
            click_count: 1,
        }));
        self.settle();
    }

    /// Turns the wheel at `position`, down by `down` pixels.
    fn wheel(&self, position: Point<Pixels>, down: f32) {
        self.screen.input(PlatformInput::Scroll(ScrollEvent {
            position,
            delta: ScrollDelta::Pixels(point(px(0.0), px(-down))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        }));
        self.settle();
    }

    /// The titles of the lines the panel shows, folders as "[name]".
    fn lines(&self) -> Result<Vec<String>> {
        use turnout_core::domain::sidebar::Line;
        self.look(|w, _, _| {
            let lines = w.panel.pane().lines.iter();
            lines
                .map(|l| match l {
                    Line::Chat { chat, .. } => chat.title.clone(),
                    Line::Folder(f) => format!("[{}]", f.label.full()),
                    Line::Heading(section) => section.title().to_owned(),
                    Line::More { hidden, .. } => format!("+{hidden}"),
                    Line::Archived => "Archived".to_owned(),
                })
                .collect()
        })
    }

    /// The middle of the row called `title`.
    fn row(&self, title: &str) -> Result<Point<Pixels>> {
        use turnout_core::domain::sidebar::Line;
        let at = self.look(|w, _, _| {
            let pane = w.panel.pane();
            let named = |l: &Line| match l {
                Line::Chat { chat, .. } => chat.title == title,
                Line::Folder(f) => f.label.full() == title,
                Line::Archived => title == "Archived",
                _ => false,
            };
            let spot = pane.spots.iter().find(|s| named(&s.line))?;
            let list = pane.scroll.bounds();
            let y = list.top() + pane.scroll.offset().y + px(spot.top + spot.height / 2.0);
            Some(point(list.left() + px(60.0), y))
        })?;
        Ok(at.ok_or_else(|| std::io::Error::other(format!("no row {title:?}")))?)
    }

    /// Which of the window's fields and lists has the keyboard.
    fn keyboard_on(&self) -> Result<&'static str> {
        self.look(|w, window, cx| {
            let on = |handle: &gpui::FocusHandle| handle.is_focused(window);
            if w.palette_field(cx).is_some_and(|field| on(&field)) {
                "search"
            } else if on(&w.composer.read(cx).focus_handle(cx)) {
                "message"
            } else if on(&w.panel.list) {
                "list"
            } else if on(&w.panel.undo) {
                "undo"
            } else if on(&w.panel.keep) {
                "keep"
            } else {
                "elsewhere"
            }
        })
    }

    /// What the message box holds.
    fn typed(&self) -> Result<String> {
        self.look(|w, _, cx| w.composer.read(cx).text().to_owned())
    }

    /// Presses Tab until the panel's list has the keyboard.
    fn to_list(&self) -> Result<()> {
        for _ in 0..40 {
            if self.keyboard_on()? == "list" {
                return Ok(());
            }
            self.keys("tab")?;
        }
        Err(std::io::Error::other("Tab never reaches the list"))?
    }

    /// The rows Cmd-K shows, chats by their titles and commands as "/name", the picked one after
    /// "> "; none when it is shut.
    fn finds(&self) -> Result<Option<Vec<String>>> {
        self.look(|w, _, _| {
            let finder = &w.palette.as_ref()?.finder;
            let at = finder.at();
            let name = |(i, row): (usize, &Row)| {
                let name = match row {
                    Row::Chat(found) => found.chat.title.clone(),
                    Row::Command(entry) => format!("/{}", entry.slug),
                    Row::Name(title) => format!("name it {title}"),
                };
                if at == Some(i) { format!("> {name}") } else { name }
            };
            Some(finder.rows().iter().enumerate().map(name).collect())
        })
    }

    /// The title of the chat on screen.
    fn on_screen(&self) -> Result<String> {
        self.look(|w, _, _| w.session.title.clone())
    }

    /// The middle of the conversation.
    fn middle(&self) -> Point<Pixels> {
        point(px(WIDE / 2.0), px(TALL / 2.0))
    }

    /// The engine started last.
    fn newest_engine(&self) -> usize {
        self.engines.borrow().len().saturating_sub(1)
    }

    /// Has the `n`th engine that was started say `update`.
    fn says(&self, n: usize, update: Update) {
        if let Some(engine) = self.engines.borrow().get(n) {
            let _ = engine.tell.send(update);
        }
        self.settle();
    }
}
