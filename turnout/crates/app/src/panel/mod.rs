//! The panel of chats at the left: what it holds between frames, and what is done to the chats
//! in it. What it shows and in which order is worked out in the core
//! (`turnout_core::domain::sidebar`).

mod archived;
mod acts;
mod bar;
mod frame;
mod keep;
mod keys;
mod list;
mod menu;
mod rename;
pub(crate) mod rows;
mod store;
mod tip;

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::time::Instant;

use gpui::{
    App, Context, Entity, FocusHandle, Focusable, ScrollHandle, Subscription, Task,
};
use turnout_core::domain::live::{ChatId, LiveChat};
use turnout_core::domain::session::{SessionRow, Status, NEW_CHAT};
use turnout_core::domain::sidebar::chat::{blank, DRAFT};
use turnout_core::domain::sidebar::folder::Label;
use turnout_core::domain::sidebar::moves::Step;
use turnout_core::domain::sidebar::pick::Picked;
use turnout_core::domain::sidebar::recent::Recent;
use turnout_core::domain::sidebar::say::Asked;
use turnout_core::domain::sidebar::shelf::Shelf;
use turnout_core::domain::sidebar::{ChatLine, Fold, Line, LineId};

use crate::input::TextArea;
use crate::theme::Palette;
use crate::window::Workspace;

/// How many saved chats the panel knows.
pub(crate) const KNOWN: usize = 2000;

/// Which list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum View {
    /// Every chat, by folder.
    Chats,
    /// The archived chats.
    Archived,
}

/// A line where it is drawn.
#[derive(Debug, Clone)]
pub(crate) struct Spot {
    pub(crate) line: Line,
    pub(crate) step: Step,
    /// How far down the list, and how tall, in pixels: less than its full height while it is
    /// being uncovered or covered.
    pub(crate) top: f32,
    pub(crate) height: f32,
    pub(crate) full: f32,
    /// How much of it shows while it comes or goes.
    pub(crate) shows: f32,
}

/// One of the panel's lists: its lines, where they are, and where the person is in it.
#[derive(Default)]
pub(crate) struct Pane {
    pub(crate) lines: Vec<Line>,
    pub(crate) spots: Vec<Spot>,
    pub(crate) tall: f32,
    pub(crate) scroll: ScrollHandle,
    /// How tall its view was a frame ago.
    room: gpui::Pixels,
    /// The text size the lines were put in their places for; none when they changed since.
    laid: Option<crate::theme::Type>,
    /// The line the keyboard is on.
    pub(crate) at: Option<LineId>,
    /// A line to bring into view with the next frame.
    pub(crate) reveal: Option<LineId>,
}

/// The menu of a row, open.
pub(crate) struct RowMenu {
    pub(crate) of: menu::Of,
    /// Where its top left corner goes, if the window has room.
    pub(crate) at: gpui::Point<gpui::Pixels>,
    /// The line it was opened on, which stays lit.
    pub(crate) line: LineId,
    /// The row picked with the arrow keys.
    pub(crate) on: Option<usize>,
}

/// A chat to name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Named {
    /// The one saved under this key.
    Saved(String),
    /// One of this window's that has nothing saved yet.
    Loaded(ChatId),
}

/// A title being changed in its row.
pub(crate) struct Rename {
    pub(crate) line: LineId,
    pub(crate) of: Named,
    pub(crate) field: Entity<TextArea>,
    /// Whether it had the keyboard already: it is shut when that goes elsewhere.
    pub(crate) typed_in: bool,
    _events: Subscription,
}

/// Chats just archived, to bring back.
#[derive(Clone)]
pub(crate) struct Undo {
    keys: Vec<String>,
    rows: Vec<SessionRow>,
    /// The one that was on screen.
    on_screen: Option<(String, String)>,
}

/// What the panel says at its foot.
pub(crate) enum Bar {
    /// Something was done.
    Done { text: String, undo: Option<Undo> },
    /// "Delete 3 chats?"
    Delete(Asked),
    /// Something couldn't be done.
    Problem(String),
}

