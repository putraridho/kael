//! The chats this window holds at once. The one on screen lives in [`Workspace`]'s own fields,
//! where every view reads it; each other is a [`Chat`] behind it, with its engine, its turns and
//! everything about how it was left. Going to another chat swaps the two, so nothing in either
//! is stopped, read again or laid out anew.
//!
//! Each chat has an engine host of its own, and what that host says is taken in by the chat it
//! belongs to, on screen or not: for one behind, its state is swapped in, the update is taken
//! in the ordinary way, and it is swapped out again before anything is drawn.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{App, Context, ScrollHandle, Task};
use tokio::sync::mpsc::UnboundedReceiver;
use turnout_core::application::{BackTo, Command, EnginePort, OlderRead, Opened, Provider, Steer, SteerPart, Update};
use turnout_core::domain::asks::Picks;
use turnout_core::domain::live::{ChatId, LiveChat};
use turnout_core::domain::paths::in_full;
use turnout_core::domain::reveal::Reveal;
use turnout_core::domain::session::{Check, Mode, Session, Status};
use turnout_core::domain::transcript::{Changed, Step, StepState, Turn, TurnEnd, TurnEvent};
use turnout_core::infrastructure::engine::now_ms;

use crate::choices::Choices;
use crate::drafts::{Draft, Drafts, Slot};
use crate::reading::{Left, Spot};
use crate::transcript::goal::Goal;
use crate::transcript::ChatScroll;
use crate::window::{Centre, Workspace};

/// Starts an engine for one chat: where its commands go, and what it says.
pub(crate) type StartEngine =
    Rc<dyn Fn() -> (Box<dyn EnginePort>, UnboundedReceiver<Update>)>;

/// How many chats nobody waits for stay loaded behind the one on screen. The one longest ago on
/// screen goes first; its turns are in the store, and its draft, place and choices are kept.
const KEPT_READY: usize = 12;

/// How long a press on a saved chat waits for its turns to be read before it draws anything.
const READ_AT_ONCE: Duration = Duration::from_millis(15);

/// One chat behind the one on screen.
pub(crate) struct Chat {
    id: ChatId,
    pump: Task<()>,
    /// What its message box held.
    draft: String,
    /// Where the person was in it, and when they left; `None` before it was ever on screen.
    left: Option<Left>,
    /// Its last turn ended behind another chat.
    unseen: bool,
    /// Something came in since it was on screen.
    touched: bool,
    /// Its place in the order the chats were on screen.
    used: u64,
    // What follows is the chat's own part of [`Workspace`], under the same names.
    host: Box<dyn EnginePort>,
    session: Session,
    /// The AIs as its own engine would use them: one may refuse this chat's folder only.
    providers: Vec<Provider>,
    attachments: Vec<String>,
    workers_open: bool,
    plan_folded: crate::plan_panel::Folded,
    plan_scroll: ScrollHandle,
    plan_seen: Option<u32>,
    open_steps: HashSet<usize>,
    flipped_reasoning: HashSet<usize>,
    open_outputs: HashSet<(usize, usize)>,
    open_switches: HashSet<usize>,
    picks: Option<Picks>,
    page: usize,
    reached: usize,
    card_scroll: crate::card_body::CardScroll,
    diffs: Option<turnout_core::infrastructure::diff::Diffs>,
    diff_open: HashSet<String>,
    diff_target: Option<String>,
    answers: RefCell<crate::answers::Answers>,
    open_pictures: HashSet<(&'static str, usize, usize)>,
    room: f64,
    wants_start: bool,
    wants_export: bool,
    new_from: Option<usize>,
    notice: Option<String>,
    scroll: ChatScroll,
    changes_scroll: ScrollHandle,
    follow: crate::follow::Follow,
    moving: RefCell<crate::motion::Moving>,
    selection: RefCell<crate::selection::ChatSelection>,
    watched: Option<(usize, u64)>,
    reveal: Option<Reveal>,
}

impl Chat {
    fn new(id: ChatId, host: Box<dyn EnginePort>, pump: Task<()>, session: Session) -> Self {
        Self {
            id,
            pump,
            draft: String::new(),
            left: None,
            unseen: false,
            touched: false,
            used: 0,
            host,
            session,
            providers: Vec::new(),
            attachments: Vec::new(),
            workers_open: true,
            plan_folded: Default::default(),
            plan_scroll: ScrollHandle::new(),
            plan_seen: None,
            open_steps: HashSet::new(),
            flipped_reasoning: HashSet::new(),
            open_outputs: HashSet::new(),
            open_switches: HashSet::new(),
            picks: None,
            page: 0,
            reached: 0,
            card_scroll: crate::card_body::CardScroll::default(),
            diffs: None,
            diff_open: HashSet::new(),
            diff_target: None,
            answers: RefCell::default(),
            open_pictures: HashSet::new(),
            room: 0.0,
            wants_start: false,
            wants_export: false,
            new_from: None,
            notice: None,
            scroll: ChatScroll::default(),
            changes_scroll: ScrollHandle::new(),
            follow: crate::follow::Follow::default(),
            moving: RefCell::default(),
            selection: RefCell::default(),
            watched: None,
            reveal: None,
        }
    }

