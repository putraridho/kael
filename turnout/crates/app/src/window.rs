//! The main window: the sessions list, the conversation with its composer, and the details
//! pane. It holds the open [`Session`] and folds its engine's [`Update`]s into it; every turn
//! runs on jev-code's engine through the [`EngineHost`]. The other chats held are behind it
//! (see [`crate::chats`]).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    actions, div, prelude::*, px, App, Context, Entity, ExternalPaths, FocusHandle, Focusable,
    KeyBinding, KeyDownEvent, KeyUpEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathPromptOptions,
    ScrollHandle,
    SharedString, Subscription, Task, Window, WindowAppearance,
};
use turnout_core::application::{
    Canned, Command, EnginePort, HistoryPort, PlanRow, Provider, Steer, SteerPart, Update,
};
use turnout_core::domain::asks::{click_counts, ApprovalAnswer, Picks};
use turnout_core::domain::live::ChatId;
use turnout_core::domain::palette::typed::stop_words;
use turnout_core::domain::session::{Mode, Session, SessionRow, Status, Submitted};
use turnout_core::domain::reveal::Reveal;
use turnout_core::domain::transcript::{shell_command, Ran, Turn, TurnEvent};
use turnout_core::infrastructure::engine::now_ms;

use crate::chats::{pump, Chats, StartEngine};
use crate::closing::With;
use crate::input::{FieldEvent, TextArea};
use crate::theme::{face, Palette, Radius, TextSize, Theme, Type};
use crate::transcript::ChatScroll;

actions!(
    turnout,
    [
        NewSession,
        OpenSettings,
        StopTurn,
        TextLarger,
        TextSmaller,
        CloseWindow,
        PageUp,
        PageDown,
        ChatStart,
        ChatEnd,
        CopySelection,
        Quit
    ]
);

/// How much of the conversation's height is kept free under an answer while it streams. The text
/// fills it with nothing moving; once it is full the view goes down by as much in one move (see
/// `crate::follow::Follow::step`), so new text is always in view and the rest rarely moves.
const HOLD_SHARE: f64 = 0.3;

/// Binds the window's keys: Cmd-N, Cmd-, Esc, Cmd-Q, Cmd-W, Cmd-+ / Cmd-- for the text size, and
/// Page Up / Page Down (Fn-Up / Fn-Down on a Mac) for the view in the middle (Enter and
/// Shift-Enter belong to the composer; Cmd-K is [`crate::palette`]'s).
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(crate::secondary!("n"), NewSession, None),
        KeyBinding::new(crate::secondary!(","), OpenSettings, None),
        KeyBinding::new("escape", StopTurn, None),
        KeyBinding::new(crate::secondary!("="), TextLarger, None),
        KeyBinding::new(crate::secondary!("+"), TextLarger, None),
        KeyBinding::new(crate::secondary!("-"), TextSmaller, None),
        KeyBinding::new(crate::secondary!("w"), CloseWindow, None),
        KeyBinding::new(crate::secondary!("q"), Quit, None),
        KeyBinding::new("pageup", PageUp, None),
        KeyBinding::new("pagedown", PageDown, None),
        KeyBinding::new("home", ChatStart, None),
        KeyBinding::new("end", ChatEnd, None),
        KeyBinding::new(crate::secondary!("home"), ChatStart, None),
        KeyBinding::new(crate::secondary!("end"), ChatEnd, None),
        KeyBinding::new(crate::secondary!("up"), ChatStart, None),
        KeyBinding::new(crate::secondary!("down"), ChatEnd, None),
        KeyBinding::new(crate::secondary!("c"), CopySelection, None),
    ]);
    cx.on_action(|_: &Quit, cx| quit(cx));
    cx.set_menus(vec![gpui::Menu::new("Turnout").items([
        gpui::MenuItem::action("Settings…", OpenSettings),
        gpui::MenuItem::separator(),
        gpui::MenuItem::action("Close Window", CloseWindow),
        gpui::MenuItem::action("Quit Turnout", Quit),
    ])]);
}

/// Quit where no window hears it, as from the menu of a program behind others: the window asks
/// first if it must.
fn quit(cx: &mut App) {
    cx.defer(|cx| {
        let window = cx.windows().iter().find_map(|w| w.downcast::<Workspace>());
        let asked = window.map(|w| w.update(cx, |this, window, cx| {
            this.ask_to_close(With::Quit, window, cx);
        }));
        if !matches!(asked, Some(Ok(()))) {
            cx.quit();
        }
    });
}

/// What the centre shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Centre {
    /// The conversation and composer.
    Conversation,
    /// Every file the session changed, with Undo.
    Changes,
    /// Settings.
    Settings,
}

/// Which menu is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Menu {
    /// The message box's one: mode, model, effort, helpers and attaching files.
    Steer(turnout_core::domain::steer_menu::SteerMenu),
    /// The text size, on the welcome.
    TextSize,
    /// The session's own actions, beside its title.
    Session,
    /// How each turn's changes are checked, beside the session's actions.
    Check,
    /// Code text size, in Settings.
    CodeSize,
}

/// Below this width the details pane folds by itself.
const NARROW: f32 = 1100.0;

/// The least window, in px. Narrower, a side panel would leave the message box no room for its
/// buttons at the largest text; lower, a question card, which scrolls where it doesn't fit,
/// would show too little of itself.
pub const LEAST: (f32, f32) = (640.0, 600.0);

/// What the turn that sums up the chat shows as its message.
pub(crate) const COMPACTS: &str = "Compact the chat";

/// That, with what the summary should keep.
pub(crate) fn compacts(focus: Option<&str>) -> String {
    focus.map_or_else(|| COMPACTS.to_owned(), |focus| format!("{COMPACTS}: {focus}"))
}

/// The notice shown when the system has no file picker to open.
const NO_FILE_PICKER: &str =
    "The file picker couldn't open. You can drag files onto the window or paste them instead.";

/// The notice shown when the system has no folder picker to open.
const NO_FOLDER_PICKER: &str = "The folder picker couldn't open on this system.";

/// Which side panel is being dragged to resize.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PanelSide {
    Left,
    Right,
    Settings,
}

/// Active pointer drag on a side panel edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PanelResize {
    pub(crate) side: PanelSide,
    pub(crate) start_x: f32,
    pub(crate) start_width: f32,
}

pub(crate) fn default_panel_width(side: PanelSide) -> f32 {
    match side {
        PanelSide::Left => 260.0,
        PanelSide::Right => 300.0,
        PanelSide::Settings => 220.0,
    }
}

pub(crate) fn clamp_panel_width(side: PanelSide, width: f32, viewport_w: f32) -> f32 {
    let (min_w, hard_max, min_centre) = match side {
        PanelSide::Left => (LEAST_LEFT, 560.0, LEAST_CHAT),
        PanelSide::Right => (LEAST_RIGHT, 600.0, LEAST_CHAT),
        PanelSide::Settings => (160.0, 420.0, 460.0),
    };
    let max_w = if viewport_w > 0.0 {
        (viewport_w - min_centre).max(min_w).min(hard_max)
    } else {
        hard_max
    };
    width.clamp(min_w, max_w)
}

/// The least width a side panel is given, and the least the chat keeps beside both.
const LEAST_LEFT: f32 = 180.0;
const LEAST_RIGHT: f32 = 220.0;
const LEAST_CHAT: f32 = 420.0;

/// How wide Sessions and Details show side by side, the chat between them, when they were left
/// `left` and `right` wide. Where that leaves the chat too little, Details gives way first, then
/// Sessions; what they were left at stays, for a wider window.
pub(crate) fn widths_beside_chat(left: f32, right: f32, viewport_w: f32) -> (f32, f32) {
    let left = clamp_panel_width(PanelSide::Left, left, viewport_w);
    let right = clamp_panel_width(PanelSide::Right, right, viewport_w);
    if viewport_w <= 0.0 {
        return (left, right);
    }
    let room = viewport_w - LEAST_CHAT;
    let right = right.min((room - left).max(LEAST_RIGHT));
    (left.min((room - right).max(LEAST_LEFT)), right)
}

/// How wide the panel being dragged is with the pointer at `x`, in a window that has `beside` px
/// for the panel on the chat's other side.
fn dragged_panel_width(drag: PanelResize, x: f32, beside: f32, viewport_w: f32) -> f32 {
    let dx = x - drag.start_x;
    let raw = match drag.side {
        PanelSide::Left | PanelSide::Settings => drag.start_width + dx,
        PanelSide::Right => drag.start_width - dx,
    };
    clamp_panel_width(drag.side, raw, viewport_w - beside)
}

