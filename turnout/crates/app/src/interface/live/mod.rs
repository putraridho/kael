//! Interactive live GPUI rendering, keyboard/IME input and click handlers for Turnout.

mod changes;
mod chat;
mod chrome;
mod menus;
mod preview;
mod settings;

use preview::LiveAttachmentPreview;

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    actions, canvas, div, point, prelude::*, px, AnimationExt, AnyElement, App, Bounds, ClipboardItem, Context,
    CursorStyle, Div, ElementInputHandler, EntityInputHandler, ExternalPaths, FocusHandle, Focusable, FontWeight,
    KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathPromptOptions, Pixels, Point,
    ScrollHandle, SharedString, UTF16Selection, Window,
};
use jev_chat_core::ipc::{ChatAttachment, ChatDecision, ChatMode, ChatPin, ChatRole, ChatSessionState};
use jev_usage_core::ipc::ProviderKey;
use turnout_conversation::domain::{
    format_attachment_size, format_session_markdown, is_long_paste, CommandMenuEntry, CommandMenuModel,
    ComposerSpec, ConversationItem, TurnBlock, VerifyMode, MAX_ATTACHMENTS,
};
use turnout_conversation::infrastructure::{center_from_session_state_revealed, composer_attachments_from_staged};
use turnout_conversation::interface::composer::{
    render_attachment_pill_with_path, render_composer_attachment, render_more_chip,
};
use turnout_conversation::interface::turns::{
    render_conversation_interactive_for_chat, LiveStepScroll, TurnActionHandlers,
};
use turnout_details::domain::{DetailsSidebar, DiffFile, DiffItem, DiffLineKind, FileStatus, ReviewChangesModel, UsageEntry};
use turnout_details::render_provider_usage;
use turnout_kit::interface::parts::{
    bottom_pin_scroll, brand_mark, button, caret_blink_animation, code_span, diff_counts, enter_animation, icon_button,
    kbd, menu_box, menu_divider, menu_item, overlay, pulsing_status_dot, section_header, smooth_transition, status_dot,
    switch_pill, turnout_icon, usage_ring, vertical_scrollbar, MenuRowSpec,
};
use turnout_kit::{ButtonVariant, IconName, Palette, ProviderMark, Spacing, Status, TextSize, ThemeMode, MONO, SANS, SERIF};
use turnout_sessions::domain::SessionsSidebar;
use turnout_settings::domain::{ReleaseEntry, SettingsSection, SettingsWindowModel};
use turnout_settings::infrastructure::live_changelog_releases;

use crate::domain::cursor::{
    line_end_at, line_start_at, move_line_down, move_line_up, next_char_boundary, next_paragraph_boundary,
    next_word_boundary, prev_char_boundary, prev_paragraph_boundary, prev_word_boundary,
};
use crate::domain::ScreenSlug;
use crate::infrastructure::clipboard::{
    classify_clipboard_item, normalize_clipboard_image, read_os_file_clipboard, ClipboardPaste,
};
use crate::infrastructure::{
    load_prefs, open_in_terminal, save_prefs, user_message_id_for_turn, write_markdown_file, LiveHandle, TurnoutPrefs,
    WorkspaceDiff,
};
use crate::interface::{render_design_screen, TurnoutShell};

#[allow(missing_docs)]
mod keys {
    use super::actions;
    actions!(
        turnout,
        [
            Quit,
            ToggleLeft,
            ToggleRight,
            NewSession,
            OpenCommands,
            OpenSettings,
            OpenChanges,
            Backspace,
            DeleteWordBack,
            DeleteWordForward,
            DeleteLineBack,
            DeleteLineForward,
            Delete,
            MoveLeft,
            MoveRight,
            MoveWordLeft,
            MoveWordRight,
            MoveLineStart,
            MoveLineEnd,
            MoveDocStart,
            MoveDocEnd,
            MoveParagraphStart,
            MoveParagraphEnd,
            MoveUp,
            MoveDown,
            SelectLeft,
            SelectRight,
            SelectWordLeft,
            SelectWordRight,
            SelectLineStart,
            SelectLineEnd,
            SelectDocStart,
            SelectDocEnd,
            SelectParagraphStart,
            SelectParagraphEnd,
            SelectUp,
            SelectDown,
            SelectAll,
            Copy,
            Cut,
            Paste,
            Newline,
            Submit,
            ApproveAllow,
            Escape
        ]
    );
}

use keys::{
    ApproveAllow, Backspace, Copy, Cut, Delete, DeleteLineBack, DeleteLineForward, DeleteWordBack, DeleteWordForward,
    Escape, MoveDocEnd, MoveDocStart, MoveDown, MoveLeft, MoveLineEnd, MoveLineStart, MoveParagraphEnd,
    MoveParagraphStart, MoveRight, MoveUp, MoveWordLeft, MoveWordRight, NewSession, Newline, OpenChanges, OpenCommands,
    OpenSettings, Paste, Quit, SelectAll, SelectDocEnd, SelectDocStart, SelectDown, SelectLeft, SelectLineEnd,
    SelectLineStart, SelectParagraphEnd, SelectParagraphStart, SelectRight, SelectUp, SelectWordLeft, SelectWordRight,
    Submit, ToggleLeft, ToggleRight,
};

/// Key context tag for Turnout's main live shell.
pub const KEY_CONTEXT: &str = "TurnoutShell";

/// Registers macOS and cross-platform keyboard shortcuts for the interactive Turnout window.
pub fn bind_keys(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    let mut bindings = vec![
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("ctrl-q", Quit, None),
        KeyBinding::new("cmd-b", ToggleLeft, None),
        KeyBinding::new("ctrl-b", ToggleLeft, None),
        KeyBinding::new("cmd-j", ToggleRight, None),
        KeyBinding::new("ctrl-j", ToggleRight, None),
        KeyBinding::new("cmd-n", NewSession, None),
        KeyBinding::new("ctrl-n", NewSession, None),
        KeyBinding::new("cmd-k", OpenCommands, None),
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("ctrl-,", OpenSettings, None),
        KeyBinding::new("cmd-d", OpenChanges, None),
        KeyBinding::new("ctrl-d", OpenChanges, None),
        KeyBinding::new("cmd-enter", ApproveAllow, None),
        KeyBinding::new("ctrl-enter", ApproveAllow, None),
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("shift-backspace", Backspace, ctx),
        KeyBinding::new("alt-backspace", DeleteWordBack, ctx),
        KeyBinding::new("ctrl-backspace", DeleteWordBack, ctx),
        KeyBinding::new("alt-delete", DeleteWordForward, ctx),
        KeyBinding::new("ctrl-delete", DeleteWordForward, ctx),
        KeyBinding::new("cmd-backspace", DeleteLineBack, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new("left", MoveLeft, ctx),
        KeyBinding::new("right", MoveRight, ctx),
        KeyBinding::new("up", MoveUp, ctx),
        KeyBinding::new("down", MoveDown, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new("shift-up", SelectUp, ctx),
        KeyBinding::new("shift-down", SelectDown, ctx),
        KeyBinding::new("alt-left", MoveWordLeft, ctx),
        KeyBinding::new("alt-right", MoveWordRight, ctx),
        KeyBinding::new("alt-shift-left", SelectWordLeft, ctx),
        KeyBinding::new("alt-shift-right", SelectWordRight, ctx),
        KeyBinding::new("ctrl-left", MoveWordLeft, ctx),
        KeyBinding::new("ctrl-right", MoveWordRight, ctx),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, ctx),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, ctx),
        KeyBinding::new("alt-up", MoveParagraphStart, ctx),
        KeyBinding::new("alt-down", MoveParagraphEnd, ctx),
        KeyBinding::new("alt-shift-up", SelectParagraphStart, ctx),
        KeyBinding::new("alt-shift-down", SelectParagraphEnd, ctx),
        KeyBinding::new("home", MoveLineStart, ctx),
        KeyBinding::new("cmd-left", MoveLineStart, ctx),
        KeyBinding::new("end", MoveLineEnd, ctx),
        KeyBinding::new("cmd-right", MoveLineEnd, ctx),
        KeyBinding::new("shift-home", SelectLineStart, ctx),
        KeyBinding::new("cmd-shift-left", SelectLineStart, ctx),
        KeyBinding::new("shift-end", SelectLineEnd, ctx),
        KeyBinding::new("cmd-shift-right", SelectLineEnd, ctx),
        KeyBinding::new("cmd-up", MoveDocStart, ctx),
        KeyBinding::new("ctrl-home", MoveDocStart, ctx),
        KeyBinding::new("cmd-down", MoveDocEnd, ctx),
        KeyBinding::new("ctrl-end", MoveDocEnd, ctx),
        KeyBinding::new("cmd-shift-up", SelectDocStart, ctx),
        KeyBinding::new("ctrl-shift-home", SelectDocStart, ctx),
        KeyBinding::new("cmd-shift-down", SelectDocEnd, ctx),
        KeyBinding::new("ctrl-shift-end", SelectDocEnd, ctx),
        KeyBinding::new("cmd-a", SelectAll, ctx),
        KeyBinding::new("cmd-c", Copy, ctx),
        KeyBinding::new("ctrl-c", Copy, ctx),
        KeyBinding::new("cmd-x", Cut, ctx),
        KeyBinding::new("ctrl-x", Cut, ctx),
        KeyBinding::new("cmd-v", Paste, ctx),
        KeyBinding::new("ctrl-v", Paste, ctx),
        KeyBinding::new("shift-enter", Newline, ctx),
        KeyBinding::new("alt-enter", Newline, ctx),
        KeyBinding::new("enter", Submit, ctx),
        KeyBinding::new("escape", Escape, None),
    ];
    #[cfg(target_os = "macos")]
    bindings.extend([
        KeyBinding::new("ctrl-a", MoveLineStart, ctx),
        KeyBinding::new("ctrl-e", MoveLineEnd, ctx),
        KeyBinding::new("ctrl-k", DeleteLineForward, ctx),
    ]);
    #[cfg(not(target_os = "macos"))]
    bindings.extend([
        KeyBinding::new("ctrl-a", SelectAll, ctx),
        KeyBinding::new("ctrl-k", OpenCommands, None),
    ]);
    cx.bind_keys(bindings);
}

