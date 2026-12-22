//! The main window: the sessions list, the conversation with its composer, and the details
//! pane. It holds the open [`Session`] and folds the engine's [`Update`]s into it; every turn
//! runs on jev-code's engine through the [`EngineHost`].

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    actions, div, prelude::*, px, App, Context, Entity, ExternalPaths, FocusHandle, Focusable,
    KeyBinding, KeyUpEvent,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathPromptOptions,
    ScrollHandle,
    SharedString, Subscription, Task, Window, WindowAppearance,
};
use tokio::sync::mpsc::UnboundedReceiver;
use turnout_core::application::{
    Canned, Command, EnginePort, HistoryPort, PlanRow, Provider, Steer, Update,
};
use turnout_core::domain::asks::{click_counts, ApprovalAnswer, Picks};
use turnout_core::domain::session::{Session, SessionRow, Status, Submitted};
use turnout_core::domain::reveal::Reveal;
use turnout_core::domain::transcript::TurnEvent;
use turnout_core::infrastructure::engine::now_ms;

use crate::drafts::Slot;
use crate::focus::{esc_step, EscOpen, EscStep};
use crate::input::{FieldEvent, TextArea};
use crate::theme::{face, Palette, Radius, TextSize, Theme, Type};

actions!(
    turnout,
    [
        NewSession,
        OpenSettings,
        StopTurn,
        TextLarger,
        TextSmaller,
        AllowOnce,
        OpenCommands,
        CloseWindow,
        PageUp,
        PageDown,
        CopySelection,
        Quit
    ]
);

/// How much of the conversation's height is kept free under an answer while it streams. The text
/// fills it with nothing moving; once it is full the view goes down by as much in one move (see
/// `crate::follow::Follow::step`), so new text is always in view and the rest rarely moves.
const HOLD_SHARE: f32 = 0.3;

/// Binds the window's keys: Cmd-N, Cmd-, Esc, Cmd-Q, Cmd-W, Cmd-+ / Cmd-- for the text size, and
/// Page Up / Page Down (Fn-Up / Fn-Down on a Mac) for the view in the middle (Enter and
/// Shift-Enter belong to the composer).
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(crate::secondary!("n"), NewSession, None),
        KeyBinding::new(crate::secondary!(","), OpenSettings, None),
        KeyBinding::new(crate::secondary!("k"), OpenCommands, None),
        KeyBinding::new("escape", StopTurn, None),
        KeyBinding::new(crate::secondary!("enter"), AllowOnce, None),
        KeyBinding::new(crate::secondary!("="), TextLarger, None),
        KeyBinding::new(crate::secondary!("+"), TextLarger, None),
        KeyBinding::new(crate::secondary!("-"), TextSmaller, None),
        KeyBinding::new(crate::secondary!("w"), CloseWindow, None),
        KeyBinding::new(crate::secondary!("q"), Quit, None),
        KeyBinding::new("pageup", PageUp, None),
        KeyBinding::new("pagedown", PageDown, None),
        KeyBinding::new(crate::secondary!("c"), CopySelection, None),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.set_menus(vec![gpui::Menu::new("Turnout").items([
        gpui::MenuItem::action("Settings…", OpenSettings),
        gpui::MenuItem::separator(),
        gpui::MenuItem::action("Close Window", CloseWindow),
        gpui::MenuItem::action("Quit Turnout", Quit),
    ])]);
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

/// The notice shown when the person opens another session while a turn runs; it goes once
/// the turn ends.
const STOP_BEFORE_SWITCH: &str = "Stop the running turn before you switch sessions.";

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
        PanelSide::Left => (180.0, 560.0, 420.0),
        PanelSide::Right => (220.0, 600.0, 420.0),
        PanelSide::Settings => (160.0, 420.0, 460.0),
    };
    let max_w = if viewport_w > 0.0 {
        (viewport_w - min_centre).max(min_w).min(hard_max)
    } else {
        hard_max
    };
    width.clamp(min_w, max_w)
}

fn dragged_panel_width(drag: PanelResize, x: f32, viewport_w: f32) -> f32 {
    let dx = x - drag.start_x;
    let raw = match drag.side {
        PanelSide::Left | PanelSide::Settings => drag.start_width + dx,
        PanelSide::Right => drag.start_width - dx,
    };
    clamp_panel_width(drag.side, raw, viewport_w)
}

