//! What a page shows from files. It is read off the window's own thread.

use gpui::{Context, TaskExt};

use crate::window::Workspace;

/// The last of it that was read.
pub(crate) struct Read<T> {
    got: Option<T>,
    /// Which read is the latest: an older one that ends later is dropped.
    asked: u64,
    waits: bool,
}

impl<T> Default for Read<T> {
    fn default() -> Self {
        Self { got: None, asked: 0, waits: false }
    }
}

impl<T: Send + 'static> Read<T> {
    pub(crate) fn get(&self) -> Option<&T> {
        self.got.as_ref()
    }

    /// Whether it was asked for and nothing came yet.
    pub(super) fn first(&self) -> bool {
        self.waits && self.got.is_none()
    }

    /// It is this, until it is read again.
    pub(super) fn put(&mut self, now: T) {
        self.asked += 1;
        self.waits = false;
        self.got = Some(now);
    }

    /// Another page or folder: what was read is no longer so.
    pub(super) fn forget(&mut self) {
        *self = Self { asked: self.asked + 1, ..Self::default() };
    }

    /// Has `read` run, and puts what it finds `at` its place in the window.
    pub(super) fn ask(
        at: fn(&mut Workspace) -> &mut Self,
        read: impl FnOnce() -> T + Send + 'static,
        window: &mut Workspace,
        cx: &mut Context<Workspace>,
    ) {
        Self::ask_then(at, read, |_, _| {}, window, cx);
    }

    /// The same, where `news` hears what came before it takes the place of what was there.
    pub(super) fn ask_then(
        at: fn(&mut Workspace) -> &mut Self,
        read: impl FnOnce() -> T + Send + 'static,
        news: fn(&mut Workspace, &T),
        window: &mut Workspace,
        cx: &mut Context<Workspace>,
    ) {
        let this = at(window);
        this.asked += 1;
        this.waits = true;
        let asked = this.asked;
        let read = cx.background_executor().spawn(async move { read() });
        cx.spawn(async move |this, cx| {
            let now = read.await;
            this.update(cx, |this, cx| {
                if at(this).asked == asked {
                    news(this, &now);
                    at(this).put(now);
                    cx.notify();
                }
            })
        })
        .detach_and_log_err(cx);
    }
}