/// What the panel holds between frames.
pub(crate) struct Panel {
    pub(crate) view: View,
    pub(crate) chats: Pane,
    pub(crate) archived: Pane,
    /// Every chat there is, as the lists show it.
    all: Vec<ChatLine>,
    pub(crate) names: HashMap<String, Label>,
    live: Vec<LiveChat>,
    /// The chats behind the one on screen with a message that wasn't sent.
    unsent: (HashSet<String>, HashSet<ChatId>),
    shelf: Shelf,
    recent: Recent,
    pub(crate) fold: Fold,
    archived_rows: Vec<SessionRow>,
    /// How many of them were asked for.
    archived_read: usize,
    pub(crate) any_archived: bool,
    /// Whether the store was read at least once.
    pub(crate) read: bool,
    /// The saved chats or the folds changed since the lists were laid out.
    stale: bool,
    /// The person changed the list with their own hand: lay it out at once, and let the rows
    /// that come and go move.
    by_hand: bool,
    /// The pointer is on the list, and since when it hasn't moved.
    over: Option<Instant>,
    /// A layout that waits for the pointer to leave or rest.
    waits: Option<Task<()>>,
    turning: Option<(Instant, Vec<(Line, Step)>)>,
    /// The open chat's line and whether it was in Active, to bring it into view when it moves.
    open_at: Option<(LineId, bool)>,
    /// Whether the last frame showed it, which list, and whether its foot said something.
    around: (bool, View, bool),
    /// This frame shows the keyboard on the list.
    pub(crate) keyed: bool,
    /// Whether it is on screen.
    pub(crate) shown: bool,
    /// All of it, to tell whether something in it has the keyboard.
    pub(crate) whole: FocusHandle,
    /// How wide it is drawn, and the folder's path as it fits at its foot.
    pub(crate) width: f32,
    path: ((String, f32, gpui::Pixels), String),
    /// The list's own keyboard focus: one stop for Tab.
    pub(crate) list: FocusHandle,
    pub(crate) menu: Option<RowMenu>,
    /// The line pressed last, while the pointer is still on it: its tooltip stays away, so
    /// none comes up over what the press just changed.
    pressed: Option<LineId>,
    pub(crate) rename: Option<Rename>,
    pub(crate) picked: Picked,
    pub(crate) bar: Option<Bar>,
    /// The Keep button, which has the keyboard when a delete is asked for with it.
    pub(crate) keep: FocusHandle,
    /// The Delete button beside it.
    pub(crate) go: FocusHandle,
    /// The delete was asked for from the message box, which gets the keyboard back.
    from_box: bool,
    /// The Undo button, and whether the keyboard is on it.
    pub(crate) undo: FocusHandle,
    on_undo: bool,
    /// The pointer is on what the panel says at its foot, which stays as long.
    pub(crate) bar_held: bool,
    /// Where that is on screen.
    pub(crate) foot: ScrollHandle,
    bar_ends: Option<Task<()>>,
    /// When that went by itself: a press meant for it now lands on a row.
    bar_went: Option<Instant>,
    writes: store::Writes,
    kept: keep::Kept,
    _ages: Task<()>,
}

