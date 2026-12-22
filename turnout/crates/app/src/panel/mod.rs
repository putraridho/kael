//! The panel of chats at the left: what it holds between frames, and what is done to the chats
//! in it. What it shows and in which order is worked out in the core
//! (`turnout_core::domain::sidebar`).

mod archived;
mod bar;
mod frame;
mod keep;
mod keys;
mod list;
mod menu;
mod rename;
mod rows;
mod search;
mod tip;

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::time::Instant;

use gpui::{
    actions, App, AppContext, Context, Entity, FocusHandle, Focusable, KeyBinding, ScrollHandle,
    Subscription, Task, Window,
};
use turnout_core::domain::live::{ChatId, LiveChat};
use turnout_core::domain::session::{SessionMark, SessionRow, Status};
use turnout_core::domain::sidebar::chat::{blank, DRAFT};
use turnout_core::domain::sidebar::find::{By, Search, Words};
use turnout_core::domain::sidebar::folder::Label;
use turnout_core::domain::sidebar::moves::Step;
use turnout_core::domain::sidebar::pick::Picked;
use turnout_core::domain::sidebar::say::Asked;
use turnout_core::domain::sidebar::shelf::Shelf;
use turnout_core::domain::sidebar::{ChatLine, Fold, Line, LineId};

use crate::input::{FieldEvent, Height, TextArea};
use crate::theme::Palette;
use crate::window::Workspace;

actions!(turnout_panel, [FindChats]);

/// Binds the panel's key: Cmd-F or Ctrl-F to search the chats.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(crate::secondary!("f"), FindChats, None)]);
}

/// How many saved chats the panel knows.
pub(crate) const KNOWN: usize = 2000;

/// Which list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum View {
    /// Every chat, by folder.
    Chats,
    /// What the search finds.
    Found,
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

/// A title being changed in its row.
pub(crate) struct Rename {
    pub(crate) line: LineId,
    pub(crate) key: String,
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
    pub(crate) found: Pane,
    pub(crate) archived: Pane,
    /// Every chat there is, as the lists show it.
    all: Vec<ChatLine>,
    pub(crate) names: HashMap<String, Label>,
    live: Vec<LiveChat>,
    shelf: Shelf,
    pub(crate) fold: Fold,
    archived_rows: Vec<SessionRow>,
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
    /// This frame shows the keyboard on the list, or on the search's finds.
    pub(crate) keyed: bool,
    pub(crate) searching: bool,
    /// Whether it is on screen.
    pub(crate) shown: bool,
    /// How wide it is drawn, and the folder's path as it fits at its foot.
    pub(crate) width: f32,
    path: ((String, f32, gpui::Pixels), String),
    /// The list's own keyboard focus: one stop for Tab.
    pub(crate) list: FocusHandle,
    pub(crate) search: Search,
    pub(crate) words: Words,
    pub(crate) by: HashMap<LineId, By>,
    /// Titles of finds that start further on, so the word found in them shows.
    pub(crate) starts: HashMap<LineId, String>,
    starts_for: f32,
    pub(crate) field: Entity<TextArea>,
    look: Option<Task<()>>,
    pub(crate) menu: Option<RowMenu>,
    pub(crate) rename: Option<Rename>,
    pub(crate) picked: Picked,
    pub(crate) bar: Option<Bar>,
    /// The Keep button, which has the keyboard when a delete is asked for with it.
    pub(crate) keep: FocusHandle,
    /// The Delete button beside it.
    pub(crate) go: FocusHandle,
    bar_ends: Option<Task<()>>,
    /// Counts the changes made to the store, so rows read before one are not shown after it.
    writes: u64,
    writing: usize,
    kept: keep::Kept,
    _ages: Task<()>,
    _subs: Vec<Subscription>,
}