/// Active sub-view inside the live Turnout window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActiveSurface {
    /// Main three-column coding-agent chat view.
    #[default]
    Chat,
    /// `6.1 · Review changes` unified diff view over the active workspace.
    Changes,
    /// `7.1 / 7.2 · Settings` view (`Appearance` and `What's new`).
    Settings,
    /// Interactive preview of one of the 23 canonical Lunagraph design screens.
    Preview(ScreenSlug),
}

/// Floating popup menu currently open above the live shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenPopup {
    /// `2.1 · Commands` palette (`/` or `⌘K`).
    Commands,
    /// Permission mode picker (`Ask`, `Edit`, `Plan`, `Auto`).
    Mode,
    /// `2.2 · Model, effort and orchestrate` picker.
    Models,
    /// `6.2 · Session actions` overflow menu (`⋯`).
    SessionActions,
}

/// Filter tab at the top of the `Sessions` rail (`Turnout · Effort and orchestrate · 1440`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionFilter {
    /// Every session.
    #[default]
    All,
    /// Sessions currently needing approval or attention.
    NeedsYou,
    /// Sessions belonging to the active folder.
    ThisFolder,
}

/// Active right-hand submenu opened beside the Model picker (`2.2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelSubmenu {
    /// Lists catalog models for the hovered/selected provider.
    Provider(ProviderKey),
    /// Reasoning effort selector (`Low`, `Medium`, `High`, `Max`).
    Effort,
}

/// Active submenu opened beside the Session actions overflow menu (`6.2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionSubmenu {
    /// Post-turn verification policy (`Auto`, `Always`, `Off`).
    Verify,
    /// Tag picker for the active session.
    Tag,
}

/// Submenu state to set when hovering a `cta_wrap_submenu` row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HoverSubmenu {
    Model(Option<ModelSubmenu>),
    Session(Option<SessionSubmenu>),
}

/// Which side panel edge is being dragged to resize.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeTarget {
    /// Left `Sessions` rail.
    Left,
    /// Right `Details` or `Changes › Files` rail.
    Right,
    /// Left `Settings` navigation rail.
    SettingsNav,
}

/// Active pointer drag state for resizing a panel.
#[derive(Clone, Copy, Debug)]
pub struct DragResize {
    /// Panel being resized.
    pub target: ResizeTarget,
    /// Pointer x position at drag start.
    pub start_x: f32,
    /// Panel width at drag start.
    pub start_width: f32,
}

/// Rewind target awaiting user confirmation (`Put files back to before this turn`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingRewind {
    /// Initiating user message ID passed to `ChatServiceHandle::rewind`.
    pub message_id: u64,
    /// Files that will be restored to their pre-turn checkpoint.
    pub files: Vec<String>,
    /// Number of logged turns that will be rewound.
    pub turns: usize,
}

const DEFAULT_LEFT_WIDTH: f32 = 256.0;
const DEFAULT_RIGHT_WIDTH: f32 = 296.0;
const DEFAULT_SETTINGS_NAV_WIDTH: f32 = 210.0;

/// Interactive mutable state owned by [`TurnoutShell`] when running in live mode.
pub struct LiveUiState {
    /// Runtime bridge to `jev-chat-io`, `jev-usage-io` and git.
    pub handle: LiveHandle,
    /// Focus handle for the composer and keyboard shortcuts.
    pub focus: FocusHandle,
    /// Latest chat session snapshot.
    pub chat: ChatSessionState,
    /// Latest sessions sidebar model.
    pub sidebar: SessionsSidebar,
    /// Latest details sidebar model.
    pub details: DetailsSidebar,
    /// Latest workspace git diff snapshot.
    pub diff: WorkspaceDiff,
    /// Current composer draft text.
    pub draft: String,
    /// Current caret UTF-8 byte offset inside `draft`.
    pub cursor: usize,
    /// Selection anchor UTF-8 byte offset inside `draft` (equals `cursor` when no selection).
    pub anchor: usize,
    /// Optional IME marked UTF-8 byte range inside `draft`.
    pub marked: Option<Range<usize>>,
    /// Files staged in the composer for the next turn.
    pub staged: Vec<ChatAttachment>,
    /// Whether external files are currently being dragged over the window.
    pub drag_over_files: bool,
    /// Currently displayed surface (`Chat`, `Changes`, `Settings`, or `Preview`).
    pub surface: ActiveSurface,
    /// Currently open popup menu, if any.
    pub popup: Option<OpenPopup>,
    /// Active submenu beside the Model menu, if any.
    pub model_submenu: Option<ModelSubmenu>,
    /// Active submenu beside the Session actions menu, if any.
    pub session_submenu: Option<SessionSubmenu>,
    /// Selected reasoning effort label in the Model menu (`Default`, `Auto`, `Low`, `Medium`, `High`).
    pub effort: &'static str,
    /// Persistent long-running Codex mode (`Work for hours` toggle in Effort submenu).
    pub work_for_hours: bool,
    /// Whether the model's reasoning is shown (`Show the model's reasoning` toggle in Session actions).
    pub show_reasoning: bool,
    /// Post-turn verification policy (`Check each turn's changes` in Session actions).
    pub verify_mode: VerifyMode,
    /// Pinned session keys (`Pin to the top`).
    pub pinned_sessions: HashSet<String>,
    /// User-assigned session tags (`Add a tag`) keyed by session key.
    pub session_tags: HashMap<String, String>,
    /// Archived session keys (`Archive`).
    pub archived_sessions: HashSet<String>,
    /// Turn index whose `Put files back to before this turn` chip is currently hovered.
    pub hovered_rewind: Option<usize>,
    /// Rewind checkpoint awaiting confirmation (`Put files back to before this turn`).
    pub pending_rewind: Option<PendingRewind>,
    /// Active full-window attachment preview lightbox (`3.2 · Attachment preview`).
    pub attachment_preview: Option<LiveAttachmentPreview>,
    /// Brief toast message shown after a session/turn action completes.
    pub toast: Option<SharedString>,
    /// Active filter tab in the left `Sessions` rail.
    pub session_filter: SessionFilter,
    /// Selected index inside the `Commands` menu.
    pub command_index: usize,
    /// Whether the `Usage` section in `Details` is expanded.
    pub usage_open: bool,
    /// Whether the `Workers` section in `Details` is expanded.
    pub workers_open: bool,
    /// Whether the `Files` section in `Details` is expanded.
    pub files_open: bool,
    /// Whether the streaming step bar list is expanded.
    pub steps_open: bool,
    /// Selected section in `Settings`.
    pub settings_section: SettingsSection,
    /// Selected text size in `Settings › Appearance`.
    pub text_size: TextSize,
    /// Selected spacing in `Settings › Appearance`.
    pub spacing: Spacing,
    /// Cached changelog releases for `Settings › What's new`.
    pub releases: Vec<ReleaseEntry>,
    /// Resizable width of the left `Sessions` rail.
    pub left_width: f32,
    /// Resizable width of the right `Details` / `Files` rail.
    pub right_width: f32,
    /// Resizable width of the `Settings` navigation rail.
    pub settings_nav_width: f32,
    /// Currently active panel drag resize, if any.
    pub dragging: Option<DragResize>,
    /// Identifier of the currently hovered interactive control for smooth hover fade-in.
    pub hovered: Option<SharedString>,
    /// Scroll handle for the `Sessions` sidebar list.
    pub sessions_scroll: ScrollHandle,
    /// Scroll handle for the `Details` sidebar.
    pub details_scroll: ScrollHandle,
    /// Scroll handle for the conversation transcript.
    pub transcript_scroll: ScrollHandle,
    /// Scroll handle for the active streaming step bar's step list.
    pub live_steps_scroll: ScrollHandle,
    /// Per-step-bar scroll handles for finished/historical step lists.
    pub step_scrolls: Rc<RefCell<HashMap<usize, ScrollHandle>>>,
    /// Keeps the active streaming step list pinned to its bottom as new steps arrive.
    pub live_steps_pin_to_bottom: bool,
    /// Scroll handle for the `Commands` palette.
    pub commands_scroll: ScrollHandle,
    /// Scroll handle for the model picker submenu.
    pub model_submenu_scroll: ScrollHandle,
    /// Scroll handle for the `Changes` diff pane.
    pub changes_scroll: ScrollHandle,
    /// Scroll handle for the `Changes › Files` rail.
    pub changes_files_scroll: ScrollHandle,
    /// Scroll handle for `Settings` pages.
    pub settings_scroll: ScrollHandle,
    /// Scroll handle for expanded composer attachment pills (> 6 attachments).
    pub attachments_scroll: ScrollHandle,
    /// Whether the composer attachment strip (> 6 attachments) is expanded to its 3-row scroll box.
    pub attachments_expanded: bool,
    /// Explicit user expand/collapse overrides per step-bar index (`None` follows each bar's default).
    pub step_overrides: HashMap<usize, bool>,
    /// Keeps the transcript pinned to the post-layout bottom while streaming or after sending.
    pub pin_to_bottom: bool,
    /// Recently copied element key (flashes `Copied ✓` for 1.5 s).
    pub copied_key: Option<SharedString>,
    /// Timestamp when the current in-flight turn began (drives the live elapsed timer).
    pub turn_started_at: Option<Instant>,
    /// Revealed UTF-8 byte length of `chat.streaming_text` for smooth 60 fps streaming interpolation.
    pub revealed_bytes: Cell<usize>,
    /// Timestamp of the last streaming reveal frame step.
    pub last_reveal_at: Cell<Instant>,
}