    fn live(&self, now_ms: u64) -> LiveChat {
        LiveChat::of(self.id, &self.session, false, self.unseen, now_ms)
    }

    /// Keeps what was typed and attached in it for when it is opened again.
    fn keep_draft(&mut self, drafts: &mut Drafts) {
        let (text, files) = (std::mem::take(&mut self.draft), std::mem::take(&mut self.attachments));
        let (slot, draft) = written_in(&self.session, text, files);
        drafts.keep(slot, draft);
    }
}

/// A saved chat on its way to the screen: its turns are being read.
struct Opening {
    key: String,
    _read: Task<()>,
}

/// The chats behind the one on screen, and what they share with it.
pub(crate) struct Chats {
    start: StartEngine,
    /// The chat whose state is in the window's own fields: the one on screen, except while an
    /// update of one behind is taken in.
    here: ChatId,
    pump: Task<()>,
    behind: Vec<Chat>,
    /// An update of a chat behind is being taken in: nothing on screen may change by it.
    taking_in: bool,
    /// What that update put in the chat's message box.
    typed: Option<String>,
    /// The mode, model, effort and helpers last chosen, here or in the terminal: what a chat
    /// starts with.
    kept: Option<Steer>,
    /// How many of these the window has sent to be kept.
    keeps: u64,
    /// Those of each saved chat.
    pub(crate) choices: Choices,
    opening: Option<Opening>,
    /// The modes of the copies made here, by key, until they are opened: the store has the mode saved
    /// with the chat, which may be a looser one picked elsewhere that this window didn't take over.
    pub(crate) copied_in: HashMap<String, Mode>,
    /// The copy of a chat asked for last, until it is open.
    pub(crate) forking: Option<crate::forks::Forking>,
    /// Counts up for each new chat and each time one leaves the screen.
    count: u64,
}

impl Chats {
    pub(crate) fn new(start: StartEngine, pump: Task<()>) -> Self {
        Self {
            start,
            here: ChatId(0),
            pump,
            behind: Vec::new(),
            taking_in: false,
            typed: None,
            kept: None,
            keeps: 0,
            choices: Choices::usual(),
            opening: None,
            copied_in: HashMap::new(),
            forking: None,
            count: 0,
        }
    }

    fn next(&mut self) -> u64 {
        self.count = self.count.saturating_add(1);
        self.count
    }

    /// Whether what is in the window's fields is a chat behind the one on screen, so nothing
    /// drawn may change: see [`Workspace::take_for`].
    pub(crate) fn taking_in(&self) -> bool {
        self.taking_in
    }

    /// Whether chat `id` is the one on screen.
    pub(crate) fn on_screen(&self, id: ChatId) -> bool {
        self.here == id
    }

    /// The check a new chat starts with, once it is known.
    pub(crate) fn usual_check(&self) -> Option<&Check> {
        self.kept.as_ref().map(|kept| &kept.check)
    }

    /// What a new chat starts with, once it is known.
    pub(crate) fn for_new(&self) -> Option<&Steer> {
        self.kept.as_ref()
    }

    /// The number of the choice made here last.
    pub(crate) fn keeps(&self) -> u64 {
        self.keeps
    }

    /// Goes by `steer` for new chats until the first news of what is kept.
    pub(crate) fn know(&mut self, steer: &Steer) {
        self.kept.get_or_insert_with(|| steer.clone());
    }

    /// Notes the choice made here last, one of `steer`, and says its number.
    pub(crate) fn keep(&mut self, steer: &Steer, choice: SteerPart) -> u64 {
        // Until the first news of what is kept, which is on its way, the others are the chat's.
        self.kept.get_or_insert_with(|| steer.clone()).take(choice, steer);
        self.keeps = self.keeps.saturating_add(1);
        self.keeps
    }

    /// Puts `text` in the message box of the chat behind that is being taken in.
    pub(crate) fn type_behind(&mut self, text: String) {
        self.typed = Some(text);
    }
}

/// Takes each update of chat `id`'s engine in, in order, for as long as the chat is held.
pub(crate) fn pump(
    id: ChatId,
    mut updates: UnboundedReceiver<Update>,
    cx: &mut Context<Workspace>,
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        while let Some(update) = updates.recv().await {
            if this
                .update(cx, |this, cx| this.take_for(id, update, cx))
                .is_err()
            {
                break;
            }
        }
    })
}