/// The main window.
pub struct Workspace {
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
    pub(crate) centre: Centre,
    pub(crate) settings_page: crate::settings::Page,
    /// The first window, until it's left.
    pub(crate) welcome: bool,
    pub(crate) menu: Option<Menu>,
    /// How many times the window sent its own mode, model and effort to be kept.
    keeps: u64,
    /// What drawing the message box's menu needs, open or not.
    pub(crate) steer_view: crate::steer_menu::SteerView,
    /// Whether Esc or a click elsewhere shut the command menu over a "/" in the composer.
    pub(crate) commands_hidden: bool,
    /// The command menu row picked with the arrow keys; until one is, Enter runs only a command
    /// typed by its name.
    pub(crate) command_at: Option<usize>,
    /// Unsent drafts of the sessions that aren't open, a new session's too: switching back
    /// brings its draft back.
    pub(crate) drafts: crate::drafts::Drafts,
    /// The title while it's being renamed, and its listener.
    pub(crate) title_edit: Option<(Entity<TextArea>, gpui::Subscription)>,
    /// The title field takes a tag, not a new name.
    pub(crate) tagging: bool,
    /// The attachment open in the preview: its turn and its place among that turn's files.
    pub(crate) preview: Option<(usize, usize)>,
    /// Whether the workers panel shows its rows.
    pub(crate) workers_open: bool,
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
    /// Where the turns were on the last frame, so the ones far out of view can stand in as
    /// empty boxes (see [`crate::cull`]).
    pub(crate) seen: std::rc::Rc<RefCell<crate::cull::Seen>>,
    /// Per-session layout and parsed-answer caches so re-opening a visited session is instant.
    session_views: HashMap<String, (crate::cull::Seen, crate::answers::Answers)>,
    /// How much room is left under the conversation's text for an answer coming in, in pixels.
    pub(crate) room: f32,
    /// Where the person left off in the other sessions.
    reading: crate::reading::Reading,
    /// Where the session just opened is to be shown, until it's laid out.
    opens_at: Option<crate::reading::Spot>,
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
    pub(crate) scroll: ScrollHandle,
    /// The sessions list's scroll and the details pane's, so a row reached with Tab can be
    /// scrolled into view.
    pub(crate) sessions_scroll: ScrollHandle,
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
    /// Where the session menu and its "Check each turn's changes" row were last drawn (their
    /// tops), so the row's submenu opens level with it.
    pub(crate) check_at: std::rc::Rc<std::cell::Cell<(gpui::Pixels, gpui::Pixels)>>,
    /// Whether the person follows the conversation's end, so the view keeps it in sight.
    follow: crate::follow::Follow,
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
    watched: Option<(usize, u64)>,
    /// Whether the computer asks for less motion (see [`Motion::System`]).
    system_still: bool,
    /// How much of the last turn's answer shows while it comes in.
    pub(crate) reveal: Option<Reveal>,
    /// The step running now (its turn and index) and since when: the steps header names it only
    /// once it has run a moment, so a step that starts and ends in a frame doesn't flash.
    step_since: Option<(usize, usize, std::time::Instant)>,
    focus: FocusHandle,
    _pump: Task<()>,
    _tick: Option<Task<()>>,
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
    /// A window on `folder`, with a new session open in it: commands go to `host`, its answers
    /// come back on `updates`, and the sessions list reads `history`.
    pub fn new(
        folder: String,
        host: Box<dyn EnginePort>,
        mut updates: UnboundedReceiver<Update>,
        history: Arc<dyn HistoryPort + Send + Sync>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let pump = cx.spawn(async move |this, cx| {
            while let Some(update) = updates.recv().await {
                if this.update(cx, |this, cx| this.take(update, cx)).is_err() {
                    break;
                }
            }
        });
        let composer = cx.new(|cx| {
            let mut area = TextArea::new("Ask anything…", None, cx);
            area.take_pasted_files();
            area.set_height(crate::composer::MESSAGE, cx);
            area
        });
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
                    this.steer_key(&key, cx)
                        || (!key.modifiers.modified() && this.arrow(&key.key, cx))
                        || this.card_key(&key, window, cx)
                })
                .unwrap_or(false);
            if took {
                cx.stop_propagation();
            }
        });
        let subs = vec![
            arrows,
            cx.on_focus_lost(window, |this, window, cx| this.focus_lost(window, cx)),
            cx.subscribe_in(
                &composer,
                window,
                |this, _, event: &FieldEvent, window, cx| match event {
                    FieldEvent::Submit => this.submit(window, cx),
                    FieldEvent::Escape => this.esc_or_stop(cx),
                    FieldEvent::Files => {
                        let files = this.composer.update(cx, |c, _| c.take_files());
                        this.attach_paths(files, cx);
                    }
                    FieldEvent::Changed => {
                        this.command_at = None;
                        this.selection_menu = None;
                        this.selection.borrow_mut().clear();
                        let text = this.composer.read(cx).text().to_owned();
                        this.steer_typed(&text, cx);
                        if !text.starts_with('/') {
                            this.commands_hidden = false;
                            this.left_commands(&text, cx);
                        }
                        if let (Some(qs), Some(picks)) = (&this.session.questions, &mut this.picks) {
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
                }
            }),
        ];
        host.send(Command::Open {
            folder: folder.clone(),
            resume: None,
        });
        let mut this = Self {
            host,
            history,
            session: Session::new(folder),
            saved: Vec::new(),
            providers: Vec::new(),
            plans: Vec::new(),
            models: Vec::new(),
            composer,
            attachments: Vec::new(),
            left_open: true,
            left_narrow: false,
            right_open: true,
            right_narrow: false,
            left_width: default_panel_width(PanelSide::Left),
            right_width: default_panel_width(PanelSide::Right),
            settings_width: default_panel_width(PanelSide::Settings),
            resizing: None,
            centre: Centre::Conversation,
            settings_page: crate::settings::Page::default(),
            welcome: crate::settings::first_run(),
            preview: None,
            workers_open: true,
            menu: None,
            keeps: 0,
            steer_view: crate::steer_menu::SteerView::default(),
            commands_hidden: false,
            command_at: None,
            drafts: crate::drafts::Drafts::default(),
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
            seen: std::rc::Rc::default(),
            session_views: HashMap::new(),
            room: 0.0,
            reading: Default::default(),
            opens_at: None,
            new_from: None,
            notice: None,
            scroll: ScrollHandle::new(),
            sessions_scroll: ScrollHandle::new(),
            details_scroll: ScrollHandle::new(),
            tab_handles: std::cell::RefCell::new(HashMap::new()),
            reveal_focus: std::rc::Rc::default(),
            changes_scroll: ScrollHandle::new(),
            settings_scroll: ScrollHandle::new(),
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
            system_still: false,
            reveal: None,
            step_since: None,
            focus: cx.focus_handle(),
            _pump: pump,
            _tick: None,
            beat: None,
            _watch: None,
            _subs: subs,
        };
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
                if last.is_some_and(|l| l != stamp)
                    && this.update(cx, |this, cx| this.reload_saved(cx)).is_err()
                {
                    break;
                }
                last = Some(stamp);
            }
        })
    }

    /// Reads the saved sessions off the UI thread.
    pub(crate) fn reload_saved(&mut self, cx: &mut Context<Self>) {
        let history = self.history.clone();
        let task = cx
            .background_executor()
            .spawn(async move { history.sessions(200) });
        cx.spawn(async move |this, cx| {
            let rows = task.await;
            let _ = this.update(cx, |this, cx| {
                this.saved = rows;
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn take(&mut self, update: Update, cx: &mut Context<Self>) {
        let now = now_ms();
        match update {
            Update::Opened {
                key,
                title,
                folder,
                turns,
                context,
            } => {
                // Each session keeps its own unsent draft, a new one's by its folder.
                let from = Slot::of(self.session.key.as_deref(), &self.session.folder);
                let to = Slot::of(key.as_deref(), &folder);
                let left = self.composer.update(cx, |a, cx| a.swap_draft("", cx));
                let restore = self.drafts.switch(from, left, &to);
                self.composer.update(cx, |a, cx| a.swap_draft(&restore, cx));
                let opens = self.leave_for(key.as_deref(), &turns, now);
                let keep = std::mem::take(&mut self.session);
                self.open_pictures.clear();
                self.session = Session::reopened(key, title, folder, turns, context);
                self.session.mode = keep.mode;
                self.session.pick = keep.pick;
                self.session.effort = keep.effort;
                self.session.orchestrate = keep.orchestrate;
                self.session.reasoning = keep.reasoning;
                self.session.check = keep.check;
                self.open_steps.clear();
                self.flipped_reasoning.clear();
                self.open_outputs.clear();
                self.open_switches.clear();
                self.moving.get_mut().forget_from(0);
                self.selection.borrow_mut().clear();
                self.selection_pointer = None;
                self.selection_menu = None;
                self.watched = None;
                self.over.clear();
                self.new_from = opens.new_from;
                self.room = 0.0;
                let x = self.scroll.offset().x;
                if let Some(spot) = opens.spot {
                    self.follow.stay();
                    let at = self.seen.borrow().offset_for(spot.turn, px(spot.above));
                    if let Some(y) = at {
                        self.scroll.set_offset(gpui::point(x, y.min(px(0.0))));
                        self.opens_at = None;
                    } else {
                        self.scroll.set_offset(gpui::point(x, px(0.0)));
                        self.opens_at = Some(spot);
                    }
                } else {
                    self.opens_at = None;
                    self.follow = crate::follow::Follow::default();
                    let end = self.seen.borrow().end_offset();
                    if let Some(end) = end {
                        self.scroll.set_offset(gpui::point(x, end));
                        self.scroll.scroll_to_bottom();
                    } else {
                        self.scroll_to_end();
                    }
                }
                self.diffs = None;
                self.refresh_diffs(cx);
            }
            Update::Turn(event) => {
                let ended = matches!(event, TurnEvent::Ended(_));
                if let Some(next) = self.session.apply(event, now) {
                    let command = self.start_command(next.text, next.attachments);
                    self.host.send(command);
                }
                if !self.session.busy() {
                    self._tick = None;
                    // The ask to stop first no longer holds once nothing runs.
                    if self.notice.as_deref() == Some(STOP_BEFORE_SWITCH) {
                        self.notice = None;
                    }
                }
                if ended {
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
                let rows = questions
                    .questions
                    .iter()
                    .map(|q| q.choices.len() + 1)
                    .max()
                    .unwrap_or(0);
                self.card_rows.fit(rows, cx);
                self.card_scroll.to_top();
                self.session.questions = Some(questions);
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
                if first {
                    let title = self.session.title.clone();
                    self.host.send(Command::Rename(title));
                }
                self.reload_saved(cx);
            }
            Update::Providers(p) => {
                if std::mem::replace(&mut self.providers, p).is_empty() {
                    self.steer_loaded();
                }
            }
            Update::Steer { steer, keeps } if keeps == self.keeps => {
                self.session.mode = steer.mode;
                self.session.pick = steer.pick;
                self.session.effort = steer.effort;
                self.session.orchestrate = steer.orchestrate;
                self.session.reasoning = steer.reasoning;
                self.session.check = steer.check;
            }
            // A choice made here since then wins, on the screen as in what is kept.
            Update::Steer { .. } => {}
            Update::Plans(p) => self.plans = p,
            Update::Models(m) => {
                if std::mem::replace(&mut self.models, m).is_empty() {
                    self.steer_loaded();
                }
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
                let summary = self.session.turns.pop();
                self.session.turns = summary.into_iter().collect();
                self.session.key = None;
                self.session.context = None;
                self.session.undoable = false;
                self.refresh_diffs(cx);
                let noun = if turns == 1 { "turn" } else { "turns" };
                self.notice = Some(format!(
                    "Compacted {turns} {noun}. Your next message starts a fresh session from this summary."
                ));
            }
            Update::Workers(w) => self.session.workers = w,
            Update::Elsewhere(now) => {
                if let Some(next) = self.session.elsewhere_now(now, now_ms()) {
                    let command = self.start_command(next.text, next.attachments);
                    self.host.send(command);
                    self.start_tick(cx);
                }
            }
            Update::Followed { turns, place } => {
                self.session.followed(turns, place);
                self.refresh_diffs(cx);
                self.reload_saved(cx);
            }
        }
        cx.notify();
    }

    /// Notes where the person is in the open session, caches its layout/answers, and says how
    /// the one they go to, `key` with `turns`, opens. Opening the same session again goes to its
    /// end.
    fn leave_for(
        &mut self,
        key: Option<&str>,
        turns: &[turnout_core::domain::transcript::Turn],
        now: u64,
    ) -> crate::reading::Opens {
        if self.session.key.as_deref() == key {
            return crate::reading::Opens::default();
        }
        let left_seen = std::mem::take(&mut *self.seen.borrow_mut());
        let left_answers = std::mem::take(&mut *self.answers.borrow_mut());
        if let Some(from) = &self.session.key {
            let top = left_seen.at_top().filter(|_| !self.follow.following());
            let spot = top.map(|(turn, above)| crate::reading::Spot {
                turn,
                above: above.into(),
            });
            self.reading.leave(from, spot, now);
            if self.session_views.len() >= 24 && !self.session_views.contains_key(from) {
                if let Some(evict) = self.session_views.keys().next().cloned() {
                    self.session_views.remove(&evict);
                }
            }
            self.session_views
                .insert(from.clone(), (left_seen, left_answers));
        }
        if let Some(key) = key {
            if let Some((cached_seen, cached_answers)) = self.session_views.remove(key) {
                *self.seen.borrow_mut() = cached_seen;
                *self.answers.borrow_mut() = cached_answers;
            }
        }
        key.map_or_else(Default::default, |key| {
            self.reading.opens(key, turns.iter().map(|t| t.asked_ms))
        })
    }

    /// Puts the view where the person left off, once the session just opened is laid out. Returns
    /// whether that is still to come.
    fn show_opened_spot(&mut self, window: &mut Window) -> bool {
        let Some(spot) = self.opens_at else {
            return false;
        };
        window.request_animation_frame();
        let at = self.seen.borrow().offset_for(spot.turn, px(spot.above));
        let Some(y) = at else {
            return true;
        };
        let x = self.scroll.offset().x;
        self.scroll.set_offset(gpui::point(x, y.min(px(0.0))));
        self.follow.stay();
        self.opens_at = None;
        false
    }

    /// The person opened something in the conversation: once the turn has ended, the view stays
    /// on it. While one runs, the newest text is still followed.
    pub(crate) fn stay_on_opened(&mut self) {
        if !self.session.busy() {
            self.follow
                .opened(f32::from(self.scroll.max_offset().y));
        }
    }

    /// Whether the person has scrolled up from the conversation's end, by more than a line or two.
    pub(crate) fn away_from_end(&self) -> bool {
        let left = self.scroll.max_offset().y + self.scroll.offset().y;
        !self.follow.following() && left > px(48.0)
    }

    /// Goes to the end of the conversation in one move, for a message just sent or a press on
    /// the arrow. From further than a view away it starts a view short of the end, so a long
    /// conversation doesn't rush past.
    pub(crate) fn land(&mut self) {
        let view = self.scroll.bounds().size.height;
        let offset = self.scroll.offset();
        let near = view - self.scroll.max_offset().y;
        if offset.y > near && near < px(0.0) {
            self.scroll.set_offset(gpui::point(offset.x, near));
        }
        self.seen.borrow_mut().redraw_all();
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

    /// Jumps to the end of the conversation, drawing every turn on the way there in full: the
    /// ones near the end may have stood in as empty boxes while the person was further up.
    pub(crate) fn scroll_to_end(&mut self) {
        self.seen.borrow_mut().redraw_all();
        self.scroll.scroll_to_bottom();
    }

    /// A screenful up or down in the view in the middle: the conversation, the changes or the
    /// settings page. Going up in the conversation stops following its end; reaching the end
    /// follows it again.
    fn page(&mut self, down: bool, cx: &mut Context<Self>) {
        let scroll = if self.welcome {
            return;
        } else {
            match self.centre {
                // A card that asks comes first: what it holds is to be read before it's answered.
                Centre::Conversation if self.asking() && self.card_scroll.scrolls() => {
                    &self.card_scroll.handle
                }
                Centre::Conversation => &self.scroll,
                Centre::Changes => &self.changes_scroll,
                Centre::Settings => &self.settings_scroll,
            }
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
        let Some(last) = self.session.turns.len().checked_sub(1) else {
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
        let running = self.session.turns.len().checked_sub(1).and_then(|last| {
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
        self.reveal = match self.session.turns.len().checked_sub(1) {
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
        if self.show_opened_spot(window) {
            return;
        }
        // Smooth edge auto-scroll while drag-selecting text near/past the top or bottom of chat.
        if self.selection.borrow().dragging() {
            if let Some(pos) = self.selection_pointer {
                let delta = crate::selection::edge_scroll_delta(pos, self.scroll.bounds());
                if delta.abs() > 0.0 {
                    let offset = self.scroll.offset();
                    let min_y = -self.scroll.max_offset().y;
                    let next_y = (offset.y + px(delta * frames.min(2.0)))
                        .min(px(0.0))
                        .max(min_y);
                    if next_y != offset.y {
                        self.scroll.set_offset(gpui::point(offset.x, next_y));
                        self.follow.stay();
                        self.selection.borrow_mut().mouse_move(pos);
                        window.request_animation_frame();
                    }
                }
            }
        }
        // Keep the end in sight while the person follows it, whatever pushed it down.
        let (offset, most) = (self.scroll.offset(), self.scroll.max_offset().y);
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
            f32::from(self.scroll.bounds().size.height) * HOLD_SHARE
        } else {
            0.0
        };
        let (offset_y, most) = (f32::from(offset.y), f32::from(most));
        let room = crate::follow::room(self.room, hold, most + offset_y);
        // Room given up here is gone from the end by the time this frame is laid out.
        let most = most - (self.room - room).max(0.0);
        self.room = room;
        match self
            .follow
            .step(offset_y, most, ease, hold)
        {
            crate::follow::Move::Stay => {}
            crate::follow::Move::To(y) => {
                self.scroll.set_offset(gpui::point(offset.x, px(y)));
                window.request_animation_frame();
            }
            crate::follow::Move::Recheck => {
                // This frame's layout may move the end (a card docked, a turn ended): look
                // again once it's laid out, and draw again only if it did.
                let scroll = self.scroll.clone();
                let view = window.current_view();
                window.on_next_frame(move |_, cx| {
                    if -scroll.offset().y < scroll.max_offset().y - px(1.0) {
                        cx.notify(view);
                    }
                });
            }
        }
    }

    /// What starts a turn for `text`: a `!command` runs in a shell, anything else is sent to the
    /// AI.
    fn start_command(&self, text: String, attachments: Vec<String>) -> Command {
        match turnout_core::domain::transcript::shell_command(&text) {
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

    /// Keep the mode, model, effort and helpers for the next session here and in jev-code.
    pub(crate) fn keep_steer(&mut self) {
        self.keeps += 1;
        self.host.send(Command::Keep(self.steer()));
    }

    /// Asks the agent to commit or open a pull request, with jev-code's own prompts.
    pub(crate) fn ask_canned(&mut self, ask: Canned, cx: &mut Context<Self>) {
        self.run_canned(
            ask.label(),
            Command::Canned {
                ask,
                steer: self.steer(),
            },
            cx,
        );
    }

    /// Summarises the session so the next message starts fresh from the summary.
    pub(crate) fn compact(&mut self, cx: &mut Context<Self>) {
        if self.session.turns.is_empty() {
            self.notice = Some("Nothing to compact yet.".into());
            return;
        }
        self.run_canned("Compact the chat", Command::Compact, cx);
    }

    fn run_canned(&mut self, label: &str, command: Command, cx: &mut Context<Self>) {
        if self.session.busy() {
            self.notice = Some("Wait for the running turn to finish first.".into());
            return;
        }
        self.session
            .turns
            .push(turnout_core::domain::transcript::Turn::new(
                label,
                vec![],
                now_ms(),
            ));
        self.host.send(command);
        self.start_tick(cx);
        self.centre = Centre::Conversation;
        self.notice = None;
        self.land();
        cx.notify();
    }

    /// Sends the last turn's message again.
    pub(crate) fn retry(&mut self, cx: &mut Context<Self>) {
        let Some(last) = self.session.turns.last() else {
            return;
        };
        let (text, attachments) = (last.prompt.clone(), last.attachments.clone());
        if let Submitted::Started(text) = self.session.submit(&text, attachments.clone(), now_ms())
        {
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
            if !self.composer.read(cx).text().trim().is_empty() {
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
        self.attachments.clear();
        self.notice = None;
        self.centre = Centre::Conversation;
        self.composer.update(cx, |a, cx| {
            a.take(window, cx);
        });
        self.land();
        cx.notify();
    }

    /// Redraws once a second while a turn runs, for its clock; nothing runs when idle.
    fn start_tick(&mut self, cx: &mut Context<Self>) {
        self._tick = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        }));
    }

    /// Draws what loops again a beat from now, if that isn't coming already.
    fn beat(&mut self, cx: &mut Context<Self>) {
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
            && self.commands(cx).is_some()
        {
            self.command_step(by, cx);
            true
        } else {
            false
        }
    }

    /// Esc in the composer or the conversation: closes what is open over it, then lets go of the
    /// selected text, and only then ends the running turn.
    fn esc_or_stop(&mut self, cx: &mut Context<Self>) {
        if self.leave_selection(cx) {
            return;
        }
        if self.commands(cx).is_some() {
            self.close_commands(cx);
            return;
        }
        if self.menu.take().is_some() {
            cx.notify();
            return;
        }
        self.stop(cx);
    }

    /// Closes the selection's menu, or lets go of the text selected in the conversation. Returns
    /// whether there was either to see.
    fn leave_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let left = self.selection_menu.take().is_some() || {
            self.selection_pointer = None;
            self.selection.borrow_mut().clear()
        };
        if left {
            cx.notify();
        }
        left
    }

    /// The Stop button: ends the running turn at once, whatever is selected or open.
    pub(crate) fn stop(&mut self, cx: &mut Context<Self>) {
        if self.session.busy() {
            // Nothing more of the answer shows after Stop: it ends where the screen got to.
            let last = self.session.turns.len().checked_sub(1);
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
        if !click_counts(approval.shown_ms, now_ms()) {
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
        if !click_counts(approval.shown_ms, now_ms()) {
            return;
        }
        let reason = self.composer.update(cx, |a, cx| a.take(window, cx));
        self.approve(ApprovalAnswer::No(reason.trim().to_owned()), cx);
    }

    /// Moves to the next of the AI's questions once this one is answered and its answer fits
    /// (a form field says what is wrong next to it instead); sends them all after the last.
    pub(crate) fn next_question(&mut self, cx: &mut Context<Self>) {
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
        self.card_moved = true;
        let typed = self
            .picks
            .as_ref()
            .and_then(|p| p.other.get(self.page))
            .cloned()
            .unwrap_or_default();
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

    /// Opens a saved session, or a new one in the same folder.
    pub(crate) fn open(&mut self, folder: String, resume: Option<String>, cx: &mut Context<Self>) {
        if resume.is_some() && self.session.key == resume {
            self.centre = Centre::Conversation;
            self.new_from = None;
            self.opens_at = None;
            self.land();
            cx.notify();
            return;
        }
        if self.session.busy() {
            self.notice = Some(STOP_BEFORE_SWITCH.into());
            cx.notify();
            return;
        }
        self.host.send(Command::Open { folder, resume });
        self.centre = Centre::Conversation;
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
                    let _ = this.update(cx, |this, cx| this.open(folder, None, cx));
                }
            }
            Ok(Ok(None)) => {}
            // No picker on this system (or it failed): say so instead of doing nothing.
            Ok(Err(_)) | Err(_) => {
                let _ = this.update(cx, |this, cx| {
                    this.notice = Some(NO_FOLDER_PICKER.into());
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
        cx.spawn(async move |this, cx| match paths.await {
            Ok(Ok(Some(paths))) => {
                let _ = this.update(cx, |this, cx| this.attach_paths(paths, cx));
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
                this.seen.borrow_mut().redraw_all();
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
                this.seen.borrow_mut().redraw_all();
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

    fn new_session(&mut self, _: &NewSession, _: &mut Window, cx: &mut Context<Self>) {
        let folder = self.session.folder.clone();
        self.open(folder, None, cx);
    }

    fn settings(&mut self, _: &OpenSettings, _: &mut Window, cx: &mut Context<Self>) {
        self.centre = if self.centre == Centre::Settings {
            Centre::Conversation
        } else {
            Centre::Settings
        };
        cx.notify();
    }

    fn escape(&mut self, _: &StopTurn, window: &mut Window, cx: &mut Context<Self>) {
        if self.leave_selection(cx) {
            return;
        }
        // The window's Esc outranks the fields' own, so a rename is cancelled here.
        // A button that has the keyboard gives it back to the composer; in the conversation
        // with nothing else open, that's all this Esc does (see `esc_step`).
        let open = EscOpen {
            button: self.leave_button(window, cx),
            rename: self.title_edit.is_some(),
            preview: self.preview.is_some(),
            menu: self.menu.is_some(),
            page: self.centre != Centre::Conversation,
        };
        match esc_step(open) {
            EscStep::ToBox => {}
            EscStep::EndRename => self.end_rename(window, cx),
            EscStep::ClosePreview => {
                self.preview = None;
                cx.notify();
            }
            EscStep::CloseMenu => {
                // An open menu (Settings' code size, say) closes alone; the page under it stays.
                self.menu = None;
                cx.notify();
            }
            EscStep::ClosePage => {
                self.centre = Centre::Conversation;
                cx.notify();
            }
            EscStep::StopTurn => self.esc_or_stop(cx),
        }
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

    /// Sets the look for every window and remembers it.
    pub(crate) fn set_look(&mut self, look: Type, cx: &mut Context<Self>) {
        cx.set_global(look);
        crate::settings::save(look);
        cx.notify();
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Self::t(cx);
        let still = t.motion.still(self.system_still);
        crate::theme::set_still(still);
        cx.set_reduce_motion(still);
        self.watch_turn();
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
        crate::tooltip::set_menu_open(self.menu.is_some() || self.commands(cx).is_some());
        self.ease(window);
        self.keep_title_edit(window, cx);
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
        self.fit_message_box(window.viewport_size().height, t, cx);
        let viewport_w = f32::from(window.viewport_size().width);
        let narrow = viewport_w < NARROW;
        let left_open = if narrow {
            self.left_narrow
        } else {
            self.left_open
        };
        let right = if narrow {
            self.right_narrow
        } else {
            self.right_open
        };
        let left_w = clamp_panel_width(PanelSide::Left, self.left_width, viewport_w);
        let right_w = clamp_panel_width(PanelSide::Right, self.right_width, viewport_w);
        let centre = match self.centre {
            Centre::Conversation => {
                self.answers.get_mut().keep_first(self.session.turns.len());
                let read = self.answers.get_mut().reads().bytes;
                let started = std::time::Instant::now();
                let view = self.conversation(t, cx).into_any_element();
                if self.moving.get_mut().take_more() {
                    window.request_animation_frame();
                }
                if self.moving.get_mut().take_loops() {
                    self.beat(cx);
                }
                let read = self.answers.get_mut().reads().bytes - read;
                crate::redraw::frame(started.elapsed(), read);
                view
            }
            Centre::Changes => self.changes(t, cx).into_any_element(),
            Centre::Settings => div().into_any_element(),
        };
        let welcome = self.welcome.then(|| self.welcome_view(t, cx));
        let settings = (!self.welcome && self.centre == Centre::Settings)
            .then(|| self.settings_view(t, viewport_w, cx));
        let preview = self.preview_view(t, cx);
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
                    let next = dragged_panel_width(drag, f32::from(event.position.x), vw);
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
            .on_action(
                cx.listener(|this, _: &OpenCommands, window, cx| this.open_commands(window, cx)),
            )
            .on_action(cx.listener(|this, _: &AllowOnce, _, cx| {
                if this.session.approval.is_some() {
                    this.approve(ApprovalAnswer::Once, cx);
                } else {
                    this.next_question(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &TextLarger, _, cx| {
                this.set_text_size(Self::t(cx).size.larger(), cx)
            }))
            .on_action(cx.listener(|this, _: &TextSmaller, _, cx| {
                this.set_text_size(Self::t(cx).size.smaller(), cx)
            }))
            .on_action(cx.listener(|_, _: &CloseWindow, window, _| {
                window.remove_window();
            }))
            .on_action(cx.listener(|_, _: &Quit, _, cx| {
                cx.quit();
            }))
            .on_action(cx.listener(|this, _: &PageUp, _, cx| this.page(false, cx)))
            .on_action(cx.listener(|this, _: &PageDown, _, cx| this.page(true, cx)))
            .on_action(cx.listener(|this, _: &CopySelection, _, cx| {
                if let Some(text) = this.selection.borrow().selected_text() {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    this.notice = Some("Copied selection.".into());
                    cx.notify();
                }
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
                            self.sessions_pane(t, left_w, cx),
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
                        if let Some(text) = this.selection.borrow().selected_text() {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                            this.notice = Some("Copied selection.".into());
                        }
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
                d.child(
                    icon_button(
                        "toggle-sessions",
                        Icon::PanelLeft,
                        if narrow {
                            self.left_narrow
                        } else {
                            self.left_open
                        },
                        t,
                    )
                    .tooltip(crate::tooltip::text("Sessions"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if narrow {
                            this.left_narrow = !this.left_narrow;
                            this.right_narrow &= !this.left_narrow;
                        } else {
                            this.left_open = !this.left_open;
                        }
                        cx.notify();
                    })),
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
                                    .text_color(Palette::needs())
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
                                    "This session is open {} too. Turns from either show in both.",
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
                        .child(format!(
                            "{} {}",
                            files.len(),
                            if files.len() == 1 { "file" } else { "files" }
                        ))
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
                let open = if narrow {
                    self.right_narrow
                } else {
                    self.right_open
                };
                d.child(
                    icon_button("toggle-details", Icon::PanelRight, open, t)
                        .tooltip(crate::tooltip::text("Details"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if narrow {
                                this.right_narrow = !this.right_narrow;
                                this.left_narrow &= !this.right_narrow;
                            } else {
                                this.right_open = !this.right_open;
                            }
                            cx.notify();
                        })),
                )
            })
    }

    /// Opens the details pane, whatever the window's width: at a narrow width it takes the
    /// place of Sessions.
    pub(crate) fn show_details(&mut self) {
        self.right_open = true;
        self.right_narrow = true;
        self.left_narrow = false;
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
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if event.click_count >= 2 {
                        this.set_panel_width(side, default_panel_width(side));
                        this.resizing = None;
                    } else {
                        this.resizing = Some(PanelResize {
                            side,
                            start_x: f32::from(event.position.x),
                            start_width: this.panel_width(side),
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
        if let Some(Diffs::Files(files)) = &self.diffs {
            return files
                .iter()
                .map(|f| turnout_core::domain::transcript::Edit {
                    path: f.path.clone(),
                    added: f.added,
                    removed: f.removed,
                })
                .collect();
        }
        self.edited_files()
    }

    /// The files the session's turns edited, each once, with the edits' counts summed.
    pub(crate) fn edited_files(&self) -> Vec<turnout_core::domain::transcript::Edit> {
        let mut out: Vec<turnout_core::domain::transcript::Edit> = Vec::new();
        for edit in self.session.turns.iter().flat_map(|t| t.files()) {
            match out.iter_mut().find(|e| e.path == edit.path) {
                Some(e) => {
                    e.added += edit.added;
                    e.removed += edit.removed;
                }
                None => out.push(edit),
            }
        }
        out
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
        assert_eq!(dragged_panel_width(left, 340.0, 1400.0), 340.0);
        assert_eq!(dragged_panel_width(left, 0.0, 1400.0), 180.0);
        assert_eq!(dragged_panel_width(left, 1200.0, 1400.0), 560.0);

        let right = PanelResize {
            side: PanelSide::Right,
            start_x: 1100.0,
            start_width: 300.0,
        };
        assert_eq!(dragged_panel_width(right, 1000.0, 1400.0), 400.0);
        assert_eq!(dragged_panel_width(right, 1350.0, 1400.0), 220.0);
        assert_eq!(dragged_panel_width(right, 0.0, 1400.0), 600.0);

        let settings = PanelResize {
            side: PanelSide::Settings,
            start_x: 220.0,
            start_width: 220.0,
        };
        assert_eq!(dragged_panel_width(settings, 300.0, 1000.0), 300.0);
        assert_eq!(dragged_panel_width(settings, 10.0, 1000.0), 160.0);
        // In the least window, what is beside the panel keeps the room it needs.
        assert_eq!(dragged_panel_width(settings, 900.0, LEAST.0), 180.0);
        assert_eq!(dragged_panel_width(left, 900.0, LEAST.0), 220.0);
        assert_eq!(dragged_panel_width(right, 0.0, LEAST.0), 220.0);
    }
}