impl LiveUiState {
    /// Initializes live UI state from a started [`LiveHandle`] and subscribes to live background feeds.
    pub fn new(handle: LiveHandle, window: &mut Window, cx: &mut Context<TurnoutShell>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let prefs = load_prefs();
        let chat = handle.chat_state();
        let initially_busy = chat.busy;
        let diff = handle.empty_workspace_diff(&chat.workspace);
        let sidebar = handle.load_sidebar(&chat);
        let details = handle.load_details(true, diff.file_count);
        let releases = live_changelog_releases();

        Self::spawn_chat_listener(&handle, cx);
        Self::spawn_usage_listener(&handle, cx);
        Self::spawn_busy_ticker(cx);
        Self::spawn_diff_refresh(&handle, chat.workspace.clone(), None, cx);

        Self {
            handle,
            focus,
            chat,
            sidebar,
            details,
            diff,
            draft: String::new(),
            cursor: 0,
            anchor: 0,
            marked: None,
            staged: Vec::new(),
            drag_over_files: false,
            surface: ActiveSurface::Chat,
            popup: None,
            model_submenu: None,
            session_submenu: None,
            effort: prefs.effort,
            work_for_hours: prefs.work_for_hours,
            show_reasoning: prefs.show_reasoning,
            verify_mode: prefs.verify_mode,
            pinned_sessions: HashSet::new(),
            session_tags: HashMap::new(),
            archived_sessions: HashSet::new(),
            hovered_rewind: None,
            pending_rewind: None,
            attachment_preview: None,
            toast: None,
            session_filter: SessionFilter::All,
            command_index: 0,
            usage_open: true,
            workers_open: false,
            files_open: false,
            steps_open: true,
            settings_section: SettingsSection::Appearance,
            text_size: prefs.text_size,
            spacing: prefs.spacing,
            releases,
            left_width: prefs.left_width,
            right_width: prefs.right_width,
            settings_nav_width: DEFAULT_SETTINGS_NAV_WIDTH,
            dragging: None,
            hovered: None,
            sessions_scroll: ScrollHandle::new(),
            details_scroll: ScrollHandle::new(),
            transcript_scroll: ScrollHandle::new(),
            live_steps_scroll: ScrollHandle::new(),
            step_scrolls: Rc::new(RefCell::new(HashMap::new())),
            live_steps_pin_to_bottom: true,
            commands_scroll: ScrollHandle::new(),
            model_submenu_scroll: ScrollHandle::new(),
            changes_scroll: ScrollHandle::new(),
            changes_files_scroll: ScrollHandle::new(),
            settings_scroll: ScrollHandle::new(),
            attachments_scroll: ScrollHandle::new(),
            attachments_expanded: false,
            step_overrides: HashMap::new(),
            pin_to_bottom: true,
            copied_key: None,
            turn_started_at: initially_busy.then(Instant::now),
            revealed_bytes: Cell::new(0),
            last_reveal_at: Cell::new(Instant::now()),
        }
    }