/// Swaps the named fields of a chat with the window's.
macro_rules! swap_fields {
    ($window:expr, $chat:expr; $($field:ident)*) => {
        $(std::mem::swap(&mut $window.$field, &mut $chat.$field);)*
    };
}

impl Workspace {
    fn swap(&mut self, chat: &mut Chat) {
        swap_fields!(self, chat;
            host session providers attachments workers_open plan_folded plan_scroll plan_seen open_steps flipped_reasoning open_outputs
            open_switches picks page reached card_scroll diffs diff_open diff_target answers open_pictures
            room wants_start wants_export new_from notice scroll changes_scroll follow moving selection
            watched reveal);
        std::mem::swap(&mut self.chats.here, &mut chat.id);
        std::mem::swap(&mut self.chats.pump, &mut chat.pump);
    }

    /// Every loaded chat that is on screen, or that would be missed if the list left it out: one
    /// that runs, waits on the person, ended while another was on screen, or isn't saved. The
    /// one on screen comes first.
    pub(crate) fn live_chats(&self) -> Vec<LiveChat> {
        let now = now_ms();
        let here = LiveChat::of(self.chats.here, &self.session, true, false, now);
        let behind = self.chats.behind.iter();
        std::iter::once(here)
            .chain(
                behind
                    .filter(|c| c.session.wanted_behind(c.unseen))
                    .map(|c| c.live(now)),
            )
            .collect()
    }

    /// Every message not sent yet, with whose it is: those kept, the one in the box, those of the
    /// chats behind, and the ones waiting for a turn to end.
    pub(crate) fn unsent_messages(&self, cx: &App) -> Vec<(Slot, Draft)> {
        let here = (&self.session, self.composer.read(cx).text(), &self.attachments);
        let behind = self.chats.behind.iter();
        let behind = behind.map(|c| (&c.session, c.draft.as_str(), &c.attachments));
        let held = std::iter::once(here).chain(behind).flat_map(|(session, text, files)| {
            let queued = session.queue.iter();
            let queued = queued.map(|q| (q.text.clone(), q.attachments.clone()));
            let last = std::iter::once((text.to_owned(), files.clone()));
            queued.chain(last).map(|(text, files)| written_in(session, text, files))
        });
        let kept = self.drafts.all().map(|(slot, draft)| (slot.clone(), draft.clone()));
        crate::draft_file::joined(kept.chain(held))
    }

    /// The titles of the chats whose AI is at work, the one on screen first, and whether each waits
    /// for the person's answer.
    pub(crate) fn at_work(&self) -> Vec<(String, bool)> {
        let behind = self.chats.behind.iter().map(|c| &c.session);
        let all = std::iter::once(&self.session).chain(behind);
        all.filter(|s| s.busy())
            .map(|s| (s.title.clone(), s.status() == Status::NeedsYou))
            .collect()
    }

    /// The chats that wait for the person's answer, the one on screen first.
    pub(crate) fn waiting(&self) -> Vec<(ChatId, String)> {
        let here = std::iter::once((self.chats.here, &self.session));
        let behind = self.chats.behind.iter().map(|c| (c.id, &c.session));
        here.chain(behind)
            .filter(|(_, s)| s.status() == Status::NeedsYou)
            .map(|(id, s)| (id, s.title.clone()))
            .collect()
    }

    /// The chats that aren't on screen and have words or files waiting in their message box: the
    /// saved ones by key, and the others.
    pub(crate) fn unsent(&self) -> (HashSet<String>, HashSet<ChatId>) {
        let mut saved: HashSet<String> = self.drafts.saved_chats().map(str::to_owned).collect();
        let mut others = HashSet::new();
        for chat in &self.chats.behind {
            if !unsent(&chat.draft, &chat.attachments) {
                continue;
            }
            match &chat.session.key {
                Some(key) => drop(saved.insert(key.clone())),
                None => drop(others.insert(chat.id)),
            }
        }
        (saved, others)
    }

    /// The saved chat pressed last, while its turns are read: its row reads as open already.
    pub(crate) fn opening_key(&self) -> Option<&str> {
        self.chats.opening.as_ref().map(|o| o.key.as_str())
    }

    /// The loaded chat saved under `key`.
    pub(crate) fn chat_of(&self, key: &str) -> Option<ChatId> {
        if self.session.key.as_deref() == Some(key) {
            return Some(self.chats.here);
        }
        let behind = self.chats.behind.iter();
        behind
            .filter(|c| c.session.key.as_deref() == Some(key))
            .map(|c| c.id)
            .next()
    }

    /// Whether a turn runs here in the chat saved under `key`.
    pub(crate) fn chat_busy(&self, key: &str) -> bool {
        if self.session.key.as_deref() == Some(key) {
            return self.session.busy();
        }
        let mut behind = self.chats.behind.iter();
        behind.any(|c| c.session.key.as_deref() == Some(key) && c.session.busy())
    }