/// The main window.
pub struct Workspace {
    /// The chats held behind the one on screen, whose own state is in the fields here.
    pub(crate) chats: Chats,
    pub(crate) host: Box<dyn EnginePort>,
    pub(crate) history: Arc<dyn HistoryPort + Send + Sync>,
    pub(crate) session: Session,
    pub(crate) saved: Vec<SessionRow>,
    pub(crate) providers: Vec<Provider>,
    pub(crate) plans: Vec<PlanRow>,
    pub(crate) models: Vec<(String, String)>,
    pub(crate) composer: Entity<TextArea>,
    pub(crate) attachments: Vec<String>,
    pub(crate) left_open: bool,
    /// Sessions, when the window is narrow: folded until opened.
    pub(crate) left_narrow: bool,
    pub(crate) right_open: bool,
    /// Details, when the window is narrow: folded until opened, and never open beside Sessions.
    pub(crate) right_narrow: bool,
    pub(crate) left_width: f32,
    pub(crate) right_width: f32,
    pub(crate) settings_width: f32,
    pub(crate) resizing: Option<PanelResize>,
    /// How much of Sessions and of Details shows, from 0 to 1, as they slide in and out.
    pub(crate) sliding: (Rc<Cell<f32>>, Rc<Cell<f32>>),
    pub(crate) centre: Centre,
    pub(crate) settings_page: crate::settings::Page,
    /// The first window, until it's left.
    pub(crate) welcome: bool,
    pub(crate) menu: Option<Menu>,
    /// What drawing the message box's menu needs, open or not.
    pub(crate) steer_view: crate::steer_menu::SteerView,
    /// The command menu over a "/" in the composer.
    pub(crate) slash: crate::slash::Slash,
    /// Cmd-K, while it is open.
    pub(crate) palette: Option<crate::palette::Open>,
    /// What Cmd-K gave the keyboard back to, which keeps it though the mouse shut that.
    pub(crate) given_back: Option<FocusHandle>,
    /// Whether the window is too narrow for both side panels.
    pub(crate) narrow: bool,
    /// Unsent drafts of the sessions that aren't open, a new session's too: switching back
    /// brings its draft back.
    pub(crate) drafts: crate::drafts::Drafts,
    /// Where they, and the one being written, wait while Turnout is closed.
    pub(crate) draft_file: crate::draft_file::DraftFile,
    /// The look picked last couldn't be saved.
    pub(crate) look_unsaved: bool,
    /// The look on file, as this window knows it.
    look_saved: Option<Type>,
    pub(crate) left: crate::left_as::Left,
    /// The AIs are being asked again whether they can take turns.
    pub(crate) asking_ais: bool,
    /// The person went off to sign in to one: it is asked again once they are back.
    pub(crate) signing_in: Option<crate::ais::SigningIn>,
    /// The row of the menu of checks that is under the keyboard.
    pub(crate) check_lit: Option<usize>,
    /// The check of the person's own that they used last, still offered once another is picked.
    pub(crate) own_check: Option<String>,
    /// Whether the last frame had nothing over a card that asks for an OK or an answer.
    card_was_up: bool,
    /// The question whether to close, while it shows.
    pub(crate) closing: Option<crate::closing::Closing>,
    /// The title while it's being renamed, and its listener.
    pub(crate) title_edit: Option<(Entity<TextArea>, gpui::Subscription)>,
    /// The title field takes a tag, not a new name.
    pub(crate) tagging: bool,
    /// The attachment open in the preview: its turn and its place among that turn's files.
    pub(crate) preview: Option<(usize, usize)>,
    /// Whether the workers panel shows its rows.
    pub(crate) workers_open: bool,
    /// Whether the plan shows its steps, and the step being written.
    pub(crate) plan_folded: crate::plan_panel::Folded,
    pub(crate) plan_edit: Option<crate::plan_panel::PlanEdit>,
    pub(crate) plan_presses: crate::plan_panel::Presses,
    pub(crate) plan_scroll: ScrollHandle,
    /// The step at work that was brought into view.
    pub(crate) plan_seen: Option<u32>,
    /// How high the window is.
    pub(crate) window_height: gpui::Pixels,
    pub(crate) open_steps: HashSet<usize>,
    /// Turns whose reasoning block the person opened or closed against the session's default.
    pub(crate) flipped_reasoning: HashSet<usize>,
    /// Failed steps (their turn and index) showing all their output.
    pub(crate) open_outputs: HashSet<(usize, usize)>,
    /// The details pane's folds turned over from how they start.
    pub(crate) folds: HashSet<&'static str>,
    /// Turns whose switch details are open.
    pub(crate) open_switches: HashSet<usize>,
    pub(crate) picks: Option<Picks>,
    /// The git diff of the files the session's turns edited, once read: the changes view
    /// shows it, and the changed-line counts come from it.
    pub(crate) diffs: Option<turnout_core::infrastructure::diff::Diffs>,
    /// Which read of the diff is the latest; an older one that ends later is dropped.
    pub(crate) diffs_asked: u64,
    /// Files whose whole diff is showing.
    pub(crate) diff_open: HashSet<String>,
    /// The file whose diff the changes view scrolls to once the diff is read again.
    pub(crate) diff_target: Option<String>,
    /// Each turn's answer read as blocks, kept between frames.
    pub(crate) answers: RefCell<crate::answers::Answers>,
    /// What is known of files on disk, read off the UI thread.
    pub(crate) files: crate::file_facts::FileFacts,
    /// Pictures from the web in answers that the person asked to load, by address.
    pub(crate) web_images: HashMap<String, crate::web_image::WebImage>,
    /// Pictures inside a sentence that the person opened by pressing their chip: the line they
    /// are in and which picture of it.
    pub(crate) open_pictures: HashSet<(&'static str, usize, usize)>,
    /// How much room is left under the conversation's text for an answer coming in, in pixels.
    pub(crate) room: f64,
    /// Where the person left off in the sessions that aren't held any more.
    pub(crate) reading: crate::reading::Reading,
    /// Home was pressed before the first turns were read: the view goes to them once they are.
    pub(crate) wants_start: bool,
    /// The person asked for the chat as a file before all of it was read.
    pub(crate) wants_export: bool,
    /// The first turn that came in while the person was in another session.
    pub(crate) new_from: Option<usize>,
    /// Which of the AI's questions is showing.
    pub(crate) page: usize,
    /// The furthest question reached on the card, so the ones before can be shown again.
    pub(crate) reached: usize,
    /// The focus handles of the question card's choice rows.
    pub(crate) card_rows: crate::card_keys::CardRows,
    /// How far the card is scrolled, in a window too low for all of it.
    pub(crate) card_scroll: crate::card_body::CardScroll,
    /// Another question shows since the last frame: a choice of the old one loses the keyboard.
    pub(crate) card_moved: bool,
    pub(crate) notice: Option<String>,
    /// The notice last drawn, and since when.
    pub(crate) noted: Option<(String, std::time::Instant)>,
    /// Where the conversation is scrolled to.
    pub(crate) scroll: ChatScroll,
    /// The panel of chats at the left.
    pub(crate) panel: crate::panel::Panel,
    /// All of the details pane, to tell whether something in it has the keyboard.
    pub(crate) details_whole: FocusHandle,
    /// The open picture with its buttons, where Tab stays.
    pub(crate) preview_whole: FocusHandle,
    /// The details pane's scroll, so a row reached with Tab can be scrolled into view.
    pub(crate) details_scroll: ScrollHandle,
    /// The focus handles of buttons and rows that scroll into view when Tab reaches them, by
    /// their element id.
    pub(crate) tab_handles: std::cell::RefCell<HashMap<gpui::ElementId, FocusHandle>>,
    /// What Tab just reached, until it's been scrolled into view.
    pub(crate) reveal_focus: std::rc::Rc<std::cell::RefCell<Option<FocusHandle>>>,
    /// The changes view's list of diffs, so a file in the list beside it can be brought into view.
    pub(crate) changes_scroll: ScrollHandle,
    /// The settings page's scroll, for Page Up and Page Down.
    pub(crate) settings_scroll: ScrollHandle,
    pub(crate) prefs: crate::settings::State,
    /// Where the session menu and its "Check each turn's work" row were last drawn (their
    /// tops), so the row's submenu opens level with it.
    pub(crate) check_at: std::rc::Rc<std::cell::Cell<(gpui::Pixels, gpui::Pixels)>>,
    /// Whether the person follows the conversation's end, so the view keeps it in sight.
    pub(crate) follow: crate::follow::Follow,
    /// What the pointer is on, of the things whose buttons show only then.
    pub(crate) over: HashSet<crate::motion::TextId>,
    /// The button the keyboard is on, by its id in `tab_handles`.
    pub(crate) keyed: Option<gpui::ElementId>,
    /// When the last frame was drawn, for moves that go by time.
    drawn: Option<std::time::Instant>,
    /// Where the pieces of the conversation that open, close and change their words are.
    pub(crate) moving: RefCell<crate::motion::Moving>,
    /// Active mouse text selection across the conversation.
    pub(crate) selection: RefCell<crate::selection::ChatSelection>,
    /// Last pointer position while drag-selecting, used for edge auto-scrolling.
    pub(crate) selection_pointer: Option<gpui::Point<gpui::Pixels>>,
    /// Position of the right-click Copy context menu when open.
    pub(crate) selection_menu: Option<gpui::Point<gpui::Pixels>>,
    /// The turn this window saw running last: its place and when it was asked. What it adds is
    /// new, so it grows in; what a reopened session holds was there already.
    pub(crate) watched: Option<(usize, u64)>,
    /// The words a search found, while the chat goes to them and marks them.
    pub(crate) seeking: Option<crate::transcript::goal::Seeking>,
    /// A long selection on its way to the clipboard.
    pub(crate) copying: Option<crate::transcript::copying::Copying>,
    /// Whether the computer asks for less motion (see [`Motion::System`]).
    system_still: bool,
    /// How much of the last turn's answer shows while it comes in.
    pub(crate) reveal: Option<Reveal>,
    /// The step running now (its turn and index) and since when: the steps header names it only
    /// once it has run a moment, so a step that starts and ends in a frame doesn't flash.
    pub(crate) step_since: Option<(usize, usize, std::time::Instant)>,
    focus: FocusHandle,
    pub(crate) _tick: Option<Task<()>>,
    /// The next redraw of what loops, while something does.
    beat: Option<Task<()>>,
    /// Looks each second whether a session was saved anywhere, to keep the list current.
    _watch: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Workspace {
    /// A window on `folder`, with a new session open in it: `start` gives each chat an engine of
    /// its own, and the sessions list reads `history`.
    pub fn new(
        folder: String,
        start: StartEngine,
        history: Arc<dyn HistoryPort + Send + Sync>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (host, updates) = start();
        let chats = Chats::new(start, pump(ChatId(0), updates, cx));
        let composer = cx.new(|cx| {
            let mut area = TextArea::new("Ask anything…", None, cx);
            area.take_pasted_files();
            area.set_height(crate::composer::MESSAGE, cx);
            area
        });
        let panel = crate::panel::Panel::new(cx);
        let me = window.window_handle();
        let weak = cx.entity().downgrade();
        // Arrow keys reach the composer's own bindings before any listener, so the open
        // command menu and the attachment preview take them here first, and the message box's
        // menu every key it uses.
        let arrows = cx.intercept_keystrokes(move |e, window, cx| {
            if window.window_handle() != me {
                return;
            }
            let key = e.keystroke.clone();
            let took = weak
                .update(cx, |this, cx| {
                    // First, as it notes which key is down, whoever takes it.
                    this.steer_key(&key, window, cx)
                        || this.closing_key(&key, cx)
                        || match this.palette_key(&key, window, cx) {
                            // Nothing behind it hears a key.
                            Some(took) => took,
                            None => {
                                this.welcome_key(&key, window, cx)
                                    || this.session_menu_key(&key, window, cx)
                                    || this.code_size_key(&key, window, cx)
                                    || this.panel_key(&key, window, cx)
                                    || (!key.modifiers.modified() && this.arrow(&key.key, cx))
                                    || this.card_key(&key, window, cx)
                            }
                        }
                })
                .unwrap_or(false);
            if took {
                cx.stop_propagation();
            }
        });
        let subs = vec![
            arrows,
            cx.on_focus_lost(window, |this, window, cx| this.focus_lost(window, cx)),
            cx.on_app_quit(Self::stop_all),
            cx.subscribe_in(
                &composer,
                window,
                |this, _, event: &FieldEvent, window, cx| match event {
                    FieldEvent::Submit => this.submit(window, cx),
                    FieldEvent::Escape => this.press_escape(window, cx),
                    FieldEvent::Files => {
                        let files = this.composer.update(cx, |c, _| c.take_files());
                        this.attach_paths(files, cx);
                    }
                    FieldEvent::Changed => {
                        this.selection_menu = None;
                        this.selection.borrow_mut().clear();
                        let text = this.composer.read(cx).text().to_owned();
                        if !text.is_empty() {
                            this.shut_session_menu();
                        }
                        this.steer_typed(&text, cx);
                        let recalled = this.composer.read(cx).recalled();
                        this.commands_typed(&text, recalled);
                        let picks = this.picks.as_mut();
                        if let (Some(qs), Some(picks)) = (&this.session.questions, picks) {
                            let qi = this.page.min(qs.questions.len().saturating_sub(1));
                            picks.type_other(qs, qi, &text);
                        }
                        cx.notify();
                    }
                },
            ),
            // A System theme follows the system's own switch.
            cx.observe_window_appearance(window, |_, _, cx| cx.notify()),
            // The computer's motion setting may have changed while another window was in front.
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.ask_system_motion(cx);
                    this.back_from_signing_in(cx);
                    if this.centre == Centre::Settings && this.settings_page == crate::settings::Page::Allowed {
                        this.read_allowed(cx);
                    }
                }
            }),
        ];
        host.send(Command::Open {
            folder: folder.clone(),
            resume: None,
            shown: 0,
            mode: Mode::default(),
        });
        // Closing the only window quits, by the way that lets running turns end first.
        let me = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let asked = me.update(cx, |this, cx| this.ask_to_close(With::Quit, window, cx));
            if asked.is_err() {
                cx.quit();
            }
            false
        });
        let left = crate::left_as::Left::usual();
        let mut session = Session::new(folder);
        session.starting = true;
        let mut this = Self {
            chats,
            host,
            history,
            session,
            saved: Vec::new(),
            providers: Vec::new(),
            plans: Vec::new(),
            models: Vec::new(),
            composer,
            attachments: Vec::new(),
            left_open: true,
            left_narrow: false,
            right_open: left.was().details,
            right_narrow: false,
            left_width: default_panel_width(PanelSide::Left),
            right_width: left.was().details_width,
            settings_width: default_panel_width(PanelSide::Settings),
            resizing: None,
            sliding: Default::default(),
            centre: Centre::Conversation,
            settings_page: crate::settings::Page::default(),
            welcome: crate::settings::first_run(),
            preview: None,
            workers_open: true,
            plan_folded: Default::default(),
            plan_edit: None,
            plan_presses: Default::default(),
            plan_scroll: ScrollHandle::new(),
            plan_seen: None,
            window_height: gpui::px(0.0),
            menu: None,
            steer_view: crate::steer_menu::SteerView::default(),
            slash: crate::slash::Slash::default(),
            palette: None,
            given_back: None,
            narrow: false,
            drafts: crate::drafts::Drafts::default(),
            draft_file: crate::draft_file::DraftFile::usual(),
            look_unsaved: false,
            look_saved: Some(Self::t(cx)),
            asking_ais: false,
            signing_in: None,
            check_lit: None,
            own_check: crate::settings::file::own_check(),
            left,
            card_was_up: false,
            closing: None,
            title_edit: None,
            tagging: false,
            open_steps: HashSet::new(),
            flipped_reasoning: HashSet::new(),
            open_outputs: HashSet::new(),
            folds: HashSet::new(),
            open_switches: HashSet::new(),
            picks: None,
            page: 0,
            reached: 0,
            card_rows: crate::card_keys::CardRows::new(),
            card_scroll: crate::card_body::CardScroll::default(),
            card_moved: false,
            diffs: None,
            diffs_asked: 0,
            diff_open: HashSet::new(),
            diff_target: None,
            answers: RefCell::default(),
            files: crate::file_facts::FileFacts::default(),
            web_images: HashMap::new(),
            open_pictures: HashSet::new(),
            room: 0.0,
            reading: Default::default(),
            wants_start: false,
            wants_export: false,
            new_from: None,
            notice: None,
            noted: None,
            scroll: ChatScroll::default(),
            panel,
            details_whole: cx.focus_handle(),
            preview_whole: cx.focus_handle(),
            details_scroll: ScrollHandle::new(),
            tab_handles: std::cell::RefCell::new(HashMap::new()),
            reveal_focus: std::rc::Rc::default(),
            changes_scroll: ScrollHandle::new(),
            settings_scroll: ScrollHandle::new(),
            prefs: crate::settings::State::default(),
            check_at: std::rc::Rc::default(),
            follow: crate::follow::Follow::default(),
            over: HashSet::new(),
            keyed: None,
            drawn: None,
            moving: RefCell::default(),
            selection: RefCell::default(),
            selection_pointer: None,
            selection_menu: None,
            watched: None,
            copying: None,
            seeking: None,
            system_still: false,
            reveal: None,
            step_since: None,
            focus: cx.focus_handle(),
            _tick: None,
            beat: None,
            _watch: None,
            _subs: subs,
        };
        this.restore_panel();
        this.bring_back_drafts(cx);
        // One of the project's file is for whoever wrote that: `/settings files` lists them all.
        let wrong = turnout_core::infrastructure::engine::settings_files_problems();
        let wrong = wrong.iter().find(|why| !why.starts_with(".kael"));
        if let Some(why) = wrong.filter(|_| this.notice.is_none()) {
            this.notice = Some(format!("Part of Kael's settings doesn't count: {why}"));
        }
        this.also_say(crate::settings::file::problem());
        this.reload_saved(cx);
        this.ask_system_motion(cx);
        this._watch = Some(this.watch_saved(cx));
        let area = this.composer.read(cx).focus_handle(cx);
        window.focus(&area, cx);
        this
    }

    /// The type sizes in use.
    pub(crate) fn t(cx: &App) -> Type {
        cx.try_global::<Type>().copied().unwrap_or_default()
    }

    /// Reloads the sessions list within about a second of a session being started or saved in
    /// either program. The look is one small read; nothing redraws unless something changed.
    fn watch_saved(&self, cx: &mut Context<Self>) -> Task<()> {
        let history = self.history.clone();
        cx.spawn(async move |this, cx| {
            let mut last = None;
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let history = history.clone();
                let stamp = cx
                    .background_executor()
                    .spawn(async move { history.stamp() })
                    .await;
                let news = last.is_some_and(|l| l != stamp);
                let looked = this.update(cx, |this, cx| {
                    this.keep_drafts(cx);
                    if news {
                        this.reload_saved(cx);
                    }
                });
                if looked.is_err() {
                    break;
                }
                last = Some(stamp);
            }
        })
    }

    pub(crate) fn take(&mut self, update: Update, cx: &mut Context<Self>) {
        let now = now_ms();
        match update {
            Update::Ready { came, context } => {
                let more = !came.is_empty();
                self.turns_come();
                self.session.ready(came, context);
                if more {
                    self.refresh_diffs(cx);
                }
            }
            Update::Titled(title) => self.session.title = title,
            Update::Turn(event) => {
                let ended = matches!(event, TurnEvent::Ended(_));
                if let Some(next) = self.session.apply(event, now) {
                    let command = self.start_command(next.text, next.attachments);
                    self.host.send(command);
                }
                if !self.session.busy() {
                    self.end_tick();
                }
                if ended {
                    self.session.turns.count_edits();
                    self.refresh_diffs(cx);
                }
            }
            Update::Approval(approval) => {
                self.session.approval = Some(approval);
                self.card_scroll.to_top();
            }
            Update::ApprovalGone(id) => {
                if self.session.approval.as_ref().is_some_and(|a| a.id == id) {
                    self.session.approval = None;
                }
            }
            Update::Questions(questions) => {
                self.picks = Some(Picks::for_questions(&questions));
                // A card shown again opens on the answer that didn't fit, its typed text back in
                // the box to fix; every question was reached already.
                let retry = questions.retry.is_some();
                self.page = questions.retry.as_ref().map_or(0, |r| r.question);
                self.reached = if retry {
                    questions.questions.len().saturating_sub(1)
                } else {
                    0
                };
                self.card_scroll.to_top();
                self.session.questions = Some(questions);
                self.fit_card_rows(cx);
                if retry {
                    self.show_typed(cx);
                }
            }
            Update::QuestionsGone(id) => {
                if self.session.questions.as_ref().is_some_and(|q| q.id == id) {
                    self.session.questions = None;
                    self.picks = None;
                }
            }
            Update::Saved(key) => {
                let first = self.session.key.is_none();
                self.session.key = Some(key);
                self.keep_choices(false, cx);
                if first {
                    let title = self.session.title.clone();
                    self.host.send(Command::Rename(title));
                }
                self.reload_saved(cx);
            }
            Update::Providers(p) => {
                self.asking_ais = false;
                self.signed_in(&p);
                if std::mem::replace(&mut self.providers, p).is_empty() {
                    self.steer_loaded();
                }
            }
            Update::Steer { steer, keeps } => self.take_steer(steer, keeps, cx),
            Update::Plans(p) => self.plans = p,
            Update::Models(m) => {
                if std::mem::replace(&mut self.models, m).is_empty() {
                    self.steer_loaded();
                }
            }
            Update::Limit(limit) => {
                if let Some(told) = self.session.limited(limit) {
                    self.notice = Some(told);
                }
            }
            Update::PickedElsewhere { picks, .. } if picks != self.session.picks => {}
            Update::PickedElsewhere { mode, .. } => {
                self.session.set_mode(mode);
                self.session.left_in = Some(mode);
                self.keep_choices(true, cx);
                let place = self.session.elsewhere.place().map_or("in another window", |p| p.phrase());
                self.notice = Some(format!(
                    "This chat is on {} now, as you picked {place}.",
                    self.session.mode.label()
                ));
            }
            Update::Undone(line) => {
                self.notice = Some(line);
                self.refresh_diffs(cx);
            }
            Update::Undoable(can) => self.session.undoable = can,
            Update::Problem(line) => self.notice = Some(line),
            Update::Compacted { turns } => {
                self.moving.get_mut().forget_from(0);
                self.selection.borrow_mut().clear();
                self.selection_pointer = None;
                self.selection_menu = None;
                self.watched = None;
                self.session.turns.keep_last();
                self.session.started_ms = 0;
                self.session.key = None;
                self.session.context = None;
                self.session.undoable = false;
                // Another program that has the chat open is in the session before this one.
                self.session.elsewhere = Default::default();
                self.refresh_diffs(cx);
                let noun = if turns == 1 { "turn" } else { "turns" };
                // One that waited goes at once.
                let next = if self.session.queue.is_empty() { " Your next message starts a fresh chat from this summary." } else { "" };
                self.notice = Some(format!("Compacted {turns} {noun}.{next}"));
            }
            Update::Workers(w) => self.session.workers = w,
            Update::Plan(plan) => self.take_plan(plan),
            Update::Elsewhere(now) => {
                if let Some(next) = self.session.elsewhere_now(now, now_ms()) {
                    let command = self.start_command(next.text, next.attachments);
                    self.host.send(command);
                    self.start_tick(cx);
                }
            }
            Update::Followed { turns, place } => {
                self.turns_come();
                self.session.followed(turns, place);
                self.refresh_diffs(cx);
                self.reload_saved(cx);
            }
        }
        if !self.chats.taking_in() {
            cx.notify();
        }
    }

    /// Room for the focus handles of the open questions' choices.
    pub(crate) fn fit_card_rows(&mut self, cx: &mut Context<Self>) {
        let Some(questions) = self
            .session
            .questions
            .as_ref()
            .filter(|_| !self.chats.taking_in())
        else {
            return;
        };
        let choices = questions.questions.iter().map(|q| q.choices.len() + 1);
        self.card_rows.fit(choices.max().unwrap_or(0), cx);
    }

    /// Turns of another program are about to go in ahead of one that runs here, which then has
    /// another place.
    fn turns_come(&self) {
        if let Some(last) = self.session.turns.last_number() {
            self.scroll.doubt_from(last);
        }
    }

    /// The person opened something in the conversation: once the turn has ended, the view stays
    /// on it. While one runs, the newest text is still followed.
    pub(crate) fn stay_on_opened(&mut self) {
        if !self.session.busy() {
            self.follow.opened(self.scroll.most());
        }
    }

    /// Whether the person has scrolled up from the conversation's end, by more than a line or two.
    pub(crate) fn away_from_end(&self) -> bool {
        !self.follow.following() && self.scroll.most() + self.scroll.y() > 48.0
    }

    /// Goes to the end of the conversation in one move, for a message just sent or a press on
    /// the arrow. From further than a view away it starts a view short of the end, so a long
    /// conversation doesn't rush past.
    pub(crate) fn land(&mut self) {
        let view = self.scroll.view();
        if self.scroll.most() + self.scroll.y() > view {
            self.scroll.to_end(view);
        }
        self.wants_start = false;
        self.follow.land();
    }

    /// Notes whether the pointer is on `id`, whose buttons show only then.
    pub(crate) fn pointer_on(
        id: crate::motion::TextId,
        cx: &Context<Self>,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let me = cx.entity().downgrade();
        move |over, _, cx| {
            let _ = me.update(cx, |this, cx| {
                let changed = if *over {
                    this.over.insert(id)
                } else {
                    this.over.remove(&id)
                };
                if changed {
                    cx.notify();
                }
            });
        }
    }

    /// Jumps to the end of the conversation.
    pub(crate) fn scroll_to_end(&mut self) {
        self.scroll.to_end(0.0);
    }

    /// Goes to the start of the conversation. While its first turns are still being read, the
    /// view goes on to them as they come in.
    fn chat_start(&mut self, _: &ChatStart, _: &mut Window, cx: &mut Context<Self>) {
        if self.welcome || self.centre != Centre::Conversation {
            return;
        }
        self.scroll.to_start();
        self.follow.stay();
        self.wants_start = !self.session.turns.whole();
        cx.notify();
    }

    /// Goes to the end of the conversation and follows it.
    fn chat_end(&mut self, _: &ChatEnd, _: &mut Window, cx: &mut Context<Self>) {
        if !self.welcome && self.centre == Centre::Conversation {
            self.land();
            cx.notify();
        }
    }

    /// A screenful up or down in the view in the middle: the conversation, the changes or the
    /// settings page. Going up in the conversation stops following its end; reaching the end
    /// follows it again.
    fn page(&mut self, down: bool, cx: &mut Context<Self>) {
        let scroll = match self.centre {
            _ if self.welcome => &self.settings_scroll,
            // A card that asks comes first: what it holds is to be read before it's answered.
            Centre::Conversation if self.asking() && self.card_scroll.scrolls() => {
                &self.card_scroll.handle
            }
            Centre::Conversation => {
                let step = crate::page::step(self.scroll.view());
                self.scroll.by(if down { -step } else { step });
                self.wants_start = false;
                cx.notify();
                return;
            }
            Centre::Changes => &self.changes_scroll,
            Centre::Settings => &self.settings_scroll,
        };
        let offset = scroll.offset();
        let y = crate::page::paged(
            f32::from(offset.y),
            f32::from(scroll.max_offset().y),
            f32::from(scroll.bounds().size.height),
            down,
        );
        scroll.set_offset(gpui::point(offset.x, px(y)));
        cx.notify();
    }

    /// Reads the computer's own motion setting off the UI thread, and redraws if it changed.
    fn ask_system_motion(&self, cx: &mut Context<Self>) {
        let task = cx
            .background_executor()
            .spawn(async { turnout_core::infrastructure::system_motion::reduced() });
        cx.spawn(async move |this, cx| {
            let still = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.system_still != still {
                    this.system_still = still;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Notes the turn running now, and forgets how the pieces of an earlier one in its place
    /// stood.
    fn watch_turn(&mut self) {
        let Some(last) = self.session.turns.last_number() else {
            return;
        };
        let turn = &self.session.turns[last];
        let now = (last, turn.asked_ms);
        if turn.running() && self.watched != Some(now) {
            self.moving.get_mut().forget_from(last);
            self.watched = Some(now);
            self.new_from = None;
            // A queued message that starts while the person reads further up leaves them there.
            if self.follow.following() {
                self.land();
            }
        }
    }

    /// How a new piece of turn `index` shows: growing in when the turn ran in front of the
    /// person, at once when it was there already.
    pub(crate) fn first(&self, index: usize) -> crate::motion::First {
        if self.watched.is_some_and(|(turn, _)| turn == index) {
            crate::motion::First::Grow
        } else {
            crate::motion::First::AtOnce
        }
    }

    /// Whether step `step` of turn `turn` has been running long enough (a third of a second) to
    /// name in the steps header. A step that starts and finishes at once never is, so the header
    /// doesn't flip for a single frame.
    pub(crate) fn step_settled(&self, turn: usize, step: usize) -> bool {
        self.step_since.is_some_and(|(t, i, at)| {
            (t, i) == (turn, step) && at.elapsed() >= std::time::Duration::from_millis(350)
        })
    }

    /// One frame of showing more of an answer that is coming in, and of keeping the conversation's
    /// end in view while the person follows it (easing down to it). Asks for another frame while
    /// either has further to go. A scroll up by the person stops the following.
    fn ease(&mut self, window: &mut Window) {
        // Note when the running step changed; ask for frames until it has run long enough to name.
        let running = self.session.turns.last_number().and_then(|last| {
            let steps = &self.session.turns[last].steps;
            steps
                .iter()
                .rposition(|s| s.state == turnout_core::domain::transcript::StepState::Running)
                .map(|i| (last, i))
        });
        self.step_since = match (running, self.step_since) {
            (Some((t, i)), Some((st, si, at))) if (t, i) == (st, si) => Some((t, i, at)),
            (Some((t, i)), _) => Some((t, i, std::time::Instant::now())),
            (None, _) => None,
        };
        if let Some((t, i, _)) = self.step_since {
            if !self.step_settled(t, i) {
                window.request_animation_frame();
            }
        }
        let still = crate::theme::still();
        // A move goes by the time since the last frame, in 60ths of a second; one that starts
        // after a quiet while counts as one frame.
        let now = std::time::Instant::now();
        let gone = self.drawn.map_or(0.0, |at| (now - at).as_secs_f32() * 60.0);
        self.drawn = Some(now);
        let frames = if gone > 12.0 { 1.0 } else { gone.max(0.1) };
        let ease = (!still).then_some(frames);
        // Show a bit more of the answer coming in (all of it at once with motion reduced).
        self.reveal = match self.session.turns.last_number() {
            Some(last) if !still => {
                let turn = &self.session.turns[last];
                let mut reveal = match self.reveal {
                    Some(reveal) if reveal.turn == last => reveal,
                    _ if turn.running() => Reveal::new(last, 0),
                    _ => Reveal::new(last, turn.answer.len()),
                };
                if reveal.step(&turn.answer, frames, !turn.running()) {
                    window.request_animation_frame();
                }
                Some(reveal)
            }
            _ => None,
        };
        // Smooth edge auto-scroll while drag-selecting text near/past the top or bottom of chat.
        if self.selection.borrow().dragging() {
            if let Some(pos) = self.selection_pointer {
                let delta = crate::selection::edge_scroll_delta(pos, self.scroll.bounds());
                if delta != 0.0 && self.scroll.by(f64::from(delta * frames.min(2.0))) {
                    self.follow.stay();
                    self.selection.borrow_mut().mouse_move(pos);
                    window.request_animation_frame();
                }
            }
        }
        // Where the chat just opened shows is known once it is laid out.
        if !self.scroll.knows_place() {
            return;
        }
        // Keep the end in sight while the person follows it, whatever pushed it down.
        let (offset, most) = (self.scroll.y(), self.scroll.most());
        // While an answer comes in the view moves only once the room under it is full; a card
        // waiting on the person is followed at once.
        let showing = self.reveal.is_some_and(|r| {
            self.session
                .turns
                .get(r.turn)
                .is_some_and(|t| r.shown < t.answer.len())
        });
        let streaming = (showing || self.session.turns.last().is_some_and(|t| t.running()))
            && self.session.approval.is_none()
            && self.session.questions.is_none();
        let hold = if streaming {
            self.scroll.view() * HOLD_SHARE
        } else {
            0.0
        };
        let room = crate::follow::room(self.room, hold, most + offset, self.scroll.view());
        // Room given up here is gone from the end by the time this frame is laid out.
        let most = most - (self.room - room).max(0.0);
        self.room = room;
        match self
            .follow
            .step(offset, most, ease.map(f64::from), hold)
        {
            crate::follow::Move::Stay => {}
            crate::follow::Move::To(y) => {
                self.scroll.to(y);
                window.request_animation_frame();
            }
            crate::follow::Move::Recheck => {
                // This frame's layout may move the end (a card docked, a turn ended): look
                // again once it's laid out, and draw again only if it did.
                let scroll = self.scroll.clone();
                let view = window.current_view();
                window.on_next_frame(move |_, cx| {
                    if -scroll.y() < scroll.most() - 1.0 {
                        cx.notify(view);
                    }
                });
            }
        }
    }

    /// What starts a turn for `text`: a `!command` runs in a shell, anything else is sent to the
    /// AI.
    pub(crate) fn start_command(&self, text: String, attachments: Vec<String>) -> Command {
        match shell_command(&text) {
            Some(command) => Command::Shell {
                command: command.to_owned(),
            },
            None => Command::Send {
                text,
                attachments,
                steer: self.steer(),
            },
        }
    }

    pub(crate) fn steer(&self) -> Steer {
        Steer {
            mode: self.session.mode,
            pick: self.session.pick.clone(),
            effort: self.session.effort,
            orchestrate: self.session.orchestrate,
            reasoning: self.session.reasoning,
            check: self.session.check.clone(),
        }
    }

    /// Puts the chat in `mode`, also while a turn runs, or says why its project doesn't let it.
    pub(crate) fn pick_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        let refused = self.session.limit.as_ref().filter(|l| !l.allows(mode));
        if let Some(limit) = refused {
            self.notice = Some(limit.refused());
            cx.notify();
            return;
        }
        self.session.set_mode(mode);
        self.session.mode_picked = true;
        self.session.picks = self.session.picks.saturating_add(1);
        self.host.send(Command::Mode(mode));
        self.keep_steer(SteerPart::Mode, cx);
        cx.notify();
    }

    /// Keep `choice`, which the person just picked, for this chat, and for the next new one here and
    /// in jev-code. The chat's other choices stay its own: they may be old, and others picked since.
    pub(crate) fn keep_steer(&mut self, choice: SteerPart, cx: &mut Context<Self>) {
        let steer = self.steer();
        let keeps = self.chats.keep(&steer, choice);
        self.host.send(Command::Keep { steer, choice, keeps });
        self.keep_choices(true, cx);
    }

    /// Asks the agent to commit or open a pull request, with jev-code's own prompts.
    /// `words` are what the person said about it.
    pub(crate) fn ask_canned(
        &mut self,
        ask: Canned,
        words: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.run_canned(
            &ask.shown(words.as_deref()),
            Ran::Git(ask, words.clone()),
            Command::Canned {
                ask,
                words,
                steer: self.steer(),
            },
            cx,
        );
    }

    /// Summarises the session so the next message starts fresh from the summary, which keeps
    /// what `focus` says above all.
    pub(crate) fn compact(&mut self, focus: Option<String>, cx: &mut Context<Self>) {
        if !self.can_compact() {
            self.notice = Some("Nothing new to compact yet.".into());
            return;
        }
        let ran = Ran::Compact(focus.clone());
        self.run_canned(&compacts(focus.as_deref()), ran, Command::Compact { focus }, cx);
    }

    /// Whether the chat has a turn that no summary has yet. A `!command` is none: what it printed
    /// goes with the next message. Nor is a message that no model took.
    pub(crate) fn can_compact(&self) -> bool {
        let taken = |t: &Turn| t.route.is_some() || !t.answer.is_empty() || !t.steps.is_empty();
        let to_sum_up = |t: &Turn| !t.sums_up() && shell_command(&t.prompt).is_none() && taken(t);
        self.session.turns.iter().any(to_sum_up)
    }

    fn run_canned(&mut self, label: &str, ran: Ran, command: Command, cx: &mut Context<Self>) {
        if self.session.busy() {
            self.notice = Some("Wait for the running turn to finish first.".into());
            return;
        }
        if let Some(there) = &self.session.elsewhere.turn {
            self.notice = Some(format!("Wait for the turn that runs {} to finish first.", there.place.phrase()));
            return;
        }
        self.unarchive_sent(cx);
        let mut turn = Turn::new(label, vec![], now_ms());
        turn.ran = Some(ran);
        self.session.turns.push(turn);
        self.host.send(command);
        self.start_tick(cx);
        self.centre = Centre::Conversation;
        self.notice = None;
        self.land();
        cx.notify();
    }

    /// Sends the last turn's message again, or runs its command again: the words that a commit
    /// shows are not what the AI was asked.
    pub(crate) fn retry(&mut self, cx: &mut Context<Self>) {
        let Some(last) = self.session.turns.last() else {
            return;
        };
        match last.ran.clone() {
            Some(Ran::Compact(focus)) => return self.compact(focus, cx),
            Some(Ran::Git(ask, words)) => return self.ask_canned(ask, words, cx),
            None => {}
        }
        let (text, attachments) = (last.prompt.clone(), last.attachments.clone());
        if let Submitted::Started(text) = self.session.submit(&text, attachments.clone(), now_ms())
        {
            self.unarchive_sent(cx);
            let command = self.start_command(text, attachments);
            self.host.send(command);
            self.start_tick(cx);
            self.land();
        }
        cx.notify();
    }

    /// Enter: start a turn, or queue the message behind the running one.
    pub(crate) fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.run_highlighted(window, cx) {
            return;
        }
        if self.session.approval.is_some() {
            let text = self.composer.read(cx).text().to_owned();
            if let Some(words) = stop_words(&text) {
                // Taken as an answer it would tell the AI to go on without this one step.
                self.composer.update(cx, |a, cx| {
                    a.remember(&text);
                    a.set_text(words, cx);
                });
                self.stop(cx);
            } else if !text.trim().is_empty() {
                self.refuse(window, cx);
            }
            return;
        }
        if self.session.questions.is_some() {
            // The box keeps the text until the answer fits, so a wrong one can be fixed.
            let typed = self.composer.read(cx).text().to_owned();
            if let (Some(qs), Some(picks)) = (&self.session.questions, &mut self.picks) {
                picks.type_other(qs, self.page, &typed);
            }
            self.next_question(cx);
            return;
        }
        let text = self.composer.read(cx).text().to_owned();
        let attachments = self.attachments.clone();
        let sent = text.clone();
        match self.session.submit(&text, attachments.clone(), now_ms()) {
            Submitted::Nothing => return,
            Submitted::Started(text) => {
                self.composer.update(cx, |a, _| a.remember(&sent));
                let command = self.start_command(text, attachments);
                self.host.send(command);
                self.start_tick(cx);
            }
            Submitted::Queued => self.composer.update(cx, |a, _| a.remember(&sent)),
        }
        self.unarchive_sent(cx);
        self.attachments.clear();
        self.notice = None;
        self.centre = Centre::Conversation;
        self.composer.update(cx, |a, cx| {
            a.take(window, cx);
        });
        self.land();
        // Or a crash now would bring back what was sent.
        self.keep_drafts(cx);
        cx.notify();
    }

    /// Redraws once a second while a turn runs, for its clock; nothing runs when idle.
    pub(crate) fn start_tick(&mut self, cx: &mut Context<Self>) {
        if self.chats.taking_in() {
            return;
        }
        self._tick = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        }));
    }

    /// The turn on screen ended: its clock stands still.
    fn end_tick(&mut self) {
        if !self.chats.taking_in() {
            self._tick = None;
        }
    }

    /// Draws what loops again a beat from now, if that isn't coming already.
    pub(crate) fn beat(&mut self, cx: &mut Context<Self>) {
        if self.beat.is_some() {
            return;
        }
        self.beat = Some(cx.spawn(async move |this, cx| {
            let beat = Duration::from_millis(turnout_core::domain::loops::BEAT_MS);
            cx.background_executor().timer(beat).await;
            let _ = this.update(cx, |this, cx| {
                this.beat = None;
                cx.notify();
            });
        }));
    }

    /// An arrow key for the attachment preview or the command menu; true when one took it.
    fn arrow(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let by = match key {
            "left" | "up" => -1,
            "right" | "down" => 1,
            _ => return false,
        };
        if self.preview.is_some() && matches!(key, "left" | "right") {
            self.preview_step(by, cx);
            true
        } else if self.preview.is_none()
            && matches!(key, "up" | "down")
            && self.steps_commands(cx)
        {
            self.command_step(by, cx);
            true
        } else {
            false
        }
    }

    /// Closes the selection's menu, or else lets go of the text selected in the conversation.
    pub(crate) fn leave_selection(&mut self) {
        if self.selection_menu.take().is_none() {
            self.selection_pointer = None;
            self.selection.borrow_mut().clear();
        }
    }

    /// The Stop button: ends the running turn at once, whatever is selected or open.
    pub(crate) fn stop(&mut self, cx: &mut Context<Self>) {
        if self.session.busy() {
            // Nothing more of the answer shows after Stop: it ends where the screen got to.
            let last = self.session.turns.last_number();
            let shown = self
                .reveal
                .filter(|r| Some(r.turn) == last)
                .map(|r| r.shown);
            self.session.stop(shown);
            self.host.send(Command::Stop);
            cx.notify();
        }
    }

    /// Takes a queued message back into the composer to change it; anything already typed
    /// stays after it.
    pub(crate) fn edit_queued(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index >= self.session.queue.len() {
            return;
        }
        let queued = self.session.queue.remove(index);
        let typed = self.composer.read(cx).text().trim().to_owned();
        let text = match (queued.text.is_empty(), typed.is_empty()) {
            (true, _) => typed,
            (false, true) => queued.text,
            (false, false) => format!("{}\n{typed}", queued.text),
        };
        for path in queued.attachments {
            if !self.attachments.contains(&path) {
                self.attachments.push(path);
            }
        }
        self.composer.update(cx, |a, cx| a.set_text(&text, cx));
        let area = self.composer.read(cx).focus_handle(cx);
        window.focus(&area, cx);
        cx.notify();
    }

    /// Drops a queued message.
    pub(crate) fn unqueue(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.session.queue.len() {
            self.session.queue.remove(index);
            cx.notify();
        }
    }

    /// Answers the approval, if the click came after the guard.
    pub(crate) fn approve(&mut self, answer: ApprovalAnswer, cx: &mut Context<Self>) {
        let Some(approval) = &self.session.approval else {
            return;
        };
        if !self.card_on_screen() || !click_counts(approval.shown_ms, now_ms()) {
            return;
        }
        self.host.send(Command::Approve {
            id: approval.id,
            answer,
        });
        self.session.approval = None;
        cx.notify();
    }

    /// No, with whatever is typed in the composer as what to do instead.
    pub(crate) fn refuse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(approval) = &self.session.approval else {
            return;
        };
        if !self.card_on_screen() || !click_counts(approval.shown_ms, now_ms()) {
            return;
        }
        let reason = self.composer.update(cx, |a, cx| a.take(window, cx));
        self.approve(ApprovalAnswer::No(reason.trim().to_owned()), cx);
    }

    /// Moves to the next of the AI's questions once this one is answered and its answer fits
    /// (a form field says what is wrong next to it instead); sends them all after the last.
    pub(crate) fn next_question(&mut self, cx: &mut Context<Self>) {
        if !self.card_on_screen() {
            return;
        }
        let (Some(qs), Some(picks)) = (&self.session.questions, &mut self.picks) else {
            return;
        };
        let fits = picks.check(qs, self.page);
        cx.notify();
        if !fits {
            return;
        }
        self.advance(cx);
    }

    /// Skip: skips this question only, keeping the others' answers. A form can't be sent
    /// without a needed field, so skipping one declines the whole form.
    pub(crate) fn skip_question(&mut self, cx: &mut Context<Self>) {
        if !self.card_on_screen() {
            return;
        }
        let (Some(qs), Some(picks)) = (&self.session.questions, &mut self.picks) else {
            return;
        };
        if !click_counts(qs.shown_ms, now_ms()) {
            return;
        }
        if qs.needed(self.page) {
            self.answer(true, cx);
            return;
        }
        picks.skip(self.page);
        cx.notify();
        self.advance(cx);
    }

    /// The next question, or, after the last, the answers sent (or the first question that
    /// still needs an answer shown).
    fn advance(&mut self, cx: &mut Context<Self>) {
        let (Some(qs), Some(picks)) = (&self.session.questions, &mut self.picks) else {
            return;
        };
        if self.page + 1 < qs.questions.len() {
            self.page += 1;
            self.reached = self.reached.max(self.page);
            self.show_typed(cx);
            return;
        }
        let open = picks.first_open(qs);
        let decline = picks.all_skipped();
        match open {
            Some(q) => {
                self.page = q;
                self.show_typed(cx);
            }
            None => self.answer(decline, cx),
        }
    }

    /// Puts the shown question's typed answer in the message box (empty when it has none), so
    /// the box always holds the answer of the question on screen.
    pub(crate) fn show_typed(&mut self, cx: &mut Context<Self>) {
        let typed = self
            .picks
            .as_ref()
            .and_then(|p| p.other.get(self.page))
            .cloned()
            .unwrap_or_default();
        self.card_scroll.to_top();
        if self.chats.taking_in() {
            self.chats.type_behind(typed);
            return;
        }
        self.card_moved = true;
        self.composer.update(cx, |a, cx| a.set_text(&typed, cx));
        cx.notify();
    }

    /// Sends the picks for the AI's questions; `decline` declines them all.
    pub(crate) fn answer(&mut self, decline: bool, cx: &mut Context<Self>) {
        let (Some(questions), Some(picks)) = (&self.session.questions, &self.picks) else {
            return;
        };
        if !click_counts(questions.shown_ms, now_ms()) || (!decline && !picks.complete()) {
            return;
        }
        let replies = if decline {
            vec![turnout_core::domain::asks::Reply::Skipped; questions.questions.len()]
        } else {
            picks.replies()
        };
        self.host.send(Command::Answer {
            id: questions.id,
            replies,
        });
        self.session.questions = None;
        self.picks = None;
        // The box held the answers' typed text; it is sent with them.
        self.composer.update(cx, |a, cx| a.set_text("", cx));
        cx.notify();
    }

    /// Picks another folder and opens a new session there.
    pub(crate) fn choose_folder(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open".into()),
        });
        cx.spawn(async move |this, cx| match paths.await {
            Ok(Ok(Some(paths))) => {
                if let Some(path) = paths.into_iter().next() {
                    let folder = path.display().to_string();
                    let _ = this.update(cx, |this, cx| this.new_chat(folder, cx));
                }
            }
            Ok(Ok(None)) => {}
            // No picker on this system (or it failed): say so instead of doing nothing.
            Ok(Err(_)) | Err(_) => {
                let _ = this.update(cx, |this, cx| {
                    this.notice = Some(NO_FOLDER_PICKER.into());
                    // It shows there, wherever a folder was asked for.
                    this.centre = Centre::Conversation;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Adds files to the next message.
    pub(crate) fn attach(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        // The picker stays open while the person may go to another chat.
        let chat = self.chat_here();
        cx.spawn(async move |this, cx| match paths.await {
            Ok(Ok(Some(paths))) => {
                let _ = this.update(cx, |this, cx| {
                    this.with_chat(chat, cx, |this, cx| this.attach_paths(paths, cx))
                });
            }
            Ok(Ok(None)) => {}
            // No picker on this system (or it failed): say so instead of doing nothing.
            Ok(Err(_)) | Err(_) => {
                let _ = this.update(cx, |this, cx| {
                    this.notice = Some(NO_FILE_PICKER.into());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Adds files dropped, pasted or picked to the next message, each once. Folders are
    /// skipped: only files can be attached.
    pub(crate) fn attach_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        // A file attached again may have changed: read its size anew.
        let named: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
        self.files.forget(named.iter().map(String::as_str));
        if add_files(&mut self.attachments, paths) {
            cx.notify();
        }
    }

    /// Reads in the background the file facts drawing asked for, and redraws once they're in.
    fn read_wanted_files(&mut self, cx: &mut Context<Self>) {
        let wanted = self.files.take_wanted();
        if wanted.is_empty() {
            return;
        }
        let task = cx
            .background_executor()
            .spawn(async move { crate::file_facts::read(wanted) });
        cx.spawn(async move |this, cx| {
            let learned = task.await;
            let _ = this.update(cx, |this, cx| {
                this.files.learn(learned);
                // A file read in can change a turn's height (a picture shows): measure them all.
                this.scroll.look_again();
                cx.notify();
            });
        })
        .detach();
    }

    /// Fetches a picture from the web that the person asked to see, off the UI thread.
    pub(crate) fn load_web_image(&mut self, url: String, cx: &mut Context<Self>) {
        use crate::web_image::WebImage;
        if matches!(
            self.web_images.get(&url),
            Some(WebImage::Loading | WebImage::Loaded(_))
        ) {
            return;
        }
        self.web_images.insert(url.clone(), WebImage::Loading);
        let fetch = url.clone();
        let task = cx
            .background_executor()
            .spawn(async move { crate::web_image::fetch(&fetch) });
        cx.spawn(async move |this, cx| {
            let got = task.await;
            let _ = this.update(cx, |this, cx| {
                this.scroll.look_again();
                this.web_images.insert(
                    url,
                    match got {
                        Ok(path) => WebImage::Loaded(path),
                        Err(why) => WebImage::Failed(why),
                    },
                );
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn new_session(&mut self, _: &NewSession, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.session.folder.clone();
        self.new_chat_in(&folder, window, cx);
    }

    fn settings(&mut self, _: &OpenSettings, _: &mut Window, cx: &mut Context<Self>) {
        if self.welcome {
            return;
        }
        self.centre = if self.centre == Centre::Settings {
            Centre::Conversation
        } else {
            Centre::Settings
        };
        cx.notify();
    }

    fn escape(&mut self, _: &StopTurn, window: &mut Window, cx: &mut Context<Self>) {
        self.press_escape(window, cx);
    }

    /// Sets the text size for every window.
    pub(crate) fn set_text_size(&mut self, size: TextSize, cx: &mut Context<Self>) {
        self.set_look(
            Type {
                size,
                ..Self::t(cx)
            },
            cx,
        );
    }

    /// Remembers the look, or says that it won't last: in the chat, and in Settings, where the
    /// chat can't be seen.
    pub(crate) fn save_look(&mut self, look: Type) {
        // The first window is over once its button is pressed, which a settings file stands for.
        if self.welcome {
            return;
        }
        let saved = crate::settings::file::save(self.look_saved, look);
        self.look_unsaved = saved.is_err();
        if let Ok(aside) = saved {
            self.look_saved = Some(look);
            self.notice = aside.or(self.notice.take());
        }
        let says = "Couldn't save this setting. It lasts until you close Turnout.";
        if self.look_unsaved {
            self.notice.get_or_insert_with(|| says.into());
        } else if self.notice.as_deref() == Some(says) {
            self.notice = None;
        }
    }

    /// Sets the look for every window and remembers it.
    pub(crate) fn set_look(&mut self, look: Type, cx: &mut Context<Self>) {
        cx.set_global(look);
        self.save_look(look);
        cx.notify();
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Self::t(cx);
        let still = t.motion.still(self.system_still);
        crate::theme::set_still(still);
        crate::theme::set_code_face(t);
        cx.set_reduce_motion(still);
        self.watch_turn();
        // One whose turn went, as after Compact, shows nothing and must not hold the keys.
        self.preview = self.preview.filter(|&(turn, i)| {
            let turn = self.session.turns.get(turn);
            turn.is_some_and(|turn| i < turn.attachments.len())
        });
        let up = self.card_on_screen();
        if up && !std::mem::replace(&mut self.card_was_up, up) {
            self.card_came_up();
        }
        self.card_was_up = up;
        self.go_on_copying(window, cx);
        self.mark_goes(window);
        self.keyed = if window.last_input_was_keyboard() {
            let handles = self.tab_handles.borrow();
            let on = handles.iter().find(|(_, h)| h.is_focused(window));
            on.map(|(id, _)| id.clone())
        } else {
            None
        };
        if self.centre != Centre::Conversation {
            // Its button went away with the message box.
            self.shut_steer(cx);
        }
        self.settings_frame(cx);
        self.note_left(window, cx);
        crate::tooltip::set_menu_open(
            self.menu.is_some()
                || self.panel.menu.is_some()
                || self.palette.is_some()
                || self.commands(cx).is_some(),
        );
        self.ease(window);
        let viewport_w = f32::from(window.viewport_size().width);
        let narrow = viewport_w < NARROW;
        self.narrow = narrow;
        self.keep_title_edit(window, cx);
        self.keep_plan_edit(window, cx);
        self.panel_frame(window, cx);
        self.release_card_rows(window, cx);
        self.keep_typing_target(window, cx);
        crate::theme::set_light(match t.theme {
            Theme::Light => true,
            Theme::Dark => false,
            Theme::System => matches!(
                window.appearance(),
                WindowAppearance::Light | WindowAppearance::VibrantLight
            ),
        });
        self.window_height = window.viewport_size().height;
        self.session.modes.note(self.session.mode, now_ms());
        self.follow_plan();
        self.fit_message_box(window.viewport_size().height, t, cx);
        self.slash.window = window.viewport_size();
        let left_open = self.sessions_shown();
        let right = self.details_shown();
        self.panel.shown = left_open;
        let (left_w, right_w) = self.side_widths(t, viewport_w);
        if self.welcome || self.centre == Centre::Settings {
            // Neither is drawn now, so nothing of one that is hidden is left on its way out.
            self.sliding.0.set(f32::from(left_open));
            self.sliding.1.set(f32::from(right));
        } else if !left_open && self.sliding.0.get() > 0.0 || !right && self.sliding.1.get() > 0.0 {
            // One still on its way out gives the other its room frame by frame, also after the
            // last one the slide itself asks for.
            window.request_animation_frame();
        }
        let centre = match self.centre {
            Centre::Conversation => {
                self.conversation(t, narrow, cx).into_any_element()
            }
            Centre::Changes => self.changes(t, cx).into_any_element(),
            Centre::Settings => div().into_any_element(),
        };
        let welcome = self.welcome.then(|| self.welcome_view(t, cx));
        let settings = (!self.welcome && self.centre == Centre::Settings)
            .then(|| self.settings_view(t, viewport_w, cx));
        let preview = self.preview_view(t, cx);
        let palette = self.palette_view(t, window, cx);
        self.read_wanted_files(cx);
        div()
            .id("turnout")
            .key_context("Turnout")
            .track_focus(&self.focus)
            .when(self.resizing.is_some(), |d| d.cursor_col_resize())
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                if let Some(drag) = this.resizing {
                    if !event.dragging() {
                        this.resizing = None;
                        cx.notify();
                        return;
                    }
                    let vw = f32::from(window.viewport_size().width);
                    let beside = match drag.side {
                        PanelSide::Left if this.details_shown() => LEAST_RIGHT,
                        PanelSide::Right if this.sessions_shown() => this.panel.width,
                        _ => 0.0,
                    };
                    let next = dragged_panel_width(drag, f32::from(event.position.x), beside, vw);
                    this.set_panel_width(drag.side, next);
                    cx.notify();
                    return;
                }
                if this.selection.borrow().dragging() {
                    if !event.dragging() {
                        this.selection.borrow_mut().mouse_up();
                        this.selection_pointer = None;
                    } else {
                        this.selection_pointer = Some(event.position);
                        let moved = this.selection.borrow_mut().mouse_move(event.position);
                        let near_edge = crate::selection::edge_scroll_delta(
                            event.position,
                            this.scroll.bounds(),
                        )
                        .abs()
                            > 0.0;
                        // `Window::request_animation_frame` works only while drawing: in a mouse
                        // handler like this one it panics. `ease` scrolls on from the next draw.
                        if near_edge || moved {
                            cx.notify();
                        }
                    }
                }
            }))
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if this.yes_key(e, cx) || this.palette_flips(e, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_key_up(cx.listener(|this, e: &KeyUpEvent, _, _| {
                let now = std::time::Instant::now();
                this.steer_view.let_go(&e.keystroke.key, now);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.selection.borrow_mut().mouse_up();
                    this.selection_pointer = None;
                    if this.resizing.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.selection.borrow_mut().mouse_up();
                    this.selection_pointer = None;
                    if this.resizing.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .on_drop(cx.listener(|this, dropped: &ExternalPaths, _, cx| {
                this.attach_paths(dropped.paths().to_vec(), cx);
            }))
            .on_action(cx.listener(Self::new_session))
            .on_action(cx.listener(Self::focus_next))
            .on_action(cx.listener(Self::focus_previous))
            .on_action(cx.listener(Self::settings))
            .on_action(cx.listener(Self::escape))
            .on_action(cx.listener(|this, _: &TextLarger, _, cx| {
                this.set_text_size(Self::t(cx).size.larger(), cx)
            }))
            .on_action(cx.listener(|this, _: &TextSmaller, _, cx| {
                this.set_text_size(Self::t(cx).size.smaller(), cx)
            }))
            .on_action(cx.listener(|this, _: &CloseWindow, window, cx| {
                this.ask_to_close(With::CtrlW, window, cx);
            }))
            .on_action(cx.listener(|this, _: &Quit, window, cx| {
                this.ask_to_close(With::Quit, window, cx);
            }))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.page(false, cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.page(true, cx)))
            .on_action(cx.listener(Self::chat_start))
            .on_action(cx.listener(Self::chat_end))
            .on_action(cx.listener(|this, _: &CopySelection, _, cx| {
                this.copy_selection(cx);
            }))
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(Palette::bg())
            .font_family(face::SANS)
            .text_size(t.body())
            .line_height(gpui::relative(1.5))
            .text_color(Palette::text())
            .child(self.title_bar(t, narrow, cx))
            .children(welcome)
            .children(settings)
            .when(!self.welcome && self.centre != Centre::Settings, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .child(crate::ui::slide(
                            true,
                            "left-pane",
                            left_open,
                            px(left_w),
                            &self.panel.whole.clone(),
                            &self.sliding.0,
                            self.sessions_pane(t, left_w, window, cx),
                        ))
                        .when(left_open, |d| {
                            d.child(self.resize_handle("resize-left", PanelSide::Left, cx))
                        })
                        .child(crate::ui::enter(
                            ("centre", self.centre as usize),
                            div().flex().flex_col().flex_1().min_w_0().child(centre),
                            0.0,
                        ))
                        .when(right, |d| {
                            d.child(self.resize_handle("resize-right", PanelSide::Right, cx))
                        })
                        .child(crate::ui::slide(
                            false,
                            "right-pane",
                            right,
                            px(right_w),
                            &self.details_whole.clone(),
                            &self.sliding.1,
                            if self.centre == Centre::Changes {
                                self.changes_files_pane(t, right_w, cx).into_any_element()
                            } else {
                                self.details_pane(t, right_w, cx).into_any_element()
                            },
                        )),
                )
            })
            .children(preview)
            .children(self.steer_menu_view(t, window, cx))
            .children(self.selection_context_menu(t, window, cx))
            .children(self.panel_menu(t, window, cx))
            .children(palette)
            .children(self.closing_view(t, window, cx))
    }
}

impl Workspace {
    fn selection_context_menu(
        &self,
        t: Type,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let pos = self.selection_menu?;
        if !self.selection.borrow().has_selection() {
            return None;
        }
        let vp = window.viewport_size();
        let x = pos.x.min((vp.width - t.len(210.0)).max(px(8.0))).max(px(8.0));
        let y = pos.y.min((vp.height - t.len(80.0)).max(px(8.0))).max(px(8.0));
        let menu = crate::ui::menu(t)
            .min_w(t.len(160.0))
            .child(
                crate::ui::MenuRow::new("ctx-copy", "Copy")
                    .lead(crate::icon::Icon::Copy.view(t.icon(), Palette::text2()))
                    .hint(crate::ui::shortcut("C"))
                    .render(t)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.copy_selection(cx);
                        this.selection_menu = None;
                        cx.notify();
                    })),
            );
        Some(
            gpui::deferred(
                div()
                    .absolute()
                    .left(x)
                    .top(y)
                    .occlude()
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.selection_menu = None;
                        cx.notify();
                    }))
                    .child(crate::ui::enter("selection-menu", menu, 4.0)),
            )
            .with_priority(2),
        )
    }
    fn title_bar(&self, t: Type, narrow: bool, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::icon::Icon;
        use crate::ui::{counts, icon_button};
        let files = self.changed_files();
        let (added, removed) = files
            .iter()
            .fold((0, 0), |(a, r), f| (a + f.added, r + f.removed));
        let in_settings = self.centre == Centre::Settings || self.welcome;
        let title: SharedString = if self.welcome {
            "Turnout".into()
        } else if in_settings {
            "Settings".into()
        } else {
            self.session.title.clone().into()
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(t.len(8.0))
            .h(t.len(44.0))
            .px(t.len(10.0))
            .bg(Palette::chrome())
            .border_b_1()
            .border_color(Palette::line())
            .when(!in_settings, |d| {
                let shown = self.sessions_shown();
                let news = self.panel.news().filter(|_| !shown);
                d.child(
                    icon_button(
                        "toggle-sessions",
                        Icon::PanelLeft,
                        shown,
                        t,
                    )
                    .relative()
                    .children(news.map(|color| {
                        crate::ui::dot(Some(color)).absolute().top(px(3.0)).right(px(3.0))
                    }))
                    .tooltip(crate::tooltip::text("Sessions"))
                    .on_click(cx.listener(|this, _, _, cx| this.flip_sessions(cx))),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(t.len(10.0))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .when(in_settings, |d| d.flex_1().text_center().pl(t.control()))
                            .child(title),
                    )
                    // With the sessions folded away, say that this one waits on the person.
                    .when(
                        narrow && !in_settings && self.session.status() == Status::NeedsYou,
                        |d| {
                            d.child(
                                div()
                                    .flex_none()
                                    .text_size(t.small())
                                    .text_color(Palette::needs_text())
                                    .child("Needs you"),
                            )
                        },
                    ),
            )
            .when_some(
                self.session.elsewhere.place().filter(|_| !in_settings),
                |d, place| {
                    let running = self.session.elsewhere.turn.is_some();
                    d.child(
                        div()
                            .id("elsewhere-pill")
                            .flex()
                            .items_center()
                            .gap(t.len(6.0))
                            .h(t.control())
                            .px(t.len(10.0))
                            .rounded(Radius::CONTROL)
                            .border_1()
                            .border_color(Palette::line_strong())
                            .text_size(t.small())
                            .text_color(Palette::text2())
                            .tooltip(crate::tooltip::text(if running {
                                format!(
                                    "A turn is running {}. Messages you send wait for it.",
                                    place.phrase()
                                )
                            } else {
                                format!(
                                    "This chat is open {} too. Turns from either show in both.",
                                    place.phrase()
                                )
                            }))
                            .child(div().size(t.len(6.0)).rounded_full().bg(if running {
                                Palette::text()
                            } else {
                                Palette::faint()
                            }))
                            .child(Icon::Terminal.view(t.icon(), Palette::text2()))
                            .child(format!("Also open {}", place.short())),
                    )
                },
            )
            .when(!files.is_empty() && !in_settings, |d| {
                d.child(
                    div()
                        .id("files-pill")
                        .flex()
                        .items_center()
                        .gap(t.len(6.0))
                        .h(t.control())
                        .px(t.len(10.0))
                        .rounded(Radius::CONTROL)
                        .border_1()
                        .border_color(Palette::line_strong())
                        .text_size(t.small())
                        .text_color(Palette::text2())
                        .cursor_pointer()
                        .hover(|s| s.bg(Palette::hover()))
                        .tab_index(0)
                        .focus_visible(crate::ui::focus_ring)
                        .child(Icon::Changes.view(t.icon(), Palette::text2()))
                        .child(self.how_many(files.len()))
                        .child(counts(added, removed, t))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.centre == Centre::Changes {
                                this.centre = Centre::Conversation;
                                cx.notify();
                            } else {
                                this.show_changes(cx);
                            }
                        })),
                )
            })
            .when(!self.welcome, |d| {
                let light = crate::theme::light();
                d.child(
                    icon_button(
                        "flip-theme",
                        if light { Icon::Moon } else { Icon::Sun },
                        false,
                        t,
                    )
                    .tooltip(crate::tooltip::text(if light {
                        "Switch to dark"
                    } else {
                        "Switch to light"
                    }))
                    .on_click(cx.listener(|this, _, _, cx| this.flip_theme(cx))),
                )
                .child(
                    icon_button(
                        "open-settings",
                        Icon::Settings,
                        self.centre == Centre::Settings,
                        t,
                    )
                    .tooltip(crate::tooltip::text("Settings"))
                    .on_click(cx.listener(|this, _, w, cx| this.settings(&OpenSettings, w, cx))),
                )
            })
            .when(!in_settings, |d| {
                d.child(
                    icon_button("toggle-details", Icon::PanelRight, self.details_shown(), t)
                        .tooltip(crate::tooltip::text("Details"))
                        .on_click(cx.listener(|this, _, _, cx| this.flip_details(cx))),
                )
            })
    }

    /// Whether the panel of chats is open.
    pub(crate) fn sessions_shown(&self) -> bool {
        if self.narrow {
            self.left_narrow
        } else {
            self.left_open
        }
    }

    /// Whether the details pane is open.
    pub(crate) fn details_shown(&self) -> bool {
        if self.narrow {
            self.right_narrow
        } else {
            self.right_open
        }
    }

    /// Opens the panel of chats, or hides it; at a narrow width it takes the place of Details.
    pub(crate) fn flip_sessions(&mut self, cx: &mut Context<Self>) {
        if self.narrow {
            self.left_narrow = !self.left_narrow;
            self.right_narrow &= !self.left_narrow;
        } else {
            self.left_open = !self.left_open;
        }
        cx.notify();
    }

    /// Opens the panel of chats if it is hidden, and leaves Settings, which have no room for it.
    pub(crate) fn show_sessions(&mut self, cx: &mut Context<Self>) {
        if self.centre == Centre::Settings {
            self.centre = Centre::Conversation;
        }
        if !self.sessions_shown() {
            self.flip_sessions(cx);
        }
    }

    /// Opens the details pane, or hides it; at a narrow width it takes the place of Sessions.
    pub(crate) fn flip_details(&mut self, cx: &mut Context<Self>) {
        if self.narrow {
            self.right_narrow = !self.right_narrow;
            self.left_narrow &= !self.right_narrow;
        } else {
            self.right_open = !self.right_open;
        }
        cx.notify();
    }

    /// Opens the details pane, whatever the window's width: at a narrow width it takes the
    /// place of Sessions.
    pub(crate) fn show_details(&mut self) {
        self.right_open = true;
        self.right_narrow = true;
        self.left_narrow = false;
    }

    /// Opens Details at the list of AIs, and why each one can or can't take a turn.
    pub(crate) fn check_models(&mut self, cx: &mut Context<Self>) {
        self.show_details();
        self.folds.insert(crate::details::MODELS);
        self.details_scroll.scroll_to_top_of_item(self.models_item());
        cx.notify();
    }

    /// How wide Sessions and Details show in a window `viewport_w` wide. One that is hidden takes
    /// nothing from the other, and on its way out only what still shows of it.
    pub(crate) fn side_widths(&self, t: Type, viewport_w: f32) -> (f32, f32) {
        let (left, right) = (self.left_shown(t), self.right_width);
        let (beside_left, beside_right) = widths_beside_chat(left, right, viewport_w);
        let alone = |side, width, least: f32, gone: f32| {
            let room = viewport_w - LEAST_CHAT - gone;
            clamp_panel_width(side, width, viewport_w).min(room.max(least))
        };
        match (self.sessions_shown(), self.details_shown()) {
            (true, false) => {
                let gone = beside_right * self.sliding.1.get();
                (alone(PanelSide::Left, left, beside_left, gone), beside_right)
            }
            (false, true) => {
                let gone = beside_left * self.sliding.0.get();
                (beside_left, alone(PanelSide::Right, right, beside_right, gone))
            }
            _ => (beside_left, beside_right),
        }
    }

    pub(crate) fn panel_width(&self, side: PanelSide) -> f32 {
        match side {
            PanelSide::Left => self.left_width,
            PanelSide::Right => self.right_width,
            PanelSide::Settings => self.settings_width,
        }
    }

    fn set_panel_width(&mut self, side: PanelSide, width: f32) {
        match side {
            PanelSide::Left => self.left_width = width,
            PanelSide::Right => self.right_width = width,
            PanelSide::Settings => self.settings_width = width,
        }
    }

    pub(crate) fn resize_handle(
        &self,
        id: &'static str,
        side: PanelSide,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.resizing.is_some_and(|r| r.side == side);
        div()
            .id(id)
            .flex()
            .justify_center()
            .flex_none()
            .w(px(6.0))
            .h_full()
            .mx(px(-3.0))
            .cursor_col_resize()
            .when(active, |d| d.bg(Palette::line()))
            .hover(|s| s.bg(Palette::line()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    // From where the edge is, which is not where it was left in a window that
                    // has no room for that.
                    let vw = f32::from(window.viewport_size().width);
                    let (left_w, right_w) = this.side_widths(Self::t(cx), vw);
                    if event.click_count >= 2 {
                        this.set_panel_width(side, default_panel_width(side));
                        this.resizing = None;
                    } else {
                        this.resizing = Some(PanelResize {
                            side,
                            start_x: f32::from(event.position.x),
                            start_width: match side {
                                PanelSide::Left => left_w,
                                PanelSide::Right => right_w,
                                PanelSide::Settings => this.panel_width(side),
                            },
                        });
                    }
                    cx.notify();
                }),
            )
    }

    /// Every file the session's turns changed, with its lines added and removed. Where the
    /// folder is in git these are its diff against the last commit, read in the background
    /// ([`Workspace::refresh_diffs`]): a file put back as it was drops out, and an edit made
    /// again isn't counted twice. Until the diff is read, and outside git, the turns' own edit
    /// counts, summed per path.
    pub(crate) fn changed_files(&self) -> Vec<turnout_core::domain::transcript::Edit> {
        use turnout_core::infrastructure::diff::Diffs;
        // Not some of them first and the rest a moment later.
        if !self.session.turns.whole() {
            return Vec::new();
        }
        if let Some(Diffs::Files { changed, .. }) = &self.diffs {
            return changed
                .iter()
                .map(|f| turnout_core::domain::transcript::Edit {
                    path: f.path.clone(),
                    added: f.added,
                    removed: f.removed,
                })
                .chain(self.outside_files())
                .collect();
        }
        self.edited_files()
    }

    /// The files among [`Self::changed_files`] that lie outside the folder's repository. Git
    /// knows nothing of them, so their counts are the edits' own.
    pub(crate) fn outside_files(&self) -> Vec<turnout_core::domain::transcript::Edit> {
        use turnout_core::infrastructure::diff::Diffs;
        match &self.diffs {
            Some(Diffs::Files { outside, .. }) if !outside.is_empty() && self.session.turns.whole() => {
                let mut edited = self.edited_files();
                let folder = &self.session.folder;
                edited.retain(|e| outside.contains(&turnout_core::domain::paths::relative(folder, &e.path)));
                edited
            }
            _ => Vec::new(),
        }
    }

    /// The files the session's turns edited, each once, with the edits' counts summed.
    /// "3 files", or "200+ files" when commands changed more than a turn lists.
    pub(crate) fn how_many(&self, files: usize) -> String {
        crate::changes::how_many(files, self.more_changed() > 0)
    }

    /// How many files commands changed that are in no list, as far as git still shows any.
    pub(crate) fn more_changed(&self) -> usize {
        use turnout_core::infrastructure::diff::Diffs;
        let changed: Option<HashSet<&str>> = match &self.diffs {
            Some(Diffs::Files { changed, .. }) => Some(changed.iter().map(|f| f.path.as_str()).collect()),
            _ => None,
        };
        let folder = &self.session.folder;
        self.session.turns.more_changed(|path| {
            changed.as_ref().is_none_or(|all| all.contains(turnout_core::domain::paths::relative(folder, path).as_str()))
        })
    }

    pub(crate) fn edited_files(&self) -> Vec<turnout_core::domain::transcript::Edit> {
        self.session.turns.edited()
    }
}

/// Adds the files among `paths` to `list`, each once and in order; folders and missing paths
/// are skipped. True when the list changed.
fn add_files(list: &mut Vec<String>, paths: Vec<PathBuf>) -> bool {
    let before = list.len();
    for p in paths {
        if !p.is_file() {
            continue;
        }
        let p = p.display().to_string();
        if !list.contains(&p) {
            list.push(p);
        }
    }
    list.len() != before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_files_attach_once_and_folders_are_skipped() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("turnout-attach-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let file = dir.join("a.txt");
        std::fs::write(&file, "x")?;
        let mut list = Vec::new();
        assert!(add_files(&mut list, vec![file.clone(), dir.clone(), dir.join("gone")]));
        assert_eq!(list, vec![file.display().to_string()]);
        assert!(!add_files(&mut list, vec![file]));
        assert_eq!(list.len(), 1);
        std::fs::remove_dir_all(&dir)
    }

    #[test]
    fn panel_resize_respects_direction_and_bounds() {
        let left = PanelResize {
            side: PanelSide::Left,
            start_x: 260.0,
            start_width: 260.0,
        };
        assert_eq!(dragged_panel_width(left, 340.0, 0.0, 1400.0), 340.0);
        assert_eq!(dragged_panel_width(left, 0.0, 0.0, 1400.0), 180.0);
        assert_eq!(dragged_panel_width(left, 1200.0, 0.0, 1400.0), 560.0);

        let right = PanelResize {
            side: PanelSide::Right,
            start_x: 1100.0,
            start_width: 300.0,
        };
        assert_eq!(dragged_panel_width(right, 1000.0, 0.0, 1400.0), 400.0);
        assert_eq!(dragged_panel_width(right, 1350.0, 0.0, 1400.0), 220.0);
        assert_eq!(dragged_panel_width(right, 0.0, 0.0, 1400.0), 600.0);

        let settings = PanelResize {
            side: PanelSide::Settings,
            start_x: 220.0,
            start_width: 220.0,
        };
        assert_eq!(dragged_panel_width(settings, 300.0, 0.0, 1000.0), 300.0);
        assert_eq!(dragged_panel_width(settings, 10.0, 0.0, 1000.0), 160.0);
        // In the least window, what is beside the panel keeps the room it needs.
        assert_eq!(dragged_panel_width(settings, 900.0, 0.0, LEAST.0), 180.0);
        assert_eq!(dragged_panel_width(left, 900.0, 0.0, LEAST.0), 220.0);
        assert_eq!(dragged_panel_width(right, 0.0, 0.0, LEAST.0), 220.0);
        // And beside a panel on the chat's other side, that one too.
        assert_eq!(dragged_panel_width(left, 900.0, LEAST_RIGHT, 1100.0), 460.0);
    }

    #[test]
    fn two_wide_panels_leave_the_chat_its_room() {
        // As they were left where there is room for both.
        assert_eq!(widths_beside_chat(300.0, 400.0, 1440.0), (300.0, 400.0));
        assert_eq!(widths_beside_chat(560.0, 600.0, 1600.0), (560.0, 600.0));
        // Details gives way first, then Sessions, and the chat never.
        assert_eq!(widths_beside_chat(560.0, 600.0, 1280.0), (560.0, 300.0));
        assert_eq!(widths_beside_chat(560.0, 600.0, 1100.0), (460.0, 220.0));
        for window in 1100..2000 {
            let window = window as f32;
            let (left, right) = widths_beside_chat(560.0, 600.0, window);
            assert!(window - left - right >= LEAST_CHAT, "{window}: {left} and {right}");
        }
    }
}