impl Panel {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let field = cx.new(|cx| {
            let mut area = TextArea::new("Search chats", None, cx);
            let height = Height {
                min: gpui::px(0.0),
                max_rows: 1,
            };
            area.set_height(height, cx);
            area.set_single_line(cx);
            area.set_history(false);
            area
        });
        let typed = cx.subscribe_in(
            &field,
            window,
            |this, _, event: &FieldEvent, window, cx| match event {
                FieldEvent::Changed => this.searched(cx),
                FieldEvent::Submit => this.open_found(window, cx),
                FieldEvent::Escape | FieldEvent::Files => {}
            },
        );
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
            found: Pane::default(),
            archived: Pane::default(),
            all: Vec::new(),
            names: HashMap::new(),
            live: Vec::new(),
            shelf: Shelf::default(),
            fold: Fold {
                closed: kept.closed.iter().cloned().collect(),
                ..Fold::default()
            },
            archived_rows: Vec::new(),
            any_archived: false,
            read: false,
            stale: true,
            by_hand: false,
            over: None,
            waits: None,
            turning: None,
            open_at: None,
            keyed: false,
            shown: true,
            width: 0.0,
            path: Default::default(),
            searching: false,
            list: cx.focus_handle().tab_stop(true),
            search: Search::default(),
            words: Words::default(),
            by: HashMap::new(),
            starts: HashMap::new(),
            starts_for: 0.0,
            field,
            look: None,
            menu: None,
            rename: None,
            picked: Picked::default(),
            bar: None,
            keep: cx.focus_handle().tab_stop(true),
            go: cx.focus_handle().tab_stop(true),
            bar_ends: None,
            writes: 0,
            writing: 0,
            kept,
            _ages: ages,
            _subs: vec![typed],
        }
    }

    /// The list that shows.
    pub(crate) fn pane(&self) -> &Pane {
        match self.view {
            View::Chats => &self.chats,
            View::Found => &self.found,
            View::Archived => &self.archived,
        }
    }

    pub(crate) fn pane_mut(&mut self) -> &mut Pane {
        match self.view {
            View::Chats => &mut self.chats,
            View::Found => &mut self.found,
            View::Archived => &mut self.archived,
        }
    }

    /// How many chats have a turn running, the ones that wait for the person among them.
    pub(crate) fn running(&self) -> usize {
        self.all.iter().filter(|c| c.busy()).count()
    }

    /// The dot on the button that shows the panel, while it is hidden: amber when a chat behind
    /// the one on screen waits for the person, plain when one has ended there unseen.
    pub(crate) fn news(&self) -> Option<gpui::Hsla> {
        let mut behind = self.live.iter().filter(|c| !c.on_screen);
        if behind.clone().any(|c| c.status == Status::NeedsYou) {
            return Some(Palette::needs().into());
        }
        behind.any(|c| c.unseen).then(|| Palette::text().into())
    }

    /// Whether `focus` is one of the panel's fields, which keep the keyboard.
    pub(crate) fn typing(&self, focus: &FocusHandle, cx: &App) -> bool {
        self.field.read(cx).focus_handle(cx) == *focus
            || self
                .rename
                .as_ref()
                .is_some_and(|r| r.field.read(cx).focus_handle(cx) == *focus)
    }

    /// The chat saved under `key`, archived ones too.
    pub(crate) fn chat(&self, key: &str) -> Option<ChatLine> {
        let has = |c: &&ChatLine| c.key.as_deref() == Some(key);
        self.all
            .iter()
            .find(has)
            .or_else(|| {
                let lines = self.found.lines.iter().chain(&self.archived.lines);
                lines.filter_map(Line::chat).find(has)
            })
            .cloned()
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
    /// Reads the saved sessions off the UI thread.
    pub(crate) fn reload_saved(&mut self, cx: &mut Context<Self>) {
        let history = self.history.clone();
        let writes = self.panel.writes;
        let archived = if self.panel.view == View::Archived {
            KNOWN
        } else {
            1
        };
        let task = cx
            .background_executor()
            .spawn(async move { (history.sessions(KNOWN), history.archived(archived)) });
        cx.spawn(async move |this, cx| {
            let (rows, archived) = task.await;
            let _ = this.update(cx, |this, cx| {
                // Read before a change that has been made since: what shows is newer.
                if this.panel.writes != writes || this.panel.writing > 0 {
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

    /// Changes the store off the UI thread, then reads it again; what shows was changed already.
    /// `then` gets the outcome.
    fn write_store(
        &mut self,
        write: impl FnOnce(&(dyn turnout_core::application::HistoryPort + Send + Sync)) -> Result<(), String>
            + Send
            + 'static,
        then: impl FnOnce(&mut Self, Result<(), String>, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.panel.writes += 1;
        self.panel.writing += 1;
        let history = self.history.clone();
        let task = cx
            .background_executor()
            .spawn(async move { write(history.as_ref()) });
        cx.spawn(async move |this, cx| {
            let did = task.await;
            let _ = this.update(cx, |this, cx| {
                this.panel.writes += 1;
                this.panel.writing -= 1;
                then(this, did, cx);
                this.reload_saved(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The chats saved under `keys`, sorted by whether they can be archived or deleted now.
    fn asked(&self, keys: &[String]) -> Asked {
        let chats: Vec<ChatLine> = keys.iter().filter_map(|k| self.panel.chat(k)).collect();
        let refs: Vec<&ChatLine> = chats.iter().collect();
        Asked::of(&refs, |c| {
            c.key.as_deref().is_some_and(|k| self.chat_busy(k))
        })
    }

    /// Takes the rows of `keys` out of every list at once, and gives the saved ones back.
    fn take_out(&mut self, keys: &[String]) -> Vec<SessionRow> {
        let (out, stay): (Vec<SessionRow>, Vec<SessionRow>) = std::mem::take(&mut self.saved)
            .into_iter()
            .partition(|r| keys.contains(&r.key));
        self.saved = stay;
        let p = &mut self.panel;
        p.archived_rows.retain(|r| !keys.contains(&r.key));
        p.search.forget(keys);
        p.picked.retain(|k| !keys.iter().any(|gone| gone == k));
        p.changed_by_hand();
        out
    }

    /// Lets go of the chats saved under `keys`; the one on screen makes way for a new chat of its
    /// folder. Returns which that was, as its folder and key.
    fn leave_chats(&mut self, keys: &[String], cx: &mut Context<Self>) -> Option<(String, String)> {
        let on_screen = self
            .session
            .key
            .clone()
            .filter(|k| keys.contains(k))
            .map(|k| (self.session.folder.clone(), k));
        for key in keys {
            self.forget_chat(key, cx);
        }
        on_screen
    }

    /// Archives the chats saved under `keys`, all but the running ones, and offers to bring them
    /// back.
    pub(crate) fn archive_chats(&mut self, keys: &[String], cx: &mut Context<Self>) {
        let asked = self.asked(keys);
        if let Some(why) = asked.refusal() {
            self.say(Bar::Problem(why), cx);
            return;
        }
        if asked.ready.is_empty() {
            return;
        }
        let on_screen = self.leave_chats(&asked.ready, cx);
        let undo = Undo {
            rows: self.take_out(&asked.ready),
            keys: asked.ready.clone(),
            on_screen,
        };
        self.panel.picked.clear();
        self.panel.any_archived = true;
        self.say(
            Bar::Done {
                text: asked.done("Archived"),
                undo: Some(undo),
            },
            cx,
        );
        self.mark_all(asked.ready, SessionMark::Archive(true), cx);
    }

    /// Undo: brings back the chats just archived, and the one that was on screen onto it.
    pub(crate) fn undo_archive(&mut self, undo: Undo, cx: &mut Context<Self>) {
        self.panel.bar = None;
        self.saved.extend(undo.rows);
        self.panel.changed_by_hand();
        self.mark_all(undo.keys, SessionMark::Archive(false), cx);
        if let Some((folder, key)) = undo.on_screen {
            // Only onto the empty chat that took its place, never away from something else.
            if self.session.untouched() {
                self.open(folder, Some(key), cx);
            }
        }
    }

    /// Restore, in the archived chats.
    pub(crate) fn restore_chats(&mut self, keys: &[String], cx: &mut Context<Self>) {
        let asked = self.asked(keys);
        let back: Vec<SessionRow> = self
            .panel
            .archived_rows
            .iter()
            .filter(|r| keys.contains(&r.key))
            .cloned()
            .collect();
        self.take_out(keys);
        self.saved.extend(back);
        self.panel.picked.clear();
        self.say(
            Bar::Done {
                text: asked.done("Restored"),
                undo: None,
            },
            cx,
        );
        self.mark_all(keys.to_vec(), SessionMark::Archive(false), cx);
    }

    /// Pins the chats saved under `keys`, or takes the pins off.
    pub(crate) fn pin_chats(&mut self, keys: &[String], on: bool, cx: &mut Context<Self>) {
        for row in self.saved.iter_mut().filter(|r| keys.contains(&r.key)) {
            row.pinned = on;
        }
        self.panel.picked.clear();
        self.panel.changed_by_hand();
        self.mark_all(keys.to_vec(), SessionMark::Pin(on), cx);
    }

    fn mark_all(&mut self, keys: Vec<String>, mark: SessionMark, cx: &mut Context<Self>) {
        self.write_store(
            move |store| keys.iter().try_for_each(|k| store.mark(k, mark.clone())),
            |this, did, cx| {
                if let Err(e) = did {
                    this.say(Bar::Problem(format!("Couldn\u{2019}t save that: {e}.")), cx);
                }
            },
            cx,
        );
    }

    /// Asks once before deleting the chats saved under `keys`. Asked for with the keyboard, the
    /// keyboard goes to Keep.
    pub(crate) fn ask_delete(
        &mut self,
        keys: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let asked = self.asked(keys);
        if let Some(why) = asked.refusal() {
            self.say(Bar::Problem(why), cx);
            return;
        }
        if asked.ready.is_empty() {
            return;
        }
        if window.last_input_was_keyboard() {
            window.focus(&self.panel.keep, cx);
        }
        self.say(Bar::Delete(asked), cx);
    }

    /// Delete, after the question.
    pub(crate) fn delete_chats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Bar::Delete(asked)) = self.panel.bar.take() else {
            return;
        };
        self.back_to_list(window, cx);
        // A turn may have started since the question was asked.
        let now = self.asked(&asked.ready);
        if let Some(why) = now.refusal() {
            self.say(Bar::Problem(why), cx);
            return;
        }
        self.leave_chats(&now.ready, cx);
        self.take_out(&now.ready);
        self.panel.picked.clear();
        let done = Asked {
            title: asked.title,
            ..now
        };
        let keys = done.ready.clone();
        self.write_store(
            move |store| store.delete(&keys).map(|_| ()),
            move |this, did, cx| {
                let bar = match did {
                    Ok(()) => Bar::Done {
                        text: done.done("Deleted"),
                        undo: None,
                    },
                    Err(e) => Bar::Problem(format!("Couldn\u{2019}t delete that: {e}.")),
                };
                this.say(bar, cx);
            },
            cx,
        );
    }

    /// Keep, after the question.
    pub(crate) fn keep_chats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel.bar = None;
        self.back_to_list(window, cx);
        cx.notify();
    }

    /// The keyboard goes from the question back to the list it came from.
    fn back_to_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.last_input_was_keyboard() {
            window.focus(&self.panel.list, cx);
        }
    }

    /// Shows `bar` at the panel's foot: a question stays until it's answered, anything else goes
    /// by itself.
    pub(crate) fn say(&mut self, bar: Bar, cx: &mut Context<Self>) {
        let stays = matches!(bar, Bar::Delete(_));
        self.panel.bar = Some(bar);
        self.panel.bar_ends = (!stays).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(8))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.panel.bar = None;
                    cx.notify();
                });
            })
        });
        cx.notify();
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
            title: "New session".into(),
            folder: folder.to_owned(),
            status: Status::Idle,
            line: format!("{DRAFT}{}", crate::drafts::first_line(draft)),
            on_screen: false,
            unseen: false,
            since_ms: 0,
        }));
        live
    }

    /// Opens the chat on `line`, saved or not.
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

    /// Shows the panel, whatever the window's width.
    fn show_panel(&mut self) {
        self.left_open = true;
        self.left_narrow = true;
        self.right_narrow = false;
    }
}