    /// The chat on screen.
    pub(crate) fn chat_here(&self) -> ChatId {
        self.chats.here
    }

    /// Runs `f` with chat `id` in the window's fields, on screen or not; nothing when it isn't
    /// loaded any more. `f` may not open or show a chat.
    pub(crate) fn with_chat<R>(
        &mut self,
        id: ChatId,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Self, &mut Context<Self>) -> R,
    ) -> Option<R> {
        if id == self.chats.here {
            return Some(f(self, cx));
        }
        let mut chats = std::mem::take(&mut self.chats.behind);
        let out = chats.iter_mut().find(|c| c.id == id).map(|chat| {
            self.swap(chat);
            self.chats.taking_in = true;
            let out = f(self, cx);
            self.chats.taking_in = false;
            self.swap(chat);
            if let Some(typed) = self.chats.typed.take() {
                chat.draft = typed;
            }
            chat.touched = true;
            out
        });
        self.chats.behind = chats;
        out
    }

    /// What commands of the last turn of chat `id` changed, without what another chat that worked
    /// in the folder meanwhile says it edited. Commands of that one may have changed some of the
    /// rest.
    fn without_others(&self, id: ChatId, mut changed: Changed) -> Changed {
        let behind = self.chats.behind.iter().map(|c| (c.id, &c.session));
        let all = || behind.clone().chain([(self.chats.here, &self.session)]);
        let ours = all().find(|(chat, _)| *chat == id).and_then(|(_, session)| session.turns.last());
        let since = ours.map_or(0, |t| t.asked_ms);
        let meanwhile = |t: &&Turn| t.running() || t.asked_ms.saturating_add(t.took_ms.unwrap_or(0)) >= since;
        let here = Path::new(&changed.folder);
        for (_, other) in all().filter(|(chat, _)| *chat != id) {
            let there = Path::new(&other.folder);
            if !(here.starts_with(there) || there.starts_with(here)) {
                continue;
            }
            for turn in other.turns.iter().filter(meanwhile).filter(|t| !t.steps.is_empty()) {
                changed.shared = true;
                let edits = turn.steps.iter().filter_map(Step::changed);
                let edits: HashSet<PathBuf> = edits.map(|e| in_full(&other.folder, &e.path)).collect();
                changed.files.retain(|f| !edits.contains(&in_full(&changed.folder, &f.path)));
            }
        }
        changed
    }

    /// Takes in what chat `id`'s engine said, wherever the chat is. The window is drawn again
    /// for one behind only when its row in the list reads differently, not for each word.
    fn take_for(&mut self, id: ChatId, update: Update, cx: &mut Context<Self>) {
        let update = match update {
            Update::Turn(TurnEvent::Changed(changed)) => {
                Update::Turn(TurnEvent::Changed(self.without_others(id, changed)))
            }
            update => update,
        };
        // What is the same for all chats is taken in as it is, with the one on screen in place.
        let of_all = matches!(
            update,
            Update::Plans(_) | Update::Models(_) | Update::Steer { .. }
        );
        if of_all || id == self.chats.here {
            let sends = matches!(update, Update::Turn(TurnEvent::Ended(_)) | Update::Elsewhere(_));
            self.take(update, cx);
            if sends {
                self.keep_drafts(cx);
            }
            return;
        }
        let now = now_ms();
        let row = |this: &Self| {
            let mut behind = this.chats.behind.iter();
            behind.find(|c| c.id == id).map(|c| c.live(now))
        };
        let ended = matches!(update, Update::Turn(TurnEvent::Ended(_)));
        let sends = ended || matches!(update, Update::Elsewhere(_));
        let before = row(self);
        self.with_chat(id, cx, |this, cx| this.take(update, cx));
        if sends {
            // A queued message may be sent now: a crash must not bring it back.
            self.keep_drafts(cx);
        }
        if ended {
            if let Some(chat) = self.chats.behind.iter_mut().find(|c| c.id == id) {
                // One the person stopped holds no news; one that goes on with a queued
                // message isn't done yet.
                let end = chat.session.turns.last().and_then(|t| t.end.as_ref());
                chat.unseen |= end.is_some_and(|end| *end != TurnEnd::Stopped);
            }
            self.let_go_of_old();
        }
        if row(self) != before {
            cx.notify();
        }
    }

    /// Goes to a chat: the saved one under `resume`, or a new one in `folder`. A loaded one is
    /// put on screen as it is. Whatever runs in the one left goes on.
    pub(crate) fn open(&mut self, folder: String, resume: Option<String>, cx: &mut Context<Self>) {
        self.open_to(folder, resume, None, cx);
    }

    /// [`Self::open`], at the words a search found in it when `goal` has some.
    pub(crate) fn open_to(
        &mut self,
        folder: String,
        resume: Option<String>,
        goal: Option<Goal>,
        cx: &mut Context<Self>,
    ) {
        self.chats.opening = None;
        self.stop_seeking();
        let Some(key) = resume else {
            if !(self.session.untouched() && self.session.folder == folder) {
                self.open_chat(folder, None, cx);
            }
            self.centre = Centre::Conversation;
            cx.notify();
            return;
        };
        if self.session.key.as_deref() == Some(&key) {
            self.centre = Centre::Conversation;
            self.new_from = None;
            match goal {
                Some(goal) => self.seek(goal, cx),
                None => self.land(),
            }
        } else if let Some(id) = self.chat_of(&key) {
            self.show_chat(id, cx);
            if let Some(goal) = goal {
                self.seek(goal, cx);
            }
        } else {
            self.read_chat(folder, key, goal, cx);
        }
        cx.notify();
    }

    /// Reads the turns saved under `key` and shows them. That takes a few milliseconds, waited
    /// for here so the next frame is the chat itself; one that takes longer is read on behind
    /// the chat before, which stays meanwhile rather than an empty one.
    fn read_chat(
        &mut self,
        folder: String,
        key: String,
        goal: Option<Goal>,
        cx: &mut Context<Self>,
    ) {
        let (history, saved) = (self.history.clone(), key.clone());
        let back_to = match &goal {
            Some(goal) => Some(goal.back_to()),
            None => self.reading.back_to(&key).map(BackTo::Asked),
        };
        let choices = self.chats.choices.file();
        let read = cx.background_executor().spawn(async move {
            let opened = history.open(&saved, back_to)?;
            Some((opened, crate::choices::on_file(choices.as_deref(), &saved)))
        });
        let slow = match cx.foreground_executor().block_with_timeout(READ_AT_ONCE, read) {
            Ok(found) => return self.show_read(folder, key, found, goal, cx),
            Err(slow) => slow,
        };
        let opened = key.clone();
        let task = cx.spawn(async move |this, cx| {
            let found = slow.await;
            let _ = this.update(cx, |this, cx| {
                this.chats.opening = None;
                this.show_read(folder, opened, found, goal, cx);
                cx.notify();
            });
        });
        self.chats.opening = Some(Opening { key, _read: task });
    }

    /// Shows the chat read from under `key`, at `goal` when there is one, or says that it is gone.
    fn show_read(
        &mut self,
        folder: String,
        key: String,
        found: Option<(Opened, Option<Steer>)>,
        goal: Option<Goal>,
        cx: &mut Context<Self>,
    ) {
        match found {
            Some((opened, choices)) => {
                self.open_chat(folder, Some((key.clone(), opened, choices)), cx);
                self.centre = Centre::Conversation;
                self.fork_opened(&key);
                if let Some(goal) = goal {
                    self.seek(goal, cx);
                }
            }
            None => {
                self.notice = Some("That chat isn't saved any more.".into());
                self.reload_saved(cx);
            }
        }
    }

    /// Loads a chat and puts it on screen: its engine starts behind it. A `saved` one comes with
    /// its key and the choices on file for it.
    fn open_chat(
        &mut self,
        folder: String,
        saved: Option<(String, Opened, Option<Steer>)>,
        cx: &mut Context<Self>,
    ) {
        let left = self.load_chat(folder, saved, cx);
        self.put_away(left);
    }

    /// [`Self::open_chat`], giving back the chat that was on screen.
    fn load_chat(
        &mut self,
        folder: String,
        saved: Option<(String, Opened, Option<Steer>)>,
        cx: &mut Context<Self>,
    ) -> Chat {
        let resume = saved.as_ref().map(|(key, ..)| key.clone());
        let mut own = None;
        let (mut session, shown, older) = match saved {
            Some((key, Opened { conversation, older }, on_file)) => {
                own = self.chats.choices.opens(&key, on_file);
                let shown = conversation.logged;
                let session = Session::reopened(Some(key), folder.clone(), conversation);
                (session, shown, older)
            }
            None => (Session::new(folder.clone()), 0, None),
        };
        session.starting = true;
        let known = own.is_some() || self.chats.kept.is_some();
        let last = || self.chats.kept.clone().unwrap_or_else(|| self.steer());
        steer(&mut session, own.unwrap_or_else(last));
        if let Some(mode) = resume.as_ref().and_then(|key| self.chats.copied_in.remove(key)) {
            session.set_mode(mode.stricter(session.mode));
        }
        let draft = self.drafts.take(&Slot::of(resume.as_deref(), &folder));
        // A message written on Ask isn't sent on Full auto because that was picked since.
        if let Some(mode) = draft.mode {
            session.set_mode(mode.stricter(session.mode));
            session.mode_picked = true;
        }
        let mode = session.mode;
        let id = ChatId(self.chats.next());
        let (host, updates) = (self.chats.start)();
        host.send(Command::Open {
            folder: folder.clone(),
            resume: resume.clone(),
            shown,
            mode,
        });
        if let Some(older) = older {
            let read = cx.background_executor().spawn(async move { older() });
            cx.spawn(async move |this, cx| {
                let read = read.await;
                let _ = this.update(cx, |this, cx| {
                    this.with_chat(id, cx, |this, cx| this.older_came(read, cx));
                });
            })
            .detach();
        }
        let mut chat = Chat::new(id, host, pump(id, updates, cx), session);
        chat.touched = true;
        // As here, until its own engine says.
        chat.providers.clone_from(&self.providers);
        chat.left = resume.as_deref().and_then(|key| self.reading.take(key));
        (chat.draft, chat.attachments) = (draft.text, draft.files);
        let left = self.go_to(chat, cx);
        // From here on they are its own, whatever is picked in other chats.
        if known {
            self.keep_choices(false, cx);
        }
        left
    }

    /// The turns before the ones the chat in the window's fields opened with were read: they go
    /// over the others, and nothing on screen moves.
    fn older_came(&mut self, read: OlderRead, cx: &mut Context<Self>) {
        self.session.older_came(read.turns, read.spent, read.context);
        if std::mem::take(&mut self.wants_start) {
            self.scroll.to_start();
        }
        self.seek_on(cx);
        if std::mem::take(&mut self.wants_export) {
            self.export(cx);
        }
        self.refresh_diffs(cx);
        if !self.chats.taking_in() {
            cx.notify();
        }
    }

    /// Puts a loaded chat on screen as it was left, with what came in since.
    pub(crate) fn show_chat(&mut self, id: ChatId, cx: &mut Context<Self>) {
        self.chats.opening = None;
        self.stop_seeking();
        if let Some(at) = self.chats.behind.iter().position(|c| c.id == id) {
            let chat = self.chats.behind.remove(at);
            let left = self.go_to(chat, cx);
            self.put_away(left);
        }
        self.centre = Centre::Conversation;
        cx.notify();
    }

    /// Shows chat `id`, whose card waits for the person.
    pub(crate) fn show_waiting(&mut self, id: ChatId, cx: &mut Context<Self>) {
        self.show_chat(id, cx);
        self.card_came_up();
    }

    /// A click or key under way when a card came into view isn't an answer to it.
    pub(crate) fn card_came_up(&mut self) {
        let now = now_ms();
        if let Some(approval) = &mut self.session.approval {
            approval.shown_ms = now;
        }
        if let Some(questions) = &mut self.session.questions {
            questions.shown_ms = now;
        }
    }

    /// Swaps `chat` onto the screen and gives back the one that was there, noting where the
    /// person left it.
    fn go_to(&mut self, mut chat: Chat, cx: &mut Context<Self>) -> Chat {
        // A title being changed belongs to the chat being left.
        self.keep_title(cx);
        self.keep_step(true, cx);
        self.plan_presses = Default::default();
        let top = self.scroll.at_top().filter(|_| !self.follow.following());
        let left = Left {
            spot: top.map(|(key, above)| Spot {
                key,
                asked_ms: self.session.turns.get(key.turn).map_or(0, |t| t.asked_ms),
                above,
            }),
            at_ms: now_ms(),
        };
        self.host.send(Command::Shown(false));
        chat.host.send(Command::Shown(true));
        let draft = self
            .composer
            .update(cx, |box_, cx| box_.swap_draft(&chat.draft, cx));
        self.swap(&mut chat);
        chat.draft = draft;
        chat.used = self.chats.next();
        let (was, touched) = (chat.left.replace(left), std::mem::take(&mut chat.touched));
        chat.unseen = false;

        // What was open over the chat, or under the pointer in it.
        self.shut_steer(cx);
        self.menu = None;
        self.steer_view.chat_changed();
        self.preview = None;
        self.slash.shut = None;
        self.selection_menu = None;
        self.selection_pointer = None;
        self.over.clear();
        self.arrive(was, touched, cx);
        chat
    }

    /// The chat just swapped in, left as `was` and `touched` since, as the person finds it.
    fn arrive(&mut self, was: Option<Left>, touched: bool, cx: &mut Context<Self>) {
        // What came in while it was away is there; only what comes from here on moves.
        self.moving.get_mut().arrive();
        let last = self.session.turns.last_number();
        let running = last.filter(|_| self.session.busy());
        self.watched = running.map(|at| (at, self.session.turns[at].asked_ms));
        self.reveal = running.map(|at| Reveal::new(at, self.session.turns[at].answer.len()));
        self.step_since = running.and_then(|at| {
            let steps = &self.session.turns[at].steps;
            let step = steps.iter().rposition(|s| s.state == StepState::Running)?;
            Some((at, step, Instant::now().checked_sub(Duration::from_secs(1))?))
        });
        self.card_came_up();
        self.fit_card_rows(cx);
        self.card_moved = self.session.questions.is_some();

        let opens = was.map_or_else(Default::default, |was| {
            was.opens(self.session.turns.numbered().map(|(n, t)| (n, t.asked_ms)))
        });
        let kept_place = was.is_some_and(|w| w.spot.is_some()) && self.scroll.laid_out();
        if kept_place {
            // It stays on the part it was left at, whatever came in over or under that.
            self.new_from = opens.new_from.or(self.new_from);
        } else {
            self.new_from = opens.new_from;
            if let Some(spot) = opens.spot {
                self.scroll.to_part(spot.key, spot.above);
                self.follow.stay();
            } else if touched {
                self.follow = crate::follow::Follow::default();
                self.scroll_to_end();
            }
        }
        if self.session.busy() {
            self.start_tick(cx);
        } else {
            self._tick = None;
        }
        self.refresh_diffs(cx);
    }

    /// Keeps the chat that left the screen, or only its draft when nothing was ever asked in it.
    fn put_away(&mut self, mut chat: Chat) {
        if chat.session.untouched() {
            chat.keep_draft(&mut self.drafts);
            return;
        }
        self.chats.behind.push(chat);
        self.let_go_of_old();
    }

    /// Lets go of the chats longest ago on screen once more than [`KEPT_READY`] are held that
    /// nobody waits for.
    fn let_go_of_old(&mut self) {
        loop {
            let idle = |c: &&Chat| !c.session.wanted_behind(c.unseen);
            let mut idle: Vec<(u64, ChatId)> = self
                .chats
                .behind
                .iter()
                .filter(idle)
                .map(|c| (c.used, c.id))
                .collect();
            if idle.len() <= KEPT_READY {
                return;
            }
            idle.sort_unstable();
            let oldest = idle[0].1;
            let Some(at) = self.chats.behind.iter().position(|c| c.id == oldest) else {
                return;
            };
            let mut chat = self.chats.behind.remove(at);
            chat.keep_draft(&mut self.drafts);
            let Some(key) = chat.session.key.take() else {
                continue;
            };
            if let Some(left) = chat.left {
                self.reading.keep(key, left);
            }
        }
    }

    /// The chat saved under `key` was archived or deleted: its engine goes without saving it
    /// again, and if it was on screen a new chat in its folder takes its place.
    pub(crate) fn forget_chat(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.opening_key() == Some(key) {
            self.chats.opening = None;
        }
        if let Some(id) = self.chat_of(key) {
            self.drop_chat(id, cx);
        }
        cx.notify();
    }

    /// Lets go of chat `id` without saving it (again); one on screen makes way for a new chat of
    /// its folder.
    pub(crate) fn drop_chat(&mut self, id: ChatId, cx: &mut Context<Self>) {
        let gone = if id == self.chats.here {
            let folder = self.session.folder.clone();
            Some(self.load_chat(folder, None, cx))
        } else {
            let at = self.chats.behind.iter().position(|c| c.id == id);
            at.map(|at| self.chats.behind.remove(at))
        };
        if let Some(mut chat) = gone {
            chat.host.send(Command::Forget {
                key: chat.session.key.clone(),
            });
            // An archived one may come back.
            if chat.session.key.is_some() {
                chat.keep_draft(&mut self.drafts);
            }
        }
        cx.notify();
    }

    /// Names the loaded chat `id`; the name counts as the person's own.
    ///
    /// # Errors
    /// Why it couldn't be named, in words.
    pub(crate) fn rename_loaded(
        &mut self,
        id: ChatId,
        name: String,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let done = self.with_chat(id, cx, |this, _| this.name_here(name));
        cx.notify();
        done.unwrap_or(Ok(()))
    }

    /// Names the chat in the window's fields, here and in the store once it's saved.
    pub(crate) fn name_here(&mut self, name: String) -> Result<(), String> {
        // The turn running there would save over the new name as another session.
        if let Some(there) = &self.session.elsewhere.turn {
            return Err(format!(
                "it is running {}. Rename it once that ends",
                there.place.phrase()
            ));
        }
        self.session.title.clone_from(&name);
        // One whose first turn runs is saved when that ends, and named right after, also when the
        // window closes on it.
        if self.session.key.is_some() || self.session.busy() {
            self.host.send(Command::Rename(name));
        }
        Ok(())
    }

    /// Takes in the mode, model, effort and helpers something else kept: what the next new chat
    /// starts with. A chat with turns keeps the ones it was given. A choice made here since the
    /// `keeps`th, in whichever chat, wins, on the screen as in what is kept.
    ///
    /// It never has the AI ask less in a chat that has a message waiting to be sent, or whose mode
    /// the person picked: that message was written to be asked about.
    ///
    /// The first news of all is also for the chats opened before it, unless they have their own.
    pub(crate) fn take_steer(&mut self, kept: Steer, keeps: u64, cx: &mut Context<Self>) {
        if keeps != self.chats.keeps || self.chats.kept.as_ref() == Some(&kept) {
            return;
        }
        let first = self.chats.kept.is_none();
        let choices = &mut self.chats.choices;
        let here = unsent(self.composer.read(cx).text(), &self.attachments);
        let behind = self.chats.behind.iter_mut();
        let behind = behind.map(|c| (unsent(&c.draft, &c.attachments), &mut c.session));
        for (unsent, session) in std::iter::once((here, &mut self.session)).chain(behind) {
            let own = session.key.as_deref().is_some_and(|key| choices.knows(key));
            if session.turns.is_empty() || (first && !own) {
                let mut kept = kept.clone();
                let meant = session.mode_picked || (!first && unsent);
                // Between two that ask as much, the one picked for this chat stays.
                let as_much = session.mode_picked && session.mode.asks_as_much_as(kept.mode);
                if meant && (as_much || !kept.mode.asks_as_much_as(session.mode)) {
                    kept.mode = session.mode;
                }
                steer(session, kept.clone());
                if let Some(key) = &session.key {
                    choices.set(key, kept.clone());
                }
            }
        }
        self.chats.kept = Some(kept);
        self.write_choices(cx);
    }

    /// Puts back the files the last turn changed, unless a turn runs that could lose by it. A
    /// turn of another chat in the same folder may have written some of those files, and only
    /// says which once it ends.
    pub(crate) fn put_files_back(&mut self, cx: &mut Context<Self>) {
        let folder = std::path::Path::new(&self.session.folder);
        let shares = |c: &Chat| {
            let other = std::path::Path::new(&c.session.folder);
            c.session.busy() && (other.starts_with(folder) || folder.starts_with(other))
        };
        if self.session.busy() {
            self.notice = Some("Stop the running turn before you undo.".into());
        } else if let Some(other) = self.chats.behind.iter().find(|c| shares(c)) {
            self.notice = Some(format!(
                "\u{201c}{}\u{201d} is working in this folder. Put the files back once it ends.",
                other.session.title
            ));
        } else {
            self.host.send(Command::Undo);
        }
        cx.notify();
    }

    /// The window is closing: stops every running turn, and gives them a moment to end what
    /// they started and note that they were stopped.
    pub(crate) fn stop_all(&mut self, cx: &mut Context<Self>) -> impl std::future::Future<Output = ()> {
        let wrote = self.plan_edit.is_some();
        self.keep_step(true, cx);
        let running: Vec<&dyn EnginePort> = self
            .chats
            .behind
            .iter()
            .filter(|c| c.session.busy())
            .map(|c| &*c.host)
            .chain(self.session.busy().then_some(&*self.host))
            .collect();
        for host in &running {
            host.send(Command::Stop);
        }
        let stops = !running.is_empty() || wrote;
        // The messages that waited for the turns stopped now are written down with the drafts, and
        // aren't sent as those end.
        self.finish_drafts(cx);
        self.session.queue.clear();
        for chat in &mut self.chats.behind {
            chat.session.queue.clear();
        }
        self.finish_writes(cx);
        self.finish_choices(cx);
        self.finish_left(cx);
        let wait = stops.then(|| {
            cx.background_executor()
                .timer(Duration::from_millis(180))
        });
        async move {
            if let Some(wait) = wait {
                wait.await;
            }
        }
    }
}

/// A message with `text` and `files` not sent yet in the chat of `session`, and whose it is.
fn written_in(session: &Session, text: String, files: Vec<String>) -> (Slot, Draft) {
    let mode = Some(session.mode);
    let first = session.turns.iter().next().filter(|_| session.key.is_none());
    let slot = match first {
        Some(first) => Slot::Begun {
            folder: session.folder.clone(),
            asked_ms: first.asked_ms,
            prompt: first.prompt.clone(),
        },
        None => Slot::of(session.key.as_deref(), &session.folder),
    };
    (slot, Draft { text, files, mode })
}

/// Whether a message box with `text` and `files` holds something to send.
fn unsent(text: &str, files: &[String]) -> bool {
    !text.trim().is_empty() || !files.is_empty()
}

/// Gives `session` the choices `kept`, but for the mode it was left in: both programs save that
/// with the chat, so it is the newest.
fn steer(session: &mut Session, kept: Steer) {
    session.set_mode(session.left_in.unwrap_or(kept.mode));
    session.pick = kept.pick;
    session.effort = kept.effort;
    session.orchestrate = kept.orchestrate;
    session.reasoning = kept.reasoning;
    session.check = kept.check;
}