    fn spawn_chat_listener(handle: &LiveHandle, cx: &mut Context<TurnoutShell>) {
        let mut rx = handle.subscribe_chat();
        let h = handle.clone();
        cx.spawn(async move |weak, cx| {
            let mut last_meta: Option<(u32, bool, usize, String)> = None;
            loop {
                let recv = cx.background_executor().spawn(async move {
                    let res = rx.recv().await;
                    (res, rx)
                });
                let (res, next_rx) = recv.await;
                rx = next_rx;
                match res {
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
                cx.background_executor().timer(Duration::from_millis(12)).await;
                let h_bg = h.clone();
                let chat = cx.background_executor().spawn(async move { h_bg.chat_state() }).await;
                let cur_meta = (
                    chat.chat_id,
                    chat.busy,
                    chat.messages.len(),
                    chat.workspace.clone(),
                );
                let need_heavy = last_meta.as_ref() != Some(&cur_meta);
                last_meta = Some(cur_meta);
                if need_heavy {
                    let h_heavy = h.clone();
                    let workspace = chat.workspace.clone();
                    let chat_snapshot = chat.clone();
                    let weak_heavy = weak.clone();
                    cx.spawn(async move |cx| {
                        let heavy = cx
                            .background_executor()
                            .spawn(async move {
                                let diff = h_heavy.read_workspace_diff(&workspace);
                                let sidebar = h_heavy.load_sidebar(&chat_snapshot);
                                let details = h_heavy.load_details(true, diff.file_count);
                                (diff, sidebar, details)
                            })
                            .await;
                        let (diff, sidebar, mut details) = heavy;
                        let _ = weak_heavy.update(cx, |shell, cx| {
                            if let Some(live) = &mut shell.live {
                                details.usage_open = live.usage_open;
                                live.details = details;
                                live.diff = diff;
                                live.sidebar = sidebar;
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
                let alive = weak
                    .update(cx, |shell, cx| {
                        if let Some(live) = &mut shell.live {
                            let was_busy = live.chat.busy;
                            let switched_chat = live.chat.chat_id != chat.chat_id;
                            let steps_grew = chat.streaming_tools.len() > live.chat.streaming_tools.len();
                            let grew = chat.messages.len() != live.chat.messages.len()
                                || chat.streaming_text.len() != live.chat.streaming_text.len()
                                || chat.streaming_tools.len() != live.chat.streaming_tools.len()
                                || chat.streaming_thinking.len() != live.chat.streaming_thinking.len();
                            let max_y = f32::from(live.transcript_scroll.max_offset().y);
                            let scrolled = (-f32::from(live.transcript_scroll.offset().y)).max(0.0);
                            let near_bottom = max_y <= 1.0 || scrolled + 100.0 >= max_y;
                            let steps_max_y = f32::from(live.live_steps_scroll.max_offset().y);
                            let steps_scrolled = (-f32::from(live.live_steps_scroll.offset().y)).max(0.0);
                            let steps_near_bottom = steps_max_y <= 1.0 || steps_scrolled + 32.0 >= steps_max_y;
                            if !was_busy && chat.busy {
                                live.turn_started_at = Some(Instant::now());
                                live.live_steps_pin_to_bottom = true;
                                live.live_steps_scroll.set_offset(point(px(0.0), px(0.0)));
                            } else if !chat.busy {
                                live.turn_started_at = None;
                            }
                            let route_changed = chat.active_route != live.chat.active_route;
                            if switched_chat
                                || !chat.busy
                                || route_changed
                                || chat.streaming_text.len() < live.revealed_bytes.get()
                            {
                                live.revealed_bytes.set(chat.streaming_text.len());
                                live.last_reveal_at.set(Instant::now());
                            }
                            live.chat = chat;
                            if switched_chat {
                                live.step_overrides.clear();
                                live.step_scrolls.borrow_mut().clear();
                                live.attachments_expanded = false;
                                live.attachment_preview = None;
                                live.pin_to_bottom = true;
                                live.live_steps_pin_to_bottom = true;
                                live.live_steps_scroll.set_offset(point(px(0.0), px(0.0)));
                                live.transcript_scroll.scroll_to_bottom();
                            } else {
                                if (grew || (was_busy && !live.chat.busy)) && (near_bottom || live.pin_to_bottom) {
                                    live.pin_to_bottom = true;
                                }
                                if steps_grew && (steps_near_bottom || live.live_steps_pin_to_bottom) {
                                    live.live_steps_pin_to_bottom = true;
                                }
                            }
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn spawn_busy_ticker(cx: &mut Context<TurnoutShell>) {
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = weak
                    .update(cx, |shell, cx| {
                        if shell.live.as_ref().is_some_and(|l| l.chat.busy) {
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn spawn_usage_listener(handle: &LiveHandle, cx: &mut Context<TurnoutShell>) {
        let Some(mut rx) = handle.subscribe_usage() else {
            return;
        };
        let h = handle.clone();
        cx.spawn(async move |weak, cx| {
            loop {
                let wait = cx.background_executor().spawn(async move {
                    let ok = rx.changed().await.is_ok();
                    (ok, rx)
                });
                let (ok, next_rx) = wait.await;
                rx = next_rx;
                if !ok {
                    break;
                }
                let h_bg = h.clone();
                let mut details = cx.background_executor().spawn(async move { h_bg.load_details(true, 0) }).await;
                let alive = weak
                    .update(cx, |shell, cx| {
                        if let Some(live) = &mut shell.live {
                            details.usage_open = live.usage_open;
                            details.files_meta = Some(format!("{} changed", live.diff.file_count));
                            live.details = details;
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    /// Computes `git diff` off the UI thread and updates `diff` (and optional selected file) when ready.
    pub fn spawn_diff_refresh(
        handle: &LiveHandle,
        workspace: String,
        select_path: Option<String>,
        cx: &mut Context<TurnoutShell>,
    ) {
        let h = handle.clone();
        cx.spawn(async move |weak, cx| {
            let ws = workspace.clone();
            let diff = cx
                .background_executor()
                .spawn(async move { h.read_workspace_diff(&ws) })
                .await;
            let _ = weak.update(cx, |shell, cx| {
                if let Some(live) = &mut shell.live {
                    if live.chat.workspace == workspace {
                        live.diff = diff;
                        if let Some(path) = select_path.as_deref() {
                            if let Some(idx) = find_diff_file_index(path, &live.diff.review.files, &live.chat.workspace) {
                                live.select_diff_file(idx);
                            }
                        }
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Refreshes chat, history, usage snapshots immediately and schedules an async git diff refresh.
    pub fn refresh_now(&mut self, cx: &mut Context<TurnoutShell>) {
        self.chat = self.handle.chat_state();
        self.sidebar = self.handle.load_sidebar(&self.chat);
        self.details = self.handle.load_details(self.usage_open, self.diff.file_count);
        Self::spawn_diff_refresh(&self.handle, self.chat.workspace.clone(), None, cx);
    }

    /// Returns the ordered selected byte range inside `draft`, snapped to valid UTF-8 boundaries.
    pub fn selection_range(&self) -> Range<usize> {
        let a = clamp_char_boundary(&self.draft, self.anchor);
        let c = clamp_char_boundary(&self.draft, self.cursor);
        a.min(c)..a.max(c)
    }

    /// Inserts `text` at the current caret, replacing any active selection.
    pub fn insert_text(&mut self, text: &str) {
        let cleaned = text.replace('\r', "");
        let range = self.selection_range();
        self.draft.replace_range(range.clone(), &cleaned);
        let pos = range.start + cleaned.len();
        self.cursor = pos;
        self.anchor = pos;
        self.marked = None;
    }

    /// Deletes the active selection, or one Unicode scalar before the caret.
    pub fn backspace(&mut self) {
        let range = self.selection_range();
        if !range.is_empty() {
            self.draft.replace_range(range.clone(), "");
            self.cursor = range.start;
            self.anchor = range.start;
        } else if self.cursor > 0 {
            let prev = prev_char_boundary(&self.draft, self.cursor);
            self.draft.replace_range(prev..self.cursor, "");
            self.cursor = prev;
            self.anchor = prev;
        }
        self.marked = None;
    }

    /// Deletes the active selection, or one Unicode scalar after the caret.
    pub fn delete_forward(&mut self) {
        let range = self.selection_range();
        if !range.is_empty() {
            self.draft.replace_range(range.clone(), "");
            self.cursor = range.start;
            self.anchor = range.start;
        } else if self.cursor < self.draft.len() {
            let next = next_char_boundary(&self.draft, self.cursor);
            self.draft.replace_range(self.cursor..next, "");
        }
        self.marked = None;
    }

    /// Moves the caret to `pos`, collapsing the selection unless `extend_selection` is true.
    pub fn move_cursor_to(&mut self, pos: usize, extend_selection: bool) {
        let clamped = pos.min(self.draft.len());
        self.cursor = clamped;
        if !extend_selection {
            self.anchor = clamped;
        }
        self.marked = None;
    }

    /// Deletes the previous word before the caret (`Option+Backspace` / `Ctrl+Backspace`).
    pub fn delete_word_back(&mut self) {
        let range = self.selection_range();
        if !range.is_empty() {
            self.backspace();
            return;
        }
        let pos = prev_word_boundary(&self.draft, self.cursor);
        let cur = self.cursor.min(self.draft.len());
        self.draft.replace_range(pos..cur, "");
        self.cursor = pos;
        self.anchor = pos;
        self.marked = None;
    }

    /// Deletes the next word after the caret (`Option+Delete` / `Ctrl+Delete`).
    pub fn delete_word_forward(&mut self) {
        let range = self.selection_range();
        if !range.is_empty() {
            self.backspace();
            return;
        }
        let cur = self.cursor.min(self.draft.len());
        let next = next_word_boundary(&self.draft, cur);
        self.draft.replace_range(cur..next, "");
        self.cursor = cur;
        self.anchor = cur;
        self.marked = None;
    }

    /// Deletes from the start of the current line to the caret (`Cmd+Backspace`).
    pub fn delete_line_back(&mut self) {
        let range = self.selection_range();
        if !range.is_empty() {
            self.backspace();
            return;
        }
        let cur = self.cursor.min(self.draft.len());
        let line_start = line_start_at(&self.draft, cur);
        self.draft.replace_range(line_start..cur, "");
        self.cursor = line_start;
        self.anchor = line_start;
        self.marked = None;
    }

    /// Deletes from the caret to the end of the current line (`Ctrl+K` on macOS).
    pub fn delete_line_forward(&mut self) {
        let range = self.selection_range();
        if !range.is_empty() {
            self.backspace();
            return;
        }
        let cur = self.cursor.min(self.draft.len());
        let line_end = line_end_at(&self.draft, cur);
        let end = if line_end == cur && cur < self.draft.len() {
            next_char_boundary(&self.draft, cur)
        } else {
            line_end
        };
        self.draft.replace_range(cur..end, "");
        self.cursor = cur;
        self.anchor = cur;
        self.marked = None;
    }

    /// Replaces the draft with `prompt` and appends `attachments` into `staged` (used when taking
    /// back a queued message for editing).
    pub fn load_for_edit(&mut self, prompt: String, attachments: Vec<ChatAttachment>) {
        self.draft = prompt;
        let end = self.draft.len();
        self.cursor = end;
        self.anchor = end;
        self.marked = None;
        for att in attachments {
            if self.staged.len() >= MAX_ATTACHMENTS {
                break;
            }
            if !self.staged.iter().any(|e| e.path == att.path) {
                self.staged.push(att);
            }
        }
    }

    /// Clears the draft and resets caret/selection to 0.
    pub fn clear_draft(&mut self) {
        self.draft.clear();
        self.cursor = 0;
        self.anchor = 0;
        self.marked = None;
    }

    /// Stable key identifying the active session for rename/pin/tag/archive metadata.
    #[must_use]
    pub fn current_session_key(&self) -> String {
        self.chat
            .session_path
            .clone()
            .unwrap_or_else(|| format!("chat-{}", self.chat.chat_id))
    }

    /// Selects changed file `idx`, expands only it so its diff is immediately visible, and scrolls to top.
    pub fn select_diff_file(&mut self, idx: usize) {
        for (i, sf) in self.diff.review.side_files.iter_mut().enumerate() {
            sf.selected = i == idx;
        }
        for (i, df) in self.diff.review.files.iter_mut().enumerate() {
            df.open = i == idx;
        }
        self.changes_scroll.set_offset(point(px(0.0), px(0.0)));
    }
}

struct SlashSpec {
    group: &'static str,
    label: &'static str,
    hint: &'static str,
    command: &'static str,
}

const SLASH_COMMANDS: &[SlashSpec] = &[
    SlashSpec { group: "This chat", label: "Start a new session", hint: "Fresh chat in this folder", command: "/new" },
    SlashSpec { group: "This chat", label: "Copy the last answer", hint: "To your clipboard", command: "/copy" },
    SlashSpec { group: "This chat", label: "Clear draft & attachments", hint: "", command: "/clear" },
    SlashSpec { group: "Model", label: "Pin a model or toggle Auto", hint: "Opens model menu", command: "/model" },
    SlashSpec { group: "Model", label: "Toggle Orchestrate", hint: "Delegate separate parts to workers", command: "/orchestrate" },
    SlashSpec { group: "Changes", label: "Review what changed", hint: "Live git diff in this folder", command: "/diff" },
    SlashSpec { group: "App", label: "Appearance & What's new", hint: "Theme, text size, changelog", command: "/settings" },
    SlashSpec { group: "App", label: "Switch dark / light theme", hint: "", command: "/theme" },
    SlashSpec { group: "Design gallery", label: "Preview: First run setup", hint: "1.1", command: "/preview first-run" },
    SlashSpec { group: "Design gallery", label: "Preview: Shared with terminal", hint: "1.2", command: "/preview shared-terminal" },
    SlashSpec { group: "Design gallery", label: "Preview: AI working on its turn", hint: "3.3", command: "/preview working" },
    SlashSpec { group: "Design gallery", label: "Preview: Messages queued", hint: "3.4", command: "/preview queued" },
    SlashSpec { group: "Design gallery", label: "Preview: Orchestrating helpers", hint: "3.5", command: "/preview orchestrating" },
    SlashSpec { group: "Design gallery", label: "Preview: Approve a command", hint: "4.1", command: "/preview approve-command" },
    SlashSpec { group: "Design gallery", label: "Preview: AI asks a question", hint: "4.2", command: "/preview ai-question" },
    SlashSpec { group: "Design gallery", label: "Preview: Model switched mid-turn", hint: "5.1", command: "/preview model-switched" },
    SlashSpec { group: "Design gallery", label: "Preview: Model switch details", hint: "5.2", command: "/preview model-switch-details" },
    SlashSpec { group: "Design gallery", label: "Preview: Step failed", hint: "5.3", command: "/preview step-failed" },
    SlashSpec { group: "Design gallery", label: "Preview: No model could finish", hint: "5.4", command: "/preview no-model-finished" },
    SlashSpec { group: "Design gallery", label: "Preview: Review changes fixture", hint: "6.1", command: "/preview review-changes" },
];

fn filtered_slash_commands(draft: &str) -> Vec<&'static SlashSpec> {
    let query = draft.trim().strip_prefix('/').unwrap_or("").trim().to_ascii_lowercase();
    SLASH_COMMANDS
        .iter()
        .filter(|s| {
            query.is_empty()
                || s.command.to_ascii_lowercase().contains(&query)
                || s.label.to_ascii_lowercase().contains(&query)
        })
        .collect()
}

impl Focusable for TurnoutShell {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.live {
            Some(l) => l.focus.clone(),
            None => cx.focus_handle(),
        }
    }
}

fn utf16_to_byte(text: &str, utf16_idx: usize) -> usize {
    let mut u16_pos = 0;
    for (byte_pos, ch) in text.char_indices() {
        if u16_pos >= utf16_idx {
            return byte_pos;
        }
        u16_pos += ch.len_utf16();
    }
    text.len()
}

fn clamp_char_boundary(text: &str, byte_idx: usize) -> usize {
    let mut pos = byte_idx.min(text.len());
    while pos > 0 && !text.is_char_boundary(pos) {
        pos -= 1;
    }
    pos
}

fn byte_to_utf16(text: &str, byte_idx: usize) -> usize {
    let clamped = clamp_char_boundary(text, byte_idx);
    text[..clamped].encode_utf16().count()
}

impl EntityInputHandler for TurnoutShell {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let live = self.live.as_ref()?;
        let start = utf16_to_byte(&live.draft, range_utf16.start);
        let end = utf16_to_byte(&live.draft, range_utf16.end).max(start);
        actual_range.replace(byte_to_utf16(&live.draft, start)..byte_to_utf16(&live.draft, end));
        Some(live.draft[start..end].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let live = self.live.as_ref()?;
        let sel = live.selection_range();
        let range = byte_to_utf16(&live.draft, sel.start)..byte_to_utf16(&live.draft, sel.end);
        Some(UTF16Selection {
            range,
            reversed: live.cursor < live.anchor,
        })
    }

    fn marked_text_range(&self, _window: &mut Window, _cx: &mut Context<Self>) -> Option<Range<usize>> {
        let live = self.live.as_ref()?;
        let m = live.marked.as_ref()?;
        Some(byte_to_utf16(&live.draft, m.start)..byte_to_utf16(&live.draft, m.end))
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(live) = &mut self.live {
            live.marked = None;
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(live) = &mut self.live else {
            return;
        };
        if live.surface != ActiveSurface::Chat {
            return;
        }
        let cleaned = new_text.replace('\r', "");
        if let Some(r) = range_utf16 {
            let start = utf16_to_byte(&live.draft, r.start);
            let end = utf16_to_byte(&live.draft, r.end).max(start);
            live.draft.replace_range(start..end, &cleaned);
            let pos = start + cleaned.len();
            live.cursor = pos;
            live.anchor = pos;
            live.marked = None;
        } else if let Some(m) = live.marked.take() {
            let start = clamp_char_boundary(&live.draft, m.start);
            let end = clamp_char_boundary(&live.draft, m.end).max(start);
            live.draft.replace_range(start..end, &cleaned);
            let pos = start + cleaned.len();
            live.cursor = pos;
            live.anchor = pos;
        } else {
            live.insert_text(&cleaned);
        }
        Self::sync_slash_popup(live);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(live) = &mut self.live else {
            return;
        };
        if live.surface != ActiveSurface::Chat {
            return;
        }
        let cleaned = new_text.replace('\r', "");
        let start = if let Some(r) = range_utf16 {
            let s = utf16_to_byte(&live.draft, r.start);
            let e = utf16_to_byte(&live.draft, r.end).max(s);
            live.draft.replace_range(s..e, &cleaned);
            s
        } else if let Some(m) = live.marked.take() {
            let s = clamp_char_boundary(&live.draft, m.start);
            let e = clamp_char_boundary(&live.draft, m.end).max(s);
            live.draft.replace_range(s..e, &cleaned);
            s
        } else {
            let sel = live.selection_range();
            live.draft.replace_range(sel.clone(), &cleaned);
            sel.start
        };
        let pos = start + cleaned.len();
        live.cursor = pos;
        live.anchor = pos;
        live.marked = (!cleaned.is_empty()).then_some(start..pos);
        Self::sync_slash_popup(live);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(Bounds::from_corners(
            element_bounds.origin,
            point(element_bounds.origin.x + px(2.0), element_bounds.origin.y + px(20.0)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let live = self.live.as_ref()?;
        Some(live.draft.encode_utf16().count())
    }
}

impl TurnoutShell {
    fn sync_slash_popup(live: &mut LiveUiState) {
        if live.draft.starts_with('/') {
            live.popup = Some(OpenPopup::Commands);
            let count = filtered_slash_commands(&live.draft).len();
            if count == 0 {
                live.command_index = 0;
            } else if live.command_index >= count {
                live.command_index = count - 1;
            }
        } else if live.popup == Some(OpenPopup::Commands) && live.draft.is_empty() {
            live.popup = None;
        }
    }

    fn submit_live(&mut self, cx: &mut Context<Self>) {
        if let Some(live) = &mut self.live {
            if live.popup == Some(OpenPopup::Commands) {
                let items = filtered_slash_commands(&live.draft);
                if let Some(chosen) = items.get(live.command_index).copied() {
                    let toggle_theme = Self::execute_slash(live, chosen.command, cx);
                    if toggle_theme {
                        self.mode = match self.mode {
                            ThemeMode::Dark | ThemeMode::System => ThemeMode::Light,
                            ThemeMode::Light => ThemeMode::Dark,
                        };
                    }
                    cx.notify();
                    return;
                }
            }
            let text = live.draft.trim().to_owned();
            if text.starts_with('/') {
                let toggle_theme = Self::execute_slash(live, &text, cx);
                if toggle_theme {
                    self.mode = match self.mode {
                        ThemeMode::Dark | ThemeMode::System => ThemeMode::Light,
                        ThemeMode::Light => ThemeMode::Dark,
                    };
                }
                cx.notify();
                return;
            }
            if text.is_empty() && live.staged.is_empty() {
                return;
            }
            let paths: Vec<String> = live.staged.drain(..).map(|a| a.path).collect();
            live.clear_draft();
            live.popup = None;
            live.pin_to_bottom = true;
            live.turn_started_at = Some(Instant::now());
            live.handle.send_prompt(text, paths);
            live.transcript_scroll.scroll_to_bottom();
            cx.notify();
        }
    }

    fn execute_slash(live: &mut LiveUiState, raw_cmd: &str, cx: &mut Context<Self>) -> bool {
        let trimmed = raw_cmd.trim();
        live.clear_draft();
        live.popup = None;
        if let Some(new_title) = trimmed.strip_prefix("/rename") {
            live.handle.rename_session(new_title.trim().to_owned());
            return false;
        }
        if let Some(slug_raw) = trimmed.strip_prefix("/preview") {
            let target = slug_raw.trim();
            if let Some(slug) = ScreenSlug::parse(target) {
                live.surface = ActiveSurface::Preview(slug);
            } else {
                live.surface = ActiveSurface::Preview(ScreenSlug::Working);
            }
            return false;
        }
        match trimmed {
            "/new" => {
                live.staged.clear();
                live.handle.new_session();
                live.surface = ActiveSurface::Chat;
            }
            "/clear" => {
                live.staged.clear();
            }
            "/diff" => {
                LiveUiState::spawn_diff_refresh(&live.handle, live.chat.workspace.clone(), None, cx);
                live.surface = if live.surface == ActiveSurface::Changes {
                    ActiveSurface::Chat
                } else {
                    ActiveSurface::Changes
                };
            }
            "/model" => {
                live.popup = Some(OpenPopup::Models);
            }
            "/orchestrate" => {
                let next = !live.chat.orchestrate;
                live.chat.orchestrate = next;
                live.handle.set_orchestrate(next);
            }
            "/copy" => {
                if let Some(last) = live
                    .chat
                    .messages
                    .iter()
                    .rev()
                    .find(|m| m.role == ChatRole::Assistant && !m.content.is_empty())
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(last.content.clone()));
                }
            }
            "/settings" => {
                live.surface = if live.surface == ActiveSurface::Settings {
                    ActiveSurface::Chat
                } else {
                    ActiveSurface::Settings
                };
            }
            "/theme" => {
                return true;
            }
            other => {
                let paths: Vec<String> = live.staged.drain(..).map(|a| a.path).collect();
                live.handle.send_prompt(other.to_owned(), paths);
            }
        }
        false
    }

    fn stage_attachments(&mut self, added: Vec<ChatAttachment>, cx: &mut Context<Self>) {
        if let Some(live) = &mut self.live {
            let mut changed = false;
            for att in added {
                if live.staged.len() >= MAX_ATTACHMENTS {
                    break;
                }
                if !live.staged.iter().any(|e| e.path == att.path) {
                    live.staged.push(att);
                    changed = true;
                }
            }
            if changed {
                cx.notify();
            }
        }
    }

    fn attach_paths_async(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let Some(handle) = self.live.as_ref().map(|l| l.handle.clone()) else {
            return;
        };
        cx.spawn(async move |weak, cx| {
            let added = cx.background_spawn(async move { handle.check_attachments(&paths) }).await;
            let _ = weak.update(cx, |shell, cx| {
                shell.stage_attachments(added, cx);
            });
        })
        .detach();
    }

    fn attach_clipboard_image(&mut self, image: gpui::Image, cx: &mut Context<Self>) {
        let Some(handle) = self.live.as_ref().map(|l| l.handle.clone()) else {
            return;
        };
        let svg = cx.svg_renderer();
        cx.spawn(async move |weak, cx| {
            let added = cx
                .background_spawn(async move {
                    let (name, bytes) = normalize_clipboard_image(&image, svg)?;
                    handle.stage_bytes(name, &bytes)
                })
                .await;
            if let Some(att) = added {
                let _ = weak.update(cx, |shell, cx| {
                    shell.stage_attachments(vec![att], cx);
                });
            }
        })
        .detach();
    }

    fn attach_pasted_text_async(&mut self, text: String, cx: &mut Context<Self>) {
        let Some(handle) = self.live.as_ref().map(|l| l.handle.clone()) else {
            return;
        };
        let fallback = text.clone();
        cx.spawn(async move |weak, cx| {
            let added = cx.background_spawn(async move { handle.stage_text(&text) }).await;
            let _ = weak.update(cx, |shell, cx| {
                if let Some(att) = added {
                    shell.stage_attachments(vec![att], cx);
                } else if let Some(live) = &mut shell.live {
                    live.insert_text(&fallback);
                    Self::sync_slash_popup(live);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn paste_from_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(live) = &self.live else {
            return;
        };
        if live.surface != ActiveSurface::Chat {
            return;
        }
        let Some(item) = cx.read_from_clipboard() else {
            cx.spawn(async move |weak, cx| {
                let paths = cx.background_spawn(async move { read_os_file_clipboard() }).await;
                if let Some(paths) = paths {
                    let _ = weak.update(cx, |shell, cx| {
                        shell.attach_paths_async(paths, cx);
                    });
                }
            })
            .detach();
            return;
        };
        let draft_empty = self
            .live
            .as_ref()
            .is_none_or(|l| l.draft.trim().is_empty());
        match classify_clipboard_item(&item, draft_empty) {
            Some(ClipboardPaste::Paths(paths)) => self.attach_paths_async(paths, cx),
            Some(ClipboardPaste::Images(images)) => {
                for image in images {
                    self.attach_clipboard_image(image, cx);
                }
            }
            Some(ClipboardPaste::Text(text)) => {
                let can_stage_text = self
                    .live
                    .as_ref()
                    .is_some_and(|l| l.staged.len() < MAX_ATTACHMENTS);
                if is_long_paste(&text) && can_stage_text {
                    self.attach_pasted_text_async(text, cx);
                } else if let Some(live) = &mut self.live {
                    live.insert_text(&text);
                    Self::sync_slash_popup(live);
                    cx.notify();
                }
            }
            None => {}
        }
    }

    fn edit_queued_message(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(live) = &mut self.live else {
            return;
        };
        let Some(pos) = live.chat.queued.iter().position(|q| q.id == id) else {
            return;
        };
        if !live.handle.unqueue(id) {
            return;
        }
        let queued = live.chat.queued.remove(pos);
        live.load_for_edit(queued.prompt, queued.attachments);
        Self::sync_slash_popup(live);
        window.focus(&live.focus, cx);
        cx.notify();
    }

    fn prompt_attach_files(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some("Attach to Turnout".into()),
        });
        cx.spawn(async move |weak, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let _ = weak.update(cx, |shell, cx| {
                shell.attach_paths_async(paths, cx);
            });
        })
        .detach();
    }

    fn prompt_switch_folder(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open folder".into()),
        });
        cx.spawn(async move |weak, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(chosen) = paths.into_iter().next() else {
                return;
            };
            let _ = weak.update(cx, |shell, cx| {
                if let Some(live) = &mut shell.live {
                    live.staged.clear();
                    live.handle.set_workspace(chosen);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn set_hovered(&mut self, id: SharedString, on: bool, cx: &mut Context<Self>) {
        if let Some(live) = &mut self.live {
            if on {
                if live.hovered.as_ref() != Some(&id) {
                    live.hovered = Some(id);
                    cx.notify();
                }
            } else if live.hovered.as_ref() == Some(&id) {
                live.hovered = None;
                cx.notify();
            }
        }
    }

    fn is_hovered(&self, id: &str) -> bool {
        self.live
            .as_ref()
            .and_then(|l| l.hovered.as_ref())
            .is_some_and(|cur| cur.as_ref() == id)
    }

    fn hover_sheen(&self, id: &str, radius: f32, color: gpui::Hsla) -> Option<AnyElement> {
        if !self.is_hovered(id) {
            return None;
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .rounded(px(radius))
                .bg(color)
                .with_animation(SharedString::from(format!("sheen-{id}")), smooth_transition(), |el, t| {
                    el.opacity(t)
                })
                .into_any_element(),
        )
    }

    fn cta_wrap(
        &self,
        id: impl Into<SharedString>,
        radius: f32,
        hover_bg: gpui::Hsla,
        child: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        self.cta_wrap_submenu(id, radius, hover_bg, None, child, cx)
    }

    fn cta_wrap_submenu(
        &self,
        id: impl Into<SharedString>,
        radius: f32,
        hover_bg: gpui::Hsla,
        submenu_on_hover: Option<HoverSubmenu>,
        child: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<Div> {
        let key: SharedString = id.into();
        let hover_key = key.clone();
        let sheen = self.hover_sheen(key.as_ref(), radius, hover_bg);
        div()
            .id(key)
            .relative()
            .rounded(px(radius))
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .active(|s| s.top(px(1.0)))
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                this.set_hovered(hover_key.clone(), *over, cx);
                if *over {
                    if let (Some(target), Some(l)) = (submenu_on_hover, &mut this.live) {
                        match target {
                            HoverSubmenu::Model(sub) => {
                                if l.model_submenu != sub {
                                    l.model_submenu = sub;
                                    cx.notify();
                                }
                            }
                            HoverSubmenu::Session(sub) => {
                                if l.session_submenu != sub {
                                    l.session_submenu = sub;
                                    cx.notify();
                                }
                            }
                        }
                    }
                }
            }))
            .children(sheen)
            .child(child)
    }

    fn render_drag_tracker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let drag = self.live.as_ref()?.dragging?;
        let weak = cx.entity().downgrade();
        Some(
            canvas(
                |_, _, _| (),
                move |_, (), window, _| {
                    window.set_window_cursor_style(CursorStyle::ResizeColumn);
                    let moving = weak.clone();
                    window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _, cx| {
                        if phase.bubble() {
                            let x = f32::from(ev.position.x);
                            let _ = moving.update(cx, |this, cx| {
                                if let Some(l) = &mut this.live {
                                    let dx = x - drag.start_x;
                                    match drag.target {
                                        ResizeTarget::Left => {
                                            l.left_width = (drag.start_width + dx).clamp(180.0, 440.0);
                                        }
                                        ResizeTarget::Right => {
                                            l.right_width = (drag.start_width - dx).clamp(220.0, 520.0);
                                        }
                                        ResizeTarget::SettingsNav => {
                                            l.settings_nav_width = (drag.start_width + dx).clamp(160.0, 340.0);
                                        }
                                    }
                                    cx.notify();
                                }
                            });
                        }
                    });
                    let ending = weak.clone();
                    window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                        if phase.bubble() && ev.button == MouseButton::Left {
                            let _ = ending.update(cx, |this, cx| {
                                if let Some(l) = &mut this.live {
                                    l.dragging = None;
                                }
                                this.persist_prefs();
                                cx.notify();
                            });
                        }
                    });
                },
            )
            .absolute()
            .size_0()
            .into_any_element(),
        )
    }

    fn render_resize_handle(&self, target: ResizeTarget, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let id: &'static str = match target {
            ResizeTarget::Left => "resize-left",
            ResizeTarget::Right => "resize-right",
            ResizeTarget::SettingsNav => "resize-settings-nav",
        };
        let active = self
            .live
            .as_ref()
            .and_then(|l| l.dragging)
            .is_some_and(|d| d.target == target);
        let hovered = self.is_hovered(id);
        let line_color = if active { p.text2 } else { p.line_strong };
        let mut handle = div()
            .id(id)
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(8.0))
            .cursor(CursorStyle::ResizeColumn)
            .flex()
            .items_center()
            .justify_center()
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                this.set_hovered(SharedString::from(id), *over, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(l) = &mut this.live {
                        if ev.click_count >= 2 {
                            match target {
                                ResizeTarget::Left => l.left_width = DEFAULT_LEFT_WIDTH,
                                ResizeTarget::Right => l.right_width = DEFAULT_RIGHT_WIDTH,
                                ResizeTarget::SettingsNav => l.settings_nav_width = DEFAULT_SETTINGS_NAV_WIDTH,
                            }
                            l.dragging = None;
                        } else {
                            let start_width = match target {
                                ResizeTarget::Left => l.left_width,
                                ResizeTarget::Right => l.right_width,
                                ResizeTarget::SettingsNav => l.settings_nav_width,
                            };
                            l.dragging = Some(DragResize {
                                target,
                                start_x: f32::from(ev.position.x),
                                start_width,
                            });
                        }
                        cx.notify();
                    }
                }),
            );
        handle = match target {
            ResizeTarget::Left | ResizeTarget::SettingsNav => handle.right(px(-4.0)),
            ResizeTarget::Right => handle.left(px(-4.0)),
        };
        if active || hovered {
            let line = div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(3.0))
                .w(px(2.0))
                .bg(line_color)
                .with_animation(SharedString::from(format!("bar-{id}")), smooth_transition(), |el, t| {
                    el.opacity(t)
                });
            let grip = div()
                .relative()
                .w(px(4.0))
                .h(px(28.0))
                .rounded(px(2.0))
                .bg(if active { p.text } else { p.text2 })
                .with_animation(SharedString::from(format!("grip-{id}")), smooth_transition(), |el, t| {
                    el.opacity(t)
                });
            handle = handle.child(line).child(grip);
        }
        handle.into_any_element()
    }

    /// Renders the interactive live Turnout window on macOS / Linux / Windows.
    pub fn render_interactive(
        &mut self,
        width: f32,
        height: f32,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let root = div()
            .id("turnout-live-root")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle(cx))
            .w(px(width))
            .h(px(height))
            .relative()
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(p.bg)
            .font_family(SANS)
            .text_size(px(13.0))
            .text_color(p.text)
            .on_action(cx.listener(|_, _: &Quit, _, cx| cx.quit()))
            .on_action(cx.listener(|this, _: &ToggleLeft, _, cx| {
                this.left_open = !this.left_open;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleRight, _, cx| {
                this.right_open = !this.right_open;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &NewSession, window, cx| {
                if let Some(live) = &mut this.live {
                    live.staged.clear();
                    live.popup = None;
                    live.surface = ActiveSurface::Chat;
                    live.handle.new_session();
                    window.focus(&live.focus, cx);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &OpenCommands, window, cx| {
                if let Some(live) = &mut this.live {
                    live.surface = ActiveSurface::Chat;
                    live.popup = if live.popup == Some(OpenPopup::Commands) {
                        None
                    } else {
                        live.command_index = 0;
                        Some(OpenPopup::Commands)
                    };
                    window.focus(&live.focus, cx);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, _, cx| {
                if let Some(live) = &mut this.live {
                    live.popup = None;
                    live.surface = if live.surface == ActiveSurface::Settings {
                        ActiveSurface::Chat
                    } else {
                        ActiveSurface::Settings
                    };
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &OpenChanges, _, cx| {
                if let Some(live) = &mut this.live {
                    live.popup = None;
                    LiveUiState::spawn_diff_refresh(&live.handle, live.chat.workspace.clone(), None, cx);
                    live.surface = if live.surface == ActiveSurface::Changes {
                        ActiveSurface::Chat
                    } else {
                        ActiveSurface::Changes
                    };
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &ApproveAllow, _, cx| {
                if let Some(live) = &mut this.live {
                    if let Some(perm) = &live.chat.pending_permission {
                        live.handle.answer_permission(perm.request_id.clone(), ChatDecision::Allow);
                        cx.notify();
                    } else {
                        this.submit_live(cx);
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &Backspace, _, cx| {
                if let Some(live) = &mut this.live {
                    live.backspace();
                    Self::sync_slash_popup(live);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &DeleteWordBack, _, cx| {
                if let Some(live) = &mut this.live {
                    live.delete_word_back();
                    Self::sync_slash_popup(live);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &DeleteWordForward, _, cx| {
                if let Some(live) = &mut this.live {
                    live.delete_word_forward();
                    Self::sync_slash_popup(live);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &DeleteLineBack, _, cx| {
                if let Some(live) = &mut this.live {
                    live.delete_line_back();
                    Self::sync_slash_popup(live);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &DeleteLineForward, _, cx| {
                if let Some(live) = &mut this.live {
                    live.delete_line_forward();
                    Self::sync_slash_popup(live);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &Delete, _, cx| {
                if let Some(live) = &mut this.live {
                    live.delete_forward();
                    Self::sync_slash_popup(live);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &MoveLeft, _, cx| {
                if let Some(live) = &mut this.live {
                    if let Some(prev) = &mut live.attachment_preview {
                        if prev.prev() {
                            cx.notify();
                        }
                        return;
                    }
                    let sel = live.selection_range();
                    let next = if !sel.is_empty() {
                        sel.start
                    } else if live.cursor > 0 {
                        prev_char_boundary(&live.draft, live.cursor)
                    } else {
                        0
                    };
                    live.move_cursor_to(next, false);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &MoveRight, _, cx| {
                if let Some(live) = &mut this.live {
                    if let Some(prev) = &mut live.attachment_preview {
                        if prev.next() {
                            cx.notify();
                        }
                        return;
                    }
                    let sel = live.selection_range();
                    let next = if !sel.is_empty() {
                        sel.end
                    } else if live.cursor < live.draft.len() {
                        next_char_boundary(&live.draft, live.cursor)
                    } else {
                        live.draft.len()
                    };
                    live.move_cursor_to(next, false);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &MoveWordLeft, _, cx| {
                if let Some(live) = &mut this.live {
                    let sel = live.selection_range();
                    let from = if !sel.is_empty() { sel.start } else { live.cursor };
                    let next = prev_word_boundary(&live.draft, from);
                    live.move_cursor_to(next, false);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &MoveWordRight, _, cx| {
                if let Some(live) = &mut this.live {
                    let sel = live.selection_range();
                    let from = if !sel.is_empty() { sel.end } else { live.cursor };
                    let next = next_word_boundary(&live.draft, from);
                    live.move_cursor_to(next, false);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &SelectLeft, _, cx| {
                if let Some(live) = &mut this.live {
                    if live.cursor > 0 {
                        let next = prev_char_boundary(&live.draft, live.cursor);
                        live.move_cursor_to(next, true);
                        cx.notify();
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &SelectRight, _, cx| {
                if let Some(live) = &mut this.live {
                    if live.cursor < live.draft.len() {
                        let next = next_char_boundary(&live.draft, live.cursor);
                        live.move_cursor_to(next, true);
                        cx.notify();
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &SelectWordLeft, _, cx| {
                if let Some(live) = &mut this.live {
                    let next = prev_word_boundary(&live.draft, live.cursor);
                    live.move_cursor_to(next, true);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &SelectWordRight, _, cx| {
                if let Some(live) = &mut this.live {
                    let next = next_word_boundary(&live.draft, live.cursor);
                    live.move_cursor_to(next, true);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &MoveLineStart, _, cx| {
                if let Some(live) = &mut this.live {
                    let next = line_start_at(&live.draft, live.cursor);
                    live.move_cursor_to(next, false);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &MoveLineEnd, _, cx| {
                if let Some(live) = &mut this.live {
                    let next = line_end_at(&live.draft, live.cursor);
                    live.move_cursor_to(next, false);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &SelectLineStart, _, cx| {
                if let Some(live) = &mut this.live {
                    let next = line_start_at(&live.draft, live.cursor);
                    live.move_cursor_to(next, true);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &SelectLineEnd, _, cx| {
                if let Some(live) = &mut this.live {
                    let next = line_end_at(&live.draft, live.cursor);
                    live.move_cursor_to(next, true);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &MoveDocStart, _, cx| {
                if let Some(live) = &mut this.live {
                    live.move_cursor_to(0, false);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &MoveDocEnd, _, cx| {
                if let Some(live) = &mut this.live {
                    let end = live.draft.len();
                    live.move_cursor_to(end, false);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &SelectDocStart, _, cx| {
                if let Some(live) = &mut this.live {
                    live.move_cursor_to(0, true);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &SelectDocEnd, _, cx| {
                if let Some(live) = &mut this.live {
                    let end = live.draft.len();
                    live.move_cursor_to(end, true);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &MoveParagraphStart, _, cx| {
                if let Some(live) = &mut this.live {
                    let next = prev_paragraph_boundary(&live.draft, live.cursor);
                    live.move_cursor_to(next, false);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &MoveParagraphEnd, _, cx| {
                if let Some(live) = &mut this.live {
                    let next = next_paragraph_boundary(&live.draft, live.cursor);
                    live.move_cursor_to(next, false);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &SelectParagraphStart, _, cx| {
                if let Some(live) = &mut this.live {
                    let next = prev_paragraph_boundary(&live.draft, live.cursor);
                    live.move_cursor_to(next, true);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &SelectParagraphEnd, _, cx| {
                if let Some(live) = &mut this.live {
                    let next = next_paragraph_boundary(&live.draft, live.cursor);
                    live.move_cursor_to(next, true);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &SelectUp, _, cx| {
                if let Some(live) = &mut this.live {
                    let next = move_line_up(&live.draft, live.cursor);
                    live.move_cursor_to(next, true);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &SelectDown, _, cx| {
                if let Some(live) = &mut this.live {
                    let next = move_line_down(&live.draft, live.cursor);
                    live.move_cursor_to(next, true);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| {
                if let Some(live) = &mut this.live {
                    live.anchor = 0;
                    live.cursor = live.draft.len();
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &Copy, _, cx| {
                if let Some(live) = &this.live {
                    let sel = live.selection_range();
                    let text = if !sel.is_empty() {
                        live.draft[sel].to_owned()
                    } else {
                        live.draft.clone()
                    };
                    if !text.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &Cut, _, cx| {
                if let Some(live) = &mut this.live {
                    let sel = live.selection_range();
                    if !sel.is_empty() {
                        let text = live.draft[sel].to_owned();
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        live.backspace();
                        Self::sync_slash_popup(live);
                        cx.notify();
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &Paste, _, cx| {
                this.paste_from_clipboard(cx);
            }))
            .on_drag_move::<ExternalPaths>(cx.listener(|this, _event, _, cx| {
                if let Some(live) = &mut this.live {
                    if live.surface == ActiveSurface::Chat && !live.drag_over_files {
                        live.drag_over_files = true;
                        cx.notify();
                    }
                }
            }))
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                let mut should_attach = false;
                if let Some(live) = &mut this.live {
                    live.drag_over_files = false;
                    should_attach = live.surface == ActiveSurface::Chat;
                    cx.notify();
                }
                if should_attach {
                    this.attach_paths_async(paths.paths().to_vec(), cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Newline, _, cx| {
                if let Some(live) = &mut this.live {
                    live.insert_text("\n");
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &Submit, _, cx| {
                this.submit_live(cx);
            }))
            .on_action(cx.listener(|this, _: &MoveUp, window, cx| {
                let queued_last = this.live.as_ref().and_then(|live| {
                    (live.popup != Some(OpenPopup::Commands)
                        && live.draft.is_empty()
                        && live.staged.is_empty())
                    .then(|| live.chat.queued.last().map(|q| q.id))
                    .flatten()
                });
                if let Some(qid) = queued_last {
                    this.edit_queued_message(qid, window, cx);
                    return;
                }
                if let Some(live) = &mut this.live {
                    if live.popup == Some(OpenPopup::Commands) {
                        let len = filtered_slash_commands(&live.draft).len();
                        if len > 0 {
                            live.command_index = if live.command_index == 0 { len - 1 } else { live.command_index - 1 };
                            cx.notify();
                        }
                    } else {
                        let sel = live.selection_range();
                        let from = if !sel.is_empty() { sel.start } else { live.cursor };
                        let next = move_line_up(&live.draft, from);
                        live.move_cursor_to(next, false);
                        cx.notify();
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &MoveDown, _, cx| {
                if let Some(live) = &mut this.live {
                    if live.popup == Some(OpenPopup::Commands) {
                        let len = filtered_slash_commands(&live.draft).len();
                        if len > 0 {
                            live.command_index = (live.command_index + 1) % len;
                            cx.notify();
                        }
                    } else {
                        let sel = live.selection_range();
                        let from = if !sel.is_empty() { sel.end } else { live.cursor };
                        let next = move_line_down(&live.draft, from);
                        live.move_cursor_to(next, false);
                        cx.notify();
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &Escape, _, cx| {
                if let Some(live) = &mut this.live {
                    if live.attachment_preview.take().is_some() {
                        cx.notify();
                        return;
                    }
                    if live.pending_rewind.take().is_some() {
                        cx.notify();
                        return;
                    }
                    if live.popup.take().is_some() {
                        live.model_submenu = None;
                        live.session_submenu = None;
                        if live.draft == "/" {
                            live.clear_draft();
                        }
                        cx.notify();
                        return;
                    }
                    if live.surface != ActiveSurface::Chat {
                        live.surface = ActiveSurface::Chat;
                        cx.notify();
                        return;
                    }
                    if live.chat.busy {
                        live.handle.cancel_turn();
                        cx.notify();
                    }
                }
            }));

        let Some(surface) = self.live.as_ref().map(|l| l.surface) else {
            return root.into_any_element();
        };
        let drag_tracker = self.render_drag_tracker(cx);

        match surface {
            ActiveSurface::Preview(slug) => {
                let preview = render_design_screen(slug, width, height, p);
                let hover_bg = p.text.opacity(0.86);
                let exit_pill = div()
                    .h(px(28.0))
                    .px(px(12.0))
                    .rounded(px(8.0))
                    .bg(p.text)
                    .hover(move |s| s.bg(hover_bg))
                    .text_color(p.bg)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            if let Some(live) = &mut this.live {
                                live.surface = ActiveSurface::Chat;
                                cx.notify();
                            }
                        }),
                    )
                    .child(format!("Previewing {} · Back to live chat", slug.slug()))
                    .child(kbd("Esc", true, p));
                root.child(preview)
                    .child(overlay((width - 340.0).max(80.0), 8.0, exit_pill))
                    .children(drag_tracker)
                    .into_any_element()
            }
            ActiveSurface::Settings => root
                .child(
                    self.render_live_settings(p, cx)
                        .with_animation("surface-settings", enter_animation(), |el, t| el.opacity(0.85 + 0.15 * t)),
                )
                .children(drag_tracker)
                .into_any_element(),
            ActiveSurface::Changes => root
                .child(
                    self.render_live_changes(width, p, cx)
                        .with_animation("surface-changes", enter_animation(), |el, t| el.opacity(0.85 + 0.15 * t)),
                )
                .children(drag_tracker)
                .into_any_element(),
            ActiveSurface::Chat => root
                .child(self.render_live_chat(width, height, p, window, cx))
                .children(drag_tracker)
                .into_any_element(),
        }
    }

    fn show_toast(&mut self, msg: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text: SharedString = msg.into();
        if let Some(l) = &mut self.live {
            l.toast = Some(text.clone());
            cx.notify();
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(Duration::from_millis(2500)).await;
                let _ = weak.update(cx, |shell, cx| {
                    if let Some(l) = &mut shell.live {
                        if l.toast.as_ref() == Some(&text) {
                            l.toast = None;
                            cx.notify();
                        }
                    }
                });
            })
            .detach();
        }
    }

    fn prompt_save_markdown(&mut self, cx: &mut Context<Self>) {
        let Some(live) = &self.live else {
            return;
        };
        let title = live
            .chat
            .title
            .clone()
            .unwrap_or_else(|| live.sidebar.folder.name.clone());
        let entries: Vec<(bool, String, String)> = live
            .chat
            .messages
            .iter()
            .filter(|m| matches!(m.role, ChatRole::User | ChatRole::Assistant))
            .map(|m| {
                let is_user = m.role == ChatRole::User;
                let author = m.model.clone().unwrap_or_else(|| "Assistant".into());
                (is_user, author, m.content.clone())
            })
            .collect();
        let refs: Vec<(bool, &str, &str)> = entries
            .iter()
            .map(|(u, a, b)| (*u, a.as_str(), b.as_str()))
            .collect();
        let markdown = format_session_markdown(&title, &refs);
        let dir = PathBuf::from(&live.chat.workspace);
        let slug: String = title
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
            .collect::<String>()
            .trim_matches('-')
            .to_owned();
        let filename = if slug.is_empty() {
            "turnout-session.md".to_owned()
        } else {
            format!("{slug}.md")
        };
        let rx = cx.prompt_for_new_path(&dir, Some(&filename));
        cx.spawn(async move |weak, cx| {
            let Ok(Ok(Some(path))) = rx.await else {
                return;
            };
            let write_res = cx
                .background_spawn(async move {
                    let res = write_markdown_file(&path, &markdown);
                    (path, res)
                })
                .await;
            let _ = weak.update(cx, |shell, cx| match write_res {
                (path, Ok(())) => {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| "session.md".into());
                    shell.show_toast(format!("Saved {name}"), cx);
                }
                (_, Err(_)) => shell.show_toast("Failed to save Markdown", cx),
            });
        })
        .detach();
    }

}

fn base_model_id(id: &str) -> &str {
    for suffix in ["-minimal", "-low", "-medium", "-high", "-max"] {
        if let Some(stem) = id.strip_suffix(suffix) {
            if !stem.is_empty() {
                return stem;
            }
        }
    }
    id
}

fn grouped_provider_models(
    models: &[jev_chat_core::ipc::ChatCatalogModel],
    provider: ProviderKey,
) -> Vec<(String, Vec<String>)> {
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for m in models.iter().filter(|m| m.provider == provider) {
        let base = base_model_id(&m.id).to_owned();
        if let Some((_, variants)) = groups.iter_mut().find(|(b, _)| b == &base) {
            if !variants.contains(&m.id) {
                variants.push(m.id.clone());
            }
        } else {
            groups.push((base, vec![m.id.clone()]));
        }
    }
    groups
}

fn resolve_model_for_effort(base: &str, variants: &[String], effort: &str) -> String {
    let wanted_suffix = match effort {
        "Low" => Some("-low"),
        "Medium" => Some("-medium"),
        "High" => Some("-high"),
        _ => None,
    };
    if let Some(suffix) = wanted_suffix {
        let candidate = format!("{base}{suffix}");
        if variants.iter().any(|v| v == &candidate) {
            return candidate;
        }
    }
    if variants.iter().any(|v| v == base) {
        return base.to_owned();
    }
    for fallback in ["-high", "-medium", "-low"] {
        let candidate = format!("{base}{fallback}");
        if variants.iter().any(|v| v == &candidate) {
            return candidate;
        }
    }
    variants.first().cloned().unwrap_or_else(|| base.to_owned())
}

fn sync_pinned_model_effort(live: &mut LiveUiState) {
    let ChatPin::Model { provider, model } = &live.chat.pin else {
        return;
    };
    let provider = *provider;
    let base = base_model_id(model).to_owned();
    let groups = grouped_provider_models(&live.chat.models, provider);
    let Some((_, variants)) = groups.into_iter().find(|(b, _)| b == &base) else {
        return;
    };
    let resolved = resolve_model_for_effort(&base, &variants, live.effort);
    if resolved != *model {
        let next = ChatPin::Model { provider, model: resolved };
        live.chat.pin = next.clone();
        live.handle.set_pin(next);
    }
}

fn normalize_rel_path<'a>(path: &'a str, workspace: &str) -> &'a str {
    let trimmed = path.trim();
    let stripped = if !workspace.is_empty() {
        let ws = workspace.trim_end_matches('/');
        trimmed
            .strip_prefix(ws)
            .and_then(|rest| rest.strip_prefix('/'))
            .unwrap_or(trimmed)
    } else {
        trimmed
    };
    stripped.strip_prefix("./").unwrap_or(stripped)
}

fn find_diff_file_index(path: &str, diff_files: &[DiffFile], workspace: &str) -> Option<usize> {
    let target = normalize_rel_path(path, workspace);
    if target.is_empty() {
        return None;
    }
    if let Some(idx) = diff_files
        .iter()
        .position(|f| normalize_rel_path(&f.path, workspace) == target)
    {
        return Some(idx);
    }
    let suffix = format!("/{target}");
    diff_files.iter().position(|f| {
        let df = normalize_rel_path(&f.path, workspace);
        df.ends_with(&suffix) || target.ends_with(&format!("/{df}"))
    })
}

fn enrich_file_chips(items: &mut [ConversationItem], diff_files: &[DiffFile], workspace: &str) {
    if diff_files.is_empty() {
        return;
    }
    for item in items {
        if let ConversationItem::Turn(blocks) = item {
            for block in blocks {
                if let TurnBlock::Files(chips) = block {
                    for chip in chips {
                        if chip.add == 0 && chip.del == 0 {
                            if let Some(idx) = find_diff_file_index(&chip.path, diff_files, workspace) {
                                chip.add = diff_files[idx].add;
                                chip.del = diff_files[idx].del;
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod file_chip_diff_tests {
    use super::*;
    use turnout_conversation::domain::FileChipSpec;

    fn sample_diff(path: &str, add: u32, del: u32) -> DiffFile {
        DiffFile { path: path.into(), add, del, is_new: false, open: true, items: Vec::new() }
    }

    #[test]
    fn enrich_file_chips_populates_add_and_del_from_workspace_diff() {
        let diffs = vec![
            sample_diff("turnout/crates/conversation/src/domain/mod.rs", 12, 3),
            sample_diff("turnout/crates/conversation/src/interface/turns.rs", 25, 0),
        ];
        let mut items = vec![ConversationItem::Turn(vec![TurnBlock::Files(vec![
            FileChipSpec { path: "turnout/crates/conversation/src/domain/mod.rs".into(), add: 0, del: 0 },
            FileChipSpec { path: "/repo/turnout/crates/conversation/src/interface/turns.rs".into(), add: 0, del: 0 },
            FileChipSpec { path: "unrelated/other.rs".into(), add: 0, del: 0 },
        ])])];
        enrich_file_chips(&mut items, &diffs, "/repo");
        let ConversationItem::Turn(blocks) = &items[0] else {
            panic!("expected turn");
        };
        let TurnBlock::Files(chips) = &blocks[0] else {
            panic!("expected files block");
        };
        assert_eq!((chips[0].add, chips[0].del), (12, 3));
        assert_eq!((chips[1].add, chips[1].del), (25, 0));
        assert_eq!((chips[2].add, chips[2].del), (0, 0));
    }

    #[test]
    fn navigation_keybindings_parse_with_expected_modifiers() {
        let opt_left = gpui::Keystroke::parse("alt-left").expect("alt-left");
        assert!(opt_left.modifiers.alt && !opt_left.modifiers.shift && !opt_left.modifiers.platform);
        assert_eq!(opt_left.key, "left");

        let opt_shift_right = gpui::Keystroke::parse("alt-shift-right").expect("alt-shift-right");
        assert!(opt_shift_right.modifiers.alt && opt_shift_right.modifiers.shift && !opt_shift_right.modifiers.platform);
        assert_eq!(opt_shift_right.key, "right");

        let cmd_left = gpui::Keystroke::parse("cmd-left").expect("cmd-left");
        assert!(cmd_left.modifiers.platform && !cmd_left.modifiers.shift && !cmd_left.modifiers.alt);
        assert_eq!(cmd_left.key, "left");

        let cmd_shift_up = gpui::Keystroke::parse("cmd-shift-up").expect("cmd-shift-up");
        assert!(cmd_shift_up.modifiers.platform && cmd_shift_up.modifiers.shift);
        assert_eq!(cmd_shift_up.key, "up");
    }

    #[test]
    fn byte_to_utf16_and_clamp_handle_mid_multibyte_indices() {
        let text = "a日本🚀z";
        for idx in 0..=text.len() + 4 {
            let clamped = clamp_char_boundary(text, idx);
            assert!(text.is_char_boundary(clamped));
            let _ = byte_to_utf16(text, idx);
        }
        assert_eq!(byte_to_utf16(text, 1), 1);
        assert_eq!(byte_to_utf16(text, 2), 1);
        assert_eq!(byte_to_utf16(text, 4), 2);
        assert_eq!(byte_to_utf16(text, text.len()), 6);
    }
}
