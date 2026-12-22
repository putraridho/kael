//! Cmd-K's looks into what was said, which only the store can do: off the UI thread, once the
//! typing pauses, one at a time.

use std::time::Duration;

use gpui::{Context, Task, Window};
use turnout_core::domain::palette::find::Hit;
use turnout_core::domain::palette::rank::MOST;

use crate::window::Workspace;

/// How long the typing pauses before the store is asked.
pub(super) const PAUSE: Duration = Duration::from_millis(100);

/// Where the look into what was said is.
pub(super) enum Looks {
    Done,
    /// It starts once the typing pauses; another letter starts the wait again.
    Soon(#[allow(dead_code)] Task<()>),
    /// The store looks. What is typed meanwhile waits for it, so that it never has two to do.
    Now(#[allow(dead_code)] Task<()>),
}

impl Workspace {
    /// Asks the store for the chats where the words were said, `after` a while from the last
    /// letter, or once it has done the look it is at.
    pub(super) fn look_soon(&mut self, after: Duration, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.palette else {
            return;
        };
        if matches!(open.looks, Looks::Now(_)) {
            return;
        }
        open.looks = Looks::Soon(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(after).await;
            let _ = this.update_in(cx, |this, window, cx| this.look_now(window, cx));
        }));
    }

    fn look_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.palette else {
            return;
        };
        if !open.finder.waiting() {
            // One letter, which is in everything that was ever said.
            open.looks = Looks::Done;
            return;
        }
        let (look, query, history) = (open.look, open.finder.text().to_owned(), self.history.clone());
        open.looks = Looks::Now(cx.spawn_in(window, async move |this, cx| {
            let looks = cx.background_executor();
            let said = looks.spawn(async move { history.search(&query, MOST) }).await;
            let _ = this.update_in(cx, |this, window, cx| this.looked(look, said, window, cx));
        }));
    }

    /// The store answered look number `look`: its finds go under what shows, and an Enter that
    /// waited for them opens the first. Words typed meanwhile are looked for next.
    fn looked(&mut self, look: u64, said: Vec<Hit>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &mut self.palette else {
            return;
        };
        open.looks = Looks::Done;
        let opens = open.finder.land(look, said);
        if open.finder.waiting() {
            self.look_soon(Duration::ZERO, window, cx);
        } else {
            open.let_go();
        }
        if let Some(row) = opens {
            self.run_row(row, window, cx);
        }
        cx.notify();
    }
}