impl Panel {
    pub(crate) fn new(cx: &mut Context<Workspace>) -> Self {
        // Ages go on while nothing else happens.
        let ages = cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(20))
                .await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        });
        let kept = keep::load();
        Self {
            view: View::Chats,
            chats: Pane::default(),
            archived: Pane::default(),
            all: Vec::new(),
            names: HashMap::new(),
            live: Vec::new(),
            unsent: Default::default(),
            shelf: Shelf::default(),
            recent: Recent::default(),
            fold: Fold {
                closed: kept.closed.iter().cloned().collect(),
                ..Fold::default()
            },
            archived_rows: Vec::new(),
            archived_read: 0,
            any_archived: false,
            read: false,
            stale: true,
            by_hand: false,
            over: None,
            waits: None,
            turning: None,
            open_at: None,
            around: (true, View::Chats, false),
            keyed: false,
            shown: true,
            whole: cx.focus_handle(),
            width: 0.0,
            path: Default::default(),
            list: cx.focus_handle().tab_stop(true),
            menu: None,
            pressed: None,
            rename: None,
            picked: Picked::default(),
            bar: None,
            keep: cx.focus_handle().tab_stop(true),
            go: cx.focus_handle().tab_stop(true),
            from_box: false,
            undo: cx.focus_handle().tab_stop(true),
            on_undo: false,
            bar_held: false,
            foot: ScrollHandle::new(),
            bar_ends: None,
            bar_went: None,
            writes: store::Writes::default(),
            kept,
            _ages: ages,
        }
    }

    /// The list that shows.
    pub(crate) fn pane(&self) -> &Pane {
        match self.view {
            View::Chats => &self.chats,
            View::Archived => &self.archived,
        }
    }

    pub(crate) fn pane_mut(&mut self) -> &mut Pane {
        match self.view {
            View::Chats => &mut self.chats,
            View::Archived => &mut self.archived,
        }
    }

    /// How many chats this window runs a turn of, the ones that wait for the person among them.
    pub(crate) fn running(&self) -> usize {
        self.all.iter().filter(|c| c.runs_here()).count()
    }

    /// The chats behind the one on screen that wait for the person, the longest-waiting first.
    pub(crate) fn needing(&self) -> Vec<&LiveChat> {
        let waits = |c: &&LiveChat| !c.on_screen && c.status == Status::NeedsYou;
        let mut needing: Vec<&LiveChat> = self.live.iter().filter(waits).collect();
        needing.sort_by_key(|c| c.since_ms);
        needing
    }

    /// How many chats wait for the person, the one on screen among them, and the one to go to:
    /// the longest-waiting of the others, or else that one.
    pub(crate) fn waiting(&self) -> (usize, Option<&LiveChat>) {
        let behind = self.needing();
        let here = |c: &&LiveChat| c.on_screen && c.status == Status::NeedsYou;
        let here = self.live.iter().find(here);
        let count = behind.len() + usize::from(here.is_some());
        (count, behind.first().copied().or(here))
    }

    /// The dot on the button that shows the panel, while it is hidden: amber when a chat behind
    /// the one on screen waits for the person, plain when one has ended there unseen.
    pub(crate) fn news(&self) -> Option<gpui::Hsla> {
        if !self.needing().is_empty() {
            return Some(Palette::needs().into());
        }
        let mut behind = self.live.iter().filter(|c| !c.on_screen);
        behind.any(|c| c.unseen).then(|| Palette::text().into())
    }

    /// Whether `focus` is the field a chat is renamed in, which keeps the keyboard.
    pub(crate) fn typing(&self, focus: &FocusHandle, cx: &App) -> bool {
        let rename = self.rename.as_ref();
        rename.is_some_and(|r| r.field.read(cx).focus_handle(cx) == *focus)
    }

    /// The chat saved under `key`, archived ones too.
    pub(crate) fn chat(&self, key: &str) -> Option<ChatLine> {
        let has = |c: &&ChatLine| c.key.as_deref() == Some(key);
        let archived = self.archived.lines.iter().filter_map(Line::chat);
        self.all.iter().chain(archived).find(has).cloned()
    }

    /// Every chat that is or could be a row of the list, archived ones aside. The empty chat on
    /// screen has none.
    pub(crate) fn listed(&self) -> Vec<&ChatLine> {
        let empty = |c: &&LiveChat| !self.shelf.has_row(c);
        let empty: HashSet<ChatId> = self.live.iter().filter(empty).map(|c| c.id).collect();
        let listed = |c: &&ChatLine| !c.live.is_some_and(|id| empty.contains(&id));
        self.all.iter().filter(listed).collect()
    }

    /// The person changed the list: it is laid out with the next frame, whatever the pointer is
    /// on.
    pub(crate) fn changed_by_hand(&mut self) {
        self.stale = true;
        self.by_hand = true;
    }
}

/// The number the panel gives the new chat of `folder`: away from the ones the window counts up.
fn new_chat_of(folder: &str) -> ChatId {
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    folder.hash(&mut hash);
    ChatId(hash.finish() | 1 << 63)
}

impl Workspace {
    /// How many of the archived chats there is a use for: all while they show, or while the chat
    /// on screen is in no list and so may be one of them; else whether there is any.
    fn archived_wanted(&self) -> usize {
        let listed = |k: &String| self.saved.iter().any(|r| r.key == *k);
        let elsewhere = self.session.key.as_ref().is_some_and(|k| !listed(k));
        if elsewhere || self.panel.view == View::Archived {
            KNOWN
        } else {
            1
        }
    }

    /// Reads the saved sessions off the UI thread.
    pub(crate) fn reload_saved(&mut self, cx: &mut Context<Self>) {
        let history = self.history.clone();
        let writes = self.panel.writes.count;
        let wanted = self.archived_wanted();
        self.panel.archived_read = wanted;
        let task = cx
            .background_executor()
            .spawn(async move { (history.sessions(KNOWN), history.archived(wanted)) });
        cx.spawn(async move |this, cx| {
            let (rows, archived) = task.await;
            let _ = this.update(cx, |this, cx| {
                // Read before a change that has been made since: what shows is newer.
                if this.panel.writes.count != writes || this.panel.writes.under_way > 0 {
                    return;
                }
                let p = &mut this.panel;
                p.read = true;
                p.any_archived = !archived.is_empty();
                p.archived_rows = archived;
                p.stale = true;
                this.saved = rows;
                cx.notify();
            });
        })
        .detach();
    }

    /// The chats this window holds, and the new ones that were left with an unsent message. Those
    /// are one to a folder, and so is the empty chat on screen, which is the same one.
    fn panel_chats(&self) -> Vec<LiveChat> {
        let mut live = self.live_chats();
        for chat in live.iter_mut().filter(|c| c.on_screen && blank(c)) {
            chat.id = new_chat_of(&chat.folder);
        }
        let drafts = self.drafts.new_sessions();
        live.extend(drafts.into_iter().map(|(folder, draft)| LiveChat {
            id: new_chat_of(folder),
            key: None,
            title: NEW_CHAT.into(),
            folder: folder.to_owned(),
            status: Status::Idle,
            line: format!("{DRAFT}{}", crate::drafts::first_line(draft)),
            on_screen: false,
            unseen: false,
            since_ms: 0,
        }));
        live
    }

    /// Opens `chat`, saved or not.
    pub(crate) fn open_line(&mut self, chat: &ChatLine, cx: &mut Context<Self>) {
        match (chat.live, &chat.key) {
            (_, Some(key)) => self.open(chat.folder.clone(), Some(key.clone()), cx),
            // Its draft waits in the folder's new chat.
            (_, None) if chat.draft => self.open(chat.folder.clone(), None, cx),
            (Some(id), None) => self.show_chat(id, cx),
            (None, None) => {}
        }
        self.centre = crate::window::Centre::Conversation;
        cx.notify();
    }

    /// Opens a folder's group, or closes it.
    pub(crate) fn fold_folder(&mut self, folder: &str, open: bool, cx: &mut Context<Self>) {
        let p = &mut self.panel;
        p.pressed = Some(LineId::Folder(folder.to_owned()));
        if open {
            p.fold.closed.remove(folder);
        } else {
            p.fold.closed.insert(folder.to_owned());
            p.fold.all.remove(folder);
        }
        p.changed_by_hand();
        cx.notify();
    }

    /// Shows all of a folder's chats, or only the newest again.
    pub(crate) fn show_all(&mut self, folder: &str, all: bool, cx: &mut Context<Self>) {
        let p = &mut self.panel;
        if all {
            p.fold.all.insert(folder.to_owned());
        } else {
            p.fold.all.remove(folder);
            // From far down a long folder, its end is what is left of it.
            p.chats.reveal = Some(LineId::Folder(folder.to_owned()));
        }
        p.changed_by_hand();
        cx.notify();
    }
}
